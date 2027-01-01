//! Deterministic scheduling and phase changes for the simulated milestone.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSpec {
    pub id: String,
    pub depends_on: Vec<String>,
    /// Literal repository-relative files or directories, not glob patterns.
    pub write_paths: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub spec: TaskSpec,
    pub phase: Phase,
    pub state: RunState,
    pub base: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Graph {
    pub tasks: BTreeMap<String, Task>,
    pub head: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Pending,
    Ready,
    Provisioning,
    TestDesign,
    Implementing,
    Reviewing,
    Rework,
    Verifying,
    Accepted,
    Integrating,
    Merged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunState {
    Queued,
    Active,
    Recovering,
    Paused,
    Blocked,
    Finished,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    Pass,
    Rework,
    Merge,
}

impl Graph {
    pub fn new(specs: Vec<TaskSpec>, head: String) -> Result<Self> {
        ensure!(!head.trim().is_empty(), "missing initial revision");
        let mut tasks = BTreeMap::new();
        for spec in specs {
            ensure!(!spec.id.trim().is_empty(), "empty task ID");
            ensure!(!tasks.contains_key(&spec.id), "duplicate task {}", spec.id);
            for path in &spec.write_paths {
                ensure!(
                    !path.contains(['\\', ':', '\0'])
                        && path.split('/').all(|c| !matches!(c, "" | "." | "..")),
                    "invalid write path for task {}",
                    spec.id
                );
            }
            let phase = if spec.depends_on.is_empty() {
                Phase::Ready
            } else {
                Phase::Pending
            };
            tasks.insert(
                spec.id.clone(),
                Task {
                    spec,
                    phase,
                    state: RunState::Queued,
                    base: head.clone(),
                },
            );
        }
        validate_dag(&tasks)?;
        Ok(Self { tasks, head })
    }

    pub fn start(&mut self, id: &str, slots: u64) -> Result<()> {
        self.start_with_pending(id, slots, &[])
    }

    pub(crate) fn start_with_pending(
        &mut self,
        id: &str,
        slots: u64,
        pending: &[String],
    ) -> Result<()> {
        let task = self.tasks.get(id).context("unknown task")?;
        match (task.phase, task.state) {
            (Phase::Ready, RunState::Queued) => {}
            (Phase::Pending | Phase::Ready | Phase::Merged, _) => bail!("task cannot start"),
            (_, RunState::Paused | RunState::Recovering) => {}
            _ => bail!("task cannot resume"),
        }
        let mut available = slots;
        for other in self
            .tasks
            .values()
            .filter(|t| t.state == RunState::Active || pending.contains(&t.spec.id))
        {
            available = available.saturating_sub(1);
            ensure!(
                !overlap(&task.spec.write_paths, &other.spec.write_paths),
                "write conflict with {}",
                other.spec.id
            );
        }
        ensure!(available > 0, "no free slot");
        let task = self.tasks.get_mut(id).context("unknown task")?;
        if task.phase == Phase::Ready {
            // A queued task can wait through several unrelated integrations.
            task.base.clone_from(&self.head);
            task.phase = Phase::Provisioning;
        }
        task.state = RunState::Active;
        Ok(())
    }

    pub fn advance(&mut self, id: &str, step: Step) -> Result<()> {
        self.advance_to_revision(id, step, None)
    }

    pub(crate) fn advance_to_revision(
        &mut self,
        id: &str,
        step: Step,
        revision: Option<&str>,
    ) -> Result<()> {
        let task = self.tasks.get_mut(id).context("unknown task")?;
        ensure!(task.state == RunState::Active, "task is not active");
        task.phase = Self::next_phase(task.phase, &step)?;
        if task.phase == Phase::Merged {
            if let Some(revision) = revision {
                self.head = revision.into();
            } else {
                // Use the writer's current base, including concurrent integrations.
                self.head.push('+');
                self.head.push_str(id);
            }
            task.state = RunState::Finished;
            self.release_dependents();
        }
        Ok(())
    }

    pub(crate) fn next_phase(phase: Phase, step: &Step) -> Result<Phase> {
        Ok(match (phase, step) {
            (Phase::Provisioning, Step::Pass) => Phase::TestDesign,
            (Phase::TestDesign | Phase::Rework, Step::Pass) => Phase::Implementing,
            (Phase::Implementing, Step::Pass) => Phase::Reviewing,
            (Phase::Reviewing | Phase::Verifying, Step::Rework) => Phase::Rework,
            (Phase::Reviewing, Step::Pass) => Phase::Verifying,
            (Phase::Verifying, Step::Pass) => Phase::Accepted,
            (Phase::Accepted, Step::Pass) => Phase::Integrating,
            (Phase::Integrating, Step::Merge) => Phase::Merged,
            _ => bail!("invalid transition from {phase:?}"),
        })
    }

    fn release_dependents(&mut self) {
        let ready = self
            .tasks
            .values()
            .filter(|task| {
                task.phase == Phase::Pending
                    && task.spec.depends_on.iter().all(|id| {
                        self.tasks
                            .get(id)
                            .is_some_and(|parent| parent.phase == Phase::Merged)
                    })
            })
            .map(|task| task.spec.id.clone())
            .collect::<Vec<_>>();
        for id in ready {
            if let Some(task) = self.tasks.get_mut(&id) {
                task.phase = Phase::Ready;
                task.base.clone_from(&self.head);
            }
        }
    }
}

fn overlap(left: &[String], right: &[String]) -> bool {
    left.iter().any(|a| {
        right
            .iter()
            .any(|b| Path::new(a).starts_with(b) || Path::new(b).starts_with(a))
    })
}

// Kahn's algorithm avoids recursive traversal of user-supplied dependency chains.
fn validate_dag(tasks: &BTreeMap<String, Task>) -> Result<()> {
    let mut remaining = BTreeMap::new();
    let mut children = BTreeMap::<&str, Vec<&str>>::new();
    let mut ready = Vec::new();
    for (id, task) in tasks {
        if task.spec.depends_on.is_empty() {
            ready.push(id.as_str());
        }
        remaining.insert(id.as_str(), task.spec.depends_on.len());
        for parent in &task.spec.depends_on {
            ensure!(
                tasks.contains_key(parent),
                "unknown dependency {parent} of {id}"
            );
            children.entry(parent).or_default().push(id);
        }
    }
    while let Some(id) = ready.pop() {
        remaining.remove(id);
        for child in children.remove(id).unwrap_or_default() {
            let count = remaining.get_mut(child).context("invalid graph")?;
            *count -= 1;
            if *count == 0 {
                ready.push(child);
            }
        }
    }
    ensure!(remaining.is_empty(), "dependency cycle");
    Ok(())
}

#[cfg(test)]
#[path = "graph_tests.rs"]
mod tests;
