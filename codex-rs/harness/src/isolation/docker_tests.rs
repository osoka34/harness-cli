use super::*;
use serde_json::json;

fn limits() -> Limits {
    Limits {
        privileged: false,
        docker_socket: false,
        cpu_cores: 2,
        memory_mib: 256,
        pids_limit: 64,
        disk_mib: 128,
        network_default: "deny".into(),
        allowed_hosts: vec![],
    }
}

fn image() -> String {
    format!("sha256:{}", "a".repeat(64))
}

#[test]
fn rejects_mutable_images_unsupported_limits_and_shared_inputs() -> Result<()> {
    for name in ["latest", "debian:latest", "sha256:abc", &"a".repeat(64)] {
        assert!(validate(name, &limits()).is_err());
    }
    for bad in [
        Limits {
            privileged: true,
            ..limits()
        },
        Limits {
            docker_socket: true,
            ..limits()
        },
        Limits {
            network_default: "allow".into(),
            ..limits()
        },
        Limits {
            allowed_hosts: vec!["example.org".into()],
            ..limits()
        },
        Limits {
            disk_mib: 1,
            ..limits()
        },
        Limits {
            memory_mib: u64::MAX,
            ..limits()
        },
        Limits {
            cpu_cores: 0,
            ..limits()
        },
        Limits {
            pids_limit: 0,
            ..limits()
        },
    ] {
        assert!(validate(&image(), &bad).is_err());
    }
    validate(&image(), &limits())?;
    let empty = tempfile::tempdir()?;
    assert!(input(empty.path()).is_err());
    for name in [".git", ".env", "credential.json", ".aws", "secret.key"] {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join(name), "private")?;
        assert!(input(dir.path()).is_err());
    }
    Ok(())
}

#[test]
fn only_the_owned_container_can_be_targeted_for_cleanup() {
    let id = "b".repeat(64);
    let doc = json!({"Id":id, "Config":{"Labels":{(OWNER):"test"}}});
    assert_eq!(owned(&doc, "test").unwrap(), id);
    assert!(owned(&doc, "other").is_err());
    assert!(
        owned(
            &json!({"Id":"--all","Config":{"Labels":{(OWNER):"test"}}}),
            "test"
        )
        .is_err()
    );
}

#[test]
fn exec_uses_the_container_id_and_the_pinned_stdio_command() {
    let container = Container {
        id: "c".repeat(64),
        owner: "owner".to_owned(),
        max_export: 1024,
    };
    let cmd = container.command();
    assert_eq!(cmd.as_std().get_program(), "docker");
    assert_eq!(
        cmd.as_std().get_args().collect::<Vec<_>>(),
        [
            "exec",
            "-i",
            "-w",
            "/workspace",
            container.id(),
            "/usr/local/bin/harness-exec"
        ]
    );
}

#[test]
fn mandatory_limits_must_be_observed_inside_the_container() -> Result<()> {
    let ok = "200000 100000\n268435456\n64\n65536\n65536\n";
    check_limits(ok, &limits(), false)?;
    assert!(check_limits(ok, &limits(), true).is_err());
    check_limits("200000 100000\n268435456\n64\n131072\n0\n", &limits(), true)?;
    for invalid in [
        ok.replace("200000", "max"),
        ok.replace("200000", "300000"),
        ok.replace("268435456", "max"),
        ok.replace("268435456", "536870912"),
        ok.replace("64\n", "128\n"),
        ok.replace("65536", "131072"),
        ok.replace("65536", "0"),
    ] {
        assert!(check_limits(&invalid, &limits(), false).is_err());
    }
    Ok(())
}

#[test]
fn rejects_ambient_environment_before_start() {
    assert!(check_environment(&json!(["HOME=/tmp", "HTTP_PROXY=", "https_proxy="])).is_ok());
    for name in [
        "HTTP_PROXY=http://dummy.invalid",
        "ACCESS_TOKEN=dummy",
        "PATH=/input",
    ] {
        assert!(check_environment(&json!([name])).is_err());
    }
}
