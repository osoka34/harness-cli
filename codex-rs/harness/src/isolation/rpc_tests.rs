use super::*;

const SESSION: &str = r#"{"id":1,"result":{"sessionId":"abc","environmentInfo":{"providerId":"sha256:7f6aa7be24634f6c9b65c20aa4f788265f7ec0f942a0e93add2e779299d17d44","executorVersion":"0.0.0","cwd":"file:///workspace","platformOs":"linux"}}}"#;

fn peer(init: &str, script: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.arg("-ec").arg(format!(
        r#"
        IFS= read -r request
        case "$request" in *'"method":"initialize"'*) ;; *) exit 1 ;; esac
        echo '{init}'
        IFS= read -r ready
        case "$ready" in *'"method":"initialized"'*) ;; *) exit 1 ;; esac
        {script}
        "#
    ));
    command
}

#[tokio::test]
async fn requires_fresh_compatible_workspace_session() {
    for init in [
        SESSION.replace("abc", ""),
        SESSION.replace("providerId", "missing"),
        SESSION.replace("sha256:", "wrong:"),
        SESSION.replace("/workspace", "/tmp"),
        SESSION.replace("0.0.0", "2.0.0"),
        SESSION.replace("linux", "other"),
        SESSION.replace("\"id\":1", "\"id\":3"),
    ] {
        assert!(Rpc::connect(peer(&init, "")).await.is_err());
    }
}

#[tokio::test]
async fn handles_notifications_and_advances_read_cursor_once() -> Result<()> {
    let mut rpc = Rpc::connect(peer(SESSION, r#"
        IFS= read -r start
        case "$start" in *'"cwd":"file:///workspace"'*) ;; *) exit 1 ;; esac
        echo '{"id":2,"result":{"processId":"p"}}'
        IFS= read -r write
        case "$write" in *'"writeId":"3"'*) ;; *) exit 1 ;; esac
        echo '{"method":"process/output","params":{"processId":"p","seq":1,"stream":"stdout","chunk":"AP8="}}'
        echo '{"id":3,"result":{"status":"accepted"}}'
        IFS= read -r first
        echo '{"id":4,"result":{"chunks":[{"seq":1,"stream":"stdout","chunk":"AP8="}],"nextSeq":2,"closed":false,"exited":false,"exitCode":null}}'
        IFS= read -r second
        case "$second" in *'"afterSeq":1'*) ;; *) exit 1 ;; esac
        echo '{"id":5,"result":{"chunks":[],"nextSeq":4,"closed":true,"exited":true,"exitCode":17}}'
        IFS= read -r stop
        echo '{"id":6,"result":{"running":false}}'
    "#)).await?;
    rpc.start("p", &["cat".into()]).await?;
    rpc.write_stdin("p", &[0, 255]).await?;
    let first = rpc.read("p", None).await?;
    assert_eq!(first.data, [0, 255]);
    assert!(!first.exited);
    let last = rpc.read("p", first.next_seq).await?;
    assert_eq!(last.exit_code, Some(17));
    assert!(last.exited);
    rpc.terminate("p").await?;
    Ok(())
}

#[tokio::test]
async fn file_access_restricts_paths_and_fails_closed_after_disconnect() -> Result<()> {
    let mut rpc = Rpc::connect(peer(
        SESSION,
        r#"
        IFS= read -r write
        case "$write" in *'"path":"file:///workspace/src/a"'*) ;; *) exit 1 ;; esac
        case "$write" in *'"followSymlinks":false'*) ;; *) exit 1 ;; esac
        echo '{"id":2,"result":{}}'
        IFS= read -r read
        echo '{"id":3,"result":{"dataBase64":"AP8="}}'
        IFS= read -r blocked
    "#,
    ))
    .await?;
    for path in [
        "",
        "/tmp",
        "../foo",
        "a//b",
        "a/./b",
        "a/.git/config",
        "%2e%2e/x",
        "a\\b",
    ] {
        assert!(rpc.read_file(path).await.is_err());
    }
    rpc.write_file("src/a", &[0, 255]).await?;
    assert_eq!(rpc.read_file("src/a").await?, [0, 255]);
    rpc.disconnect().await;
    assert!(rpc.read_file("src/a").await.is_err());
    Ok(())
}

#[tokio::test]
async fn cannot_reuse_channel_after_mismatched_response() -> Result<()> {
    let mut rpc = Rpc::connect(peer(
        SESSION,
        r#"
        IFS= read -r read
        echo '{"id":99,"result":{"dataBase64":""}}'
        IFS= read -r retry
        echo '{"id":3,"result":{"dataBase64":""}}'
    "#,
    ))
    .await?;
    assert!(rpc.read_file("a").await.is_err());
    assert!(rpc.read_file("a").await.is_err());
    Ok(())
}

#[tokio::test]
async fn rejects_lost_output_and_incomplete_frames() -> Result<()> {
    let mut rpc = Rpc::connect(peer(SESSION, r#"
        IFS= read -r read
        echo '{"id":2,"result":{"chunks":[{"seq":55,"chunk":"YQ=="}],"nextSeq":56,"exited":false,"closed":false}}'
    "#)).await?;
    assert!(rpc.read("p", None).await.is_err());
    let mut rpc = Rpc::connect(peer(
        SESSION,
        r#"
        IFS= read -r read
        printf '%s' '{"id":2,"result":{"dataBase64":"YQ=="}}'
    "#,
    ))
    .await?;
    assert!(rpc.read_file("a").await.is_err());
    Ok(())
}

#[tokio::test]
async fn closed_process_does_not_hide_evicted_first_chunk() -> Result<()> {
    let mut rpc = Rpc::connect(peer(SESSION, r#"
        IFS= read -r read
        echo '{"method":"process/exited","params":{"processId":"other","seq":1,"exitCode":0}}'
        echo '{"method":"process/exited","params":{"processId":"p","seq":3,"exitCode":0}}'
        echo '{"id":2,"result":{"chunks":[{"seq":2,"chunk":"YQ=="}],"nextSeq":3,"exited":true,"exitCode":0,"closed":true}}'
    "#)).await?;
    assert!(rpc.read("p", None).await.is_err());
    Ok(())
}

#[tokio::test]
async fn only_a_matching_exit_can_precede_late_output() -> Result<()> {
    let mut rpc = Rpc::connect(peer(SESSION, r#"
        IFS= read -r read
        echo '{"method":"process/exited","params":{"processId":"p","seq":1,"exitCode":0}}'
        echo '{"id":2,"result":{"chunks":[{"seq":2,"chunk":"YQ=="}],"nextSeq":3,"exited":true,"exitCode":0,"closed":true}}'
        IFS= read -r read
        echo '{"id":3,"result":{"chunks":[{"seq":4,"chunk":"Yg=="}],"nextSeq":5,"exited":true,"exitCode":0,"closed":true}}'
    "#)).await?;
    let page = rpc.read("p", None).await?;
    assert_eq!(page.data, b"a");
    assert!(rpc.read("p", page.next_seq).await.is_err());
    Ok(())
}

#[tokio::test]
async fn cancellation_invalidates_the_channel() -> Result<()> {
    let mut rpc = Rpc::connect(peer(
        SESSION,
        r#"
        IFS= read -r read
        IFS= read -r retry
        echo '{"id":3,"result":{"dataBase64":"YQ=="}}'
    "#,
    ))
    .await?;
    assert!(
        timeout(Duration::from_millis(50), rpc.read_file("a"))
            .await
            .is_err()
    );
    assert!(rpc.read_file("a").await.is_err());
    Ok(())
}
