//! Single-owner milestone approvals in a dedicated controller directory.
//! The caller supplies trusted UTC seconds. Checkpoints never populate this log.
//! Only the controller can propose/resolve changes. Workers cannot access the ledger.
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs::File;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_state::SqliteConfig;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;
use sqlx::Row;
use sqlx::SqlitePool;

use crate::Role;
use crate::policy::Action;
use crate::policy::Decision;
use crate::policy::Delta;
use crate::policy::Policy;
use crate::policy::Reason;
use crate::policy::Request;
use crate::policy::Restrictions;
use crate::policy::Usage;

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;

/// Show the policy and delta to the user. Resolve only the returned hash.
/// A duplicate is the original outstanding question, never a new prompt.
#[derive(Debug, Serialize)]
pub struct Proposal {
    pub policy: Policy,
    pub hash: String,
    pub delta: Option<Delta>,
    pub duplicate: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Entry {
    pub utc_seconds: u64,
    pub hash: Option<String>,
    pub version: Option<u64>,
    pub event: Event,
}

/// Only validated task identifiers and typed facts enter the public audit.
/// Never log arbitrary paths, command text, host names or supplied hashes.
#[derive(Debug, Serialize, Deserialize)]
pub enum Event {
    Proposed,
    Approved,
    Refused,
    Rejected(Reason),
    Revoked,
    Dispatch {
        task: Option<String>,
        role: Role,
        action: Action,
        tokens: u64,
        decision: Decision,
    },
}

fn digest(policy: &Policy) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(policy)?)))
}

#[derive(Default)]
struct State {
    approved: Option<(String, Policy)>,
    pending: BTreeMap<String, Policy>,
    refused: BTreeSet<String>,
    usage: Usage,
    last_seen: u64,
    revoked: bool,
}

impl State {
    // Rebuild authority and consumption from the same immutable records that
    // authorized dispatch. An extension never replaces the accumulated spend.
    fn apply(&mut self, entry: &Entry, proposal: Option<Policy>) -> Result<()> {
        ensure!(entry.utc_seconds >= self.last_seen, "clock regression");
        self.last_seen = entry.utc_seconds;
        match &entry.event {
            Event::Proposed => {
                let policy = proposal.context("missing requested policy")?;
                let hash = digest(&policy)?;
                ensure!(
                    entry.hash.as_ref() == Some(&hash) && entry.version == Some(policy.version),
                    "approval hash or version mismatch"
                );
                ensure!(
                    !self.revoked
                        && !self.refused.contains(&hash)
                        && entry.utc_seconds < policy.expires_at,
                    "invalid proposal history"
                );
                policy.validate()?;
                if self.approved.is_none() {
                    // A fresh initial request replaces an expired or invalid one.
                    self.pending.clear();
                }
                self.pending.insert(hash, policy);
            }
            Event::Approved | Event::Refused => {
                let hash = entry.hash.as_ref().context("missing approval hash")?;
                let policy = self.pending.remove(hash).context("missing proposal")?;
                ensure!(
                    !self.revoked
                        && entry.version == Some(policy.version)
                        && entry.utc_seconds < policy.expires_at,
                    "invalid authorization history"
                );
                if matches!(entry.event, Event::Approved) {
                    self.approved = Some((hash.clone(), policy));
                    self.pending.clear();
                } else {
                    self.refused.insert(hash.clone());
                }
            }
            Event::Revoked => {
                self.revoked = true;
                self.pending.clear();
            }
            Event::Dispatch {
                task,
                role,
                action,
                tokens,
                decision: Decision::Allow,
            } => {
                let (hash, policy) = self.approved.as_ref().context("unapproved dispatch")?;
                let id = task.as_ref().context("missing dispatch task")?;
                ensure!(
                    !self.revoked
                        && entry.hash.as_ref() == Some(hash)
                        && entry.version == Some(policy.version)
                        && entry.utc_seconds < policy.expires_at
                        && policy.tasks.contains_key(id),
                    "stale dispatch"
                );
                let mut request = Request::new(id, *role, *action);
                request.tokens = *tokens;
                self.usage.charge(&request)?;
            }
            Event::Rejected(_) | Event::Dispatch { .. } => {}
        }
        Ok(())
    }
}

pub struct Ledger {
    pool: SqlitePool,
    _config: SqliteConfig,
    lock: File,
    restrictions: Restrictions,
    state: State,
    seq: i64,
    healthy: bool,
}

impl Ledger {
    /// Use a separate directory for each milestone and provide current outer
    /// restrictions at every restart. Opening the ledger grants no permission.
    pub async fn open(config: SqliteConfig, restrictions: Restrictions) -> Result<Self> {
        std::fs::create_dir_all(config.home())?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(config.home().join("permissions.lock"))?;
        lock.try_lock()
            .context("approval controller already active")?;
        let pool = config
            .open_read_write_pool(&config.home().join("permissions.sqlite"))
            .await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS approval_events (
            seq INTEGER PRIMARY KEY, entry TEXT NOT NULL, proposal TEXT
        )",
        )
        .execute(&pool)
        .await?;
        let mut state = State::default();
        let mut seq = 0_i64;
        loop {
            let rows = sqlx::query("SELECT seq,entry,proposal FROM approval_events WHERE seq > ? ORDER BY seq LIMIT 128")
                .bind(seq).fetch_all(&pool).await?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                seq += 1;
                ensure!(
                    row.try_get::<i64, _>("seq")? == seq,
                    "incomplete approval history"
                );
                let entry = serde_json::from_str(row.try_get("entry")?)?;
                let policy = row
                    .try_get::<Option<&str>, _>("proposal")?
                    .map(serde_json::from_str)
                    .transpose()?;
                state.apply(&entry, policy)?;
            }
        }
        Ok(Self {
            pool,
            _config: config,
            lock,
            restrictions,
            state,
            seq,
            healthy: true,
        })
    }

    /// The last approved terms, including after expiry. Only authorize() can
    /// grant dispatch and charge the budget under the current restrictions.
    pub fn policy(&self) -> Option<&Policy> {
        self.state.approved.as_ref().map(|(_, p)| p)
    }

    pub fn policy_hash(&self) -> Option<&str> {
        self.state.approved.as_ref().map(|(h, _)| h.as_str())
    }

    pub fn usage(&self) -> &Usage {
        &self.state.usage
    }

    pub fn restrictions(&self) -> &Restrictions {
        &self.restrictions
    }

    pub fn is_revoked(&self) -> bool {
        self.state.revoked || !self.healthy
    }

    /// Recover outstanding, still admissible questions without prompting again.
    pub fn pending(&self, now: u64) -> Vec<Proposal> {
        self.state
            .pending
            .iter()
            .filter_map(|(hash, policy)| {
                Some(Proposal {
                    delta: self.validate_proposal(policy, now).ok()?,
                    hash: hash.clone(),
                    policy: policy.clone(),
                    duplicate: true,
                })
            })
            .collect()
    }

    pub async fn history(&self) -> Result<Vec<Entry>> {
        let entries: Vec<String> =
            sqlx::query_scalar("SELECT entry FROM approval_events ORDER BY seq")
                .fetch_all(&self.pool)
                .await?;
        entries
            .into_iter()
            .map(|json| Ok(serde_json::from_str(&json)?))
            .collect()
    }

    pub async fn close(mut self) -> Result<()> {
        self.shutdown().await
    }

    pub(crate) async fn shutdown(&mut self) -> Result<()> {
        self.healthy = false;
        self.pool.close().await;
        self.lock.unlock()?;
        Ok(())
    }

    fn reason(&self, now: u64) -> Option<Reason> {
        if self.is_revoked() {
            Some(Reason::Revoked)
        } else if now < self.state.last_seen {
            Some(Reason::Stale)
        } else if self
            .policy()
            .is_some_and(|p| now >= p.expiry(&self.restrictions))
        {
            Some(Reason::Expired)
        } else {
            None
        }
    }

    // One SQLite statement records both an approval transition and its evidence.
    // If the future is cancelled during the write, require a reopen. Inserting
    // at a specific sequence fences a delayed write from the previous owner.
    async fn record(
        &mut self,
        now: u64,
        event: Event,
        subject: Option<&str>,
        proposal: Option<&Policy>,
    ) -> Result<()> {
        ensure!(self.healthy, "reopen interrupted approval ledger");
        let (hash, version) = if let Some(hash) = subject {
            let policy = proposal
                .or_else(|| self.state.pending.get(hash))
                .context("missing policy")?;
            (Some(hash.to_owned()), Some(policy.version))
        } else {
            (
                self.policy_hash().map(str::to_owned),
                self.policy().map(|p| p.version),
            )
        };
        let entry = Entry {
            utc_seconds: now.max(self.state.last_seen),
            hash,
            version,
            event,
        };
        let json = serde_json::to_string(&entry)?;
        let terms = proposal.map(serde_json::to_string).transpose()?;
        self.healthy = false;
        sqlx::query("INSERT INTO approval_events(seq,entry,proposal) VALUES (?,?,?)")
            .bind(self.seq + 1)
            .bind(json)
            .bind(terms)
            .execute(&self.pool)
            .await?;
        self.state.apply(&entry, proposal.cloned())?;
        self.seq += 1;
        self.healthy = true;
        Ok(())
    }

    fn validate_proposal(&self, policy: &Policy, now: u64) -> Result<Option<Delta>> {
        ensure!(self.reason(now).is_none(), "inactive approval");
        if let Some(current) = self.policy() {
            return Ok(Some(current.extension(policy, &self.restrictions, now)?));
        }
        policy.check(&self.restrictions, now)?;
        Ok(None)
    }

    pub async fn propose(&mut self, mut policy: Policy, now: u64) -> Result<Proposal> {
        if policy.validate().is_ok() {
            policy.canonicalize_roots();
        }
        let hash = digest(&policy)?;
        let duplicate = self.state.pending.contains_key(&hash);
        let checked = self.validate_proposal(&policy, now).and_then(|delta| {
            ensure!(!self.state.refused.contains(&hash), "already refused");
            ensure!(
                self.policy().is_some()
                    || duplicate
                    || self
                        .state
                        .pending
                        .values()
                        .all(|p| p.check(&self.restrictions, now).is_err()),
                "another initial proposal is pending"
            );
            Ok(delta)
        });
        let delta = match checked {
            Ok(delta) => delta,
            Err(error) => {
                self.record(
                    now,
                    Event::Rejected(self.reason(now).unwrap_or(Reason::Invalid)),
                    None,
                    None,
                )
                .await?;
                return Err(error);
            }
        };
        if !duplicate {
            self.record(now, Event::Proposed, Some(&hash), Some(&policy))
                .await?;
        }
        Ok(Proposal {
            policy,
            hash,
            delta,
            duplicate,
        })
    }

    pub async fn resolve(&mut self, hash: &str, approve: bool, now: u64) -> Result<()> {
        let pending = self.state.pending.get(hash);
        let reason = self.reason(now).or_else(|| match pending {
            None => Some(Reason::Stale),
            Some(p) if now >= p.expires_at => Some(Reason::Expired),
            // Tightened outer restrictions can prevent approval, never refusal.
            Some(p) if approve && self.validate_proposal(p, now).is_err() => {
                Some(Reason::Forbidden)
            }
            _ => None,
        });
        if let Some(reason) = reason {
            self.record(now, Event::Rejected(reason), pending.map(|_| hash), None)
                .await?;
            anyhow::bail!("cannot resolve proposal: {reason:?}");
        }
        let event = if approve {
            Event::Approved
        } else {
            Event::Refused
        };
        self.record(now, event, Some(hash), None).await
    }

    pub async fn revoke(&mut self, now: u64) -> Result<()> {
        self.record(now, Event::Revoked, None, None).await
    }

    pub async fn authorize(&mut self, request: &Request, now: u64) -> Result<Decision> {
        let decision = if let Some(reason) = self.reason(now) {
            Decision::Deny(reason)
        } else if let Some(policy) = self.policy() {
            policy.decide(&self.restrictions, self.usage(), now, request)
        } else {
            Decision::Deny(Reason::Invalid)
        };
        self.log_dispatch(request, decision, now).await
    }

    pub async fn deny(&mut self, request: &Request, reason: Reason, now: u64) -> Result<Decision> {
        self.log_dispatch(request, Decision::Deny(reason), now)
            .await
    }

    async fn log_dispatch(
        &mut self,
        request: &Request,
        decision: Decision,
        now: u64,
    ) -> Result<Decision> {
        let task = self
            .policy()
            .and_then(|p| p.tasks.get_key_value(&request.task))
            .map(|(key, _)| key.clone());
        self.record(
            now,
            Event::Dispatch {
                task,
                role: request.role,
                action: request.action,
                tokens: request.tokens,
                decision,
            },
            None,
            None,
        )
        .await?;
        Ok(decision)
    }
}
