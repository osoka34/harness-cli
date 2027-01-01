use std::fs;
use std::path::Path;
use std::process::Command;

use codex_state::SqliteConfig;
use codex_utils_absolute_path::AbsolutePathBuf;

use super::*;
use crate::{Action, Contract, Kind, Profile, Stamp, Step, TaskSpec};

fn fixture(root: &Path) -> Result<Archive> {
    let repo = root.join("repo");
    fs::create_dir(&repo)?;
    fs::create_dir(root.join("state"))?;
    fs::create_dir(root.join("artifacts"))?;
    for args in [
        vec!["init", "-q"],
        vec![
            "commit",
            "-q",
            "--allow-empty",
            "--no-gpg-sign",
            "-m",
            "test: create base",
        ],
    ] {
        ensure!(
            crate::archive::git_command(&repo)
                .args(args)
                .status()?
                .success(),
            "git fixture"
        );
    }
    fs::write(repo.join("report"), "before")?;
    Archive::new(repo, root.join("artifacts"))
}

const CONTRACT: Contract = Contract {
    spec_version: 7,
    policy_version: 2,
};

fn tasks() -> Vec<TaskSpec> {
    vec![TaskSpec {
        id: "A".into(),
        depends_on: vec![],
        write_paths: vec!["report".into()],
    }]
}

fn database(root: &Path) -> Result<SqliteConfig> {
    Ok(SqliteConfig::new_for_testing(AbsolutePathBuf::try_from(
        root.join("state"),
    )?))
}

async fn open(root: &Path, archive: &Archive) -> Result<Controller> {
    Controller::open(
        database(root)?,
        Profile::parse(crate::profile::tests::appendix_a())?,
        CONTRACT,
        tasks(),
        archive.head()?,
        1000,
    )
    .await
}

fn note() -> Semantic {
    Semantic {
        next_action: "Rerun the report".into(),
        completed: vec!["Unverified agent claim".into()],
        ..Semantic::default()
    }
}

#[tokio::test]
async fn interrupted_git_publication_keeps_previous_generation() -> Result<()> {
    // The child exits between verified Git preparation and SQLite publication.
    // No shutdown, unwinding or cleanup runs in that process.
    if let Ok(owner) = std::env::var("HARNESS_TEST_CHECKPOINT_CRASH_OWNER") {
        let root = std::env::current_dir()?;
        let archive = Archive::new(root.join("repo"), root.join("artifacts"))?;
        let mut c = open(&root, &archive).await?;
        prepare(&mut c, &archive, &owner, None, Trigger::Deadline).await?;
        std::process::exit(73)
    }
    for owner in ["A", "main"] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let archive = fixture(&root)?;
        let mut c = open(&root, &archive).await?;
        let prior = save(&mut c, &archive, owner, Some(note()), Trigger::Manual).await?;
        c.shutdown().await?;
        fs::write(archive.repo().join("report"), "divergent")?;
        let status = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "checkpoint::tests::interrupted_git_publication_keeps_previous_generation",
            ])
            .current_dir(&root)
            .env("HARNESS_TEST_CHECKPOINT_CRASH_OWNER", owner)
            .status()?;
        assert_eq!(status.code(), Some(73));
        let mut c = open(&root, &archive).await?;
        let restored = load(&mut c, &archive, owner).await?;
        assert_eq!(restored.checkpoint, prior);
        assert!(restored.stale);
        assert_eq!(restored.skipped.len(), 1);
        assert!(cleanup(&mut c, &archive).await? > 0);
        assert_eq!(cleanup(&mut c, &archive).await?, 0);
        archive.verify(&prior.bundle)?;
        assert_eq!(
            fs::read_to_string(archive.repo().join("report"))?,
            "divergent"
        );
        c.shutdown().await?;
    }
    Ok(())
}

#[tokio::test]
async fn failed_pointer_update_rolls_back_both_owners_and_preserves_live_facts() -> Result<()> {
    for owner in ["A", "main"] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let archive = fixture(&root)?;
        let mut c = open(&root, &archive).await?;
        assert!(!exists(&c, owner).await?);
        let start = c.submit("A", Stamp::default(), Action::Start).await?;
        let old = save(&mut c, &archive, owner, Some(note()), Trigger::Manual).await?;
        assert!(!load(&mut c, &archive, owner).await?.stale);
        c.acknowledge(start.seq).await?;
        let intent = Action::Intent {
            tokens: 10,
            kind: Kind::Tool,
        };
        c.submit("A", old.technical.sessions["A"].stamp, intent)
            .await?;
        let op = save(&mut c, &archive, owner, None, Trigger::BeforeOperation).await?;
        assert_eq!(op.technical.reserved(), 10);
        assert_eq!(op.assignments["A"].intent, op.technical.sessions["A"].stamp);
        assert_eq!(op.semantic_seq, Some(old.seq));
        assert_eq!(old.pending_responses, [start.seq]);
        assert!(op.pending_responses.is_empty());
        assert!(!fs::read_to_string(archive.artifact(&op.bundle)?)?.contains("agent claim"));
        assert!(load(&mut c, &archive, owner).await?.stale);
        c.submit(
            "A",
            op.technical.sessions["A"].stamp,
            Action::Complete {
                used: 4,
                step: Step::Pass,
            },
        )
        .await?;
        sqlx::query(
            "CREATE TRIGGER disconnect BEFORE UPDATE ON checkpoint_heads
                     BEGIN SELECT RAISE(ABORT,'connection lost'); END",
        )
        .execute(&c.pool)
        .await?;
        assert!(
            save(
                &mut c,
                &archive,
                owner,
                Some(note()),
                Trigger::AfterOperation
            )
            .await
            .is_err()
        );
        c.shutdown().await?;
        let mut c = open(&root, &archive).await?;
        assert!(exists(&c, owner).await?);
        let recovered = load(&mut c, &archive, owner).await?;
        assert_eq!(recovered.checkpoint, op);
        assert_eq!(recovered.current.spent, 4);
        assert_eq!(recovered.current.reserved(), 0);
        assert_eq!(recovered.cursor, start.seq);
        assert!(recovered.stale);
        fs::remove_file(archive.artifact(&op.bundle)?)?;
        let previous = load(&mut c, &archive, owner).await?;
        assert_eq!(previous.checkpoint, old);
        assert!(previous.skipped.contains(&op.seq));
        assert_eq!(previous.checkpoint.semantic, Some(note()));
        assert!(previous.stale);
        assert_eq!(previous.current.spent, 4);
        archive.restore(&old.bundle, &root.join("replacement"))?;
        assert_eq!(
            fs::read_to_string(root.join("replacement/report"))?,
            "before"
        );
        c.shutdown().await?;
    }
    Ok(())
}

#[tokio::test]
async fn damaged_database_payload_never_authorizes_cleanup() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let archive = fixture(&root)?;
    let mut c = open(&root, &archive).await?;
    let old = save(&mut c, &archive, "A", Some(note()), Trigger::Manual).await?;
    let next = save(&mut c, &archive, "A", Some(note()), Trigger::Manual).await?;
    sqlx::query(
        "UPDATE checkpoints SET payload=replace(payload,'Rerun','Never rerun') WHERE seq=?",
    )
    .bind(next.seq)
    .execute(&c.pool)
    .await?;
    assert_eq!(load(&mut c, &archive, "A").await?.checkpoint, old);
    assert!(cleanup(&mut c, &archive).await.is_err());
    archive.verify(&next.bundle)?;

    // SQLite permits invalid UTF-8 even in a TEXT column. A decoding error
    // must disqualify just this generation, not hide its predecessor.
    for query in [
        "UPDATE checkpoints SET payload=CAST(x'ff' AS TEXT) WHERE seq=?",
        "UPDATE checkpoints SET checksum=CAST(x'fe' AS TEXT) WHERE seq=?",
    ] {
        let cp = save(&mut c, &archive, "A", Some(note()), Trigger::Manual).await?;
        sqlx::query(query).bind(cp.seq).execute(&c.pool).await?;
        let restored = load(&mut c, &archive, "A").await?;
        assert_eq!(restored.checkpoint, old);
        assert!(restored.skipped.contains(&cp.seq));
        assert!(cleanup(&mut c, &archive).await.is_err());
        archive.verify(&cp.bundle)?;
    }
    Ok(())
}

#[tokio::test]
async fn agent_notes_cannot_fabricate_results_or_renew_prior_evidence() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let archive = fixture(&root)?;
    let mut c = open(&root, &archive).await?;
    let submit = |expected: Stamp, action| c.submit("A", expected, action);
    submit(Stamp::default(), Action::Start).await?;
    for pass in [true, false] {
        let stamp = c.snapshot().await?.sessions["A"].stamp;
        submit(
            stamp,
            Action::Intent {
                tokens: 1,
                kind: Kind::Tool,
            },
        )
        .await?;
        let stamp = c.snapshot().await?.sessions["A"].stamp;
        let action = if pass {
            Action::Complete {
                used: 1,
                step: Step::Pass,
            }
        } else {
            Action::Fail { used: 1 }
        };
        submit(stamp, action).await?;
    }
    let cp = save(&mut c, &archive, "A", Some(note()), Trigger::Manual).await?;
    assert_eq!(cp.confirmed_progress, [3]);
    assert_eq!(cp.technical.graph.tasks["A"].phase, Phase::TestDesign);
    c.submit("A", cp.technical.sessions["A"].stamp, Action::Start)
        .await?;
    let next = save(&mut c, &archive, "A", None, Trigger::RoleChange).await?;
    assert!(next.confirmed_progress.is_empty());
    assert_eq!(next.semantic_seq, Some(cp.seq));
    assert!(load(&mut c, &archive, "A").await?.stale);
    c.shutdown().await
}

#[tokio::test]
async fn workspace_edits_invalidate_notes_without_moving_either_cursor() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let archive = fixture(&root)?;
    let mut c = open(&root, &archive).await?;
    let main = c.submit("A", Stamp::default(), Action::Start).await?.seq;
    c.acknowledge(main).await?;
    let stamp = c.snapshot().await?.sessions["A"].stamp;
    let worker = c.submit("A", stamp, Action::Heartbeat).await?.seq;
    assert_ne!(main, worker);
    for owner in ["A", "main"] {
        save(&mut c, &archive, owner, Some(note()), Trigger::Manual).await?;
    }
    fs::write(
        archive.repo().join("unrelated"),
        "outside the allowed paths",
    )?;
    for owner in ["A", "main"] {
        let fresh = load(&mut c, &archive, owner).await?;
        assert!(!fresh.divergent && !fresh.stale);
    }
    c.shutdown().await?;
    fs::write(archive.repo().join("report"), "edited after checkpoint")?;
    let mut c = open(&root, &archive).await?;
    for owner in ["A", "main"] {
        let r = load(&mut c, &archive, owner).await?;
        assert!(r.divergent && r.stale);
        assert!(r.skipped.is_empty());
        assert_eq!(r.checkpoint.technical, r.current);
        assert_eq!(
            (r.checkpoint.cursor, r.checkpoint.event_seq),
            (main, worker)
        );
        assert_eq!((r.cursor, r.event_seq), (main, worker));
    }
    c.shutdown().await
}

#[tokio::test]
async fn migration_preserves_stage_one_inflight_intent_and_acknowledgement() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let archive = fixture(&root)?;
    let config = database(&root)?;
    let pool = config
        .open_read_write_pool(&config.home().join("harness.sqlite"))
        .await?;
    sqlx_macros::migrate!("./migrations")
        .run_to(1, &pool)
        .await?;
    let mut snapshot = Snapshot {
        contract: CONTRACT,
        profile: Profile::parse(crate::profile::tests::appendix_a())?,
        graph: crate::Graph::new(tasks(), archive.head()?)?,
        sessions: BTreeMap::from([("A".into(), Default::default())]),
        start_utc: 1_000,
        elapsed: 0,
        spent: 0,
    };
    let initial = serde_json::to_string(&snapshot)?;
    let intent = Action::Intent {
        tokens: 10,
        kind: Kind::Tool,
    };
    for (seq, event_id, action) in [(1, "task:A:0:0", Action::Start), (2, "task:A:1:1", intent)] {
        let expected = snapshot.sessions["A"].stamp;
        let notices = snapshot.apply("A", expected, &action)?;
        let assignment = (seq == 2).then(|| snapshot.assignment("A"));
        let request = Request::Task {
            id: "A".into(),
            expected,
            action,
        };
        sqlx::query("INSERT INTO task_events VALUES(?,?,1000,?,?,?)")
            .bind(seq)
            .bind(event_id)
            .bind(serde_json::to_string(&request)?)
            .bind(serde_json::to_string(&assignment)?)
            .bind(serde_json::to_string(&notices)?)
            .execute(&pool)
            .await?;
        sqlx::query("INSERT INTO outbox VALUES(?,?,?)")
            .bind(seq)
            .bind(seq == 1)
            .bind(seq == 1)
            .execute(&pool)
            .await?;
    }
    let payload = serde_json::to_string(&snapshot)?;
    assert!(!payload.contains("managed"));
    sqlx::query("INSERT INTO milestone(id,snapshot,initial) VALUES(1,?,?)")
        .bind(payload)
        .bind(initial)
        .execute(&pool)
        .await?;
    pool.close().await;

    let mut c = open(&root, &archive).await?;
    assert_eq!(c.snapshot().await?, snapshot);
    assert_eq!(c.history(0).await?.len(), 2);
    let stamp = snapshot.sessions["A"].stamp;
    let complete = Action::Complete {
        used: 6,
        step: Step::Pass,
    };
    assert_eq!(c.submit("A", stamp, complete.clone()).await?.seq, 3);
    assert!(c.submit("A", stamp, complete).await?.duplicate);
    let cp = save(&mut c, &archive, "A", None, Trigger::AfterOperation).await?;
    assert_eq!((cp.cursor, cp.event_seq), (1, 3));
    assert_eq!(cp.pending_responses, [3]);
    assert_eq!((cp.technical.spent, cp.technical.reserved()), (6, 0));
    c.shutdown().await
}
