use crate::archive::git_command;
use std::path::Path;

use anyhow::Result;
use codex_state::SqliteConfig;
use codex_utils_absolute_path::AbsolutePathBuf;
use tempfile::TempDir;

use crate::operations::{dispatch, integration_ref, reconcile};
use crate::*;

async fn open(dir: &TempDir, head: &str) -> Result<Controller> {
    Controller::open(
        SqliteConfig::new_for_testing(AbsolutePathBuf::try_from(dir.path())?),
        Profile::parse(profile::tests::appendix_a())?,
        Contract {
            spec_version: 1,
            policy_version: 1,
        },
        vec![TaskSpec {
            id: "A".into(),
            depends_on: vec![],
            write_paths: vec![],
        }],
        head.into(),
        100,
    )
    .await
}

async fn send(c: &Controller, action: Action) -> Result<()> {
    c.submit("A", c.snapshot().await?.sessions["A"].stamp, action)
        .await?;
    Ok(())
}

fn prepare(effect: Effect) -> Action {
    Action::Prepare {
        tokens: 10,
        kind: Kind::Tool,
        effect,
    }
}

#[tokio::test]
async fn crash_before_dispatch_lost_reply_and_recovered_charge() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    let mut runner = MockRunner::default();
    let c = open(&dir, "base").await?;
    send(&c, Action::Start).await?;
    send(&c, prepare(Effect::Safe)).await?;
    c.shutdown().await?;
    let c = open(&dir, "base").await?;
    assert_eq!(
        reconcile(&c, repo, &mut runner, "A").await?,
        Resolution::Pending
    );
    assert_eq!(runner.launches(), 0);
    runner.disconnect_next();
    assert!(dispatch(&c, repo, &mut runner, "A").await.is_err());
    c.shutdown().await?;
    let c = open(&dir, "base").await?;
    assert_eq!(
        reconcile(&c, repo, &mut runner, "A").await?,
        Resolution::Running
    );
    assert!(dispatch(&c, repo, &mut runner, "A").await.is_err());
    assert_eq!(runner.launches(), 1);
    let s = c.snapshot().await?;
    let id = s.sessions["A"]
        .operation
        .as_ref()
        .unwrap()
        .managed
        .as_ref()
        .unwrap()
        .run_id
        .clone();
    runner.finish(&id, 4, Some(Step::Pass))?;
    c.shutdown().await?;
    let c = open(&dir, "base").await?;
    assert_eq!(
        reconcile(&c, repo, &mut runner, "A").await?,
        Resolution::Succeeded
    );
    assert_eq!(
        reconcile(&c, repo, &mut runner, "A").await?,
        Resolution::Idle
    );
    let s = c.snapshot().await?;
    assert_eq!(s.spent, 4);
    assert_eq!(s.reserved(), 0);
    assert_eq!(s.graph.tasks["A"].phase, Phase::TestDesign);
    Ok(())
}

#[tokio::test]
async fn missing_runner_keeps_irreversible_intent_fenced() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let c = open(&dir, "base").await?;
    let mut runner = MockRunner::default();
    send(&c, Action::Start).await?;
    send(&c, prepare(Effect::Irreversible)).await?;
    let run = dispatch(&c, dir.path(), &mut runner, "A").await?;
    runner.lose(&run);
    c.shutdown().await?;
    let c = open(&dir, "base").await?;
    for _ in 0..2 {
        assert_eq!(
            reconcile(&c, dir.path(), &mut runner, "A").await?,
            Resolution::Paused
        );
    }
    let s = c.snapshot().await?;
    assert_eq!(s.reserved(), 10);
    assert_eq!(s.sessions["A"].reason, Some(Reason::UnknownOutcome));
    assert!(send(&c, Action::Start).await.is_err());
    assert!(dispatch(&c, dir.path(), &mut runner, "A").await.is_err());
    assert_eq!(runner.launches(), 1);
    Ok(())
}

async fn reach(c: &Controller, phase: Phase) -> Result<()> {
    send(c, Action::Start).await?;
    while c.snapshot().await?.graph.tasks["A"].phase != phase {
        send(
            c,
            Action::Intent {
                tokens: 1,
                kind: Kind::Tool,
            },
        )
        .await?;
        send(
            c,
            Action::Complete {
                used: 0,
                step: Step::Pass,
            },
        )
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn interrupted_review_and_expired_worker_cannot_pass() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let c = open(&dir, "base").await?;
    let mut runner = MockRunner::default();
    reach(&c, Phase::Reviewing).await?;
    send(&c, prepare(Effect::Safe)).await?;
    let run = dispatch(&c, dir.path(), &mut runner, "A").await?;
    runner.finish(&run, 3, None)?;
    c.shutdown().await?;
    let c = open(&dir, "base").await?;
    assert_eq!(
        reconcile(&c, dir.path(), &mut runner, "A").await?,
        Resolution::Failed
    );
    assert_eq!(c.snapshot().await?.graph.tasks["A"].phase, Phase::Reviewing);
    send(&c, Action::Start).await?;
    send(&c, prepare(Effect::Safe)).await?;
    let retry = dispatch(&c, dir.path(), &mut runner, "A").await?;
    assert_ne!(retry, run);
    assert!(runner.finish(&run, 5, Some(Step::Pass)).is_err());
    c.advance_to(600).await?;
    assert_eq!(c.snapshot().await?.reserved(), 10);
    assert_eq!(
        reconcile(&c, dir.path(), &mut runner, "A").await?,
        Resolution::Paused
    );
    assert!(runner.finish(&retry, 6, Some(Step::Pass)).is_err());
    let s = c.snapshot().await?;
    assert_eq!(s.graph.tasks["A"].phase, Phase::Reviewing);
    assert_eq!(s.reserved(), 0);
    assert_eq!(s.spent, 3);
    Ok(())
}

fn git(path: &Path, args: &[&str]) -> String {
    let output = git_command(path).args(args).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[tokio::test]
async fn interrupted_conditional_ref_update_and_changed_tip() -> Result<()> {
    for conflict in [false, true] {
        let dir = tempfile::tempdir()?;
        let repo = dir.path();
        git(repo, &["init", "-q"]);
        let commit = |msg| {
            git(repo, &["commit", "--allow-empty", "-qm", msg]);
            git(repo, &["rev-parse", "HEAD"])
        };
        let base = commit("base");
        let target = commit("candidate");
        let other = commit("unrelated");
        let reference = integration_ref("M-01");
        let c = open(&dir, &base).await?;
        let mut runner = MockRunner::default();
        reach(&c, Phase::Integrating).await?;
        send(
            &c,
            prepare(Effect::Integrate {
                expected: base.clone(),
                target: target.clone(),
            }),
        )
        .await?;
        if conflict {
            git(repo, &["update-ref", &reference, &other]);
        }
        runner.disconnect_next();
        assert!(dispatch(&c, repo, &mut runner, "A").await.is_err());
        c.shutdown().await?;
        let c = open(&dir, &base).await?;
        let outcome = reconcile(&c, repo, &mut runner, "A").await?;
        let s = c.snapshot().await?;
        assert_eq!(git(repo, &["rev-parse", "HEAD"]), other);
        if conflict {
            assert_eq!(outcome, Resolution::Failed);
            assert_eq!(s.sessions["A"].reason, Some(Reason::GitConflict));
            assert_eq!(s.graph.tasks["A"].phase, Phase::Rework);
            assert_eq!(git(repo, &["rev-parse", &reference]), other);
            assert_eq!(s.graph.head, other);
            assert_eq!(s.graph.tasks["A"].base, other);
            c.shutdown().await?;
            let c = open(&dir, &base).await?;
            reach(&c, Phase::Integrating).await?;
            let rebuilt = commit("rechecked");
            send(
                &c,
                prepare(Effect::Integrate {
                    expected: other,
                    target: rebuilt.clone(),
                }),
            )
            .await?;
            dispatch(&c, repo, &mut runner, "A").await?;
            assert_eq!(
                reconcile(&c, repo, &mut runner, "A").await?,
                Resolution::Succeeded
            );
            let final_state = c.snapshot().await?;
            assert_eq!(final_state.graph.head, rebuilt);
            assert_eq!(final_state.graph.tasks["A"].phase, Phase::Merged);
            assert_eq!(git(repo, &["rev-parse", &reference]), rebuilt);
            assert_eq!(
                reconcile(&c, repo, &mut runner, "A").await?,
                Resolution::Idle
            );
            assert_eq!(runner.launches(), 2);
            continue;
        } else {
            assert_eq!(outcome, Resolution::Succeeded);
            assert_eq!(s.graph.tasks["A"].phase, Phase::Merged);
            assert_eq!(s.graph.head, target);
            assert_eq!(git(repo, &["rev-parse", &reference]), target);
        }
        assert_eq!(
            reconcile(&c, repo, &mut runner, "A").await?,
            Resolution::Idle
        );
        assert_eq!(runner.launches(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn invalid_result_charges_once_without_advancing_or_blocking_recovery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let c = open(&dir, "base").await?;
    let mut runner = MockRunner::default();
    send(&c, Action::Start).await?;
    send(&c, prepare(Effect::Safe)).await?;
    let run = dispatch(&c, dir.path(), &mut runner, "A").await?;
    runner.finish(&run, 3, Some(Step::Rework))?;
    assert_eq!(
        reconcile(&c, dir.path(), &mut runner, "A").await?,
        Resolution::Failed
    );
    assert_eq!(
        c.snapshot().await?.graph.tasks["A"].phase,
        Phase::Provisioning
    );
    assert_eq!(c.snapshot().await?.spent, 3);
    Ok(())
}

#[tokio::test]
async fn unknown_run_holds_its_workspace() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let c = Controller::open(
        SqliteConfig::new_for_testing(AbsolutePathBuf::try_from(dir.path())?),
        Profile::parse(profile::tests::appendix_a())?,
        Contract {
            spec_version: 1,
            policy_version: 1,
        },
        ["A", "B"]
            .into_iter()
            .map(|id| TaskSpec {
                id: id.into(),
                depends_on: vec![],
                write_paths: vec!["shared".into()],
            })
            .collect(),
        "base".into(),
        100,
    )
    .await?;
    send(&c, Action::Start).await?;
    send(&c, prepare(Effect::Irreversible)).await?;
    send(&c, Action::Dispatch).await?;
    let mut runner = MockRunner::default();
    assert_eq!(
        reconcile(&c, dir.path(), &mut runner, "A").await?,
        Resolution::Paused
    );
    assert!(
        c.submit("B", Stamp::default(), Action::Start)
            .await
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn confirmed_irreversible_effect_survives_timeout_and_retry() -> Result<()> {
    for phase in [Phase::Provisioning, Phase::Reviewing] {
        let dir = tempfile::tempdir()?;
        let c = open(&dir, "base").await?;
        let mut runner = MockRunner::default();
        reach(&c, phase).await?;
        send(&c, prepare(Effect::Irreversible)).await?;
        let run = dispatch(&c, dir.path(), &mut runner, "A").await?;
        runner.finish(&run, 4, Some(Step::Pass))?;
        c.shutdown().await?;
        let c = open(&dir, "base").await?;
        c.advance_to(600).await?;
        assert_eq!(
            reconcile(&c, dir.path(), &mut runner, "A").await?,
            Resolution::Paused
        );
        let s = c.snapshot().await?;
        assert_eq!(s.spent, 4);
        assert_eq!(s.reserved(), 0);
        assert_eq!(s.graph.tasks["A"].phase, phase);
        c.shutdown().await?;
        let c = open(&dir, "base").await?;
        send(&c, Action::Start).await?;
        assert!(send(&c, prepare(Effect::Irreversible)).await.is_err());
        assert_eq!(runner.launches(), 1);
        send(&c, prepare(Effect::Safe)).await?;
        let check = dispatch(&c, dir.path(), &mut runner, "A").await?;
        runner.finish(&check, 1, Some(Step::Pass))?;
        assert_eq!(
            reconcile(&c, dir.path(), &mut runner, "A").await?,
            Resolution::Succeeded
        );
        assert_eq!(c.snapshot().await?.spent, 5);
    }
    Ok(())
}
