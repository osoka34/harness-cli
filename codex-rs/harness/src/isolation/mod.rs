//! Controller-owned, disposable Docker fixtures. No CLI, model, or local fallback.
//! Only the trusted controller holds a [Runtime]. Workers receive opaque bindings.
//! Run lifecycle calls to completion and explicitly capture before cleanup.
mod docker;
mod guarded;
pub use guarded::Runtime;

#[cfg(test)]
mod guarded_tests;
#[cfg(test)]
mod profile_tests;
mod rpc;
mod tree;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;

use self::docker::Container;
pub use self::rpc::Output;
use self::rpc::Rpc;
use self::tree::Tree;
use crate::Archive;
use crate::Profile;
use crate::archive::identifier;
use crate::profile::Backend;
use crate::profile::Container as Limits;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Implementer,
    Reviewer,
    Verifier,
}

/// Opaque handle issued only after a successful executor handshake.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Binding {
    task: String,
    attempt: u64,
    role: Role,
    session: String,
    environment: String,
}

struct Environment {
    binding: Binding,
    container: Container,
    rpc: Rpc,
    revoked: bool,
    _source: tempfile::TempDir,
}

impl Environment {
    async fn launch(
        pool: &Pool,
        task: &str,
        attempt: u64,
        role: Role,
        source: tempfile::TempDir,
    ) -> Result<Self> {
        let container = Container::launch(
            &pool.image,
            &pool.limits,
            source.path(),
            &pool.checks,
            role != Role::Implementer,
            pool.rust && role == Role::Verifier,
            pool.expiry.filter(|_| role == Role::Verifier),
        )
        .await?;
        let rpc = match Rpc::connect(container.command()).await {
            Ok(rpc) => rpc,
            Err(error) => {
                container.remove().await?;
                return Err(error.context("BLOCKED: executor handshake failed"));
            }
        };
        let binding = Binding {
            task: task.into(),
            attempt,
            role,
            session: rpc.session.clone(),
            environment: container.id().into(),
        };
        Ok(Self {
            binding,
            container,
            rpc,
            revoked: false,
            _source: source,
        })
    }

    async fn revoke(&mut self) {
        self.revoked = true;
        self.rpc.disconnect().await;
    }
}

struct Task {
    tree: Tree,
    attempt: u64,
    worker: Option<Environment>,
    revision: Option<String>,
    pending_discard: Option<Binding>,
}

/// A single trusted controller owns one milestone, one pinned image and one base.
struct Pool {
    expiry: Option<u64>,
    rust: bool,
    read_roots: Option<Vec<String>>,
    repo: PathBuf,
    root: PathBuf,
    checks: PathBuf,
    image: String,
    base: String,
    milestone: String,
    capacity: u64,
    limits: Limits,
    tasks: BTreeMap<String, Task>,
    verifier: Option<Environment>,
}

impl Pool {
    /// Supply separate, trusted fixture directories. The checks must stay immutable
    /// throughout the run. Never supply a real developer checkout or home directory.
    pub fn new(
        repo: &Path,
        root: &Path,
        checks: &Path,
        profile: &Profile,
        image: &str,
    ) -> Result<Self> {
        profile.validate().context("BLOCKED: invalid profile")?;
        let m = &profile.milestone;
        let e = &profile.execution;
        ensure!(
            e.backend == Backend::CentralExecServer,
            "BLOCKED: unsupported backend"
        );
        ensure!(
            identifier(&m.id) && m.max_active_containers >= 2,
            "BLOCKED: invalid milestone or missing verification slot"
        );
        docker::validate(image, &e.container).context("BLOCKED: unsupported Docker policy")?;
        let repo = repo.canonicalize()?;
        let root = root.canonicalize()?;
        let checks = checks.canonicalize()?;
        for (a, b) in [(&repo, &root), (&repo, &checks), (&root, &checks)] {
            ensure!(
                a.is_dir() && b.is_dir() && !a.starts_with(b) && !b.starts_with(a),
                "overlapping or invalid fixture roots"
            );
        }
        let base = Archive::new(repo.clone(), root.clone())?.head()?;
        Ok(Self {
            expiry: None,
            rust: false,
            read_roots: None,
            repo,
            root,
            checks,
            base,
            image: image.into(),
            milestone: m.id.clone(),
            capacity: m.max_concurrent_tasks.min(m.max_active_containers - 1),
            limits: e.container.clone(),
            tasks: BTreeMap::new(),
            verifier: None,
        })
    }

    pub async fn start(&mut self, task: &str, attempt: u64, paths: &[String]) -> Result<Binding> {
        ensure!(
            !self.tasks.contains_key(task)
                && attempt > 0
                && (self.read_roots.is_some() || !paths.is_empty()),
            "invalid or active task"
        );
        ensure!(
            (self.tasks.len() as u64) < self.capacity,
            "worker pool full"
        );
        let mut tree = Tree::create(
            &self.repo,
            &self.root,
            &self.milestone,
            task,
            attempt,
            &self.base,
            paths,
        )?;
        tree.read_roots.clone_from(&self.read_roots);
        let result = async {
            let source = tree.export(&self.base)?;
            Environment::launch(self, task, attempt, Role::Implementer, source).await
        }
        .await;
        let worker = match result {
            Ok(env) => env,
            Err(error) => {
                tree.cleanup()?;
                return Err(error);
            }
        };
        let binding = worker.binding.clone();
        self.tasks.insert(
            task.into(),
            Task {
                tree,
                attempt,
                worker: Some(worker),
                revision: None,
                pending_discard: None,
            },
        );
        Ok(binding)
    }

    pub fn session(&mut self, binding: &Binding) -> Result<Session<'_>> {
        let env = match binding.role {
            Role::Verifier => self.verifier.as_mut(),
            _ => self
                .tasks
                .get_mut(&binding.task)
                .and_then(|task| task.worker.as_mut()),
        }
        .context("missing binding")?;
        ensure!(!env.revoked && env.binding == *binding, "stale binding");
        Ok(Session {
            rpc: &mut env.rpc,
            role: binding.role,
        })
    }

    /// Revoke the writer even on failure. Keep the frozen container until the
    /// validated commit is durable. A disconnected writer can still be saved.
    pub async fn capture(&mut self, writer: &Binding) -> Result<String> {
        let task = self.tasks.get_mut(&writer.task).context("missing task")?;
        let env = task.worker.as_mut().context("missing writer")?;
        ensure!(
            writer.role == Role::Implementer && env.binding == *writer,
            "invalid writer binding"
        );
        env.revoke().await;
        if task.revision.is_none() {
            env.container.freeze().await?;
            let dir = tempfile::tempdir_in(&self.root)?;
            let tar = dir.path().join("workspace.tar");
            env.container.export(&tar).await?;
            task.revision = Some(task.tree.import(&tar)?);
        }
        env.container.remove().await?;
        task.worker = None;
        self.revision(&writer.task).map(str::to_owned)
    }

    /// Explicit, irreversible controller decision after rejected capture.
    /// Never discard an active writer or another attempt's work.
    pub async fn discard_failed(&mut self, writer: &Binding) -> Result<()> {
        let task = self.tasks.get_mut(&writer.task).context("missing task")?;
        if let Some(pending) = &task.pending_discard {
            ensure!(pending == writer, "wrong discard binding");
        } else {
            let env = task.worker.as_ref().context("missing writer")?;
            ensure!(
                writer.role == Role::Implementer
                    && env.binding == *writer
                    && env.revoked
                    && task.revision.is_none(),
                "not a failed writer"
            );
            task.tree.verify()?;
            env.container.remove().await?;
            task.pending_discard = Some(writer.clone());
            task.worker = None;
        }
        task.tree.cleanup()?;
        self.tasks.remove(&writer.task);
        Ok(())
    }

    pub fn revision(&self, task: &str) -> Result<&str> {
        self.tasks
            .get(task)
            .and_then(|t| t.revision.as_deref())
            .context("no recorded revision")
    }

    async fn readonly(&self, id: &str, role: Role) -> Result<Environment> {
        let task = self.tasks.get(id).context("missing task")?;
        if let Some(worker) = &task.worker {
            ensure!(
                role == Role::Verifier && worker.binding.role == Role::Reviewer,
                "worker still active"
            );
        }
        let source = task.tree.export(self.revision(id)?)?;
        Environment::launch(self, id, task.attempt, role, source).await
    }

    pub async fn review(&mut self, task: &str) -> Result<Binding> {
        let reviewer = self.readonly(task, Role::Reviewer).await?;
        let binding = reviewer.binding.clone();
        self.tasks.get_mut(task).context("missing task")?.worker = Some(reviewer);
        Ok(binding)
    }

    pub async fn verify(&mut self, task: &str) -> Result<Binding> {
        ensure!(self.verifier.is_none(), "verification slot busy");
        let verifier = self.readonly(task, Role::Verifier).await?;
        let binding = verifier.binding.clone();
        self.verifier = Some(verifier);
        Ok(binding)
    }

    pub async fn finish_verification(&mut self, binding: &Binding) -> Result<()> {
        let verifier = self.verifier.as_mut().context("missing verifier")?;
        ensure!(verifier.binding == *binding, "invalid verifier binding");
        verifier.revoke().await;
        verifier.container.remove().await?;
        self.verifier = None;
        Ok(())
    }

    /// Called by the controller after recording results. Retain the candidate ref.
    pub async fn cleanup(&mut self, id: &str) -> Result<()> {
        self.revision(id)?;
        if let Some(verifier) = &self.verifier
            && verifier.binding.task == id
        {
            self.finish_verification(&verifier.binding.clone()).await?;
        }
        let task = self.tasks.get_mut(id).context("missing task")?;
        if let Some(worker) = &mut task.worker {
            worker.revoke().await;
            worker.container.remove().await?;
            task.worker = None;
        }
        task.tree.cleanup()?;
        self.tasks.remove(id);
        Ok(())
    }
}

/// The borrow prevents a role transition while this session is in use.
/// This is the entire worker surface. There is no raw RPC or environment selector.
struct Session<'a> {
    rpc: &'a mut Rpc,
    role: Role,
}

impl Session<'_> {
    pub async fn start(&mut self, process: &str, argv: &[String]) -> Result<()> {
        self.rpc.start(process, argv).await
    }

    #[cfg(test)]
    pub async fn write_stdin(&mut self, process: &str, chunk: &[u8]) -> Result<()> {
        self.rpc.write_stdin(process, chunk).await
    }

    pub async fn read(&mut self, process: &str, after: Option<u64>) -> Result<Output> {
        self.rpc.read(process, after).await
    }

    #[cfg(test)]
    pub async fn terminate(&mut self, process: &str) -> Result<()> {
        self.rpc.terminate(process).await
    }

    pub async fn read_file(&mut self, path: &str) -> Result<Vec<u8>> {
        self.rpc.read_file(path).await
    }

    pub async fn write_file(&mut self, path: &str, data: &[u8]) -> Result<()> {
        ensure!(self.role == Role::Implementer, "read-only session");
        self.rpc.write_file(path, data).await
    }
}
