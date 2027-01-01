//! Versioned simulation inputs from Appendix A. Parsing grants no permissions.
//! Durations use integer seconds internally and require explicit units on disk.

use anyhow::Result;
use anyhow::ensure;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub schema_version: u64,
    pub milestone: Milestone,
    pub execution: Execution,
    pub permissions: Permissions,
    pub task: Task,
    pub session: Session,
    pub recovery: Recovery,
    pub stopping: Stopping,
    pub telemetry: Telemetry,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Milestone {
    pub id: String,
    pub target_branch: String,
    #[serde(with = "seconds")]
    pub max_wall_time: u64,
    pub max_tokens: u64,
    pub max_concurrent_tasks: u64,
    pub max_active_containers: u64,
    pub allow_local_integration: bool,
    pub allow_push: bool,
    pub allow_protected_merge: bool,
    pub allow_deploy: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Execution {
    pub backend: Backend,
    pub supported_backends: Vec<Backend>,
    pub host_fallback: bool,
    pub workspace: String,
    pub reuse_task_container_for_review: bool,
    pub require_verified_role_handoff: bool,
    pub final_verification: String,
    pub container: Container,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    CentralExecServer,
    CodexInContainer,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Container {
    pub privileged: bool,
    pub docker_socket: bool,
    pub cpu_cores: u64,
    pub memory_mib: u64,
    pub pids_limit: u64,
    pub disk_mib: u64,
    pub network_default: String,
    pub allowed_hosts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    pub approval_scope: String,
    pub enforce_role_policy: bool,
    pub deny_unknown_actions: bool,
    pub allow_scope_expansion_without_approval: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    #[serde(with = "seconds")]
    pub max_wall_time: u64,
    #[serde(with = "seconds")]
    pub llm_request_timeout: u64,
    #[serde(with = "seconds")]
    pub default_tool_timeout: u64,
    #[serde(with = "seconds")]
    pub inactivity_probe_after: u64,
    #[serde(with = "seconds")]
    pub heartbeat_interval: u64,
    pub missed_heartbeats_before_probe: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    #[serde(with = "seconds")]
    pub soft_deadline: u64,
    #[serde(with = "seconds")]
    pub checkpoint_deadline: u64,
    #[serde(with = "seconds")]
    pub hard_deadline: u64,
    #[serde(with = "seconds")]
    pub max_active_time: u64,
    pub max_tokens: u64,
    pub context_prepare_fraction: f64,
    pub context_handoff_fraction: f64,
    #[serde(with = "seconds")]
    pub checkpoint_active_interval: u64,
    pub min_valid_checkpoints_to_keep: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recovery {
    pub llm_max_retries: u64,
    #[serde(with = "seconds")]
    pub initial_backoff: u64,
    #[serde(with = "seconds")]
    pub max_backoff: u64,
    pub jitter: bool,
    pub malformed_call_max_corrections: u64,
    pub max_container_restarts: u64,
    pub max_session_restarts: u64,
    pub unknown_irreversible_outcome: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stopping {
    pub max_rework_rounds: u64,
    pub max_followup_reviews: u64,
    pub max_consecutive_failures: u64,
    pub max_repeated_error: u64,
    pub blocking_severities: Vec<String>,
    pub non_blocking_action: String,
    pub on_exhaustion: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Telemetry {
    pub store: String,
    pub jsonl_export: bool,
    pub otel: bool,
    pub raw_prompts: bool,
    pub raw_tool_output: bool,
}

mod seconds {
    use serde::Deserialize;
    use serde::Deserializer;
    use serde::Serializer;
    use serde::de::Error;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde passes fields by reference"
    )]
    pub fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{value}s"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let mut text = String::deserialize(deserializer)?;
        let scale = match text.pop() {
            Some('s') => 1,
            Some('m') => 60,
            Some('h') => 3600,
            _ => return Err(D::Error::custom("expected duration in s, m or h")),
        };
        if !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err(D::Error::custom("expected unsigned integer duration"));
        }
        let count = text.parse::<u64>().map_err(D::Error::custom)?;
        count
            .checked_mul(scale)
            .ok_or_else(|| D::Error::custom("duration overflow"))
    }
}

impl Profile {
    pub fn parse(yaml: &str) -> Result<Self> {
        let profile: Self = serde_yaml::from_str(yaml)?;
        profile.validate()?;
        Ok(profile)
    }

    /// Recheck invariants after modifying inputs or loading a persisted simulation.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema_version == 1,
            "unsupported profile schema_version"
        );
        let m = &self.milestone;
        ensure!(
            !m.id.trim().is_empty() && !m.target_branch.trim().is_empty(),
            "milestone id and target_branch are required"
        );
        ensure!(
            m.max_tokens > 0
                && m.max_wall_time > 0
                && m.max_concurrent_tasks > 0
                && m.max_active_containers > 0,
            "milestone budgets and slot counts must be positive"
        );

        let e = &self.execution;
        ensure!(
            e.supported_backends.contains(&e.backend)
                && !e.host_fallback
                && e.workspace == "git_worktree_per_task"
                && e.require_verified_role_handoff
                && e.final_verification == "clean_container",
            "unsupported execution or isolation settings"
        );
        let c = &e.container;
        ensure!(
            !c.privileged && !c.docker_socket && c.network_default == "deny",
            "unsafe container settings"
        );
        ensure!(
            c.cpu_cores > 0 && c.memory_mib > 0 && c.pids_limit > 0 && c.disk_mib > 0,
            "container resource limits must be positive"
        );
        let p = &self.permissions;
        ensure!(
            p.approval_scope == "milestone"
                && p.enforce_role_policy
                && p.deny_unknown_actions
                && !p.allow_scope_expansion_without_approval,
            "invalid milestone permissions policy"
        );

        let task = &self.task;
        ensure!(
            task.max_wall_time > 0
                && task.llm_request_timeout > 0
                && task.default_tool_timeout > 0
                && task.inactivity_probe_after > 0
                && task.heartbeat_interval > 0
                && task.missed_heartbeats_before_probe > 0
                && task
                    .heartbeat_interval
                    .checked_mul(task.missed_heartbeats_before_probe)
                    .is_some(),
            "invalid task timeout or heartbeat settings"
        );
        let s = &self.session;
        ensure!(
            s.soft_deadline > 0
                && s.soft_deadline < s.checkpoint_deadline
                && s.checkpoint_deadline < s.hard_deadline,
            "session deadlines must increase from soft to checkpoint to hard"
        );
        ensure!(
            s.max_active_time > 0 && s.max_active_time <= s.hard_deadline && s.max_tokens > 0,
            "invalid session time or token budget"
        );
        ensure!(
            0.0 < s.context_prepare_fraction
                && s.context_prepare_fraction < s.context_handoff_fraction
                && s.context_handoff_fraction <= 1.0,
            "invalid context thresholds"
        );
        ensure!(
            s.checkpoint_active_interval > 0 && s.min_valid_checkpoints_to_keep >= 2,
            "invalid checkpoint interval or retention"
        );
        let r = &self.recovery;
        ensure!(
            r.initial_backoff > 0
                && r.initial_backoff <= r.max_backoff
                && r.unknown_irreversible_outcome == "pause",
            "invalid recovery policy"
        );
        let stop = &self.stopping;
        ensure!(
            stop.max_consecutive_failures > 0
                && stop.max_repeated_error > 0
                && stop.blocking_severities.len() == 2
                && stop.blocking_severities.iter().any(|v| v == "CRITICAL")
                && stop.blocking_severities.iter().any(|v| v == "MAJOR")
                && stop.non_blocking_action == "backlog"
                && stop.on_exhaustion == "escalate",
            "invalid stopping policy"
        );
        let t = &self.telemetry;
        ensure!(
            t.store == "sqlite" && !t.raw_prompts && !t.raw_tool_output,
            "unsupported telemetry or raw data collection"
        );
        Ok(())
    }
}

#[cfg(test)]
#[path = "profile_tests.rs"]
pub(crate) mod tests;
