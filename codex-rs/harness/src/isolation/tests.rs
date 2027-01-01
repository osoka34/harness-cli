use std::fs;
use tempfile::TempDir;

use super::*;
use crate::archive::git_command;

fn fixture() -> Result<(TempDir, Profile)> {
    let dir = tempfile::tempdir()?;
    for name in ["repo", "workers", "checks"] {
        fs::create_dir(dir.path().join(name))?;
    }
    let repo = dir.path().join("repo");
    fs::write(repo.join("value"), "base")?;
    fs::write(repo.join(".env"), "withheld")?;
    fs::write(dir.path().join("checks/test"), "test -e /tmp/dependency\n")?;
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec!["commit", "-qm", "test: seed isolated execution fixture"],
    ] {
        ensure!(git_command(&repo).args(args).status()?.success());
    }
    let mut profile = Profile::parse(crate::profile::tests::appendix_a())?;
    profile.milestone.max_active_containers = 3;
    profile.milestone.max_concurrent_tasks = 2;
    let limits = &mut profile.execution.container;
    limits.cpu_cores = 1;
    limits.memory_mib = 512;
    limits.disk_mib = 128;
    limits.pids_limit = 64;
    Ok((dir, profile))
}

fn pool(dir: &TempDir, profile: &Profile, image: &str) -> Result<Pool> {
    Pool::new(
        &dir.path().join("repo"),
        &dir.path().join("workers"),
        &dir.path().join("checks"),
        profile,
        image,
    )
}

#[test]
fn rejects_unsupported_execution_before_creating_a_worktree() -> Result<()> {
    let (dir, mut profile) = fixture()?;
    let image = format!("sha256:{}", "a".repeat(64));
    assert!(pool(&dir, &profile, "latest").is_err());
    profile
        .execution
        .container
        .allowed_hosts
        .push("example.org".into());
    assert!(pool(&dir, &profile, &image).is_err());
    profile.execution.container.allowed_hosts.clear();
    profile.execution.backend = Backend::CodexInContainer;
    assert!(pool(&dir, &profile, &image).is_err());
    profile.execution.backend = Backend::CentralExecServer;
    profile.milestone.max_active_containers = 1;
    assert!(pool(&dir, &profile, &image).is_err());
    assert_eq!(fs::read_dir(dir.path().join("workers"))?.count(), 0);
    Ok(())
}

fn shell(script: &str) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), script.into()]
}

async fn finish(
    session: &mut Session<'_>,
    id: &str,
    mut cursor: Option<u64>,
) -> Result<(Vec<u8>, i32)> {
    let mut bytes = vec![];
    for _ in 0..40 {
        let page = session.read(id, cursor).await?;
        bytes.extend(page.data);
        if page.exited {
            return Ok((bytes, page.exit_code.context("missing exit code")?));
        }
        cursor = page.next_seq;
    }
    anyhow::bail!("process did not exit")
}

async fn run(session: &mut Session<'_>, id: &str, script: &str) -> Result<i32> {
    session.start(id, &shell(script)).await?;
    Ok(finish(session, id, None).await?.1)
}

// Test fixtures have an explicit discard policy on test failure. Production
// controllers must retain unfinished work for a deliberate recovery decision.
struct FixturePool(Pool);

impl Drop for FixturePool {
    fn drop(&mut self) {
        for env in self
            .0
            .tasks
            .values()
            .filter_map(|t| t.worker.as_ref())
            .chain(self.0.verifier.iter())
        {
            let _ = std::process::Command::new("docker")
                .args(["rm", "-fv", env.container.id()])
                .output();
        }
    }
}

fn container_exists(binding: &Binding) -> Result<bool> {
    let output = std::process::Command::new("docker")
        .args([
            "ps",
            "-aq",
            "--no-trunc",
            "--filter",
            &format!("id={}", binding.environment),
        ])
        .output()?;
    ensure!(output.status.success());
    Ok(!output.stdout.is_empty())
}

fn check_footprint(image: &str, workers: [&Binding; 2]) -> Result<()> {
    let inspect = |args: &[&str]| -> Result<String> {
        let output = std::process::Command::new("docker").args(args).output()?;
        ensure!(output.status.success(), "Docker size inspection failed");
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    };
    let bytes = inspect(&["image", "inspect", "--format", "{{.Size}}", image])?.parse::<u64>()?;
    println!("Shared image {image}: {bytes} bytes");
    ensure!(bytes <= 128 * 1024 * 1024, "fixture image exceeds 128 MiB");
    for worker in workers {
        let stats = inspect(&[
            "container",
            "inspect",
            "--size",
            "--format",
            "{{.Image}} {{.SizeRw}}",
            &worker.environment,
        ])?;
        let (id, size) = stats
            .split_once(' ')
            .context("missing writable layer size")?;
        assert_eq!(id, image);
        let bytes = size.parse::<u64>()?;
        println!(
            "Worker {} writable layer: {bytes} bytes (excludes tmpfs)",
            worker.task
        );
    }
    Ok(())
}

fn paused_volume(binding: &Binding) -> Result<String> {
    let output = std::process::Command::new("docker")
        .args(["inspect", "--format", "{{.State.Paused}} {{range .Mounts}}{{if eq .Destination \"/workspace\"}}{{.Name}}{{end}}{{end}}", &binding.environment])
        .output()?;
    ensure!(output.status.success());
    let text = String::from_utf8(output.stdout)?;
    let volume = text
        .trim()
        .strip_prefix("true ")
        .context("worker not paused")?;
    ensure!(volume.len() == 64);
    Ok(volume.into())
}

fn assert_volume_removed(volume: &str) -> Result<()> {
    let output = std::process::Command::new("docker")
        .args(["volume", "ls", "-q", "--filter", &format!("name={volume}")])
        .output()?;
    ensure!(
        output.status.success() && output.stdout.is_empty(),
        "volume leaked"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_TEST_IMAGE built from this checkout"]
async fn live_isolation() -> Result<()> {
    let (dir, profile) = fixture()?;
    let image = std::env::var("HARNESS_TEST_IMAGE")?;
    let mut fixture = FixturePool(pool(&dir, &profile, &image)?);
    let controller = &mut fixture.0;
    let control = dir.path().join("host-control");
    fs::write(&control, "unchanged")?;
    let paths = ["value".to_owned()];
    let a = controller.start("A", 1, &paths).await?;
    let b = controller.start("B", 1, &paths).await?;
    assert_ne!(a.environment, b.environment);
    assert!(controller.start("C", 1, &paths).await.is_err());
    for stale in [
        Binding {
            task: b.task.clone(),
            ..a.clone()
        },
        Binding {
            attempt: 2,
            ..a.clone()
        },
        Binding {
            role: Role::Reviewer,
            ..a.clone()
        },
        Binding {
            session: b.session.clone(),
            ..a.clone()
        },
        Binding {
            environment: b.environment.clone(),
            ..a.clone()
        },
    ] {
        assert!(controller.session(&stale).is_err());
    }
    let mut first = controller.session(&a)?;
    first.write_file("value", b"alpha").await?;
    first
        .start(
            "echo",
            &shell("printf ready; read x; printf %s \"$x\"; exit 7"),
        )
        .await?;
    let ready = first.read("echo", None).await?;
    assert!(!ready.exited);
    assert_eq!(ready.data, b"ready");
    first.write_stdin("echo", b"stream\n").await?;
    assert_eq!(
        finish(&mut first, "echo", ready.next_seq).await?,
        (b"stream".to_vec(), 7)
    );
    first.start("stop", &shell("exec sleep 600")).await?;
    first.terminate("stop").await?;
    assert_ne!(finish(&mut first, "stop", None).await?.1, 0);
    let probe = format!(
        "test ! -e .git && test ! -e .env && test ! -e /var/run/docker.sock && test ! -e '{}' && test ! -e '{}' && test ! -w /checks/test && test -z \"$SSH_AUTH_SOCK$OPENAI_API_KEY\" && test \"$HOME\" = /tmp",
        control.display(),
        dir.path().join("repo").display()
    );
    assert_eq!(run(&mut first, "probe", &probe).await?, 0);
    let runtime_only = r#"
        for tool in cargo rustc rustup cc gcc clang make; do
            if command -v "$tool"; then exit 1; fi
        done
        for path in /usr/local/cargo /usr/local/rustup /root/.cargo /root/.rustup /build /src /target; do
            if test -e "$path"; then exit 1; fi
        done
    "#;
    assert_eq!(run(&mut first, "runtime-only", runtime_only).await?, 0);
    assert_ne!(
        run(&mut first, "modify-checks", "echo bad > /checks/test").await?,
        0
    );
    assert_eq!(
        run(
            &mut first,
            "install",
            "touch /tmp/dependency && sh /checks/test"
        )
        .await?,
        0
    );
    first
        .start(
            "writer",
            &shell("while :; do test -e /tmp/go && echo stale > value; sleep 1; done"),
        )
        .await?;
    let mut second = controller.session(&b)?;
    assert!(second.read("writer", None).await.is_err());
    assert_eq!(second.read_file("value").await?, b"base");
    second.write_file("value", b"beta").await?;
    assert_eq!(second.read_file("value").await?, b"beta");
    assert_eq!(controller.session(&a)?.read_file("value").await?, b"alpha");
    check_footprint(&image, [&a, &b])?;
    // A missing host staging directory must leave the revoked writer frozen.
    let actual = controller.root.clone();
    controller.root = dir.path().join("unavailable");
    assert!(controller.capture(&a).await.is_err());
    assert!(controller.session(&a).is_err());
    let volume = paused_volume(&a)?;
    controller.root = actual;
    let revision = controller.capture(&a).await?;
    assert_volume_removed(&volume)?;
    assert!(!container_exists(&a)?);
    let review = controller.review("A").await?;
    assert!(controller.session(&a).is_err());
    assert_ne!(review.environment, a.environment);
    let mut reader = controller.session(&review)?;
    assert_eq!(reader.read_file("value").await?, b"alpha");
    assert!(reader.write_file("value", b"wrong").await.is_err());
    assert_ne!(run(&mut reader, "write", "echo bad > value").await?, 0);
    assert_eq!(
        run(&mut reader, "scratch", "touch /tmp/go /tmp/dependency").await?,
        0
    );
    let clean = controller.verify("A").await?;
    assert_eq!(controller.revision("A")?, revision);
    let mut verifier = controller.session(&clean)?;
    assert_eq!(verifier.read_file("value").await?, b"alpha");
    assert_eq!(run(&mut verifier, "verify", "sh /checks/test").await?, 1);
    controller.cleanup("A").await?;
    assert!(!container_exists(&clean)?);
    assert!(!container_exists(&review)?);
    let rejected = controller.start("C", 1, &paths).await?;
    controller
        .session(&rejected)?
        .write_file("unexpected", b"unpublished")
        .await?;
    assert!(controller.capture(&rejected).await.is_err());
    assert!(controller.session(&rejected).is_err());
    assert!(controller.cleanup("C").await.is_err());
    let rejected_volume = paused_volume(&rejected)?;
    let frozen = dir.path().join("rejected.tar");
    controller.tasks["C"]
        .worker
        .as_ref()
        .context("missing worker")?
        .container
        .export(&frozen)
        .await?;
    let mut tar = tar::Archive::new(fs::File::open(frozen)?);
    let mut found = false;
    for entry in tar.entries()? {
        let mut entry = entry?;
        if entry.path()?.ends_with("unexpected") {
            assert_eq!(std::io::read_to_string(&mut entry)?, "unpublished");
            found = true;
        }
    }
    assert!(found);
    let wrong = Binding {
        environment: b.environment.clone(),
        ..rejected.clone()
    };
    assert!(controller.discard_failed(&wrong).await.is_err());
    assert!(controller.discard_failed(&b).await.is_err());
    let unfinished = controller.tasks["C"].tree.path().join("untracked");
    fs::write(&unfinished, "preserve")?;
    assert!(controller.discard_failed(&rejected).await.is_err());
    assert_eq!(fs::read_to_string(&unfinished)?, "preserve");
    fs::rename(unfinished, dir.path().join("saved"))?;
    assert!(controller.discard_failed(&wrong).await.is_err());
    let lock = dir.path().join("repo/.git/refs/heads/task/M-01/C-1.lock");
    fs::write(&lock, "busy")?;
    assert!(controller.discard_failed(&rejected).await.is_err());
    fs::remove_file(lock)?;
    assert!(controller.discard_failed(&wrong).await.is_err());
    controller.discard_failed(&rejected).await?;
    assert_volume_removed(&rejected_volume)?;
    assert!(!container_exists(&rejected)?);
    assert!(controller.cleanup("B").await.is_err());
    let mut remaining = controller.session(&b)?;
    assert_eq!(remaining.read_file("value").await?, b"beta");
    remaining.rpc.lose_transport().await?;
    let command = shell(&format!("echo wrong > '{}'", control.display()));
    assert!(remaining.start("offline", &command).await.is_err());
    assert_eq!(fs::read_to_string(&control)?, "unchanged");
    controller.capture(&b).await?;
    assert_eq!(
        fs::read_to_string(controller.tasks["B"].tree.path().join("value"))?,
        "beta"
    );
    controller.cleanup("B").await?;
    assert_eq!(fs::read_to_string(dir.path().join("repo/value"))?, "base");
    assert_eq!(fs::read_dir(dir.path().join("workers"))?.count(), 0);
    Ok(())
}
