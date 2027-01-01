# Codex Harness implementation plan

[Specification v1.0](codex-harness.md) · [Scope](requirements.md) · [Validation](validation.md) · [Decisions](decisions.md) · [Roadmap](../roadmap.md)

**Status on 1 January 2027.** Stage 0 met the criteria in Appendix B. Stages 1 and 2 passed with a test backend. Stage 3 passed on backend B with Docker fixtures. Stage 4 passed on the same backend with permissions and language profiles. Stages 5–7 have not started.
The fork's starting revision on `main` was `d30bd3268722668e20a6c3257fb2eacfd5cbe697`.
Under D008, we verified the fork map and the reproducibility of the [A/B/C sample](baseline_fixture.py). The [report](baseline.md) records build conditions, results and gaps. The standard CLI built successfully and 50 selected tests passed on the reference build. On retry, the Docker server responded through OrbStack. Measuring KPIs requires a separate series of agent tasks. Independent review and rechecking of the fixes are complete. [PR #1](https://github.com/osoka34/harness-cli/pull/1) merged into `main`, establishing `c994e19fc7f3f23720ca2e8da2eba9a5a26da6d0` as the base for stage 1.

### Stage 0 handoff

1. Check the eight files, links, checksums and reproducibility of A/B/C.
2. Open a PR from `docs/codex-harness-stage-0` to `osoka34/harness-cli:main`. Verify the published revision and change set. The user handles the merge.

### Stage 1 implementation

Under [D010](decisions.md#d010-separate-controller-for-simulation), work in `codex-rs/harness`. Add tests first for each part. [V1](validation.md#v1) lists the test conditions.

1. The separate library in the Cargo workspace now includes the [profile](../../codex-rs/harness/src/profile.rs) and [graph and transitions](../../codex-rs/harness/src/graph.rs).
2. It implements the [migration](../../codex-rs/harness/migrations/0001_controller.sql), [writer and delivery](../../codex-rs/harness/src/store.rs), and [simulation, timing and budget](../../codex-rs/harness/src/simulation.rs).
3. The [controller scenarios](../../codex-rs/harness/src/tests.rs) passed on temporary SQLite databases. The [reference formulas](../../codex-rs/harness/src/formula_tests.rs) passed in test-only code.
4. Independent review and verification of the fixes under [D011](decisions.md#d011-operation-versions-and-simulated-integration) are complete. The [results and limitations](validation.md#v1-simulation-regressions) are recorded. Stage 2 will cover snapshots and recovery in a separate iteration.

### Stage 1 handoff

1. Repeat the checks and compare the commit contents with the stage 1 changes. Apply [project D003](../decisions.md#d003-commit-message-language).
2. Open a PR from `feat/codex-harness-stage-1` to `osoka34/harness-cli:main` and verify the revision and file list. The user handles the merge.

[PR #2](https://github.com/osoka34/harness-cli/pull/2) merged into `main`, completing the stage 1 handoff.

## Requirements and checks

R1–R8 correspond to the sections of the author's specification. The Stages column shows where each requirement is implemented and receives its main checks. The links provide full contracts, formats and exceptions.

| Requirement | Observable behavior | Stages | Validation | Decision |
| --- | --- | --- | --- | --- |
| [R1. Roles and graph](codex-harness.md#1-three-roles-and-the-main-agent) | The controller assigns independent tasks. The Main Agent waits for events without polling the LLM. A dependent task starts from an integrated base. | 1, 5 | [V1](validation.md#v1) | D002 |
| [R2. Isolation](codex-harness.md#2-containers-and-git-worktrees) | Each active task has a separate worktree and container. Both backends stop if the binding is lost. VERIFY runs in a clean environment. | 3, 5, 6 | [V2](validation.md#v2) | D003 |
| [R3. Permissions](codex-harness.md#3-a-single-approval-per-milestone) | The user sees the effective boundaries. A normal restart preserves them. Revocation or expiration ends access. | 1, 4, 6 | [V3](validation.md#v3) | D004 |
| [R4. State and failures](codex-harness.md#4-automatic-recovery-and-state-tracking) | The log shows the phase, reason for stopping and action outcome. An old attempt cannot change a new one. | 1, 2, 5 | [V4](validation.md#v4) | D002, D006 |
| [R5. Evidence](codex-harness.md#5-tdd-independent-review-and-formal-acceptance) | Checks, findings and verdict concern the same candidate. Updates to the target branch are serialized. | 3, 5 | [V5](validation.md#v5) | D005 |
| [R6. Checkpoints](codex-harness.md#6-hybrid-checkpoints-and-bounded-sessions) | Recovery after session loss restores code, progress, evidence and remaining allowances. | 1, 2, 5 | [V6](validation.md#v6) | D006 |
| [R7. Stopping](codex-harness.md#7-stop-policy--acceptance-stopping-and-escalation) | A blocking defect requires a fix. Risk stops a dangerous action. An exhausted budget prevents further spending. | 1, 4, 5 | [V7](validation.md#v7) | D005 |
| [R8. Metrics](codex-harness.md#8-operational-metrics--measuring-harness-performance) | The sanitized log reproduces four KPIs. Gaps are visible and export failure does not interrupt work. | 0–1 preparation, 6–7 integration and comparison | [V8](validation.md#v8) | D007, D009 |

## Stages and exit criteria

[Appendix B](codex-harness.md#appendix-b-implementation-and-delivery-plan) sets the order.
At each stage, capture the required behavior in a test first, then implement the change and check for regressions. Save the diff, revision, commands, results and limitations. Before stage 5, use controlled tests without autonomous project access.

- [x] **0. Audit and baseline.** Update the map below at the starting SHA. Check the standard CLI, prompts, authentication, manual Plan mode, approval, review and chat resumption. Record tasks, initial trees, criteria, model, resources, seed, cache state and formulas. Obtain baseline values or identify gaps and plan a baseline run. Prepare [V0](validation.md#v0).
- [x] **1. Controller.** Build a minimal single-task loop in Rust/Tokio with a test backend and controlled clock. Add SQLite with migrations, a single writer, a bounded queue and a transaction covering state, event and outbox. Check the DAG, transition versions, deduplication, competing reservations and deadlines. For KPIs, test only formulas on synthetic events per Appendix B. Check the [profile](codex-harness.md#appendix-a-default-profile) against the validator.
- [x] **2. Persistence and recovery.** Connect technical and semantic snapshots to Git and artifacts. Restore the Main Agent and a worker with their cursors. Reconcile unfinished operations before scheduling. [V4 and V6 interruption tests](validation.md#stage-2-recovery-checks) passed with a test backend and temporary Git repository.
- [x] **3. Isolation.** [V2 passed on backend B](validation.md#stage-3-isolation-checks) with a pinned executor and image, two isolated workers, enforced limits, read-only review and a reserved verification slot. Disconnecting the executor stopped dispatch without host fallback.
- [ ] **4. Permissions and project environments.** Implement the intersection of restrictions and role-based access from § 3, denial handling, requests showing changes to permissions, revocation and expiration. Include [Rust and Python profiles](#stage-4-environment-profiles). Pass the V2 and V3 negative tests on the chosen backend before any real autonomous workload. Block startup if a required restriction is unavailable.
- [ ] **5. Full cycle.** Connect all three roles, the Main Agent operations from § 1.3, independent RED, test versioning, candidate verification, stop policy and integration queue. Complete one task first. Then run an independent pair, stop one worker and check dependent task C in the [end-to-end run](validation.md#end-to-end-run). Confirm the final local SHA and verify that the user's working copy remains unchanged.
- [ ] **6. Second backend and observability.** Repeat the contract and critical checks on the second backend. Connect the four KPI calculations to the log of real runs. Add JSONL export, OpenTelemetry, Prometheus, Jaeger and Grafana. Prepare separate records for A and B and compare actual costs under otherwise identical conditions. Verify autonomous operation without the external stack.
- [ ] **7. Pilot.** After end-to-end checks, run the agreed sample of up to 20 tasks with controlled failures. Compare results with baseline measurements, varying one factor at a time. Present the [deliverables](validation.md#delivery) and list outstanding obligations.

## Fork map

This map reflects a static inspection at the revision above. The last column describes milestone work.
The presence of a symbol in the code does not establish that the scenario passed.

| Area | Where to look in the fork | What to check or add |
| --- | --- | --- |
| Model requests | [client.rs](../../codex-rs/core/src/client.rs) — `stream_responses_http`, `stream_responses_websocket` | Reserve budget before a request, reconcile usage and log retries for both transports. |
| Child sessions | [spawn.rs](../../codex-rs/core/src/agent/control/spawn.rs) — `spawn_agent_internal`, `ensure_v2_agent_loaded` | Link owner, attempt, role and environment. The `spawn_agent` helper here is available only in tests. |
| Review | [session/review.rs](../../codex-rs/core/src/session/review.rs) — `spawn_review_thread`, [tasks/review.rs](../../codex-rs/core/src/tasks/review.rs) calls `ReviewSpec::prepare` from [spec_review.rs](../../codex-rs/core/src/tools/handlers/spec_review.rs) | Preserve the standard workflow. For milestones, separate test design from candidate handoff. |
| Registration and invocation | [spec_plan.rs](../../codex-rs/core/src/tools/spec_plan.rs) — `build_tool_router`, [registry.rs](../../codex-rs/core/src/tools/registry.rs) — `dispatch_any_with_state`, `with_updated_function_input` | Restrict tools by role and check the actual action, including nested calls and argument changes by hooks. |
| CLI approval | [spec_workflow.rs](../../codex-rs/core/src/tools/handlers/spec_workflow.rs) — `enabled`, `require_approval`, `ApprovalCheck::check_target` | The check applies under specific conditions for `SessionSource::Cli`. Workers need a separate check against controller policy. See D004. |
| Command approval | [process_manager.rs](../../codex-rs/core/src/unified_exec/process_manager.rs) — `open_session_with_sandbox`, [orchestrator.rs](../../codex-rs/core/src/tools/orchestrator.rs) — `ToolOrchestrator::run`, [approvals.rs](../../codex-rs/core/src/tools/approvals.rs) — `Session::request_approval` | Specification approval leaves a separate command check in place. Depending on policy, the command may be allowed, require another prompt or be denied before execution. |
| Environment selection | [context.rs](../../codex-rs/core/src/tools/context.rs) — `ToolEnvironments`, [turn_context.rs](../../codex-rs/core/src/session/turn_context.rs) — `TurnEnvironment`, [environment_selection.rs](../../codex-rs/core/src/environment_selection.rs) — `TurnEnvironmentSnapshot::resolve_env`, `select_for_child` | Check the attempt binding even with one environment. Losing the selected environment during delegation or recovery must fail the call. |
| Transport and commands | [client_transport.rs](../../codex-rs/exec-server/src/client_transport.rs) — `connect_stdio_command`, [client.rs](../../codex-rs/exec-server/src/client.rs) — `ExecServerClient`, `start_process`, [protocol](../../codex-rs/exec-server/README.md#lifecycle) | Check stdio with the container and specific build. Check the status of long operations after a disconnect. Account for the availability of the saved session and output. |
| Files and patches | [remote_file_system.rs](../../codex-rs/exec-server/src/remote_file_system.rs) and [file_system_handler.rs](../../codex-rs/exec-server/src/server/file_system_handler.rs) — `write_file_checked`, [apply_patch.rs](../../codex-rs/core/src/tools/handlers/apply_patch.rs) — `ApplyPatchHandler` | On both sides, check read, write and patch paths and protection of tests and internal files. |
| Compaction | [session/turn.rs](../../codex-rs/core/src/session/turn.rs) — `run_auto_compact` selects [TokenBudget](../../codex-rs/core/src/compact_token_budget.rs), [Remote V2](../../codex-rs/core/src/compact_remote_v2.rs) or [local compaction](../../codex-rs/core/src/compact.rs). The manual path is in [tasks/compact.rs](../../codex-rs/core/src/tasks/compact.rs) | Check that every path saves a snapshot before compaction or replacement of the context window. |
| Resume | [thread_manager.rs](../../codex-rs/core/src/thread_manager.rs) — `resume_thread_with_history` | Reconcile operations, usage, permissions and Git on startup independently of chat history. |
| Telemetry | [otel_init.rs](../../codex-rs/core/src/otel_init.rs) — `build_provider` | Link attempts to operations and bound the export queue. Reproduce KPIs from SQLite with the exporter disabled. |

## Open questions by stage

| When | What to determine | What it affects |
| --- | --- | --- |
| Before comparing with the pilot | Model profile, available measurements, prices and conditions for an authorized baseline run on sample V0 | Comparability of baseline and final figures |
| Before connecting real execution | How users opt in, where to store the local database and artifacts, how long to retain them and who can access sensitive evidence | Configuration, migrations and cleanup |
| 3 | Can we protect the worktree metadata file, confirm limits and transfer permissions? Do long operations need an independent runner? | If guarantees are unavailable, export a snapshot, recreate the container or explicitly interrupt execution as specified |
| 4–5 | Specific paths, network access, expiration, budget, mandatory manual checks and permission for local integration during the run | Scope of one-time approval. Until approval, Appendix A settings remain examples |
| Before A | Available trusted gateway or limited, temporary model authorization | Whether A can run without passing secrets to child processes |

Possible launch methods and numeric settings remain open. The MOEX L3 converter illustrates testable behavior and falls outside the implementation scope.

## Repository language migration

1. Translate specifications and project documentation under [project D004](../decisions.md#d004-english-repository-content). Keep source attribution, decisions, open items and verification evidence.
2. Update prompts, UI labels, tests and references together. Keep chat and dynamic approval summaries in the user's language.
3. Check repository text, anchors, configuration samples and affected tests. Stage 2 stays on hold.

Completed on 1 January 2027. The translated specification and test profile passed the [repository language checks](validation.md#repository-language-checks). Stage 2 follows in a separate iteration.

## Stage 2 implementation

Base `5b8577e82f3884b8c8e5f8ef5517ba34b8340b3a` includes [PR #3](https://github.com/osoka34/harness-cli/pull/3). Follow [D012](decisions.md#d012-stage-2-recovery-boundary) and the [failure matrix](validation.md#stage-2-recovery-checks). Start each component with tests.

1. [Archive](../../codex-rs/harness/src/archive.rs) prepares and verifies restricted Git snapshots and evidence. It restores to a new directory and removes orphaned refs and artifacts.
2. [Checkpoint storage](../../codex-rs/harness/src/checkpoint.rs) publishes Main Agent and worker checkpoints transactionally with semantic state, technical facts and cursors. The [checkpoint migration](../../codex-rs/harness/migrations/0002_checkpoints.sql) retains older generations.
3. [Operations](../../codex-rs/harness/src/operations.rs) reconcile durable intents against mock runner observations and conditional Git effects. The [runtime migration](../../codex-rs/harness/migrations/0003_runtime.sql) preserves the storage identity and approval cutoff.
4. [Recovery](../../codex-rs/harness/src/recovery.rs) handles startup, deadline and lifecycle triggers. The [failure policy](../../codex-rs/harness/src/failure.rs) derives retry limits from committed events. Independent reviews and regression checks are complete under [D013](decisions.md#d013-recovery-after-partial-writes).

Stage 2 stops here. The next iteration evaluates the isolation guarantees of backend B before connecting any autonomous workload.

### Stage 2 handoff

Check the stage 2 changes and commit them in English under [project D003](../decisions.md#d003-commit-message-language). Push `feat/codex-harness-stage-2` and open a PR against `osoka34/harness-cli:main`. Verify the head revision and changed paths before sharing the link. The user handles the merge.

## Stage 3 implementation

[PR #4](https://github.com/osoka34/harness-cli/pull/4) merged at `b346607479bca544fcb9d7d7954c8463e45a4a61`. Under [D014](decisions.md#d014-isolated-execution-for-stage-3), start with [V2](validation.md#v2) on backend B.

1. Completed the [stdio entry point](../../codex-rs/exec-server/src/bin/harness-exec.rs), [RPC client](../../codex-rs/harness/src/isolation/rpc.rs) and [pinned image](../../codex-rs/harness/docker/README.md). The protocol baseline and image ID are checked before dispatch.
2. Completed [worktree isolation](../../codex-rs/harness/src/isolation/tree.rs) with shared Git plumbing in `archive.rs`. The controller validates snapshots before publishing task and candidate refs together.
3. Completed [Docker enforcement](../../codex-rs/harness/src/isolation/docker.rs) and [session routing](../../codex-rs/harness/src/isolation/mod.rs). The worker pool reserves one verification slot. Every role transition uses a new container.
4. Completed the [live scenario](../../codex-rs/harness/src/isolation/tests.rs), independent review and fault injection. The first run exposed a missing file during transfer. [D015](decisions.md#d015-snapshot-transport-and-recovery-after-rejection) and [D016](decisions.md#d016-interrupted-capture-and-cleanup) cover the corrections and retry cases. See [final results and limits](validation.md#stage-3-isolation-checks).

Stage 3 ended before permissions and project environments. Real autonomous workloads, CLI integration and KPI comparison remain deferred.

### Stage 3 compact image

Completed [D017](decisions.md#d017-compact-executor-image). The [compact image checks](validation.md#compact-image-checks) passed for two workers on the same image. Packaging uses the stripped Linux executable and the pinned Debian slim base. Independent review is complete.

## Stage 4 environment profiles

Completed under [D018](decisions.md#d018-project-environments-in-stage-4).

1. Select an approved profile from trusted configuration. Otherwise use `Cargo.toml` or `pyproject.toml` in the task scope to suggest Rust or Python. Require an explicit selection for mixed or ambiguous projects. Validate the choice against the milestone policy before launch.
2. Keep the compact base available for shell tasks. Prepare minimal pinned images for Rust (rustc, Cargo and linker) and Python (interpreter and package tooling). Reuse each image across matching workers. Record tool versions, image ID and dependency inputs for verification.
3. Share approved dependency files read-only. Give each attempt private, bounded writable storage for Cargo output, Python environments and temporary files. Run clean verification from the recorded revision with the same pinned inputs and fresh writable storage.
4. Run the [profile checks](validation.md#stage-4-profile-checks) alongside V2 and V3. Measure shared and per-task storage separately. Keep the 128 MiB regression budget specific to the compact base.

## Stage 4 implementation

[PR #5](https://github.com/osoka34/harness-cli/pull/5) merged at `966500280f609bb35c98b1b04d27c4446703ddc0`. Follow [D019](decisions.md#d019-stage-4-approval-boundary) and [D020](decisions.md#d020-offline-project-checks). Start with negative tests for each component.

1. Completed the [permission engine](../../codex-rs/harness/src/policy.rs) and [approval ledger](../../codex-rs/harness/src/ledger.rs). The controller rechecks current restrictions, deadlines and usage on restart.
2. Completed [profile selection and input pinning](../../codex-rs/harness/src/environment.rs) and the two [language images](../../codex-rs/harness/docker/Profile.Dockerfile). Each profile passed offline verification on two independent changes.
3. Completed [guarded dispatch](../../codex-rs/harness/src/isolation/guarded.rs), scoped Git exports, isolated test previews, reviewer proposals and interruption. The raw executor is private.
4. V2, V3, language checks and independent review are complete. See [measurements and remaining limits](validation.md#stage-4-verification).

Stop after stage 4. The next stage starts with one task through local integration. Leave CLI integration, autonomous workloads and KPIs outside this change.
