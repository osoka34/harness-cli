//! Bounded Git queries on the selected executor. No shell, user-supplied flags,
//! writable sandbox, or retry outside the sandbox.
use super::error;
use super::project_root;
use crate::function_tool::FunctionCallError;
use crate::session::turn_context::TurnEnvironment;
use crate::unified_exec::exec_env_policy_from_shell_policy;
use codex_exec_server::ExecOutputStream;
use codex_exec_server::ExecParams;
use codex_exec_server::ExecProcess;
use codex_exec_server::ProcessId;
use codex_protocol::config_types::ShellEnvironmentPolicyInherit;
use codex_utils_path_uri::PathUri;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

const PAGE_BYTES: usize = 24_000;
pub(super) const OPERATIONS: [&str; 6] =
    ["status", "log", "diff", "staged", "merge_base", "search"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    operation: String,
    revision: Option<String>,
    query: Option<String>,
    #[serde(default)]
    offset: usize,
}

// Allow ordinary local refs, object IDs and ancestry suffixes, never an option,
// path, reflog search or a revision that reads from a file.
fn valid_revision(value: &str, ranges: bool) -> bool {
    let valid_ref = |name: &str| {
        name.as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
            && !name.contains("..")
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/._-~^".contains(&c))
    };
    if value.len() > 512 {
        return false;
    }
    if ranges
        && let Some((left, right)) = value.split_once("...").or_else(|| value.split_once(".."))
    {
        return valid_ref(left) && valid_ref(right);
    }
    valid_ref(value)
}

impl Query {
    fn argv(&self) -> Result<Vec<String>, FunctionCallError> {
        let operation = self.operation.as_str();
        let mut args = vec![
            "git",
            "--no-pager",
            "--no-optional-locks",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "status.submoduleSummary=false",
            "-c",
            "log.showSignature=false",
        ];
        if self.query.is_some() && operation != "search" {
            return Err(error("Only search takes a query."));
        }
        let revision = self.revision.as_deref();
        if let Some(rev) = revision
            && (!matches!(operation, "diff" | "staged" | "log" | "merge_base")
                || !valid_revision(rev, matches!(operation, "diff" | "log")))
        {
            return Err(error(
                "Expected a Git ref or commit, or an A..B / A...B range for diff and log.",
            ));
        }
        match operation {
            "status" => args.extend([
                "status",
                "--short",
                "--branch",
                "--ignore-submodules=dirty",
                "--",
            ]),
            "log" | "diff" | "staged" => {
                if operation == "log" {
                    args.extend(["log", "--format=%H %s", "--no-decorate", "--no-patch"]);
                } else {
                    args.extend(["diff", "--ignore-submodules=dirty"]);
                    if operation == "staged" {
                        args.push("--cached");
                    }
                }
                args.extend([
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--end-of-options",
                ]);
                args.extend(revision);
                args.push("--");
            }
            "merge_base" => args.extend([
                "merge-base",
                "--end-of-options",
                revision.ok_or_else(|| error("Provide a revision to compare with HEAD."))?,
                "HEAD",
            ]),
            "search" => {
                let pattern = self
                    .query
                    .as_deref()
                    .filter(|s| !s.is_empty() && s.len() <= 1024 && !s.contains(['\0', '\n', '\r']))
                    .ok_or_else(|| error("Provide a single-line literal query of 1–1024 bytes."))?;
                args.extend([
                    "grep",
                    "--no-index",
                    "--exclude-standard",
                    "--no-color",
                    "--no-textconv",
                    "-I",
                    "-n",
                    "-F",
                    "-e",
                    pattern,
                    "--",
                    ".",
                ]);
            }
            _ => return Err(error("Unsupported repository query.")),
        }
        Ok(args.into_iter().map(str::to_owned).collect())
    }

    fn params(&self, env: &TurnEnvironment, cwd: PathUri) -> Result<ExecParams, FunctionCallError> {
        let mut sandbox = env.sandbox_context(None);
        sandbox.permissions = sandbox
            .permissions
            .intersect_with_read_only()
            .ok_or_else(|| error("Read-only execution is unavailable in this environment."))?;
        let mut policy = exec_env_policy_from_shell_policy(env.shell_environment_policy());
        if matches!(policy.inherit, ShellEnvironmentPolicyInherit::All) {
            policy.inherit = ShellEnvironmentPolicyInherit::Core;
        }
        policy.r#set.clear();
        Ok(ExecParams {
            process_id: ProcessId::from(format!("inspect-{}", uuid::Uuid::new_v4())),
            metadata: None,
            argv: self.argv()?,
            cwd,
            env_policy: Some(policy),
            shell_snapshot: None,
            env: [
                ("GIT_CONFIG_NOSYSTEM", "1"),
                ("GIT_CONFIG_GLOBAL", ""),
                ("GIT_ALLOW_PROTOCOL", ""),
                ("GIT_NO_LAZY_FETCH", "1"),
                ("GIT_TERMINAL_PROMPT", "0"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
            tty: false,
            pipe_stdin: false,
            arg0: None,
            enforce_managed_network: false,
            sandbox: Some(sandbox),
            managed_network: None,
            network_proxy: None,
        })
    }
}

// Stop the child when a caller cancels or when the requested page is full.
struct StopOnDrop(Option<Arc<dyn ExecProcess>>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if let Some(process) = self.0.take() {
            tokio::spawn(async move {
                let _ = process.terminate().await;
            });
        }
    }
}

fn page(bytes: &[u8], offset: usize) -> String {
    if bytes.len() <= PAGE_BYTES {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut end = PAGE_BYTES;
    // Do not split a multibyte character at the page boundary.
    while end > PAGE_BYTES - 3 && bytes[end] & 0xc0 == 0x80 {
        end -= 1;
    }
    format!(
        "next_offset={}\n{}",
        offset + end,
        String::from_utf8_lossy(&bytes[..end])
    )
}

pub(super) async fn inspect(
    env: &TurnEnvironment,
    query: Query,
) -> Result<String, FunctionCallError> {
    tokio::time::timeout(Duration::from_secs(15), async {
        let params = query.params(env, project_root(env).await.map_err(error)?)?;
        let process = env
            .environment()
            .get_exec_backend()
            .start(params)
            .await
            .map_err(error)?
            .process;
        let mut guard = StopOnDrop(Some(Arc::clone(&process)));
        let mut after = 0;
        let mut skip = query.offset;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        loop {
            let result = process
                .read(Some(after), Some(64 * 1024), Some(1000))
                .await
                .map_err(error)?;
            if let Some(failure) = result.failure {
                return Err(error(failure));
            }
            if result.sandbox_denied {
                return Err(error(
                    "Repository inspection denied by the read-only sandbox.",
                ));
            }
            if result.closed && result.chunks.is_empty() {
                guard.0 = None;
                return match result.exit_code {
                    Some(0) => Ok(page(&stdout, query.offset)),
                    Some(1) if query.operation == "search" => Ok("No matches.".into()),
                    code => Err(error(format!(
                        "Git exited with {code:?}: {}",
                        String::from_utf8_lossy(&stderr)
                    ))),
                };
            }
            for chunk in result.chunks {
                if chunk.seq != after + 1 {
                    return Err(error("Executor lost part of the output. Narrow the query."));
                }
                after = chunk.seq;
                let bytes = &chunk.chunk.0;
                if chunk.stream == ExecOutputStream::Stderr {
                    stderr.extend_from_slice(&bytes[..bytes.len().min(4096 - stderr.len())]);
                    continue;
                }
                let skipped = skip.min(bytes.len());
                skip -= skipped;
                let bytes = &bytes[skipped..];
                stdout.extend_from_slice(&bytes[..bytes.len().min(PAGE_BYTES + 1 - stdout.len())]);
                if stdout.len() > PAGE_BYTES {
                    return Ok(page(&stdout, query.offset));
                }
            }
            after = result.next_seq.saturating_sub(1).max(after);
        }
    })
    .await
    .map_err(|_| error("Repository inspection timed out."))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PermissionProfileSnapshot;
    use crate::session::tests::make_session_and_context;
    use crate::session::tests::update_selected_settings_for_test;
    use crate::session::tests::update_turn_settings_for_test;
    use crate::tools::handlers::spec_workflow::register;
    use crate::tools::registry::ToolRegistry;
    use codex_protocol::config_types::ModeKind;
    use codex_protocol::models::PermissionProfile;
    use codex_protocol::permissions::NetworkSandboxPolicy;
    use codex_protocol::protocol::SessionSource;
    use codex_tools::ToolName;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn argv(input: serde_json::Value) -> Result<Vec<String>, FunctionCallError> {
        serde_json::from_value::<Query>(input)
            .map_err(error)?
            .argv()
    }

    #[test]
    fn only_fixed_queries_and_literal_patterns_are_accepted() {
        for input in [
            json!({"operation":"reset"}),
            json!({"operation":"status","args":["--help"]}),
            json!({"operation":"log","revision":"--output=file"}),
            json!({"operation":"diff","revision":"HEAD; touch file"}),
            json!({"operation":"diff","revision":"HEAD:secret"}),
            json!({"operation":"staged","revision":"main..HEAD"}),
            json!({"operation":"merge_base"}),
            json!({"operation":"search","query":"x\ny"}),
        ] {
            assert!(argv(input.clone()).is_err(), "{input}");
        }
        let literal = "--help $(echo no) *";
        let search = argv(json!({"operation":"search","query":literal})).unwrap();
        assert_eq!(&search[search.len() - 4..], &["-e", literal, "--", "."]);
        for revision in [
            "HEAD",
            "HEAD^..HEAD",
            "origin/main...HEAD",
            "feature/abc-2~1",
        ] {
            let args = argv(json!({"operation":"diff","revision":revision})).unwrap();
            assert_eq!(
                &args[args.len() - 3..],
                &["--end-of-options", revision, "--"]
            );
            for flag in [
                "--no-pager",
                "--no-optional-locks",
                "core.fsmonitor=false",
                "--no-ext-diff",
                "--no-textconv",
            ] {
                assert!(args.iter().any(|arg| arg == flag));
            }
        }
        assert!(
            argv(json!({"operation":"staged"}))
                .unwrap()
                .iter()
                .any(|arg| arg == "--cached")
        );
    }

    #[test]
    fn next_offset_preserves_utf8_across_page_boundaries() {
        let prefix = "A".repeat(PAGE_BYTES - 1);
        let text = format!("{prefix}Я");
        assert_eq!(
            page(text.as_bytes(), 40),
            format!("next_offset={}\n{prefix}", 40 + prefix.len())
        );
        assert_eq!(
            page(&text.as_bytes()[prefix.len()..], 40 + prefix.len()),
            "Я"
        );
    }

    #[tokio::test]
    async fn inspection_requires_a_managed_read_only_sandbox_including_in_plan() {
        let (_session, mut turn) = make_session_and_context().await;
        turn.session_source = SessionSource::Cli;
        update_turn_settings_for_test(&mut turn, |settings| {
            update_selected_settings_for_test(settings, |selected| {
                selected.collaboration_mode.mode = ModeKind::Plan;
            });
        });
        let mut registry = ToolRegistry::default();
        register(&turn, &mut registry);
        let name = ToolName::plain("inspect_repository");
        assert!(registry.tool(&name).unwrap().available_before_spec());
        assert!(registry.tool(&ToolName::plain("submit_spec")).is_none());
        let mut env = turn.initial_environments.resolve_env(None).unwrap().clone();
        let query: Query = serde_json::from_value(json!({"operation":"status"})).unwrap();
        env.config_mut().permission_profile =
            PermissionProfileSnapshot::legacy(PermissionProfile::Disabled);
        let params = query.params(&env, env.cwd().clone()).unwrap();
        assert_eq!(
            params.sandbox.unwrap().permissions,
            PermissionProfile::read_only()
        );
        assert_eq!(params.argv[0], "git");
        env.config_mut().permission_profile =
            PermissionProfileSnapshot::legacy(PermissionProfile::External {
                network: NetworkSandboxPolicy::Restricted,
            });
        assert!(query.params(&env, env.cwd().clone()).is_err());
        turn.session_source = SessionSource::Exec;
        let mut registry = ToolRegistry::default();
        register(&turn, &mut registry);
        assert!(registry.tool(&name).is_none());
    }
}
