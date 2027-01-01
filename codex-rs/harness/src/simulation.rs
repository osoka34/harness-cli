use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::operations::{DispatchState, Managed};
use crate::{Controller, Effect, Graph, Phase, Profile, RunState, Step};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contract {
    pub spec_version: u64,
    pub policy_version: u64,
}

/// Simulated ownership of a step, without creating any agent sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Main,
    Implementer,
    Reviewer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub role: Role,
    pub contract: Contract,
    pub intent: Stamp,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub version: u64,
    pub attempt: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Model,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Start,
    Heartbeat,
    Output,
    Intent {
        tokens: u64,
        kind: Kind,
    },
    Prepare {
        tokens: u64,
        kind: Kind,
        effect: Effect,
    },
    Dispatch,
    Running,
    UnknownOutcome,
    Revoke,
    Settle {
        run_id: String,
        used: u64,
        step: Option<Step>,
        conflict_base: Option<String>,
        incident: Option<(crate::Fault, crate::Response)>,
    },
    Complete {
        used: u64,
        step: Step,
    },
    Fail {
        used: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    UnknownOutcome,
    ApprovalExpired,
    GitConflict,
    OperationTimeout,
    SessionDeadline,
    TaskDeadline,
    MilestoneDeadline,
    BackendFailure,
    BudgetExhausted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Notice {
    Incident(crate::Response),
    Probe,
    Started,
    Advanced(Phase),
    Stopped(Reason),
    SoftDeadline,
    Checkpoint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Operation {
    /// The version at which the intent was committed, unique within the task.
    pub version: u64,
    pub tokens: u64,
    pub kind: Kind,
    pub deadline: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed: Option<Managed>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub stamp: Stamp,
    pub reason: Option<Reason>,
    pub task_start: Option<u64>,
    pub session_start: u64,
    pub active_seconds: u64,
    pub heartbeat: u64,
    pub last_activity: u64,
    pub last_progress: u64,
    pub spent: u64,
    pub operation: Option<Operation>,
    /// A runner confirmed the effect but its response could not advance the phase.
    /// Retries can check the result without issuing the irreversible action again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_effect: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub contract: Contract,
    pub profile: Profile,
    pub graph: Graph,
    pub sessions: BTreeMap<String, Session>,
    pub start_utc: i64,
    /// Monotonic seconds from start_utc, including time spent waiting.
    pub elapsed: u64,
    pub spent: u64,
}

pub(crate) type Notices = BTreeMap<String, Notice>;

impl Action {
    pub(crate) fn settles_intent(&self) -> bool {
        matches!(
            self,
            Self::Complete { .. } | Self::Fail { .. } | Self::Settle { .. }
        )
    }
}

impl Snapshot {
    pub(crate) fn assignment(&self, id: &str) -> Assignment {
        let role = match self.graph.tasks[id].phase {
            Phase::Implementing | Phase::Rework => Role::Implementer,
            Phase::TestDesign | Phase::Reviewing | Phase::Verifying => Role::Reviewer,
            _ => Role::Main,
        };
        Assignment {
            role,
            contract: self.contract,
            intent: self.sessions[id].stamp,
        }
    }

    pub fn reserved(&self) -> u64 {
        self.sessions
            .values()
            .filter_map(|s| s.operation.as_ref())
            .map(|op| op.tokens)
            .sum()
    }

    pub(crate) fn apply(&mut self, id: &str, expected: Stamp, action: &Action) -> Result<Notices> {
        let limits = &self.profile.milestone;
        let now = self.elapsed;
        let reconciling = matches!(
            action,
            Action::Settle { .. } | Action::UnknownOutcome | Action::Revoke
        );
        ensure!(
            reconciling || now < limits.max_wall_time,
            "milestone expired"
        );
        let managed = match action {
            Action::Prepare { effect, .. } => {
                ensure!(self.sessions.contains_key(id), "unknown task");
                Some(Managed::prepare(effect, id, expected, self)?)
            }
            _ => None,
        };
        // An unresolved external run can still own its slot and write paths.
        let mut pending = Vec::new();
        if matches!(action, Action::Start) {
            for (key, s) in &self.sessions {
                if s.operation.is_some() && self.graph.tasks[key].state == RunState::Paused {
                    pending.push(key.clone());
                }
            }
        }
        let reserved = self.reserved();
        let session = self.sessions.get_mut(id).context("unknown task")?;
        let mut required = session.stamp;
        if action.settles_intent() {
            required.version = session
                .operation
                .as_ref()
                .context("missing intent")?
                .version;
        }
        ensure!(required == expected, "stale version or attempt");
        ensure!(
            reconciling
                || session
                    .task_start
                    .is_none_or(|t| now - t < self.profile.task.max_wall_time),
            "task expired"
        );
        if !reconciling && !matches!(action, Action::Start) {
            ensure!(
                self.graph.tasks[id].state == RunState::Active,
                "inactive task"
            );
        }
        session.stamp.version += 1;
        let notice = match action {
            Action::Start => {
                ensure!(session.operation.is_none(), "reconciliation required");
                ensure!(
                    session.reason != Some(Reason::ApprovalExpired),
                    "approval expired"
                );
                ensure!(self.spent < limits.max_tokens, "milestone budget exhausted");
                self.graph.start_with_pending(
                    id,
                    limits
                        .max_concurrent_tasks
                        .min(limits.max_active_containers),
                    &pending,
                )?;
                session.stamp.attempt += 1;
                session.task_start.get_or_insert(now);
                session.session_start = now;
                session.active_seconds = 0;
                session.spent = 0;
                session.heartbeat = now;
                session.last_activity = now;
                session.last_progress = now;
                session.reason = None;
                Notice::Started
            }
            Action::Heartbeat => {
                session.heartbeat = now;
                return Ok(Notices::new());
            }
            Action::Output => {
                session.last_activity = now;
                return Ok(Notices::new());
            }
            Action::Dispatch | Action::Running => {
                let m = session
                    .operation
                    .as_mut()
                    .and_then(|op| op.managed.as_mut())
                    .context("no managed intent")?;
                m.state = match (action, m.state) {
                    (Action::Dispatch, DispatchState::Prepared) => {
                        ensure!(
                            now - session.session_start < self.profile.session.checkpoint_deadline,
                            "checkpoint required"
                        );
                        DispatchState::Permitted
                    }
                    (Action::Running, DispatchState::Permitted) => DispatchState::Running,
                    _ => anyhow::bail!("invalid dispatch state"),
                };
                session.last_activity = now;
                return Ok(Notices::new());
            }
            Action::Revoke | Action::UnknownOutcome => {
                let task = self.graph.tasks.get_mut(id).context("unknown task")?;
                ensure!(
                    matches!(task.state, RunState::Active | RunState::Paused),
                    "no active session"
                );
                let reason = if matches!(action, Action::Revoke) {
                    Reason::ApprovalExpired
                } else {
                    let m = session
                        .operation
                        .as_mut()
                        .and_then(|op| op.managed.as_mut())
                        .context("no managed intent")?;
                    ensure!(m.state != DispatchState::Prepared, "not dispatched");
                    m.state = DispatchState::Unknown;
                    Reason::UnknownOutcome
                };
                task.state = RunState::Paused;
                session.reason = Some(reason);
                Notice::Stopped(reason)
            }
            Action::Intent { tokens, kind } | Action::Prepare { tokens, kind, .. } => {
                ensure!(session.operation.is_none(), "operation in progress");
                ensure!(
                    now - session.session_start < self.profile.session.checkpoint_deadline,
                    "checkpoint required"
                );
                ensure!(
                    *tokens > 0
                        && *tokens <= limits.max_tokens - self.spent - reserved
                        && *tokens <= self.profile.session.max_tokens - session.spent,
                    "token budget exceeded"
                );
                let timeout = match kind {
                    Kind::Tool => self.profile.task.default_tool_timeout,
                    Kind::Model => self.profile.task.llm_request_timeout,
                };
                session.operation = Some(Operation {
                    version: session.stamp.version,
                    tokens: *tokens,
                    kind: *kind,
                    deadline: now.saturating_add(timeout),
                    managed,
                });
                session.last_activity = now;
                return Ok(Notices::new());
            }
            Action::Complete { used, .. } | Action::Fail { used } | Action::Settle { used, .. } => {
                let op = session.operation.take().context("missing intent")?;
                ensure!(*used <= op.tokens, "usage exceeds reservation");
                self.spent += used;
                session.spent += used;
                session.last_activity = now;
                let mut conflict_base = None;
                let mut revision = None;
                let step = match (&op.managed, action) {
                    (None, Action::Complete { step, .. }) => Some(step),
                    (None, Action::Fail { .. }) => None,
                    (
                        Some(m),
                        Action::Settle {
                            run_id,
                            step,
                            conflict_base: observed,
                            ..
                        },
                    ) => {
                        ensure!(&m.run_id == run_id, "stale run");
                        ensure!(
                            m.state != DispatchState::Prepared
                                || (step.is_none()
                                    && *used == 0
                                    && self.graph.tasks[id].state == RunState::Paused),
                            "missing dispatch"
                        );
                        if let Effect::Integrate { target, .. } = &m.effect {
                            ensure!(
                                step.is_none() || *step == Some(Step::Merge),
                                "invalid integration result"
                            );
                            ensure!(
                                step.is_none() || observed.is_none(),
                                "conflicting integration result"
                            );
                            if step.is_some() {
                                revision = Some(target.as_str());
                            }
                            conflict_base = observed.as_ref();
                        } else {
                            ensure!(
                                observed.is_none() && *step != Some(Step::Merge),
                                "missing integration evidence"
                            );
                            if m.effect == Effect::Irreversible && step.is_some() {
                                session.confirmed_effect = Some(m.run_id.clone());
                            }
                        }
                        // Invalid or late results still carry usage and evidence of an effect.
                        step.as_ref().filter(|step| {
                            Graph::next_phase(self.graph.tasks[id].phase, step).is_ok()
                        })
                    }
                    _ => anyhow::bail!("wrong settlement type"),
                };
                if let Some(base) = conflict_base {
                    let task = self.graph.tasks.get_mut(id).context("missing task")?;
                    self.graph.head.clone_from(base);
                    task.base.clone_from(base);
                    task.phase = Phase::Rework;
                    if task.state != RunState::Paused {
                        session.reason = Some(Reason::GitConflict);
                        task.state = RunState::Recovering;
                    }
                    Notice::Stopped(session.reason.context("missing stop reason")?)
                } else if self.graph.tasks[id].state == RunState::Paused && revision.is_none() {
                    Notice::Stopped(session.reason.context("missing pause reason")?)
                } else if let Some(step) = step {
                    if revision.is_some() {
                        self.graph.tasks.get_mut(id).context("missing task")?.state =
                            RunState::Active;
                        session.reason = None;
                    }
                    self.graph.advance_to_revision(id, step.clone(), revision)?;
                    session.confirmed_effect = None;
                    let task = self.graph.tasks.get_mut(id).context("unknown task")?;
                    if task.phase == Phase::Accepted && !limits.allow_local_integration {
                        task.state = RunState::Finished;
                    }
                    session.last_progress = now;
                    Notice::Advanced(self.graph.tasks[id].phase)
                } else {
                    let task = self.graph.tasks.get_mut(id).context("unknown task")?;
                    session.reason = Some(Reason::BackendFailure);
                    task.state = if matches!(
                        action,
                        Action::Settle {
                            incident: Some((_, crate::Response::Escalate)),
                            ..
                        }
                    ) {
                        RunState::Paused
                    } else {
                        RunState::Recovering
                    };
                    Notice::Stopped(Reason::BackendFailure)
                }
            }
        };
        let mut notices = Notices::from([(id.into(), notice)]);
        if notice == Notice::Advanced(Phase::Merged) {
            for (key, task) in &self.graph.tasks {
                if task.phase == Phase::Ready
                    && task.spec.depends_on.iter().any(|parent| parent == id)
                {
                    self.sessions
                        .get_mut(key)
                        .context("missing session")?
                        .stamp
                        .version += 1;
                    notices.insert(key.clone(), Notice::Advanced(Phase::Ready));
                }
            }
        }
        if action.settles_intent()
            && (self.spent == limits.max_tokens
                || self.sessions[id].spent == self.profile.session.max_tokens)
        {
            for (key, task) in &mut self.graph.tasks {
                if task.state != RunState::Active || (key != id && self.spent < limits.max_tokens) {
                    continue;
                }
                let s = self.sessions.get_mut(key).context("missing session")?;
                if key != id {
                    s.stamp.version += 1;
                }
                task.state = RunState::Paused;
                s.reason = Some(Reason::BudgetExhausted);
                notices.insert(key.clone(), Notice::Stopped(Reason::BudgetExhausted));
            }
        }
        Ok(notices)
    }

    pub(crate) fn tick(&mut self, now: u64) -> Result<Notices> {
        self.tick_clock(now, true)
    }

    /// Downtime counts toward the absolute deadlines but never as active work.
    pub(crate) fn tick_restart(&mut self, now: u64) -> Result<Notices> {
        self.tick_clock(now, false)
    }

    fn tick_clock(&mut self, now: u64, online: bool) -> Result<Notices> {
        ensure!(now > self.elapsed, "clock must advance");
        let mut notices = Notices::new();
        let limits = &self.profile.session;
        for (id, task) in &mut self.graph.tasks {
            if task.state != RunState::Active {
                continue;
            }
            let s = self.sessions.get_mut(id).context("missing session")?;
            let start = s.session_start;
            let mut cutoff = (
                self.profile.milestone.max_wall_time,
                Reason::MilestoneDeadline,
            );
            let mut session_end = start.saturating_add(limits.hard_deadline);
            // Section 6.3 distinguishes active time from time waiting on the
            // model or tool. Both remain subject to the wall-clock cutoff.
            if online && s.operation.is_none() {
                session_end = session_end.min(
                    self.elapsed
                        .saturating_add(limits.max_active_time - s.active_seconds),
                );
            }
            let deadlines = [
                (
                    s.task_start
                        .context("missing task start")?
                        .saturating_add(self.profile.task.max_wall_time),
                    Reason::TaskDeadline,
                ),
                (session_end, Reason::SessionDeadline),
                (
                    s.operation.as_ref().map_or(u64::MAX, |op| op.deadline),
                    Reason::OperationTimeout,
                ),
            ];
            for candidate in deadlines {
                if candidate.0 < cutoff.0 {
                    cutoff = candidate;
                }
            }
            if online && s.operation.is_none() {
                s.active_seconds += now.min(cutoff.0) - self.elapsed;
            }
            let notice = if now >= cutoff.0 {
                // Only legacy virtual operations have no external usage to reconcile.
                if s.operation.as_ref().is_some_and(|op| op.managed.is_none()) {
                    s.operation = None;
                }
                task.state = RunState::Paused;
                s.reason = Some(cutoff.1);
                Notice::Stopped(cutoff.1)
            } else if self.elapsed - start < limits.checkpoint_deadline
                && now - start >= limits.checkpoint_deadline
            {
                Notice::Checkpoint
            } else if self.elapsed - start < limits.soft_deadline
                && now - start >= limits.soft_deadline
            {
                Notice::SoftDeadline
            } else if s.operation.as_ref().is_some_and(|op| op.managed.is_some()) && {
                let t = &self.profile.task;
                let missed = s
                    .heartbeat
                    .saturating_add(t.heartbeat_interval * t.missed_heartbeats_before_probe);
                let silent = s.last_activity.saturating_add(t.inactivity_probe_after);
                [missed, silent]
                    .iter()
                    .any(|at| self.elapsed < *at && *at <= now)
            } {
                // Recheck the runner without treating silence as a failed command.
                Notice::Probe
            } else {
                continue;
            };
            s.stamp.version += 1;
            notices.insert(id.clone(), notice);
        }
        self.elapsed = now;
        Ok(notices)
    }
}

/// A scripted happy path. Each fake operation costs one token and is only
/// invoked by the caller that committed its intent.
#[derive(Default)]
pub struct TestBackend {
    pub calls: u64,
}

impl TestBackend {
    pub async fn run(&mut self, c: &Controller, id: &str) -> Result<()> {
        loop {
            let state = c.snapshot().await?;
            let task = state.graph.tasks.get(id).context("unknown task")?;
            let stamp = state.sessions[id].stamp;
            if task.state == RunState::Finished {
                return Ok(());
            }
            if task.state == RunState::Queued {
                c.submit(id, stamp, Action::Start).await?;
                continue;
            }
            let intent = c
                .submit(
                    id,
                    stamp,
                    Action::Intent {
                        kind: Kind::Tool,
                        tokens: 1,
                    },
                )
                .await?;
            ensure!(!intent.duplicate, "intent already dispatched");
            self.calls += 1;
            let step = if task.phase == Phase::Integrating {
                Step::Merge
            } else {
                Step::Pass
            };
            c.submit(
                id,
                Stamp {
                    version: stamp.version + 1,
                    ..stamp
                },
                Action::Complete { used: 1, step },
            )
            .await?;
        }
    }
}
