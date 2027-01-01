//! Exclusive owner of a recoverable simulation. Holding the only controller
//! handle keeps the journal boundary fixed throughout a checkpoint. Only this
//! simulator may issue commands to its mock runner or write its disposable tree.
use std::path::Path;

use anyhow::{Context, Result, ensure};
use codex_state::SqliteConfig;

use crate::{
    Action, Archive, Checkpoint, Contract, Controller, Effect, Event, Fault, Kind, MockRunner,
    Notice, Phase, Profile, Receipt, Request, Resolution, Response, Restored, RunState, Semantic,
    Snapshot, Step, TaskSpec, Trigger, checkpoint, failure, operations,
};

pub struct RecoveryConfig {
    pub database: SqliteConfig,
    pub profile: Profile,
    pub contract: Contract,
    pub tasks: Vec<TaskSpec>,
    pub base: String,
    pub start_utc: i64,
    pub archive: Archive,
    /// Current upper bound supplied by the test policy, never by a checkpoint.
    pub expires_utc: i64,
}

pub struct Recovery<'a> {
    controller: Controller,
    runner: &'a mut MockRunner,
    archive: Archive,
    expires_at: u64,
}

impl<'a> Recovery<'a> {
    /// The caller supplies controlled absolute time at startup. No scheduling
    /// handle escapes until all live operations have been inspected.
    pub async fn open(
        cfg: RecoveryConfig,
        now_utc: i64,
        runner: &'a mut MockRunner,
    ) -> Result<Self> {
        for name in
            std::iter::once(&cfg.profile.milestone.id).chain(cfg.tasks.iter().map(|t| &t.id))
        {
            ensure!(
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
                "invalid checkpoint namespace"
            );
        }
        ensure!(
            cfg.tasks.iter().all(|t| t.id != "main"),
            "reserved Main Agent ID"
        );
        let now = u64::try_from(
            now_utc
                .checked_sub(cfg.start_utc)
                .context("clock overflow")?,
        )?;
        let controller = Controller::open_inner(
            cfg.database,
            cfg.profile,
            cfg.contract,
            cfg.tasks,
            cfg.base,
            cfg.start_utc,
            Some(cfg.expires_utc),
        )
        .await?;
        let expiry: i64 = sqlx::query_scalar("SELECT expires_utc FROM recovery_runtime")
            .fetch_one(&controller.pool)
            .await?;
        let mut runtime = Self {
            controller,
            runner,
            archive: cfg.archive,
            expires_at: expiry.saturating_sub(cfg.start_utc).max(0) as u64,
        };
        if let Err(err) = runtime.resume(now).await {
            runtime.disconnect().await?;
            return Err(err);
        }
        Ok(runtime)
    }

    async fn resume(&mut self, now: u64) -> Result<()> {
        let s = self.snapshot().await?;
        let owner: String = sqlx::query_scalar("SELECT owner FROM recovery_runtime")
            .fetch_one(&self.controller.pool)
            .await?;
        self.archive.bind(&s.profile.milestone.id, &owner)?;
        ensure!(now >= s.elapsed, "restart clock moved backwards");
        if now > s.elapsed {
            self.controller.dispatch(Request::Restart(now)).await?;
        }
        self.recheck(false).await?;
        // Never overwrite surviving code on startup. The workspace may be
        // missing files or contain local changes since the last capture.
        for owner in std::iter::once("main").chain(s.sessions.keys().map(String::as_str)) {
            if checkpoint::exists(&self.controller, owner).await? {
                self.latest(owner).await?;
            }
        }
        Ok(())
    }

    async fn recheck(&mut self, live_workspace: bool) -> Result<()> {
        let s = self.snapshot().await?;
        for (id, session) in &s.sessions {
            if s.elapsed >= self.expires_at && s.graph.tasks[id].state == RunState::Active {
                self.controller
                    .submit(id, session.stamp, Action::Revoke)
                    .await?;
            }
            if session.operation.is_some() {
                if live_workspace {
                    self.reconcile(id).await?;
                } else {
                    operations::reconcile(&self.controller, self.archive.repo(), self.runner, id)
                        .await?;
                }
            }
        }
        Ok(())
    }

    async fn allowed(&self, id: &str) -> Result<Snapshot> {
        let s = self.snapshot().await?;
        ensure!(s.sessions.contains_key(id), "unknown task");
        ensure!(s.elapsed < self.expires_at, "approval expired");
        ensure!(
            !failure::blocked(&self.history(0).await?, id, s.elapsed),
            "retry deferred or escalated"
        );
        Ok(s)
    }

    pub async fn snapshot(&self) -> Result<Snapshot> {
        self.controller.snapshot().await
    }
    pub async fn history(&self, after: i64) -> Result<Vec<Event>> {
        self.controller.history(after).await
    }
    pub async fn wait_for_event(&self) -> Result<Event> {
        self.controller.wait_for_event().await
    }
    pub async fn acknowledge(&mut self, seq: i64) -> Result<()> {
        self.controller.acknowledge(seq).await
    }

    /// Record liveness and output separately. Neither counts as progress.
    pub async fn heartbeat(&mut self, id: &str) -> Result<Receipt> {
        let s = self.snapshot().await?;
        let session = s.sessions.get(id).context("unknown task")?;
        self.controller
            .submit(id, session.stamp, Action::Heartbeat)
            .await
    }

    pub async fn output(&mut self, id: &str) -> Result<Receipt> {
        let s = self.snapshot().await?;
        let session = s.sessions.get(id).context("unknown task")?;
        self.controller
            .submit(id, session.stamp, Action::Output)
            .await
    }

    pub async fn start(&mut self, id: &str) -> Result<Receipt> {
        let s = self.allowed(id).await?;
        let receipt = self
            .controller
            .submit(id, s.sessions[id].stamp, Action::Start)
            .await?;
        self.capture(id, Trigger::RoleChange).await?;
        self.capture("main", Trigger::RoleChange).await?;
        Ok(receipt)
    }

    /// Commit the reservation and intent, then record the corresponding code
    /// and operation ID. A failed capture leaves an undispatched intent.
    pub async fn prepare(
        &mut self,
        id: &str,
        tokens: u64,
        kind: Kind,
        effect: Effect,
    ) -> Result<Receipt> {
        let s = self.allowed(id).await?;
        let receipt = self
            .controller
            .submit(
                id,
                s.sessions[id].stamp,
                Action::Prepare {
                    tokens,
                    kind,
                    effect,
                },
            )
            .await?;
        self.capture(id, Trigger::BeforeOperation).await?;
        Ok(receipt)
    }

    pub async fn dispatch(&mut self, id: &str) -> Result<String> {
        let s = self.allowed(id).await?;
        let session = &s.sessions[id];
        ensure!(
            s.elapsed - session.session_start < s.profile.session.checkpoint_deadline,
            "handoff required"
        );
        checkpoint::verify_intent(&self.controller, &self.archive, id, &s).await?;
        operations::dispatch(&self.controller, self.archive.repo(), self.runner, id).await
    }

    /// Register the runner's independent observation before handling its reply.
    pub fn finish(&mut self, run_id: &str, used: u64, step: Option<Step>) -> Result<()> {
        self.runner.finish(run_id, used, step)
    }

    pub async fn reconcile(&mut self, id: &str) -> Result<Resolution> {
        self.resolve(id, None).await
    }

    async fn resolve(
        &mut self,
        id: &str,
        incident: Option<(Fault, Response)>,
    ) -> Result<Resolution> {
        let s = self.snapshot().await?;
        let session = s.sessions.get(id).context("unknown task")?;
        if let Some(m) = session
            .operation
            .as_ref()
            .and_then(|op| op.managed.as_ref())
            && (self.runner.may_advance(&m.run_id) || matches!(m.effect, Effect::Integrate { .. }))
            && s.graph.tasks[id].state == RunState::Active
            && m.state != operations::DispatchState::Prepared
        {
            self.capture(id, Trigger::RoleChange).await?;
        }
        let resolution = operations::reconcile_with_incident(
            &self.controller,
            self.archive.repo(),
            self.runner,
            id,
            incident,
        )
        .await?;
        if matches!(
            resolution,
            Resolution::Succeeded | Resolution::Failed | Resolution::Paused
        ) {
            self.capture(id, Trigger::AfterOperation).await?;
        }
        Ok(resolution)
    }

    pub async fn report(&mut self, id: &str, fault: Fault) -> Result<Response> {
        let s = self.allowed(id).await?;
        ensure!(s.graph.tasks[id].state == RunState::Active, "inactive task");
        if fault == Fault::ReviewerLost {
            ensure!(
                matches!(
                    s.graph.tasks[id].phase,
                    Phase::Reviewing | Phase::Verifying | Phase::TestDesign
                ),
                "no pending review"
            );
        }
        let mut response =
            failure::decide(&s.profile, &self.history(0).await?, id, s.elapsed, fault);
        let resolution = self.resolve(id, Some((fault, response))).await?;
        match resolution {
            Resolution::Running => response = Response::WaitForRun,
            Resolution::Succeeded | Resolution::Paused => return Ok(Response::Reconciled),
            Resolution::Pending | Resolution::Idle | Resolution::Failed => {}
        }
        if resolution != Resolution::Failed {
            let expected = self.snapshot().await?.sessions[id].stamp;
            self.controller
                .dispatch(Request::Incident {
                    id: id.into(),
                    expected,
                    fault,
                    response,
                })
                .await?;
        }
        if response == Response::Compact {
            self.before_compaction(id).await?;
        } else if matches!(
            response,
            Response::RestoreWorkspace | Response::ResumeReview | Response::Escalate
        ) {
            self.capture(id, Trigger::Crash).await?;
        }
        Ok(response)
    }

    pub async fn advance_to(&mut self, elapsed: u64) -> Result<()> {
        let prior = self.snapshot().await?;
        ensure!(elapsed > prior.elapsed, "clock must advance");
        let receipt = self.controller.advance_to(elapsed).await?;
        self.recheck(true).await?;
        let current = self.snapshot().await?;
        let events = self.history(receipt.seq - 1).await?;
        let interval = current.profile.session.checkpoint_active_interval;
        for (id, s) in &current.sessions {
            if prior.graph.tasks[id].state != RunState::Active {
                continue;
            }
            if events.iter().any(|e| {
                matches!(
                    e.notices.get(id),
                    Some(Notice::Checkpoint | Notice::Stopped(_))
                )
            }) {
                self.capture(id, Trigger::Deadline).await?;
            } else if s.active_seconds / interval > prior.sessions[id].active_seconds / interval {
                self.capture(id, Trigger::Interval).await?;
            }
        }
        Ok(())
    }

    async fn capture(&mut self, owner: &str, trigger: Trigger) -> Result<Checkpoint> {
        checkpoint::save(&mut self.controller, &self.archive, owner, None, trigger).await
    }

    pub async fn save_checkpoint(&mut self, owner: &str, semantic: Semantic) -> Result<Checkpoint> {
        checkpoint::save(
            &mut self.controller,
            &self.archive,
            owner,
            Some(semantic),
            Trigger::Manual,
        )
        .await
    }

    pub async fn before_compaction(&mut self, owner: &str) -> Result<Checkpoint> {
        self.capture(owner, Trigger::BeforeCompaction).await
    }

    pub async fn latest(&mut self, owner: &str) -> Result<Restored> {
        checkpoint::load(&mut self.controller, &self.archive, owner).await
    }

    pub async fn restore(&mut self, owner: &str, dest: &Path) -> Result<Restored> {
        let snapshot = self.latest(owner).await?;
        self.archive.restore(&snapshot.checkpoint.bundle, dest)?;
        Ok(snapshot)
    }

    pub async fn cleanup(&mut self) -> Result<usize> {
        checkpoint::cleanup(&mut self.controller, &self.archive).await
    }

    /// Lose the current session without creating a normal shutdown checkpoint.
    pub async fn disconnect(self) -> Result<()> {
        self.controller.shutdown().await
    }

    pub async fn shutdown(mut self) -> Result<()> {
        self.recheck(true).await?;
        let s = self.snapshot().await?;
        for (id, session) in &s.sessions {
            if session.task_start.is_some() {
                self.capture(id, Trigger::Shutdown).await?;
            }
        }
        self.capture("main", Trigger::Shutdown).await?;
        self.disconnect().await
    }
}
