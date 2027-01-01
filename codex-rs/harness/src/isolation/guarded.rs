//! The trusted controller supplies authenticated bindings. Never deserialize a
//! role, task selector, command, or verifier handle from worker input.
use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use sha2::Digest;
use sha2::Sha256;
use tempfile::TempDir;

use super::Binding;
use super::Environment;
use super::Output;
use super::Pool;
use super::Role;
use crate::Profile;
use crate::Role as Actor;
use crate::environment::Kind;
use crate::ledger::Ledger;
use crate::ledger::Proposal;
use crate::policy::Action;
use crate::policy::Decision;
use crate::policy::Policy;
use crate::policy::Reason;
use crate::policy::Request;

pub(super) fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

impl Binding {
    fn request(&self, action: Action) -> Request {
        let role = match self.role {
            Role::Implementer => Actor::Implementer,
            Role::Reviewer => Actor::Reviewer,
            Role::Verifier => Actor::Main,
        };
        Request::new(&self.task, role, action)
    }
}

struct Run {
    owner: Binding,
    verifier: Binding,
    cursor: Option<u64>,
    watchdog: tokio::task::JoinHandle<()>,
    interrupt: Option<tokio::sync::oneshot::Sender<()>>,
}

/// One approved milestone. Run lifecycle methods to completion. The controller
/// keeps the ledger exclusive until all active environments are retired.
pub struct Runtime {
    ledger: Ledger,
    pools: BTreeMap<String, Pool>,
    _inputs: BTreeMap<String, TempDir>,
    proposals: BTreeMap<(String, String), Vec<u8>>,
    tools: BTreeMap<String, String>,
    capacity: u64,
    deadline: u64,
    running: Option<Run>,
    stopped: bool,
    failed_starts: BTreeMap<String, Binding>,
}

impl Runtime {
    pub fn new(
        ledger: Ledger,
        profile: Profile,
        repo: &Path,
        root: &Path,
        images: BTreeMap<Kind, String>,
        inputs: BTreeMap<String, PathBuf>,
    ) -> Result<Self> {
        let policy = ledger.policy().context("missing approval")?;
        let outer = ledger.restrictions();
        let deadline = policy.expiry(outer);
        ensure!(
            !ledger.is_revoked() && now()? < deadline && profile.milestone.id == policy.milestone,
            "invalid milestone approval"
        );
        let mut pools = BTreeMap::new();
        let mut suites = BTreeMap::new();
        let mut capacity = profile.milestone.max_concurrent_tasks;
        for (id, task) in &policy.tasks {
            policy.validate_task_scope(outer, id)?;
            let limits = policy.limits(outer, id)?;
            let pin = &task.pin;
            ensure!(
                images.get(&pin.kind) == Some(&pin.image),
                "BLOCKED: untrusted profile"
            );
            let checks = inputs.get(id).context("BLOCKED: missing check inputs")?;
            let mut pool = Pool::new(repo, root, checks, &profile, &pin.image)?;
            ensure!(pool.base == pin.base, "BLOCKED: wrong base revision");
            pool.rust = pin.kind == Kind::Rust;
            pool.expiry = Some(deadline);
            pool.read_roots = Some(task.read.clone());
            let c = &mut pool.limits;
            c.cpu_cores = c.cpu_cores.min(limits.cpu_cores);
            c.memory_mib = c.memory_mib.min(limits.memory_mib);
            c.pids_limit = c.pids_limit.min(limits.pids_limit);
            c.disk_mib = c.disk_mib.min(limits.disk_mib);
            super::docker::validate(&pin.image, c)?;
            capacity = capacity
                .min(pool.capacity)
                .min(limits.max_active_containers.saturating_sub(1));
            ensure!(capacity > 0, "BLOCKED: no verification slot");
            let suite = pin
                .snapshot(checks, root)
                .context("BLOCKED: invalid checks or dependencies")?;
            let shared = suites.entry(pin.checks_digest.clone()).or_insert(suite);
            pool.checks = shared.path().to_owned();
            pools.insert(id.clone(), pool);
        }
        Ok(Self {
            ledger,
            pools,
            _inputs: suites,
            proposals: BTreeMap::new(),
            tools: BTreeMap::new(),
            capacity,
            deadline,
            running: None,
            stopped: false,
            failed_starts: BTreeMap::new(),
        })
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    pub async fn propose(&mut self, policy: Policy) -> Result<Proposal> {
        self.live()?;
        self.ledger.propose(policy, now()?).await
    }

    /// The controller can resolve action, time and spend changes in place.
    /// New mounts or container limits require fresh verified environments.
    pub async fn resolve(&mut self, hash: &str, approve: bool) -> Result<()> {
        self.live()?;
        let timestamp = now()?;
        if approve
            && let Some(proposal) = self
                .ledger
                .pending(timestamp)
                .into_iter()
                .find(|p| p.hash == hash)
        {
            let previous = self.ledger.policy().context("missing approval")?;
            let next = &proposal.policy;
            ensure!(
                self.running.is_none(),
                "finish current test before updating approval"
            );
            for (id, task) in &next.tasks {
                let prior = &previous.tasks[id];
                let old = previous.limits(self.ledger.restrictions(), id)?;
                let new = next.limits(self.ledger.restrictions(), id)?;
                ensure!(
                    prior.read == task.read
                        && prior.write == task.write
                        && prior.pin == task.pin
                        && old
                            == crate::policy::Limits {
                                operations: old.operations,
                                tokens: old.tokens,
                                ..new
                            },
                    "capture and reopen with new inputs before applying this change"
                );
            }
        }
        self.ledger.resolve(hash, approve, timestamp).await?;
        self.deadline = self
            .ledger
            .policy()
            .context("missing approval")?
            .expiry(self.ledger.restrictions());
        for pool in self.pools.values_mut() {
            pool.expiry = Some(self.deadline);
        }
        Ok(())
    }

    pub fn tool_versions(&self, task: &str) -> Option<&str> {
        self.tools.get(task).map(String::as_str)
    }

    fn pool(&mut self, task: &str) -> Result<&mut Pool> {
        self.pools.get_mut(task).context("unknown task")
    }

    fn active(&self) -> usize {
        self.pools.values().map(|p| p.tasks.len()).sum()
    }

    fn live(&self) -> Result<()> {
        ensure!(
            !self.stopped && now()? < self.deadline,
            "approval revoked or expired"
        );
        Ok(())
    }

    async fn allow(&mut self, request: Request, binding: Option<&Binding>) -> Result<()> {
        let stale = binding.is_some_and(|b| self.pool(&b.task).and_then(|p| p.session(b)).is_err());
        let decision = if self.stopped {
            self.ledger.deny(&request, Reason::Revoked, now()?).await?
        } else if stale {
            self.ledger.deny(&request, Reason::Stale, now()?).await?
        } else {
            self.ledger.authorize(&request, now()?).await?
        };
        if decision != Decision::Allow {
            return Err(anyhow::anyhow!(decision));
        }
        self.live()
    }

    async fn manage(&mut self, task: &str) -> Result<()> {
        self.allow(Request::new(task, Actor::Main, Action::Manage), None)
            .await
    }

    pub async fn start(&mut self, task: &str, attempt: u64) -> Result<Binding> {
        self.manage(task).await?;
        ensure!((self.active() as u64) < self.capacity, "worker pool full");
        let approved = &self.ledger.policy().context("missing approval")?.tasks[task];
        let paths = approved.write.clone();
        let kind = approved.pin.kind;
        let pool = self.pool(task)?;
        let binding = pool.start(task, attempt, &paths).await?;
        let env = pool.tasks[task].worker.as_ref().context("missing writer")?;
        let probe = env.container.tools(kind).await.and_then(|versions| {
            self.live()?;
            Ok(versions)
        });
        match probe {
            Ok(versions) => {
                self.tools.insert(task.to_owned(), versions);
                Ok(binding)
            }
            Err(error) => {
                // No handle has escaped. This writer has no edits to preserve.
                let pool = self.pool(task)?;
                let t = pool.tasks.get_mut(task).context("missing task")?;
                t.worker.as_mut().context("missing writer")?.revoke().await;
                self.failed_starts.insert(task.into(), binding);
                self.cleanup(task).await?;
                Err(error)
            }
        }
    }

    pub async fn read_file(&mut self, b: &Binding, path: &str) -> Result<Vec<u8>> {
        self.allow(b.request(Action::Read).path(path), Some(b))
            .await?;
        self.pool(&b.task)?.session(b)?.read_file(path).await
    }

    /// Only the approved entry point is exposed. Never accept a host path.
    pub async fn read_tests(&mut self, b: &Binding) -> Result<Vec<u8>> {
        self.allow(b.request(Action::ReadTests), Some(b)).await?;
        Ok(std::fs::read(self.pool(&b.task)?.checks.join("run"))?)
    }

    pub async fn write_file(&mut self, b: &Binding, path: &str, data: &[u8]) -> Result<()> {
        self.allow(b.request(Action::Write).path(path), Some(b))
            .await?;
        self.pool(&b.task)?.session(b)?.write_file(path, data).await
    }

    /// No arbitrary shell, network or out-of-band tool dispatch is available.
    pub async fn unsupported(&mut self, b: &Binding, action: Action) -> Result<()> {
        let decision = self
            .ledger
            .deny(&b.request(action), Reason::Forbidden, now()?)
            .await?;
        Err(anyhow::anyhow!(decision))
    }

    pub async fn propose_test(&mut self, b: &Binding, bytes: &[u8]) -> Result<String> {
        self.allow(b.request(Action::ProposeTests), Some(b)).await?;
        ensure!((1..=65536).contains(&bytes.len()), "invalid proposal size");
        let hash = format!("{:x}", Sha256::digest(bytes));
        self.proposals
            .entry((b.task.clone(), hash.clone()))
            .or_insert_with(|| bytes.to_vec());
        Ok(hash)
    }

    /// A controller may include the returned proposal in a new suite. Only
    /// separate approval of its new digest permits running that version.
    pub async fn review_proposal(&mut self, task: &str, id: &str) -> Result<Vec<u8>> {
        self.allow(Request::new(task, Actor::Main, Action::ApproveTests), None)
            .await?;
        self.proposals
            .get(&(task.into(), id.into()))
            .cloned()
            .context("unknown proposal")
    }

    // Recovery operations never run project code. They remain available even
    // when the approval has expired or a previous capture needs a retry.
    pub async fn capture(&mut self, writer: &Binding) -> Result<String> {
        ensure!(
            self.running.as_ref().is_none_or(|r| r.owner != *writer),
            "test in progress"
        );
        self.pool(&writer.task)?.capture(writer).await
    }

    pub async fn discard_failed(&mut self, writer: &Binding) -> Result<()> {
        self.pool(&writer.task)?.discard_failed(writer).await
    }

    pub fn revision(&self, task: &str) -> Result<&str> {
        self.pools.get(task).context("unknown task")?.revision(task)
    }

    pub async fn review(&mut self, task: &str) -> Result<Binding> {
        self.manage(task).await?;
        self.pool(task)?.review(task).await
    }

    fn free_slot(&self) -> Result<()> {
        ensure!(
            self.pools.values().all(|p| p.verifier.is_none()),
            "verification slot busy"
        );
        Ok(())
    }

    pub async fn verify(&mut self, task: &str) -> Result<Binding> {
        self.manage(task).await?;
        self.free_slot()?;
        self.pool(task)?.verify(task).await
    }

    async fn prepare(&mut self, b: &Binding) -> Result<Binding> {
        if b.role == Role::Verifier {
            return Ok(b.clone());
        }
        self.free_slot()?;
        let pool = self.pool(&b.task)?;
        if b.role == Role::Reviewer {
            return pool.verify(&b.task).await;
        }
        let task = &pool.tasks[&b.task];
        let container = &task.worker.as_ref().context("missing writer")?.container;
        let dir = tempfile::tempdir_in(&pool.root)?;
        let tar = dir.path().join("workspace.tar");
        container.freeze().await?;
        let export = container.export(&tar).await;
        container.thaw().await?;
        export?;
        let source = task.tree.preview(&tar)?;
        let env = Environment::launch(pool, &b.task, b.attempt, Role::Verifier, source).await?;
        let binding = env.binding.clone();
        pool.verifier = Some(env);
        Ok(binding)
    }

    pub async fn begin_tests(&mut self, b: &Binding) -> Result<()> {
        self.allow(b.request(Action::RunTests), Some(b)).await?;
        ensure!(self.running.is_none(), "test already running");
        let verifier = self.prepare(b).await?;
        let container = self
            .pool(&b.task)?
            .verifier
            .as_ref()
            .context("missing verifier")?
            .container
            .clone();
        let deadline = self.deadline;
        let (interrupt, mut signal) = tokio::sync::oneshot::channel();
        let watchdog = tokio::spawn(async move {
            // Dropping the controller or revoking the approval wakes the
            // watchdog independently of SQLite, RPC and subsequent polls.
            while let Ok(t) = SystemTime::now().duration_since(UNIX_EPOCH) {
                let Some(remaining) = Duration::from_secs(deadline).checked_sub(t) else {
                    break;
                };
                tokio::select! {
                    _=&mut signal=>break,
                    _=tokio::time::sleep(remaining.min(Duration::from_secs(1)))=>{}
                }
            }
            while container.interrupt_verifier().await.is_err() {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        });
        self.running = Some(Run {
            owner: b.clone(),
            verifier: verifier.clone(),
            cursor: None,
            watchdog,
            interrupt: Some(interrupt),
        });
        let result = async {
            self.live()?;
            self.pool(&b.task)?
                .session(&verifier)?
                .start("check", &["/bin/sh".into(), "/checks/run".into()])
                .await
        }
        .await;
        if result.is_err() {
            self.stop_tests().await?;
        }
        result
    }

    pub async fn poll_tests(&mut self, b: &Binding) -> Result<Output> {
        let run = self.running.as_ref().context("no tests running")?;
        ensure!(run.owner == *b, "wrong test owner");
        let verifier = run.verifier.clone();
        let cursor = run.cursor;
        let result = async {
            self.live()?;
            let output = self
                .pool(&b.task)?
                .session(&verifier)?
                .read("check", cursor)
                .await?;
            self.live()?;
            Ok::<_, anyhow::Error>(output)
        }
        .await;
        match &result {
            Ok(page) if !page.exited => {
                self.running.as_mut().context("missing run")?.cursor = page.next_seq
            }
            _ => self.stop_tests().await?,
        }
        result
    }

    fn interrupt(&mut self) {
        if let Some(signal) = self.running.as_mut().and_then(|run| run.interrupt.take()) {
            let _ = signal.send(());
        }
    }

    async fn stop_tests(&mut self) -> Result<()> {
        self.interrupt();
        if let Some(run) = &self.running {
            let verifier = run.verifier.clone();
            self.pool(&verifier.task)?
                .finish_verification(&verifier)
                .await?;
            if let Some(run) = self.running.take() {
                run.watchdog.abort();
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn watchdog_finished(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|run| run.watchdog.is_finished())
    }

    #[cfg(test)]
    pub(super) fn running_id(&self, id: &str) -> Result<String> {
        let run = self.running.as_ref().context("no tests running")?;
        ensure!(run.owner.task == id);
        Ok(run.verifier.environment.clone())
    }

    /// Stop dispatch immediately, even if persistence or Docker fails. Keep
    /// attempting independent saves and leave failed ones available for retry.
    pub async fn revoke(&mut self) -> Result<()> {
        self.stopped = true;
        self.interrupt();
        let mut result = match now() {
            Ok(t) => self.ledger.revoke(t).await,
            Err(error) => Err(error),
        };
        let stop = self.stop_tests().await;
        result = result.and(stop);
        for (id, pool) in &mut self.pools {
            if let Some(binding) = self.failed_starts.get(id) {
                let cleanup = pool.discard_failed(binding).await;
                if cleanup.is_ok() {
                    self.failed_starts.remove(id);
                }
                result = result.and(cleanup);
                continue;
            }
            let writer = pool
                .tasks
                .values()
                .find_map(|task| task.worker.as_ref())
                .filter(|env| env.binding.role == Role::Implementer)
                .map(|env| env.binding.clone());
            if let Some(writer) = writer {
                result = result.and(pool.capture(&writer).await.map(|_| ()));
            }
        }
        result
    }

    pub async fn cleanup(&mut self, task: &str) -> Result<()> {
        if let Some(failed) = self.failed_starts.get(task).cloned() {
            self.pool(task)?.discard_failed(&failed).await?;
            self.failed_starts.remove(task);
            return Ok(());
        }
        if self
            .running
            .as_ref()
            .is_some_and(|run| run.owner.task == task)
        {
            self.stop_tests().await?
        }
        self.pool(task)?.cleanup(task).await
    }

    pub async fn close(&mut self) -> Result<()> {
        ensure!(
            self.active() == 0,
            "capture and clean up tasks before closing"
        );
        self.stopped = true;
        self.ledger.shutdown().await
    }
}
