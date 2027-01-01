//! Pure authorization decisions. Only the trusted controller supplies policy,
//! outer restrictions, cumulative consumption, time and the authenticated role.
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use serde::Deserialize;
use serde::Serialize;

use crate::Role;
use crate::archive::excluded;
use crate::archive::identifier;
use crate::archive::relative;
use crate::environment::Pin;

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Read,
    Write,
    Plan,
    ProposePlan,
    /// Main requests a controller run. Workers run only approved checks.
    RunTests,
    ReadTests,
    ProposeTests,
    ApproveTests,
    Arbitrate,
    Respond,
    Review,
    /// Request a controller operation. Never grant direct administrative access.
    Manage,
    LocalIntegration,
    Network,
    Push,
    ProtectedMerge,
    Deploy,
    Secrets,
    Production,
    Patch,
    Terminal,
    Mcp,
    Plugin,
    Hook,
    Browser,
    External,
    #[serde(other)]
    Unknown,
}

impl Action {
    fn permitted_role(self, role: Role) -> bool {
        use Action::*;
        use Role::{Implementer, Main, Reviewer};
        match self {
            Read | RunTests | ReadTests | Network => true,
            Write | Respond => role == Implementer,
            ProposeTests | Review => role == Reviewer,
            ProposePlan => role != Main,
            Plan | ApproveTests | Arbitrate | Manage | LocalIntegration | Push | ProtectedMerge
            | Deploy | Secrets | Production => role == Main,
            Patch | Terminal | Mcp | Plugin | Hook | Browser | External | Unknown => false,
        }
    }
}

/// Safe to log. Never include request strings in a reason.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Invalid,
    Stale,
    Expired,
    Revoked,
    Forbidden,
    Scope,
    Budget,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Decision {
    Allow,
    Deny(Reason),
    RequireApproval(Reason),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub task: String,
    pub role: Role,
    pub action: Action,
    pub path: Option<String>,
    pub host: Option<String>,
    pub tokens: u64,
}

impl Request {
    pub fn new(task: impl Into<String>, role: Role, action: Action) -> Self {
        Self {
            task: task.into(),
            role,
            action,
            path: None,
            host: None,
            tokens: 0,
        }
    }

    pub fn path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn host(mut self, host: impl Into<String>) -> Self {
        self.host = Some(host.into());
        self
    }

    fn valid(&self) -> bool {
        match (self.action, self.path.as_deref(), self.host.as_deref()) {
            (Action::Read | Action::Write, path, host) => {
                host.is_none() && path.is_some_and(valid_path)
            }
            (Action::Network, path, host) => path.is_none() && host.is_some_and(valid_host),
            (_, path, host) => path.is_none() && host.is_none(),
        }
    }
}

pub(crate) fn valid_path(path: &str) -> bool {
    relative(path)
        && !excluded(path)
        && path.len() <= 4096
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
}

fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
}

fn covers(roots: &[String], path: &str) -> bool {
    roots
        .iter()
        .any(|root| valid_path(root) && Path::new(path).starts_with(root))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub operations: u64,
    pub tokens: u64,
    pub cpu_cores: u64,
    pub memory_mib: u64,
    pub disk_mib: u64,
    pub pids_limit: u64,
    pub max_active_containers: u64,
}

impl Limits {
    fn intersect(self, other: Self) -> Self {
        Self {
            operations: self.operations.min(other.operations),
            tokens: self.tokens.min(other.tokens),
            cpu_cores: self.cpu_cores.min(other.cpu_cores),
            memory_mib: self.memory_mib.min(other.memory_mib),
            disk_mib: self.disk_mib.min(other.disk_mib),
            pids_limit: self.pids_limit.min(other.pids_limit),
            max_active_containers: self.max_active_containers.min(other.max_active_containers),
        }
    }

    fn valid(self) -> bool {
        self.operations > 0
            && self.cpu_cores > 0
            && self.memory_mib > 0
            && self.disk_mib > 0
            && self.pids_limit > 0
            && self.max_active_containers > 0
    }

    fn available(self, operations: u64, tokens: u64, cost: u64) -> bool {
        operations < self.operations
            && tokens
                .checked_add(cost)
                .is_some_and(|sum| sum <= self.tokens)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grants {
    pub actions: BTreeSet<Action>,
    pub deny: BTreeSet<Action>,
    pub hosts: BTreeSet<String>,
    pub limits: Limits,
}

impl Grants {
    fn permits(&self, action: Action) -> bool {
        self.actions.contains(&action) && !self.deny.contains(&action)
    }

    fn validate(&self) -> Result<()> {
        ensure!(self.limits.valid(), "invalid resource limit");
        ensure!(
            self.hosts.iter().all(|host| valid_host(host)),
            "invalid host"
        );
        ensure!(
            self.actions
                .iter()
                .all(|a| [Role::Main, Role::Implementer, Role::Reviewer]
                    .into_iter()
                    .any(|role| a.permitted_role(role))),
            "unsupported tool channel"
        );
        Ok(())
    }

    fn fits(&self, outer: &Self) -> bool {
        self.actions
            .difference(&self.deny)
            .all(|a| outer.permits(*a))
            && self.hosts.is_subset(&outer.hosts)
            && self.limits.intersect(outer.limits) == self.limits
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub grants: Grants,
    pub read: Vec<String>,
    pub write: Vec<String>,
    pub expires_at: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Restrictions {
    pub host: Layer,
    pub organization: Layer,
    pub project: Layer,
}

impl Restrictions {
    fn layers(&self) -> [&Layer; 3] {
        [&self.host, &self.organization, &self.project]
    }

    /// Build matching outer limits for controlled fixtures. Real host and
    /// organization policy must come from independent trusted configuration.
    pub fn for_policy(policy: &Policy) -> Self {
        let layer = Layer {
            grants: policy.grants.clone(),
            read: policy
                .tasks
                .values()
                .flat_map(|t| t.read.iter().cloned())
                .collect(),
            write: policy
                .tasks
                .values()
                .flat_map(|t| t.write.iter().cloned())
                .collect(),
            expires_at: policy.expires_at,
        };
        Self {
            host: layer.clone(),
            organization: layer.clone(),
            project: layer,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub read: Vec<String>,
    pub write: Vec<String>,
    pub pin: Pin,
    pub grants: Grants,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub milestone: String,
    pub version: u64,
    pub expires_at: u64,
    pub scope: String,
    pub outcomes: Vec<String>,
    pub stops: Vec<String>,
    pub tasks: BTreeMap<String, Task>,
    pub grants: Grants,
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Consumption {
    pub operations: u64,
    pub tokens: u64,
}

#[derive(Default, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usage {
    pub operations: u64,
    pub tokens: u64,
    pub tasks: BTreeMap<String, Consumption>,
}

impl Usage {
    /// Called only on ALLOW. Compute all counters before committing any change.
    pub fn charge(&mut self, request: &Request) -> Result<()> {
        let current = self.tasks.get(&request.task).copied().unwrap_or_default();
        let add = |value: u64, delta| value.checked_add(delta).context("usage overflow");
        let task = Consumption {
            operations: add(current.operations, 1)?,
            tokens: add(current.tokens, request.tokens)?,
        };
        let operations = add(self.operations, 1)?;
        let tokens = add(self.tokens, request.tokens)?;
        self.tasks.insert(request.task.clone(), task);
        self.operations = operations;
        self.tokens = tokens;
        Ok(())
    }
}

impl Policy {
    pub(crate) fn canonicalize_roots(&mut self) {
        for task in self.tasks.values_mut() {
            for roots in [&mut task.read, &mut task.write] {
                roots.sort();
                let mut minimal = Vec::new();
                for root in roots.drain(..) {
                    if !covers(&minimal, &root) {
                        minimal.push(root);
                    }
                }
                *roots = minimal;
            }
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            identifier(&self.milestone)
                && self.version > 0
                && self.expires_at > 0
                && !self.scope.trim().is_empty()
                && !self.tasks.is_empty()
                && !self.outcomes.is_empty()
                && !self.stops.is_empty()
                && self
                    .outcomes
                    .iter()
                    .chain(&self.stops)
                    .all(|s| !s.trim().is_empty()),
            "invalid milestone"
        );
        self.grants.validate()?;
        for (id, task) in &self.tasks {
            ensure!(
                identifier(id)
                    && !task.read.is_empty()
                    && task.read.iter().all(|p| valid_path(p))
                    && task
                        .write
                        .iter()
                        .all(|p| valid_path(p) && covers(&task.read, p)),
                "invalid task scope"
            );
            task.pin.validate()?;
            task.grants.validate()?;
        }
        Ok(())
    }

    /// Validate the complete approval before presenting or accepting it.
    /// After restart, individual decisions also enforce newly tightened layers.
    pub fn check(&self, current: &Restrictions, now: u64) -> Result<()> {
        self.validate()?;
        ensure!(
            now < self.expires_at && self.expiry(current) == self.expires_at,
            "invalid approval deadline"
        );
        for layer in current.layers() {
            ensure!(
                self.grants.fits(&layer.grants),
                "milestone exceeds outer limits"
            );
        }
        for (id, task) in &self.tasks {
            ensure!(task.grants.fits(&self.grants), "task exceeds milestone");
            self.validate_task_scope(current, id)?;
        }
        Ok(())
    }

    pub fn expiry(&self, current: &Restrictions) -> u64 {
        current
            .layers()
            .iter()
            .fold(self.expires_at, |end, l| end.min(l.expires_at))
    }

    pub fn limits(&self, current: &Restrictions, task: &str) -> Result<Limits> {
        let task = self.tasks.get(task).context("unknown task")?;
        let limits = current.layers().iter().fold(
            self.grants.limits.intersect(task.grants.limits),
            |limits, l| limits.intersect(l.grants.limits),
        );
        ensure!(limits.valid(), "invalid effective limit");
        Ok(limits)
    }

    /// A test program can inspect the whole exported tree. Confirm that every
    /// visible root is still accessible before preparing its environment.
    pub fn validate_task_scope(&self, current: &Restrictions, task: &str) -> Result<()> {
        let t = self.tasks.get(task).context("unknown task")?;
        ensure!(
            self.grants.permits(Action::Read) && t.grants.permits(Action::Read),
            "source access denied"
        );
        for layer in current.layers() {
            ensure!(
                layer.grants.permits(Action::Read)
                    && t.read
                        .iter()
                        .all(|p| valid_path(p) && covers(&layer.read, p))
                    && t.write
                        .iter()
                        .all(|p| valid_path(p) && covers(&layer.write, p)),
                "task scope exceeds current restrictions"
            );
        }
        Ok(())
    }

    pub fn decide(
        &self,
        current: &Restrictions,
        usage: &Usage,
        now: u64,
        request: &Request,
    ) -> Decision {
        use Decision::{Allow, Deny, RequireApproval};
        use Reason::{Budget, Expired, Forbidden, Invalid, Scope};
        if now >= self.expiry(current) {
            return Deny(Expired);
        }
        let Some(task) = self.tasks.get(&request.task) else {
            return Deny(Invalid);
        };
        if !request.valid() || self.validate().is_err() {
            return Deny(Invalid);
        }
        let action = request.action;
        if !action.permitted_role(request.role)
            || self.grants.deny.contains(&action)
            || task.grants.deny.contains(&action)
        {
            return Deny(Forbidden);
        }
        for layer in current.layers() {
            if !layer.grants.permits(action)
                || request
                    .host
                    .as_ref()
                    .is_some_and(|host| !layer.grants.hosts.contains(host))
                || request.path.as_ref().is_some_and(|path| {
                    !covers(&layer.read, path)
                        || (action == Action::Write && !covers(&layer.write, path))
                })
            {
                return Deny(Forbidden);
            }
            if !layer.grants.limits.valid()
                || !layer
                    .grants
                    .limits
                    .available(usage.operations, usage.tokens, request.tokens)
            {
                return Deny(Budget);
            }
        }
        if matches!(action, Action::RunTests | Action::Write)
            && self.validate_task_scope(current, &request.task).is_err()
        {
            return Deny(Forbidden);
        }
        if !self.grants.permits(action)
            || !task.grants.permits(action)
            || request
                .host
                .as_ref()
                .is_some_and(|h| !self.grants.hosts.contains(h) || !task.grants.hosts.contains(h))
            || request.path.as_ref().is_some_and(|p| {
                !covers(&task.read, p) || (action == Action::Write && !covers(&task.write, p))
            })
        {
            return RequireApproval(Scope);
        }
        let spent = usage.tasks.get(&request.task).copied().unwrap_or_default();
        if !task
            .grants
            .limits
            .available(spent.operations, spent.tokens, request.tokens)
            || !self
                .grants
                .limits
                .available(usage.operations, usage.tokens, request.tokens)
        {
            return RequireApproval(Budget);
        }
        Allow
    }
}

/// User-facing permission changes. Only the decision codes belong in the audit log.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Delta {
    pub changes: Vec<String>,
    pub tasks: Vec<String>,
    pub expires_at: u64,
}

fn grant_changes(
    current: &Restrictions,
    label: &str,
    old: &Grants,
    new: &Grants,
    changes: &mut Vec<String>,
) -> Result<()> {
    let layers = current.layers();
    let effective = layers
        .iter()
        .fold(old.limits, |l, layer| l.intersect(layer.grants.limits));
    ensure!(
        old.deny == new.deny && effective.intersect(new.limits) == effective,
        "an extension must preserve existing grants and denials"
    );
    for action in old.actions.difference(&new.actions) {
        ensure!(
            layers.iter().any(|layer| !layer.grants.permits(*action)),
            "removed action"
        );
        changes.push(format!(
            "{label} remove action {}",
            serde_json::to_string(action)?
        ));
    }
    for host in old.hosts.difference(&new.hosts) {
        ensure!(
            layers
                .iter()
                .any(|layer| !layer.grants.hosts.contains(host)),
            "removed host"
        );
        changes.push(format!("{label} remove host {host}"));
    }
    for action in new.actions.difference(&old.actions) {
        ensure!(!old.deny.contains(action), "explicit denial");
        changes.push(format!("{label} allow {}", serde_json::to_string(action)?));
    }
    for host in new.hosts.difference(&old.hosts) {
        changes.push(format!("{label} add host {host}"));
    }
    let before = serde_json::to_value(old.limits)?;
    let after = serde_json::to_value(new.limits)?;
    for (name, value) in after.as_object().context("missing limits")? {
        if before[name] != *value {
            changes.push(format!("{label} {name} {} -> {value}", before[name]));
        }
    }
    Ok(())
}

impl Policy {
    /// An extension changes authority for existing tasks. A different goal,
    /// base or toolchain requires a separate milestone contract.
    pub fn extension(&self, next: &Self, current: &Restrictions, now: u64) -> Result<Delta> {
        self.validate()?;
        next.check(current, now)?;
        ensure!(
            self.version.checked_add(1) == Some(next.version)
                && now < self.expiry(current)
                && self.expiry(current) <= next.expires_at,
            "stale extension"
        );
        ensure!(
            self.milestone == next.milestone
                && self.scope == next.scope
                && self.outcomes == next.outcomes
                && self.stops == next.stops
                && self.tasks.keys().eq(next.tasks.keys()),
            "contract change"
        );
        let mut changes = Vec::new();
        if self.expires_at != next.expires_at {
            changes.push(format!(
                "expires_at {} -> {}",
                self.expires_at, next.expires_at
            ));
        }
        grant_changes(
            current,
            "milestone",
            &self.grants,
            &next.grants,
            &mut changes,
        )?;
        let all = !changes.is_empty();
        let mut tasks = Vec::new();
        for (id, old) in &self.tasks {
            let new = &next.tasks[id];
            let start = changes.len();
            grant_changes(current, id, &old.grants, &new.grants, &mut changes)?;
            for (kind, before, after) in [
                ("read", &old.read, &new.read),
                ("write", &old.write, &new.write),
            ] {
                ensure!(
                    before.iter().all(|root| covers(after, root)),
                    "removed scope"
                );
                for root in after.iter().filter(|root| !covers(before, root)) {
                    changes.push(format!("{id} add {kind} {root}"));
                }
            }
            ensure!(
                old.pin.kind == new.pin.kind
                    && old.pin.image == new.pin.image
                    && old.pin.base == new.pin.base,
                "environment change"
            );
            if old.pin.checks_digest != new.pin.checks_digest {
                changes.push(format!(
                    "{id} checks_digest {} -> {}",
                    old.pin.checks_digest, new.pin.checks_digest
                ));
            }
            if all || start != changes.len() {
                tasks.push(id.clone());
            }
        }
        ensure!(!changes.is_empty(), "no permission change");
        Ok(Delta {
            changes,
            tasks,
            expires_at: next.expires_at,
        })
    }
}

#[cfg(test)]
pub(crate) fn dummy_pin() -> Pin {
    Pin::fixture()
}

#[cfg(test)]
pub(crate) fn fixture(pin: Pin) -> Policy {
    use Action::*;
    let grants = Grants {
        actions: BTreeSet::from([
            Read,
            Write,
            RunTests,
            ReadTests,
            ProposeTests,
            ApproveTests,
            LocalIntegration,
            Manage,
        ]),
        deny: BTreeSet::new(),
        hosts: BTreeSet::new(),
        limits: Limits {
            operations: 100,
            tokens: 1000,
            cpu_cores: 1,
            memory_mib: 512,
            disk_mib: 128,
            pids_limit: 64,
            max_active_containers: 3,
        },
    };
    let task = Task {
        read: vec!["src".into()],
        write: vec!["src".into()],
        pin,
        grants: grants.clone(),
    };
    Policy {
        milestone: "M".into(),
        version: 1,
        expires_at: 1000,
        scope: "Build the fixture".into(),
        outcomes: vec!["All mandatory checks pass".into()],
        stops: vec!["Stop after verification".into()],
        tasks: BTreeMap::from([("A".into(), task)]),
        grants,
    }
}

impl std::fmt::Display for Decision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
