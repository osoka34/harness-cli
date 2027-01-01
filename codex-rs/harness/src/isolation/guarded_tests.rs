use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::Result;
use anyhow::ensure;
use codex_state::SqliteConfig;
use codex_utils_absolute_path::AbsolutePathBuf;
use tempfile::TempDir;

use super::Binding;
use super::Runtime;
use crate::Archive;
use crate::Profile;
use crate::archive::git_command;
use crate::environment::Kind;
use crate::environment::Pin;
use crate::ledger::Ledger;
use crate::policy::{Action, Limits, Restrictions, fixture};

pub(super) async fn approved(
    kind: Kind,
    image: &str,
    script: &str,
    prepare: fn(&Path, &Path) -> Result<()>,
) -> Result<(TempDir, Runtime)> {
    with_inputs(kind, image, script, prepare, 600, |_, _| Ok(())).await
}

async fn with_inputs(
    kind: Kind,
    image: &str,
    script: &str,
    prepare: fn(&Path, &Path) -> Result<()>,
    seconds: u64,
    after_approval: impl FnOnce(&Path, &mut BTreeMap<Kind, String>) -> Result<()>,
) -> Result<(TempDir, Runtime)> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("repo");
    let checks = dir.path().join("checks");
    let root = dir.path().join("work");
    fs::create_dir_all(repo.join("src"))?;
    fs::create_dir_all(checks.join("deps"))?;
    fs::create_dir(&root)?;
    fs::write(checks.join("run"), script)?;
    fs::write(repo.join("hidden"), "outside")?;
    prepare(&repo, &checks)?;
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec!["commit", "-qm", "test: seed approved task"],
    ] {
        ensure!(git_command(&repo).args(args).status()?.success());
    }
    let archive = Archive::new(repo.clone(), root.clone())?;
    let mut images = BTreeMap::from([(kind, image.to_owned())]);
    let pin = Pin::select(
        &archive,
        &archive.head()?,
        &["src".into()],
        None,
        &images,
        &checks,
    )?;
    let mut policy = fixture(pin);
    let now = super::guarded::now()?;
    policy.expires_at = now + seconds;
    let limits = Limits {
        operations: 1000,
        tokens: 1000,
        cpu_cores: 1,
        memory_mib: 768,
        disk_mib: 192,
        pids_limit: 128,
        max_active_containers: 3,
    };
    policy.grants.limits = limits;
    policy.tasks.get_mut("A").unwrap().grants.limits = limits;
    policy.tasks.insert("B".into(), policy.tasks["A"].clone());
    let mut profile = Profile::parse(crate::profile::tests::appendix_a())?;
    profile.milestone.id = policy.milestone.clone();
    let config = SqliteConfig::new_for_testing(AbsolutePathBuf::try_from(dir.path())?);
    let mut outer = Restrictions::for_policy(&policy);
    for layer in [&mut outer.project, &mut outer.organization, &mut outer.host] {
        layer.grants.actions.insert(Action::Review);
    }
    policy
        .tasks
        .get_mut("A")
        .unwrap()
        .grants
        .actions
        .remove(&Action::ProposeTests);
    let mut ledger = Ledger::open(config, outer).await?;
    let prompt = ledger.propose(policy, now).await?;
    ledger.resolve(&prompt.hash, true, now).await?;
    after_approval(&checks, &mut images)?;
    let inputs = BTreeMap::from([("A".into(), checks.clone()), ("B".into(), checks)]);
    let runtime = Runtime::new(ledger, profile, &repo, &root, images, inputs)?;
    Ok((dir, runtime))
}

pub(super) async fn passed(runtime: &mut Runtime, binding: &Binding) -> Result<Vec<u8>> {
    runtime.begin_tests(binding).await?;
    let mut output = vec![];
    for _ in 0..240 {
        let page = runtime.poll_tests(binding).await?;
        output.extend(page.data);
        if page.exited {
            ensure!(
                page.exit_code == Some(0),
                "fixture failed {:?}: {}",
                page.exit_code,
                String::from_utf8_lossy(&output)
            );
            return Ok(output);
        }
    }
    anyhow::bail!("check timeout")
}

#[tokio::test]
#[ignore = "requires HARNESS_TEST_IMAGE and Docker"]
async fn live_policy() -> Result<()> {
    let script = r#"set -eu
test ! -e hidden
test ! -w src/value
test ! -w /checks/run
if [ "$(cat src/value)" = long ]; then
    printf running
    exec sleep 600
fi
cat src/value
"#;
    let image = std::env::var("HARNESS_TEST_IMAGE")?;
    let (dir, mut runtime) = approved(Kind::Base, &image, script, |repo, _| {
        fs::write(repo.join("src/value"), "base")?;
        Ok(())
    })
    .await?;
    let a = runtime.start("A", 1).await?;
    let b = runtime.start("B", 1).await?;
    assert_eq!(runtime.read_tests(&a).await?, script.as_bytes());
    assert!(runtime.close().await.is_err());
    for _ in 0..10 {
        assert_eq!(runtime.read_file(&a, "src/value").await?, b"base");
    }
    assert!(runtime.write_file(&a, "/checks/run", b"bad").await.is_err());
    assert!(runtime.read_file(&a, "hidden").await.is_err());
    assert!(
        runtime
            .write_file(&a, "src/../hidden", b"bad")
            .await
            .is_err()
    );
    let wrong = Binding {
        environment: b.environment.clone(),
        ..a.clone()
    };
    assert!(runtime.read_tests(&wrong).await.is_err());
    assert!(runtime.read_file(&wrong, "src/value").await.is_err());
    for action in [
        Action::Terminal,
        Action::Patch,
        Action::Mcp,
        Action::Plugin,
        Action::Browser,
        Action::External,
        Action::Hook,
        Action::Unknown,
        Action::Network,
    ] {
        assert!(runtime.unsupported(&a, action).await.is_err());
    }
    runtime.write_file(&a, "src/value", b"edit").await?;
    assert_eq!(passed(&mut runtime, &a).await?, b"edit");
    runtime.capture(&a).await?;
    let reviewer = runtime.review("A").await?;
    assert!(runtime.read_file(&a, "src/value").await.is_err());
    assert!(
        runtime
            .write_file(&reviewer, "src/value", b"bad")
            .await
            .is_err()
    );
    assert!(runtime.propose_test(&b, b"exit 0").await.is_err());
    let mut next = runtime.ledger().policy().unwrap().clone();
    next.version += 1;
    assert_eq!(
        runtime
            .propose_test(&reviewer, b"true")
            .await
            .unwrap_err()
            .downcast::<crate::policy::Decision>()?,
        crate::policy::Decision::RequireApproval(crate::policy::Reason::Scope)
    );
    next.tasks
        .get_mut("A")
        .unwrap()
        .grants
        .actions
        .insert(Action::ProposeTests);
    let extension = runtime.propose(next.clone()).await?;
    assert!(!extension.duplicate);
    assert!(runtime.propose(next.clone()).await?.duplicate);
    runtime.resolve(&extension.hash, false).await?;
    assert!(runtime.propose_test(&reviewer, b"true").await.is_err());
    assert!(runtime.propose(next.clone()).await.is_err());
    assert_eq!(runtime.read_file(&reviewer, "src/value").await?, b"edit");
    next.grants.actions.insert(Action::Review);
    let extension = runtime.propose(next).await?;
    runtime.resolve(&extension.hash, true).await?;
    runtime.propose_test(&reviewer, b"true").await?;
    let id = runtime
        .propose_test(&reviewer, b"test -r src/value")
        .await?;
    let proposal = runtime.review_proposal("A", &id).await?;
    assert_eq!(proposal, b"test -r src/value");
    assert_eq!(passed(&mut runtime, &reviewer).await?, b"edit");
    assert_eq!(fs::read_to_string(dir.path().join("checks/run"))?, script);
    runtime.cleanup("A").await?;
    runtime.write_file(&b, "src/value", b"long").await?;
    runtime.begin_tests(&b).await?;
    let mut started = false;
    for _ in 0..20 {
        if runtime.poll_tests(&b).await?.data == b"running" {
            started = true;
            break;
        }
    }
    assert!(started);
    let run = runtime.running_id("B")?;
    runtime.revoke().await?;
    assert!(runtime.read_file(&b, "src/value").await.is_err());
    assert!(runtime.start("A", 2).await.is_err());
    assert!(runtime.poll_tests(&b).await.is_err());
    let output = std::process::Command::new("docker")
        .args(["ps", "-aq", "--filter", &format!("id={run}")])
        .output()?;
    assert!(output.status.success() && output.stdout.is_empty());
    let sha = runtime.revision("B")?;
    let out = git_command(&dir.path().join("repo"))
        .args(["show", &format!("{sha}:src/value")])
        .output()?;
    assert!(out.status.success());
    assert_eq!(out.stdout, b"long");
    runtime.cleanup("B").await?;
    runtime.close().await?;
    Ok(())
}

fn project(repo: &Path, checks: &Path) -> Result<()> {
    fs::write(repo.join("src/value"), "ok")?;
    fs::write(checks.join("deps/helper"), "dependency")?;
    Ok(())
}

#[tokio::test]
async fn changed_inputs_are_rejected_before_docker() -> Result<()> {
    let image = format!("sha256:{}", "a".repeat(64));
    let wrong = with_inputs(Kind::Base, &image, "true", project, 600, |_, images| {
        images.clear();
        Ok(())
    })
    .await;
    assert!(
        wrong
            .err()
            .unwrap()
            .to_string()
            .contains("untrusted profile")
    );
    let missing = with_inputs(Kind::Base, &image, "true", project, 600, |checks, _| {
        fs::remove_file(checks.join("deps/helper"))?;
        Ok(())
    })
    .await;
    assert!(missing.err().unwrap().to_string().contains("dependencies"));
    Ok(())
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_TEST_IMAGE"]
async fn live_expiry_interrupts_without_polling() -> Result<()> {
    let image = std::env::var("HARNESS_TEST_IMAGE")?;
    let (_dir, mut runtime) =
        with_inputs(Kind::Base, &image, "exec sleep 600", project, 7, |_, _| {
            Ok(())
        })
        .await?;
    let writer = runtime.start("A", 1).await?;
    runtime.write_file(&writer, "src/value", b"saved").await?;
    runtime.begin_tests(&writer).await?;
    let id = runtime.running_id("A")?;
    let end = runtime.ledger().policy().unwrap().expires_at;
    while super::guarded::now()? < end + 2 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let state = std::process::Command::new("docker")
        .args(["inspect", "--format", "{{.State.Status}}", &id])
        .output()?;
    assert!(state.status.success());
    assert!(matches!(
        String::from_utf8(state.stdout)?.trim(),
        "paused" | "exited"
    ));
    assert!(runtime.watchdog_finished());
    assert!(runtime.poll_tests(&writer).await.is_err());
    assert!(runtime.read_file(&writer, "src/value").await.is_err());
    runtime.capture(&writer).await?;
    runtime.cleanup("A").await?;
    runtime.close().await
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_TEST_IMAGE"]
async fn live_restart_keeps_one_approval_and_retires_old_sessions() -> Result<()> {
    let image = std::env::var("HARNESS_TEST_IMAGE")?;
    let (dir, mut runtime) = approved(Kind::Base, &image, "true", project).await?;
    let first = runtime.start("A", 1).await?;
    for _ in 0..10 {
        assert_eq!(runtime.read_file(&first, "src/value").await?, b"ok");
    }
    runtime.capture(&first).await?;
    runtime.cleanup("A").await?;
    let outer = runtime.ledger().restrictions().clone();
    let hash = runtime.ledger().policy_hash().unwrap().to_owned();
    runtime.close().await?;
    drop(runtime);
    let config = SqliteConfig::new_for_testing(AbsolutePathBuf::try_from(dir.path())?);
    let ledger = Ledger::open(config, outer).await?;
    assert_eq!(ledger.policy_hash(), Some(hash.as_str()));
    assert_eq!(ledger.usage().operations, 11);
    let mut profile = Profile::parse(crate::profile::tests::appendix_a())?;
    profile.milestone.id = ledger.policy().unwrap().milestone.clone();
    let checks = dir.path().join("checks");
    let inputs = BTreeMap::from([("A".into(), checks.clone()), ("B".into(), checks)]);
    let images = BTreeMap::from([(Kind::Base, image)]);
    let mut runtime = Runtime::new(
        ledger,
        profile,
        &dir.path().join("repo"),
        &dir.path().join("work"),
        images,
        inputs,
    )?;
    let next = runtime.start("A", 2).await?;
    assert!(runtime.read_file(&first, "src/value").await.is_err());
    assert_eq!(runtime.read_file(&next, "src/value").await?, b"ok");
    assert_eq!(
        runtime
            .ledger()
            .history()
            .await?
            .iter()
            .filter(|entry| matches!(entry.event, crate::ledger::Event::Proposed))
            .count(),
        1
    );
    runtime.capture(&next).await?;
    runtime.cleanup("A").await?;
    runtime.close().await
}
