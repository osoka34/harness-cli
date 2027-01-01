use codex_state::SqliteConfig;
use codex_utils_absolute_path::AbsolutePathBuf;
use tempfile::TempDir;

use super::*;

#[tokio::test]
async fn task_reaches_merge_through_recorded_intents() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let controller = open(&dir, 100).await?;
    let mut backend = TestBackend::default();
    backend.run(&controller, "A").await?;
    let snapshot = controller.snapshot().await?;
    assert_eq!(snapshot.graph.tasks["A"].phase, Phase::Merged);
    assert_eq!(snapshot.graph.tasks["A"].state, RunState::Finished);
    assert_eq!(snapshot.spent, 7);
    assert_eq!(snapshot.reserved(), 0);
    assert_eq!(backend.calls, 7);
    Ok(())
}

const CONTRACT: Contract = Contract {
    spec_version: 7,
    policy_version: 3,
};

fn config(dir: &TempDir) -> anyhow::Result<SqliteConfig> {
    Ok(SqliteConfig::new_for_testing(AbsolutePathBuf::try_from(
        dir.path(),
    )?))
}

async fn open(dir: &TempDir, budget: u64) -> anyhow::Result<Controller> {
    let mut profile = Profile::parse(profile::tests::appendix_a())?;
    profile.milestone.max_tokens = budget;
    let tasks = ["A", "B", "C"]
        .into_iter()
        .map(|id| TaskSpec {
            id: id.into(),
            depends_on: if id == "C" { vec!["A".into()] } else { vec![] },
            write_paths: vec![id.into()],
        })
        .collect();
    Controller::open(config(dir)?, profile, CONTRACT, tasks, "base".into(), 1_000).await
}

async fn send(c: &Controller, id: &str, action: Action) -> anyhow::Result<Receipt> {
    let stamp = c.snapshot().await?.sessions[id].stamp;
    c.submit(id, stamp, action).await
}

#[tokio::test]
async fn concurrency_deduplication_and_reopen() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = open(&dir, 10).await?;
    assert!(open(&dir, 10).await.is_err());
    let first = send(&c, "A", Action::Start).await?;
    let replay = c.submit("A", Stamp::default(), Action::Start).await?;
    assert_eq!(first.seq, replay.seq);
    assert!(replay.duplicate);
    assert!(
        c.submit("A", Stamp::default(), Action::Heartbeat)
            .await
            .is_err()
    );
    send(&c, "B", Action::Start).await?;
    let reserve = Action::Intent {
        tokens: 10,
        kind: Kind::Model,
    };
    let (a, b) = tokio::join!(send(&c, "A", reserve.clone()), send(&c, "B", reserve));
    assert_ne!(a.is_ok(), b.is_ok());
    let winner = if a.is_ok() { "A" } else { "B" };
    assert_eq!(c.snapshot().await?.reserved(), 10);
    let stamp = c.snapshot().await?.sessions[winner].stamp;
    let complete = Action::Complete {
        used: 3,
        step: Step::Pass,
    };
    c.submit(winner, stamp, complete.clone()).await?;
    assert_eq!(c.history(0).await?.len(), 4);
    let event = c.wait_for_event().await?;
    assert_eq!(event.seq, first.seq);
    c.acknowledge(first.seq).await?;
    let before = c.snapshot().await?;
    c.shutdown().await?;
    let c = open(&dir, 10).await?;
    assert_eq!(before, c.snapshot().await?);
    assert!(c.submit(winner, stamp, complete).await?.duplicate);
    assert_eq!(c.snapshot().await?.spent, 3);
    assert_eq!(c.wait_for_event().await?.seq, first.seq + 1);
    assert_eq!(c.history(first.seq).await?.len(), 3);
    Ok(())
}

#[tokio::test]
async fn failure_and_recovery_keep_phase_and_fence_attempt() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = open(&dir, 100).await?;
    send(&c, "A", Action::Start).await?;
    send(
        &c,
        "A",
        Action::Intent {
            tokens: 1,
            kind: Kind::Tool,
        },
    )
    .await?;
    send(&c, "A", Action::Fail { used: 0 }).await?;
    let mut backend = TestBackend::default();
    backend.run(&c, "B").await?;
    assert!(send(&c, "C", Action::Start).await.is_err());
    send(&c, "A", Action::Start).await?;
    let s = c.snapshot().await?;
    assert_eq!(s.graph.tasks["A"].phase, Phase::Provisioning);
    let mut stale = s.sessions["A"].stamp;
    stale.attempt -= 1;
    assert!(c.submit("A", stale, Action::Heartbeat).await.is_err());
    backend.run(&c, "A").await?;
    send(&c, "C", Action::Start).await?;
    let s = c.snapshot().await?;
    assert_eq!(s.graph.tasks["C"].base, s.graph.head);
    assert_ne!(s.graph.head, "base");
    Ok(())
}

#[tokio::test]
async fn rollback_if_delivery_cannot_be_recorded() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = open(&dir, 100).await?;
    let before = c.snapshot().await?;
    sqlx::query(
        "CREATE TRIGGER inject BEFORE INSERT ON outbox BEGIN SELECT RAISE(ABORT,'test'); END",
    )
    .execute(&c.pool)
    .await?;
    assert!(send(&c, "A", Action::Start).await.is_err());
    assert_eq!(c.snapshot().await?, before);
    assert!(c.history(0).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn clock_wakes_only_on_significant_events_and_stops_a_silent_worker() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = open(&dir, 100).await?;
    let start = send(&c, "A", Action::Start).await?;
    c.acknowledge(start.seq).await?;
    send(&c, "A", Action::Heartbeat).await?;
    send(&c, "A", Action::Output).await?;
    c.advance_to(2699).await?;
    let intent = Action::Intent {
        tokens: 2,
        kind: Kind::Model,
    };
    let (warning, tick) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(c.wait_for_event(), c.advance_to(2700))
    })
    .await?;
    let warning = warning?;
    assert_eq!(warning.seq, tick?.seq);
    assert_eq!(warning.notices["A"], Notice::SoftDeadline);
    c.acknowledge(warning.seq).await?;
    c.advance_to(3300).await?;
    assert_eq!(c.wait_for_event().await?.notices["A"], Notice::Checkpoint);
    assert!(send(&c, "A", intent).await.is_err());
    c.advance_to(3600).await?;
    let s = c.snapshot().await?;
    assert_eq!(s.graph.tasks["A"].state, RunState::Paused);
    assert_eq!(s.sessions["A"].reason, Some(Reason::SessionDeadline));
    send(&c, "A", Action::Start).await?;
    send(
        &c,
        "A",
        Action::Intent {
            tokens: 2,
            kind: Kind::Tool,
        },
    )
    .await?;
    c.advance_to(4200).await?;
    let s = c.snapshot().await?;
    assert_eq!(s.sessions["A"].reason, Some(Reason::OperationTimeout));
    assert_eq!(s.reserved(), 0);
    assert!(c.advance_to(4199).await.is_err());
    c.advance_to(7200).await?;
    assert!(send(&c, "A", Action::Start).await.is_err());
    Ok(())
}

#[tokio::test]
async fn settlement_survives_heartbeat_output_and_deadline_warning() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = open(&dir, 100).await?;
    send(&c, "A", Action::Start).await?;
    c.advance_to(2699).await?;
    send(
        &c,
        "A",
        Action::Intent {
            tokens: 3,
            kind: Kind::Model,
        },
    )
    .await?;
    let stamp = c.snapshot().await?.sessions["A"].stamp;
    send(&c, "A", Action::Heartbeat).await?;
    send(&c, "A", Action::Output).await?;
    c.advance_to(2700).await?;
    let complete = Action::Complete {
        used: 2,
        step: Step::Pass,
    };
    c.submit("A", stamp, complete.clone()).await?;
    assert!(c.submit("A", stamp, complete).await?.duplicate);
    let s = c.snapshot().await?;
    assert_eq!(s.spent, 2);
    assert_eq!(s.reserved(), 0);
    assert_eq!(s.graph.tasks["A"].phase, Phase::TestDesign);
    Ok(())
}

#[tokio::test]
async fn no_integration_stops_on_acceptance_before_another_intent() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = single_with(&dir, |p| p.milestone.allow_local_integration = false).await?;
    let mut backend = TestBackend::default();
    backend.run(&c, "A").await?;
    let s = c.snapshot().await?;
    assert_eq!(backend.calls, 5);
    assert_eq!(s.reserved(), 0);
    assert_eq!(s.graph.head, "base");
    assert_eq!(s.graph.tasks["A"].state, RunState::Finished);
    assert_eq!(s.graph.tasks["A"].phase, Phase::Accepted);
    Ok(())
}

async fn single_with(dir: &TempDir, edit: impl FnOnce(&mut Profile)) -> anyhow::Result<Controller> {
    let mut profile = Profile::parse(profile::tests::appendix_a())?;
    edit(&mut profile);
    let tasks = vec![TaskSpec {
        id: "A".into(),
        depends_on: vec![],
        write_paths: vec![],
    }];
    Controller::open(config(dir)?, profile, CONTRACT, tasks, "base".into(), 1000).await
}

#[tokio::test]
async fn session_limit_releases_slot_and_does_not_restore_shared_tokens() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = single_with(&dir, |p| {
        p.session.max_tokens = 1;
        p.milestone.max_tokens = 2;
    })
    .await?;
    for _ in 0..2 {
        send(&c, "A", Action::Start).await?;
        send(
            &c,
            "A",
            Action::Intent {
                tokens: 1,
                kind: Kind::Model,
            },
        )
        .await?;
        send(
            &c,
            "A",
            Action::Complete {
                used: 1,
                step: Step::Pass,
            },
        )
        .await?;
        let s = c.snapshot().await?;
        assert_eq!(s.graph.tasks["A"].state, RunState::Paused);
        assert!(s.sessions["A"].reason.is_some());
    }
    assert!(send(&c, "A", Action::Start).await.is_err());
    Ok(())
}

#[tokio::test]
async fn active_time_excludes_operation_wait_but_wall_clock_does_not() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = single_with(&dir, |p| p.session.max_active_time = 10).await?;
    send(&c, "A", Action::Start).await?;
    c.advance_to(5).await?;
    send(
        &c,
        "A",
        Action::Intent {
            tokens: 1,
            kind: Kind::Model,
        },
    )
    .await?;
    c.advance_to(25).await?;
    send(
        &c,
        "A",
        Action::Complete {
            used: 1,
            step: Step::Pass,
        },
    )
    .await?;
    c.advance_to(30).await?;
    assert_eq!(
        c.snapshot().await?.sessions["A"].reason,
        Some(Reason::SessionDeadline)
    );
    Ok(())
}

#[tokio::test]
async fn earlier_outer_deadline_cancels_the_reserved_operation() -> anyhow::Result<()> {
    for (limit, expected) in [
        (60, Reason::MilestoneDeadline),
        (200, Reason::OperationTimeout),
    ] {
        let dir = tempfile::tempdir()?;
        let c = single_with(&dir, |p| p.milestone.max_wall_time = limit).await?;
        send(&c, "A", Action::Start).await?;
        send(
            &c,
            "A",
            Action::Intent {
                tokens: 1,
                kind: Kind::Model,
            },
        )
        .await?;
        c.advance_to(210).await?;
        let s = c.snapshot().await?;
        assert_eq!(s.sessions["A"].reason, Some(expected));
        assert_eq!(s.reserved(), 0);
    }
    Ok(())
}

#[tokio::test]
async fn assignments_are_pinned_to_the_same_contract_after_reopen() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = open(&dir, 100).await?;
    TestBackend::default().run(&c, "A").await?;
    c.shutdown().await?;
    let c = open(&dir, 100).await?;
    let assignments: Vec<_> = c
        .history(0)
        .await?
        .into_iter()
        .filter_map(|event| event.assignment)
        .collect();
    let roles: Vec<_> = assignments.iter().map(|a| a.role).collect();
    assert_eq!(
        roles,
        [
            Role::Main,
            Role::Reviewer,
            Role::Implementer,
            Role::Reviewer,
            Role::Reviewer,
            Role::Main,
            Role::Main
        ]
    );
    assert!(assignments.iter().all(|a| a.contract == CONTRACT));
    Ok(())
}

#[tokio::test]
async fn timeout_rejects_late_settlement_and_keeps_new_reservation() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = open(&dir, 100).await?;
    let intent = Action::Intent {
        tokens: 5,
        kind: Kind::Model,
    };
    send(&c, "A", Action::Start).await?;
    send(&c, "A", intent.clone()).await?;
    let expired = c.snapshot().await?.sessions["A"].stamp;
    c.advance_to(180).await?;
    send(&c, "A", Action::Start).await?;
    send(&c, "A", intent).await?;
    let current = c.snapshot().await?;
    assert!(
        c.submit(
            "A",
            expired,
            Action::Complete {
                used: 5,
                step: Step::Pass
            }
        )
        .await
        .is_err()
    );
    assert!(send(&c, "A", Action::Fail { used: 6 }).await.is_err());
    assert_eq!(c.snapshot().await?, current);
    assert_eq!(current.reserved(), 5);
    Ok(())
}
