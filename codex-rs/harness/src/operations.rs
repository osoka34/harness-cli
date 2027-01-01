//! Evidence held by a mock executor independent of the controller's SQLite database.
//! A dispatch permit is durable before the mock can observe it. Losing the permit's
//! reply is ambiguous even if a replacement runner has no matching record.
use crate::archive::git_command;
use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Action, Controller, Phase, Reason, RunState, Stamp, Step};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    Safe,
    Irreversible,
    /// Compare and swap only the dedicated local simulation ref.
    Integrate {
        expected: String,
        target: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Idle,
    Pending,
    Running,
    Succeeded,
    Failed,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DispatchState {
    Prepared,
    Permitted,
    Running,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Managed {
    pub effect: Effect,
    pub run_id: String,
    pub state: DispatchState,
}

impl Managed {
    pub(crate) fn prepare(
        effect: &Effect,
        id: &str,
        stamp: Stamp,
        s: &crate::Snapshot,
    ) -> Result<Self> {
        ensure!(
            !matches!(effect, Effect::Irreversible) || s.sessions[id].confirmed_effect.is_none(),
            "irreversible effect already confirmed, verify it with a safe operation"
        );
        let integrating = s.graph.tasks[id].phase == Phase::Integrating;
        ensure!(
            matches!(effect, Effect::Integrate { .. }) == integrating,
            "unexpected integration effect"
        );
        if let Effect::Integrate { expected, target } = effect {
            ensure!(
                s.profile.milestone.allow_local_integration
                    && &s.graph.head == expected
                    && matches!(expected.len(), 40 | 64)
                    && target.len() == expected.len()
                    && expected
                        .bytes()
                        .chain(target.bytes())
                        .all(|b| b.is_ascii_hexdigit())
                    && expected != target,
                "invalid integration revisions"
            );
            ensure!(
                !s.sessions.values().any(|session| matches!(
                    session
                        .operation
                        .as_ref()
                        .and_then(|op| op.managed.as_ref())
                        .map(|m| &m.effect),
                    Some(Effect::Integrate { .. })
                )),
                "integration already in progress"
            );
        }
        let key = serde_json::to_vec(&(
            &s.profile.milestone.id,
            s.start_utc,
            s.contract,
            id,
            stamp,
            effect,
        ))?;
        Ok(Self {
            effect: effect.clone(),
            run_id: format!("{:x}", Sha256::digest(key)),
            state: DispatchState::Prepared,
        })
    }
}

#[derive(Debug)]
enum Run {
    Live { tokens: u64 },
    Done { used: u64, step: Option<Step> },
    Conflict,
    Missing,
}

/// Keep this object alive across controller restarts to simulate an external runner.
/// Replacing it with an empty runner models a loss of evidence.
#[derive(Default, Debug)]
pub struct MockRunner {
    runs: BTreeMap<String, Run>,
    disconnect: bool,
}

impl MockRunner {
    pub(crate) fn may_advance(&self, run_id: &str) -> bool {
        matches!(
            self.runs.get(run_id),
            Some(Run::Done { step: Some(_), .. } | Run::Conflict)
        )
    }

    pub fn launches(&self) -> usize {
        self.runs.len()
    }

    pub fn disconnect_next(&mut self) {
        self.disconnect = true;
    }

    pub fn lose(&mut self, run_id: &str) {
        if let Some(run) = self.runs.get_mut(run_id) {
            *run = Run::Missing;
        }
    }

    pub fn finish(&mut self, run_id: &str, used: u64, step: Option<Step>) -> Result<()> {
        let run = self.runs.get_mut(run_id).context("unknown run")?;
        let Run::Live { tokens } = run else {
            bail!("run already closed")
        };
        ensure!(used <= *tokens, "usage exceeds reservation");
        ensure!(
            step != Some(Step::Merge),
            "integration requires a verified ref"
        );
        *run = Run::Done { used, step };
        Ok(())
    }
}

pub(crate) async fn dispatch(
    c: &Controller,
    repo: &Path,
    runner: &mut MockRunner,
    id: &str,
) -> Result<String> {
    let s = c.snapshot().await?;
    let session = s.sessions.get(id).context("unknown task")?;
    let op = session.operation.as_ref().context("missing intent")?;
    let m = op.managed.as_ref().context("unmanaged operation")?;
    ensure!(
        m.state == DispatchState::Prepared && !runner.runs.contains_key(&m.run_id),
        "already dispatched"
    );
    let permit = c.submit(id, session.stamp, Action::Dispatch).await?;
    ensure!(!permit.duplicate, "already dispatched");
    let run = if let Effect::Integrate { expected, target } = &m.effect {
        let reference = integration_ref(&s.profile.milestone.id);
        integrate(repo, &reference, expected, target)?
    } else {
        Run::Live { tokens: op.tokens }
    };
    runner.runs.insert(m.run_id.clone(), run);
    ensure!(
        !std::mem::take(&mut runner.disconnect),
        "mock RPC disconnected"
    );
    c.submit(
        id,
        Stamp {
            version: session.stamp.version + 1,
            ..session.stamp
        },
        Action::Running,
    )
    .await?;
    Ok(m.run_id.clone())
}

pub(crate) async fn reconcile(
    c: &Controller,
    repo: &Path,
    runner: &mut MockRunner,
    id: &str,
) -> Result<Resolution> {
    reconcile_with_incident(c, repo, runner, id, None).await
}

pub(crate) async fn reconcile_with_incident(
    c: &Controller,
    repo: &Path,
    runner: &mut MockRunner,
    id: &str,
    incident: Option<(crate::Fault, crate::Response)>,
) -> Result<Resolution> {
    let s = c.snapshot().await?;
    let session = s.sessions.get(id).context("unknown task")?;
    let Some(op) = session.operation.as_ref() else {
        return Ok(Resolution::Idle);
    };
    let m = op.managed.as_ref().context("unmanaged operation")?;
    let paused = s.graph.tasks[id].state == RunState::Paused;
    let run = runner.runs.get(&m.run_id);
    let (used, step, conflict_base) = if m.state == DispatchState::Prepared {
        if !paused {
            return Ok(Resolution::Pending);
        }
        (0, None, None)
    } else if let Effect::Integrate { target, .. } = &m.effect {
        // A missing RPC reply cannot invalidate the effect of a completed ref update.
        let reference = integration_ref(&s.profile.milestone.id);
        let Some(observed) = tip(repo, &reference) else {
            return unknown(c, id, session.stamp, session.reason).await;
        };
        if matches!(run, Some(Run::Conflict)) {
            (0, None, Some(observed))
        } else if &observed == target {
            (0, Some(Step::Merge), None)
        } else {
            return unknown(c, id, session.stamp, session.reason).await;
        }
    } else {
        match run {
            Some(Run::Live { .. }) if paused => {
                // In this simulator an unfinished operation has zero usage.
                runner.finish(&m.run_id, 0, None)?;
                (0, None, None)
            }
            Some(Run::Live { .. }) => {
                if m.state == DispatchState::Permitted {
                    c.submit(id, session.stamp, Action::Running).await?;
                }
                return Ok(Resolution::Running);
            }
            Some(Run::Done { used, step }) => (*used, step.clone(), None),
            _ => return unknown(c, id, session.stamp, session.reason).await,
        }
    };
    let outcome = if paused {
        Resolution::Paused
    } else if step
        .as_ref()
        .is_some_and(|step| crate::Graph::next_phase(s.graph.tasks[id].phase, step).is_ok())
    {
        Resolution::Succeeded
    } else {
        Resolution::Failed
    };
    c.submit(
        id,
        Stamp {
            version: op.version,
            ..session.stamp
        },
        Action::Settle {
            run_id: m.run_id.clone(),
            used,
            step,
            conflict_base,
            // A crash during the result checkpoint must not erase Retry-After.
            incident: incident.filter(|_| outcome == Resolution::Failed),
        },
    )
    .await?;
    Ok(outcome)
}

async fn unknown(
    c: &Controller,
    id: &str,
    stamp: Stamp,
    reason: Option<Reason>,
) -> Result<Resolution> {
    if reason != Some(Reason::UnknownOutcome) {
        c.submit(id, stamp, Action::UnknownOutcome).await?;
    }
    Ok(Resolution::Paused)
}

pub fn integration_ref(milestone: &str) -> String {
    format!("refs/harness/integration/{:x}", Sha256::digest(milestone))
}

fn tip(repo: &Path, reference: &str) -> Option<String> {
    let output = git_command(repo)
        .args(["rev-parse", "--verify", &format!("{reference}^{{commit}}")])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn integrate(repo: &Path, reference: &str, expected: &str, target: &str) -> Result<Run> {
    if tip(repo, reference).is_none() {
        let zero = "0".repeat(expected.len());
        git_command(repo)
            .args(["update-ref", "--no-deref", reference, expected, &zero])
            .output()?;
    }
    if tip(repo, reference).as_deref() != Some(expected)
        || tip(repo, &format!("{target}^1")).as_deref() != Some(expected)
    {
        return Ok(Run::Conflict);
    }
    let status = git_command(repo)
        .args(["update-ref", "--no-deref", reference, target, expected])
        .output()?
        .status;
    if status.success() {
        Ok(Run::Done {
            used: 0,
            step: Some(Step::Merge),
        })
    } else {
        Ok(Run::Conflict)
    }
}
