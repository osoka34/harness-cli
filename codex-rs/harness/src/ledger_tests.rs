use codex_utils_absolute_path::AbsolutePathBuf;
use tempfile::TempDir;

use super::*;
use crate::policy::dummy_pin;
use crate::policy::fixture;

fn config(dir: &TempDir) -> Result<SqliteConfig> {
    Ok(SqliteConfig::new_for_testing(AbsolutePathBuf::try_from(
        dir.path(),
    )?))
}

fn read() -> Request {
    Request::new("A", Role::Implementer, Action::Read).path("src/main.rs")
}

fn extended(policy: &Policy) -> Policy {
    let mut next = policy.clone();
    next.version += 1;
    next.grants.limits.tokens = 2000;
    next.tasks.get_mut("A").unwrap().grants.limits.tokens = 2000;
    next
}

#[tokio::test]
async fn one_approval_covers_reads_and_restart_without_refunding_spend() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let policy = fixture(dummy_pin());
    let limits = Restrictions::for_policy(&policy);
    let mut ledger = Ledger::open(config(&dir)?, limits.clone()).await?;
    assert!(Ledger::open(config(&dir)?, limits.clone()).await.is_err());
    let prompt = ledger.propose(policy.clone(), 10).await?;
    assert!(!prompt.duplicate);
    assert_eq!(prompt.policy, policy);
    assert!(prompt.delta.is_none());
    assert!(matches!(
        ledger.authorize(&read(), 10).await?,
        Decision::Deny(_)
    ));
    assert!(ledger.resolve("wrong-hash", true, 10).await.is_err());
    ledger.resolve(&prompt.hash, true, 11).await?;
    assert!(ledger.resolve(&prompt.hash, true, 11).await.is_err());
    let mut request = read();
    request.tokens = 100;
    for _ in 0..10 {
        assert_eq!(ledger.authorize(&request, 12).await?, Decision::Allow);
    }
    ledger.close().await?;
    let mut ledger = Ledger::open(config(&dir)?, limits).await?;
    assert_eq!(ledger.policy(), Some(&policy));
    assert_eq!(ledger.policy_hash(), Some(prompt.hash.as_str()));
    assert_eq!(ledger.usage().tokens, 1000);
    assert_ne!(ledger.authorize(&request, 13).await?, Decision::Allow);
    assert_eq!(ledger.authorize(&read(), 13).await?, Decision::Allow);
    assert_eq!(ledger.usage().operations, 11);
    assert_eq!(
        ledger
            .history()
            .await?
            .iter()
            .filter(|e| matches!(e.event, Event::Proposed))
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn deduplicates_pending_and_refused_extensions_after_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let policy = fixture(dummy_pin());
    let next = extended(&policy);
    let restrictions = Restrictions::for_policy(&next);
    let mut ledger = Ledger::open(config(&dir)?, restrictions.clone()).await?;
    let initial = ledger.propose(policy.clone(), 1).await?;
    ledger.resolve(&initial.hash, true, 2).await?;
    let extension = ledger.propose(next.clone(), 3).await?;
    let delta = extension.delta.as_ref().unwrap();
    assert!(!delta.changes.is_empty());
    assert!(delta.tasks.contains(&"A".to_owned()));
    assert_eq!(delta.expires_at, next.expires_at);
    assert_eq!(ledger.policy(), Some(&policy));
    ledger.close().await?;
    let mut ledger = Ledger::open(config(&dir)?, restrictions).await?;
    let restored = ledger.pending(4);
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].policy, next);
    assert_eq!(restored[0].delta, extension.delta);
    assert!(restored[0].duplicate);
    let mut redundant = next.clone();
    redundant
        .tasks
        .get_mut("A")
        .unwrap()
        .read
        .extend(["src/sub".into(), "src".into()]);
    let repeated = ledger.propose(redundant.clone(), 4).await?;
    assert!(repeated.duplicate);
    assert_eq!(extension.hash, repeated.hash);
    ledger.resolve(&extension.hash, false, 5).await?;
    assert!(ledger.pending(5).is_empty());
    assert!(ledger.resolve(&extension.hash, true, 6).await.is_err());
    assert!(ledger.propose(next, 6).await.is_err());
    assert!(ledger.propose(redundant, 6).await.is_err());
    assert_eq!(ledger.policy(), Some(&policy));
    assert_eq!(ledger.authorize(&read(), 7).await?, Decision::Allow);
    assert_eq!(
        ledger
            .history()
            .await?
            .iter()
            .filter(|e| matches!(e.event, Event::Proposed))
            .count(),
        2
    );
    Ok(())
}

#[tokio::test]
async fn grant_changes_only_after_approval_and_never_resets_usage() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let policy = fixture(dummy_pin());
    let next = extended(&policy);
    let restrictions = Restrictions::for_policy(&next);
    let mut ledger = Ledger::open(config(&dir)?, restrictions.clone()).await?;
    let initial = ledger.propose(policy.clone(), 1).await?;
    ledger.resolve(&initial.hash, true, 2).await?;
    let mut request = read();
    request.tokens = 800;
    assert_eq!(ledger.authorize(&request, 2).await?, Decision::Allow);
    let extension = ledger.propose(next.clone(), 3).await?;
    let mut alternative = next.clone();
    alternative.tasks.get_mut("A").unwrap().grants.limits.tokens = 1500;
    let alternative = ledger.propose(alternative, 3).await?;
    assert_eq!(
        ledger.authorize(&request, 4).await?,
        Decision::RequireApproval(Reason::Budget)
    );
    ledger.resolve(&extension.hash, true, 5).await?;
    assert_eq!(ledger.authorize(&request, 5).await?, Decision::Allow);
    ledger.close().await?;
    let mut ledger = Ledger::open(config(&dir)?, restrictions).await?;
    assert!(ledger.pending(6).is_empty());
    assert!(ledger.resolve(&alternative.hash, true, 6).await.is_err());
    assert_eq!(ledger.policy(), Some(&next));
    assert_eq!(ledger.usage().tokens, 1600);
    assert_ne!(ledger.authorize(&request, 6).await?, Decision::Allow);
    assert!(ledger.propose(policy, 6).await.is_err());
    Ok(())
}

#[tokio::test]
async fn expired_initial_prompt_does_not_block_fresh_approval() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let policy = fixture(dummy_pin());
    let limits = Restrictions::for_policy(&policy);
    let mut ledger = Ledger::open(config(&dir)?, limits.clone()).await?;
    let mut short = policy.clone();
    short.expires_at = 5;
    let old = ledger.propose(short, 1).await?;
    assert!(ledger.propose(policy.clone(), 2).await.is_err());
    assert!(ledger.resolve(&old.hash, true, 5).await.is_err());
    let fresh = ledger.propose(policy.clone(), 6).await?;
    ledger.close().await?;
    let mut ledger = Ledger::open(config(&dir)?, limits).await?;
    assert!(ledger.resolve(&old.hash, true, 6).await.is_err());
    assert!(ledger.policy().is_none());
    ledger.resolve(&fresh.hash, true, 6).await?;
    assert_eq!(ledger.policy(), Some(&policy));
    Ok(())
}

#[tokio::test]
async fn recovery_rejects_policy_that_no_longer_matches_the_approved_hash() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let policy = fixture(dummy_pin());
    let limits = Restrictions::for_policy(&policy);
    let mut ledger = Ledger::open(config(&dir)?, limits.clone()).await?;
    let prompt = ledger.propose(policy, 1).await?;
    ledger.resolve(&prompt.hash, true, 1).await?;
    sqlx::query("UPDATE approval_events SET proposal=replace(proposal,'src','other')")
        .execute(&ledger.pool)
        .await?;
    ledger.close().await?;
    assert!(Ledger::open(config(&dir)?, limits).await.is_err());
    Ok(())
}

#[tokio::test]
async fn rechecks_live_restrictions_and_redacts_audit_inputs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let policy = fixture(dummy_pin());
    let next = extended(&policy);
    let mut ledger = Ledger::open(config(&dir)?, Restrictions::for_policy(&next)).await?;
    let initial = ledger.propose(policy.clone(), 1).await?;
    ledger.resolve(&initial.hash, true, 1).await?;
    let pending = ledger.propose(next, 2).await?;
    ledger.close().await?;
    let mut current = Restrictions::for_policy(&policy);
    current.organization.grants.deny.insert(Action::Read);
    let mut ledger = Ledger::open(config(&dir)?, current).await?;
    assert!(ledger.resolve(&pending.hash, true, 3).await.is_err());
    ledger.resolve(&pending.hash, false, 3).await?;
    assert!(matches!(
        ledger.authorize(&read(), 4).await?,
        Decision::Deny(_)
    ));
    let untrusted = Request::new("do-not-log", Role::Main, Action::Unknown)
        .path("do-not-log")
        .host("do-not-log");
    assert!(matches!(
        ledger.authorize(&untrusted, 5).await?,
        Decision::Deny(_)
    ));
    let log = serde_json::to_string(&ledger.history().await?)?;
    assert!(!log.contains("do-not-log"));
    assert!(log.contains(&initial.hash));
    Ok(())
}

#[tokio::test]
async fn older_clock_or_approval_cannot_restore_revoked_or_expired_work() -> Result<()> {
    for revoke in [true, false] {
        let dir = tempfile::tempdir()?;
        let policy = fixture(dummy_pin());
        let next = extended(&policy);
        let restrictions = Restrictions::for_policy(&next);
        let mut ledger = Ledger::open(config(&dir)?, restrictions.clone()).await?;
        let initial = ledger.propose(policy.clone(), 1).await?;
        ledger.resolve(&initial.hash, true, 1).await?;
        let pending = ledger.propose(next, 2).await?;
        let now = if revoke {
            ledger.revoke(3).await?;
            3
        } else {
            policy.expires_at
        };
        assert!(ledger.resolve(&pending.hash, true, now).await.is_err());
        assert!(matches!(
            ledger.authorize(&read(), now).await?,
            Decision::Deny(_)
        ));
        ledger.close().await?;
        let mut ledger = Ledger::open(config(&dir)?, restrictions).await?;
        assert_eq!(ledger.is_revoked(), revoke);
        assert!(matches!(
            ledger.authorize(&read(), 2).await?,
            Decision::Deny(_)
        ));
        assert!(matches!(
            ledger.authorize(&read(), now).await?,
            Decision::Deny(_)
        ));
    }
    Ok(())
}
