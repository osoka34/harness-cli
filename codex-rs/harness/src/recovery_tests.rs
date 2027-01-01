use std::fs;

use anyhow::{Result, ensure};
use codex_state::SqliteConfig;
use codex_utils_absolute_path::AbsolutePathBuf;
use tempfile::TempDir;

use super::*;

struct Fixture {
    dir: TempDir,
    base: String,
}

impl Fixture {
    fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("repo");
        fs::create_dir(&repo)?;
        fs::write(repo.join("code"), "original")?;
        for args in [
            vec!["init", "-q"],
            vec!["add", "code"],
            vec![
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "test: seed recovery",
            ],
        ] {
            ensure!(
                crate::archive::git_command(&repo)
                    .args(args)
                    .status()?
                    .success()
            );
        }
        let base = Archive::new(repo, dir.path().join("artifacts"))?.head()?;
        Ok(Self { dir, base })
    }

    fn settings(&self) -> Result<RecoveryConfig> {
        Ok(RecoveryConfig {
            database: SqliteConfig::new_for_testing(AbsolutePathBuf::try_from(self.dir.path())?),
            profile: Profile::parse(profile::tests::appendix_a())?,
            contract: Contract {
                spec_version: 1,
                policy_version: 2,
            },
            tasks: vec![TaskSpec {
                id: "A".into(),
                depends_on: vec![],
                write_paths: vec!["code".into()],
            }],
            base: self.base.clone(),
            start_utc: 1_000,
            archive: Archive::new(
                self.dir.path().join("repo"),
                self.dir.path().join("artifacts"),
            )?,
            expires_utc: 30_000,
        })
    }

    async fn open<'a>(&self, runner: &'a mut MockRunner, elapsed: u64) -> Result<Recovery<'a>> {
        Recovery::open(self.settings()?, 1_000 + i64::try_from(elapsed)?, runner).await
    }
}

#[tokio::test]
async fn restart_reconciles_usage_before_work_and_restores_both_owners() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut runtime = f.open(&mut runner, 0).await?;
    let mut other = MockRunner::default();
    assert!(f.open(&mut other, 0).await.is_err());
    let seq = runtime.start("A").await?.seq;
    runtime.acknowledge(seq).await?;
    fs::write(f.dir.path().join("repo/code"), "updated")?;
    for owner in ["A", "main"] {
        runtime
            .save_checkpoint(
                owner,
                Semantic {
                    next_action: "Check the output".into(),
                    ..Default::default()
                },
            )
            .await?;
    }
    runtime.prepare("A", 5, Kind::Tool, Effect::Safe).await?;
    let run = runtime.dispatch("A").await?;
    runtime.disconnect().await?;
    runner.finish(&run, 3, Some(Step::Pass))?;
    let mut runtime = f.open(&mut runner, 5).await?;
    let state = runtime.snapshot().await?;
    assert_eq!((state.spent, state.reserved()), (3, 0));
    assert_eq!(state.graph.tasks["A"].phase, Phase::TestDesign);
    for owner in ["A", "main"] {
        let dest = f.dir.path().join(owner);
        let resumed = runtime.restore(owner, &dest).await?;
        assert!(resumed.stale);
        assert_eq!(
            resumed.checkpoint.semantic.unwrap().next_action,
            "Check the output"
        );
        if owner == "main" {
            assert_eq!(resumed.cursor, seq);
        }
        if owner == "A" {
            assert_eq!(fs::read_to_string(dest.join("code"))?, "updated");
        }
    }
    runtime.shutdown().await?;
    assert_eq!(runner.launches(), 1);
    Ok(())
}

#[tokio::test]
async fn clock_and_lifecycle_boundaries_are_persisted() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut r = f.open(&mut runner, 0).await?;
    r.start("A").await?;
    fs::write(f.dir.path().join("repo/code"), "dirty")?;
    r.advance_to(899).await?;
    r.advance_to(900).await?;
    assert_eq!(r.latest("A").await?.checkpoint.trigger, Trigger::Interval);
    r.before_compaction("A").await?;
    assert_eq!(
        r.latest("A").await?.checkpoint.trigger,
        Trigger::BeforeCompaction
    );
    r.advance_to(2700).await?;
    assert!(
        r.history(0)
            .await?
            .iter()
            .any(|e| e.notices.get("A") == Some(&Notice::SoftDeadline))
    );
    r.advance_to(3300).await?;
    assert!(r.prepare("A", 1, Kind::Tool, Effect::Safe).await.is_err());
    assert_eq!(r.latest("A").await?.checkpoint.trigger, Trigger::Deadline);
    r.advance_to(3600).await?;
    assert_eq!(
        r.snapshot().await?.sessions["A"].reason,
        Some(Reason::SessionDeadline)
    );
    r.shutdown().await?;
    let mut r = f.open(&mut runner, 3601).await?;
    assert_eq!(
        r.latest("main").await?.checkpoint.trigger,
        Trigger::Shutdown
    );
    Ok(())
}

#[tokio::test]
async fn older_state_cannot_renew_approval_or_roll_back_time() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut cfg = f.settings()?;
    cfg.expires_utc = 1_050;
    let mut r = Recovery::open(cfg, 1000, &mut runner).await?;
    r.start("A").await?;
    r.prepare("A", 8, Kind::Tool, Effect::Safe).await?;
    r.dispatch("A").await?;
    r.disconnect().await?;
    let mut r = f.open(&mut runner, 60).await?;
    assert_eq!(
        r.snapshot().await?.sessions["A"].reason,
        Some(Reason::ApprovalExpired)
    );
    assert!(r.start("A").await.is_err());
    assert!(r.dispatch("A").await.is_err());
    r.disconnect().await?;
    assert!(f.open(&mut runner, 1).await.is_err());
    Ok(())
}

#[tokio::test]
async fn retry_window_and_failure_limits_survive_restart() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut r = f.open(&mut runner, 0).await?;
    r.start("A").await?;
    assert_eq!(
        r.report("A", Fault::RateLimited { retry_after: 30 })
            .await?,
        Response::RetryAt(30)
    );
    r.disconnect().await?;
    let mut r = f.open(&mut runner, 29).await?;
    assert!(r.prepare("A", 3, Kind::Model, Effect::Safe).await.is_err());
    r.advance_to(30).await?;
    assert_eq!(r.report("A", Fault::Truncated).await?, Response::ReduceStep);
    assert_eq!(
        r.report("A", Fault::ContextOverflow).await?,
        Response::Compact
    );
    assert_eq!(
        r.latest("A").await?.checkpoint.trigger,
        Trigger::BeforeCompaction
    );
    for _ in 0..3 {
        assert_eq!(
            r.report("A", Fault::InvalidCall).await?,
            Response::CorrectCall
        );
    }
    assert_eq!(r.report("A", Fault::InvalidCall).await?, Response::Escalate);
    assert!(r.prepare("A", 3, Kind::Tool, Effect::Safe).await.is_err());
    r.disconnect().await?;
    let mut r = f.open(&mut runner, 150).await?;
    assert!(r.start("A").await.is_err());
    Ok(())
}

#[tokio::test]
async fn clock_observes_completed_operation_and_preserves_its_tree() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut r = f.open(&mut runner, 0).await?;
    r.start("A").await?;
    r.prepare("A", 3, Kind::Tool, Effect::Safe).await?;
    let run = r.dispatch("A").await?;
    fs::write(f.dir.path().join("repo/code"), "effect")?;
    r.finish(&run, 2, Some(Step::Pass))?;
    r.advance_to(1).await?;
    r.disconnect().await?;
    fs::remove_file(f.dir.path().join("repo/code"))?;
    let mut r = f.open(&mut runner, 10).await?;
    let dest = f.dir.path().join("new-worker");
    let cp = r.restore("A", &dest).await?;
    assert_eq!(cp.checkpoint.trigger, Trigger::AfterOperation);
    assert_eq!(fs::read_to_string(dest.join("code"))?, "effect");
    assert_eq!(cp.current.spent, 2);
    Ok(())
}

#[tokio::test]
async fn foreign_database_cannot_claim_archives_or_remove_evidence() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut r = f.open(&mut runner, 0).await?;
    r.start("A").await?;
    let first = r.latest("A").await?.checkpoint;
    r.disconnect().await?;
    let other = tempfile::tempdir()?;
    let mut cfg = f.settings()?;
    cfg.database = SqliteConfig::new_for_testing(AbsolutePathBuf::try_from(other.path())?);
    assert!(Recovery::open(cfg, 1000, &mut runner).await.is_err());
    let mut r = f.open(&mut runner, 0).await?;
    assert_eq!(r.latest("A").await?.checkpoint, first);
    Ok(())
}

#[tokio::test]
async fn dispatch_checks_the_prepared_tree_and_faults_cancel_invalid_intents() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut r = f.open(&mut runner, 0).await?;
    r.start("A").await?;
    r.prepare("A", 5, Kind::Tool, Effect::Safe).await?;
    fs::write(f.dir.path().join("repo/code"), "different")?;
    assert!(r.dispatch("A").await.is_err());
    r.save_checkpoint("A", Semantic::default()).await?;
    assert!(r.dispatch("A").await.is_err());
    assert_eq!(
        r.report("A", Fault::InvalidCall).await?,
        Response::CorrectCall
    );
    assert!(r.dispatch("A").await.is_err());
    assert_eq!(r.snapshot().await?.reserved(), 0);
    r.prepare("A", 5, Kind::Model, Effect::Safe).await?;
    let run = r.dispatch("A").await?;
    assert_eq!(
        r.report("A", Fault::Disconnected).await?,
        Response::WaitForRun
    );
    r.finish(&run, 1, None)?;
    assert_eq!(
        r.report("A", Fault::RateLimited { retry_after: 30 })
            .await?,
        Response::RetryAt(30)
    );
    assert!(r.start("A").await.is_err());
    r.disconnect().await?;
    let mut r = f.open(&mut runner, 30).await?;
    assert_eq!(r.snapshot().await?.sessions["A"].active_seconds, 0);
    r.start("A").await?;
    assert_eq!(r.snapshot().await?.spent, 1);
    Ok(())
}

#[tokio::test]
async fn restart_counts_wall_time_but_no_active_work() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut cfg = f.settings()?;
    cfg.profile.session.max_active_time = 60;
    let mut r = Recovery::open(cfg, 1000, &mut runner).await?;
    r.start("A").await?;
    r.disconnect().await?;
    let mut cfg = f.settings()?;
    cfg.profile.session.max_active_time = 60;
    let mut r = Recovery::open(cfg, 1061, &mut runner).await?;
    let s = r.snapshot().await?;
    assert_eq!(s.sessions["A"].active_seconds, 0);
    assert_eq!(s.graph.tasks["A"].state, RunState::Active);
    r.advance_to(121).await?;
    assert_eq!(
        r.snapshot().await?.sessions["A"].reason,
        Some(Reason::SessionDeadline)
    );
    Ok(())
}

#[tokio::test]
async fn missed_heartbeat_probes_the_runner_without_relaunching_it() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut r = f.open(&mut runner, 0).await?;
    r.start("A").await?;
    r.prepare("A", 5, Kind::Tool, Effect::Safe).await?;
    let run = r.dispatch("A").await?;
    r.advance_to(45).await?;
    assert!(
        r.history(0)
            .await?
            .iter()
            .any(|e| e.notices.get("A") == Some(&Notice::Probe))
    );
    r.heartbeat("A").await?;
    r.advance_to(47).await?;
    r.output("A").await?;
    r.advance_to(350).await?;
    let s = r.snapshot().await?;
    let a = &s.sessions["A"];
    assert_eq!((a.heartbeat, a.last_activity, a.last_progress), (45, 47, 0));
    assert_eq!(a.active_seconds, 0);
    assert_eq!(s.graph.tasks["A"].state, RunState::Active);
    r.finish(&run, 2, Some(Step::Pass))?;
    assert_eq!(r.reconcile("A").await?, Resolution::Succeeded);
    assert_eq!(
        r.report("A", Fault::ReviewerLost).await?,
        Response::ResumeReview
    );
    assert_eq!(
        r.snapshot().await?.graph.tasks["A"].phase,
        Phase::TestDesign
    );
    r.disconnect().await?;
    assert_eq!(runner.launches(), 1);
    Ok(())
}

#[tokio::test]
async fn transport_backoff_and_oom_escalation_follow_the_profile() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut r = f.open(&mut runner, 0).await?;
    r.start("A").await?;
    for fault in [Fault::ServerError, Fault::Timeout] {
        let now = r.snapshot().await?.elapsed;
        let Response::RetryAt(at) = r.report("A", fault).await? else {
            anyhow::bail!("missing retry")
        };
        assert!(at > now && at <= now + 4);
        r.advance_to(at).await?;
    }
    for _ in 0..2 {
        assert_eq!(
            r.report("A", Fault::OutOfMemory).await?,
            Response::RestoreWorkspace
        );
    }
    assert_eq!(r.report("A", Fault::OutOfMemory).await?, Response::Escalate);
    assert_eq!(r.snapshot().await?.graph.tasks["A"].state, RunState::Paused);
    Ok(())
}

#[tokio::test]
async fn retry_after_survives_interrupted_result_checkpoint() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut r = f.open(&mut runner, 0).await?;
    r.start("A").await?;
    r.prepare("A", 5, Kind::Model, Effect::Safe).await?;
    let run = r.dispatch("A").await?;
    r.finish(&run, 2, None)?;
    let cfg = f.settings()?.database;
    let pool = cfg
        .open_read_write_pool(&cfg.home().join("harness.sqlite"))
        .await?;
    sqlx::query("CREATE TRIGGER interrupt AFTER INSERT ON checkpoints WHEN NEW.payload LIKE '%AfterOperation%' BEGIN SELECT RAISE(ABORT,'disconnect'); END")
        .execute(&pool).await?;
    pool.close().await;
    assert!(
        r.report("A", Fault::RateLimited { retry_after: 45 })
            .await
            .is_err()
    );
    r.disconnect().await?;
    let mut r = f.open(&mut runner, 1).await?;
    assert_eq!(r.snapshot().await?.spent, 2);
    assert!(r.start("A").await.is_err());
    Ok(())
}

#[tokio::test]
async fn hard_deadline_stops_a_silent_run_and_rejects_late_evidence() -> Result<()> {
    let f = Fixture::new()?;
    let mut runner = MockRunner::default();
    let mut r = f.open(&mut runner, 0).await?;
    r.start("A").await?;
    r.advance_to(3100).await?;
    r.prepare("A", 4, Kind::Tool, Effect::Safe).await?;
    let run = r.dispatch("A").await?;
    r.advance_to(3300).await?;
    let cp = r.latest("A").await?.checkpoint;
    assert_eq!(cp.trigger, Trigger::Deadline);
    assert_eq!(cp.technical.reserved(), 4);
    assert_eq!(cp.assignments["A"].role, Role::Main);
    r.advance_to(3600).await?;
    assert!(r.finish(&run, 4, Some(Step::Pass)).is_err());
    let last = r.latest("A").await?.checkpoint;
    assert!(last.seq > cp.seq);
    assert_eq!(
        last.technical.sessions["A"].reason,
        Some(Reason::SessionDeadline)
    );
    assert_eq!(last.technical.reserved(), 0);
    assert_eq!(last.technical.graph.tasks["A"].phase, Phase::Provisioning);
    r.disconnect().await?;
    assert_eq!(runner.launches(), 1);
    Ok(())
}
