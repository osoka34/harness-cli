# Codex Harness specification

[Product requirements](codex-harness.md) · [Plan](plan.md) · [Validation](validation.md) · [Decisions](decisions.md) · [Roadmap](../roadmap.md)

## Objective

The author supplied `~/Downloads/codex-harness-spec.md` for `harness-cli`. This specification incorporates the complete product requirements and scope by reference to [Codex Harness](codex-harness.md). Preserve the external original. The current iteration covers only stage 4 of Appendix B. Assign implementation to subagents and independent verification to different subagents.

## Starting point

The interactive CLI supports specification-driven work and neutral output. It stores documents under `specs/`, requests approval in chat and restores context. Stage 0 mapped integration points, linked all eight sections to stages and checks, completed the [audit and baseline](baseline.md) and prepared a reproducible A/B/C fixture. It exercised available CLI scenarios and Exec Server and checked Docker API connectivity. The report records measurement limitations and the baseline procedure. [PR #1](https://github.com/osoka34/harness-cli/pull/1) delivered these materials.

## Stage 1 deliverables and scope

- Preserve the author's meaning, terminology, constraints and priorities. Maintain the links, plan, decision log, results and roadmap. Distinguish experimental parameters from approved limits.
- Implement a minimal task loop in a separate Rust/Tokio library with a test backend, controlled clock and explicitly selected test database. Validate the Appendix A profile and reject invalid settings. Keep autonomous execution disconnected from the standard CLI.
- Implement SQLite migrations, a single writer, a bounded queue and atomic updates to state, event log and outbox. Test transition versions, stale attempts, duplicate delivery, persistence on reopen and rollback on failure.
- Test the dependency graph, available slots, path conflicts, separate phases and execution states, significant event delivery, competing budget reservations, usage reconciliation, timeouts and deadlines with synthetic events. Only test KPI formulas on synthetic inputs per D009.
- Use subagents for implementation and independent review. Resolve confirmed findings, rerun checks and record results and limitations.
- Record English commit messages in the shared project decisions. Check the change set, create an English Conventional Commit for stage 1, push the branch and open a PR against `osoka34/harness-cli:main`. Verify the published changes and share the link. The user handles the merge.
- Stop after stage 1. Stages 2–7, real workloads, paid model calls, metrics integration and changes to the original source specification are outside this iteration.

## Repository language change

Use English by default for repository content, including project instructions, system prompts, generated specifications, review drafts, documentation, examples, UI defaults and commit messages. Translate the in-repository product specification in full while retaining the external source and its historical provenance. Preserve decision IDs, requirements, algorithms, test coverage, links, code references and data formats. Keep chat responses in the user's language. Preserve multilingual input support and Unicode test intent. Check tracked files and new project files for remaining Russian text, validate references and run affected tests. Do not rewrite history, publish this translation or start stage 2 as part of this change.

## Stage 2 deliverables and scope

Build on the stage 1 simulator delivered in [PR #2](https://github.com/osoka34/harness-cli/pull/2). Implement persistence and recovery under §§ 4 and 6, Appendix B stage 2 and checks [V4](validation.md#v4) and [V6](validation.md#v6). Use controlled time, a mock executor, disposable Git repositories and explicitly selected local storage.

- Capture controller-owned technical state, agent-provided semantic progress, permitted Git changes and verified evidence for the Main Agent and workers. Publish pointers atomically in SQLite after verifying objects and hashes. Preserve earlier valid checkpoints, report stale or missing information and support verifiable orphan cleanup. Leave user changes, HEAD and index intact.
- Restore assignments, pending work, cursors, outstanding operations and the next step. Reconcile live operations, Git effects, actual usage, policy validity and deadlines before resuming scheduling. Fence stale owners and attempts. Avoid duplicate execution, charges and branch updates. Pause ambiguous irreversible work and keep unfinished reviews open.
- Exercise checkpoint triggers, deadline handling and interruption cases from V4 and V6, including a failure between Git object creation and SQLite publication. Test first, independently review changes, resolve confirmed findings and record evidence and limitations in English.
- Check the stage 2 changes, create an English Conventional Commit, push `feat/codex-harness-stage-2` and open a PR against `osoka34/harness-cli:main`. Verify the published revision and file list and share the link. The user handles the merge.
- Stop after stage 2. Keep the standard CLI disconnected. Stages 3–7, real autonomous workloads, paid calls, KPI integration and changes to the external source are outside this iteration.

## Stage 3 deliverables and scope

Implement one isolated execution backend under § 2, Appendix B stage 3, D003 and [V2](validation.md#v2). Evaluate B first using the fork's Exec Server over private stdio. If it requires substantial rework, document the gap before implementing A. Pin the client, executor and image. Keep the selection explicit and fail closed on unsupported capabilities, binding loss or transport failure.

- Use disposable local Git fixtures, separate linked task worktrees outside the main checkout and unprivileged Docker environments. Protect Git metadata, credentials, control sockets, other workers and the host. Enforce and verify CPU, memory, process, disk and network limits. Block launch when a mandatory limit cannot be met.
- Keep the shared executor image small. Package only the executor, necessary runtime libraries and tools for the supported fixture. Keep compiler toolchains, source checkouts and build caches out of the image. Avoid multi-gigabyte Docker builders for packaging. Measure the shared image and per-container writable layer and repeat the live isolation checks.
- Bind the task, attempt, role and session to the environment. Cover process start, stdin, streaming, status, exit, termination, file operations and owned cleanup. Preserve unfinished work. Prove a disconnect cannot cause host execution or a backend switch.
- Verify isolation with two simultaneous tasks, revoke the old writer before a read-only reviewer handoff and run independent clean verification against the recorded revision with the worker pool full. Exercise failures, document evidence and limitations, and have independent subagents review the implementation and fixes.
- Stop after stage 3. Leave ordinary CLI behavior unchanged. Use dummy data only. Defer the full permission engine, live autonomous workloads, second backend and metrics integration to later stages. Keep the external source unchanged.

## Stage 4 deliverables and scope

Implement § 3, Appendix B stage 4, [V3](validation.md#v3) and [project environment profiles](plan.md#stage-4-environment-profiles) under D018 on the stage 3 Docker backend. Use a controller-facing approval API and disposable local fixtures.

- Present one milestone request with the scope, outcomes, actions, paths, network destinations, limits, duration, stop conditions and publication terms. Persist the approved policy, version, hash, expiry and sanitized decisions. Recheck current restrictions and usage on restart. Ten routine reads and a session restart within approval require no additional prompt.
- Intersect host, organization, project, milestone, task and role restrictions. Enforce the role matrix, strict numeric bounds, denial precedence, default denial and separation of local integration from publication. Return ALLOW, DENY or REQUIRE_APPROVAL before dispatch. Show the delta, affected tasks and duration for authorized extensions, deduplicate requests and preserve the previous scope on refusal. Reject stale or expired approval and support explicit revocation during execution with interruption and state preservation.
- Enforce the policy in the isolated execution path. Protect immutable acceptance tests and separate reviewer proposals. Disable uncontrolled channels. Exercise V2 and V3 negative cases including bindings, tool routes, protected paths and forbidden network access. No fallback to the host.
- Support compact base, Rust and Python profiles with trusted selection, manifest detection, explicit overrides and pinned inputs. Share read-only dependencies, isolate writable output and verify small projects offline in fresh containers. Measure footprint and retain the compact base check. Follow the [profile checks](validation.md#stage-4-profile-checks).
- Test first, use subagents for implementation and separate review, address confirmed findings and record results and limits. Stop after stage 4. Keep the ordinary CLI, its approvals and the external specification unchanged. Exclude real autonomous workloads, live model calls, actual publication or deployment, the second backend and KPI integration.

## Open details

Decide how users enable the mode, where real artifacts persist, how long they are kept and who can access sensitive evidence before integrating those capabilities. Defer real workload decisions to the relevant stages of the plan.