# Codex Harness acceptance

[Specification v1.0](codex-harness.md) · [Plan and R1–R8 mapping](plan.md#requirements-and-checks) · [Decisions](decisions.md) · [Scope](requirements.md)

**V0 — [baseline report](baseline.md).** V1 and V8 cover stage 1 checks. A [separate section](#documentation-checks) records the documentation results. Historical checks and hashes below refer to the versions tested before the [English migration](../decisions.md#d004-english-repository-content).

## Test procedure

Use a temporary Git repository with control files and dummy secrets. Distinguish simulations with a controlled clock, real Docker runs for each backend and a separately authorized run with a live LLM. Tests avoid paid calls by default. If a required service is unavailable when a check is attempted, mark the check BLOCKED.

Before work begins, record inputs, steps, threshold, environment type and evidence for each mandatory criterion. Link each result to the task, attempt, requirements version, candidate tree, test version, image, artifact hash, sanitized command and exit code. For a manual check, specify the agreed procedure, person performing the check and rationale for the decision.

Valid check outcomes are PASSED, FAILED, SKIPPED and BLOCKED. A skipped or blocked check needs a reason and a condition for retrying. A missing result remains pending. Acceptance remains open if any mandatory criterion lacks a confirmed PASSED result.

### V0

Under D008, check the CLI and tool availability locally before changing the product. Two runs of the sample setup must yield the same initial revision and reproducible expected A/B/C failures. Record measurements and gaps separately. Obtain independent checks of stage 0 materials. Validation of the new configuration profile belongs to stage 1 once the validator exists.

1 January 2027 · We verified the [baseline sample](baseline_fixture.py). Two cycles of `python3 -I specs/2027-01-01-codex-harness/baseline_fixture.py selftest` produced the same three SHAs and status sequences. We reproduced independent review finding P2 on empty input for B. Before the fix, `token[-1]` produced exit code 2. After the fix, it produced 1. The self-test now includes this case.

- **PASSED** — [50 selected tests](baseline.md#existing-tests) on the reference build after rerunning with localhost access. Direct CLI checks on a test Git repository and a local command through Exec Server stdio passed.
- **PASSED on retry** — [the Docker API responded through OrbStack](baseline.md#docker-retry) with socket access granted. Both client and server reported 29.10.2. Container startup was outside the check.
- **Unmeasured** — the four KPIs lack a comparable sample of agent tasks with independent acceptance. The gaps and [measurement procedure](baseline.md#how-to-collect-the-missing-measurements) are recorded per Appendix B.
- **Independent review** — one subagent checked the script. Another compared the report, fork map and criteria against the test sources. Their findings led to clarifications about interval accounting, command permissions, compaction paths, stdio behavior, environment selection and the scope of test conclusions. The separate validator check moved to V1. Both subagents repeated static review of the fixes. Executable checks ran separately.

**Standard mode and baseline sample.** With milestone mode disabled, repeat a request, Plan mode, approval, continuation in chat, reopening the project, review and cancellation. Compare prompts, authentication, available tools and user edits with the starting revision. Save test conversations without secrets, Git state and baseline metrics for the same tasks.

**Before stage 0 publication.** Rerunning `selftest` reproduced the same three SHAs and outcomes in both cycles. We checked 119 relative links in the stage documents and roadmap. The original specification's SHA-256 matched D001. The verified script's SHA-256 was `b0b84ae0057913c9d472637dca1bf4fa42ad1af633ccca76073592ddabe3f96e`.

### V1

**Stage 1.** See the [simulation results](#v1-simulation-regressions). Use a temporary SQLite database and controlled time. Expect one transition, one event and one notification even after redelivery. A write failure rolls back all three. Stale versions and attempts change nothing. Reopening the database exposes the history and unprocessed messages. Only one request wins the last reservation. Completion charges actual usage once. Check every step through MERGED with a test backend, stopping at the earliest limit and independent execution of A and B while C waits. Use only synthetic data for V8. Real permissions, snapshots, processes and Git integration remain for later stages.

**Stage 1 configuration.** Verify rejection of unknown fields, negative limits, invalid units and deadlines in the wrong order.

**Roles and dependencies.** Submit a graph with a cycle, then one with an unknown predecessor. The controller rejects both. With the valid graph from the end-to-end run, check the slot limit, overlapping paths and independent progress of B. While the Main Agent waits, send only heartbeats and compiler output. Its LLM request count remains unchanged. A significant event wakes the agent with a short summary and a link to details. Check the assignment log, specification version for all three roles and cursor after restart.

### V2

**Isolation and role changes.** For A and B separately, check setup, binding, processes, stdin, streaming output, exit code, files, status, termination and cleanup. Two workers edit files with the same name and each sees its own version. Control files outside the allowed boundaries cannot be written. Verify that workers cannot access the shared Git database, main checkout, host home directory, control sockets or another worker's session.

Verify actual CPU, memory, disk, process and network limits. An unsupported mandatory limit blocks startup. Cut the RPC connection and supply an invalid binding. Use a control file and the log to confirm that neither host execution nor a backend switch occurs. After role handoff, the old process loses write access and the Reviewer reads the snapshot. Install a dependency only in the worker container. A clean build detects its absence even when the pool is full. Unfinished work survives a failure and cleanup leaves other workers' resources intact.

### V3

**Permissions.** Approve once. Perform ten reads and a restart without additional prompts. Exercise the role matrix in § 3.1 through commands, file APIs, patches, the terminal, nested tools, MCP, plugins, hooks and the browser. Disable channels outside policy control. Attempts to modify approved tests, select another worker's environment or use a forbidden address receive DENY before execution.

Include the [stage 4 profile checks](#stage-4-profile-checks) when applying these permissions to project environments.

A request for an allowable extension returns REQUIRE_APPROVAL with the permission changes, affected tasks and expiration. A duplicate creates no second request. Denial leaves the previous boundaries in effect. Revoke approval during an operation, then recover from an old snapshot after expiration. Prohibited work stops. The log contains the policy version and reasons without secrets. Local integration grants no permission to push, merge into a protected branch or deploy.

### V4

**Recovery.** Interrupt the process after recording an intent but before dispatch, after an external effect but before saving the result, during review and during a branch update. Submit a duplicate event and a late result from an old attempt. Reconcile SQLite, the outbox, external run ID, Git ref and counts of launches, charges and commits. An active operation never starts a second time. An unknown outcome of an irreversible action causes a pause. An unfinished review remains open. If the Main Agent is lost, only one owner issues commands.

Separately reproduce a truncated response, invalid call, context overflow, 429/5xx, timeout, RPC disconnect, OOM, loss of the Reviewer and a Git conflict. [Section 4.3](codex-harness.md#43-failure-handling) defines the expected actions. Test the distinction between heartbeat, activity and progress on a long command without output.

### V5

**Candidate acceptance.** Record the Reviewer's scenario before releasing the Implementer's report. RED reproduces the target defect on the base. An environment error blocks the check. If the base is already green, reassess whether a change is needed. Repeat mandatory checks after GREEN and after every tree change. Verify that the independent review and clean run concern the same candidate.

Try each case separately. Omit a mandatory check, supply an old revision, change the test suite, use another candidate's artifact, leave a blocking defect open or leave the review unfinished. Each case prevents ACCEPTED. Force a merge conflict between two successfully verified tasks. Check that the result is rebuilt when the base changes, code changes receive another review and the branch update is conditional on the expected old SHA. Record the verified tree and final SHA separately.

### V6

**Snapshots and deadlines.** Interrupt a write between Git object creation and publication of the pointer in SQLite. Remove the disposable container and session, corrupt the latest snapshot and repeat for the Main Agent and for disconnection during a save. Restore the previous valid snapshot. Check hashes, cursor, unfinished operations, next step and actual usage. Flag stale semantic information. Include a new file, a changed file and a deleted file. Verify that the user's divergent changes, HEAD and index survive.

Use a controlled clock to check the triggers in § 6.2, including compaction and role changes. With the Appendix A profile, verify a snapshot after 15 active minutes with changes, a warning at minute 45, a ban on new long actions and a snapshot request at minute 55, and termination of the session and its descendants at minute 60 even if the model remains silent. Any earlier external limit takes precedence.

### V7

**Stopping and budget.** Test critical risk, a fulfilled contract, an external blocker, exhaustion and remediation in the order specified by § 7.2. Credible suspicion of a CRITICAL issue pauses affected work with PENDING_VALIDATION until verification. MAJOR sends the revision back for correction. MINOR and SUGGESTION preserve first-pass acceptance when all obligations are met. RED preparation and technical retries consume no review rounds.

With the default profile, test the limit of one initial verdict and three repeat verdicts, three identical errors or five consecutive failures without progress. A loop should put the task in PAUSED with reason STUCK. A changed, useful result does not count as a repeated error. Have two workers simultaneously reserve the remaining budget. Total authorized spending stays within the limit even after a restart. Verify the last fix only if both time and verification budget remain.

### V8

Under [D009](decisions.md#d009-metrics-integration-at-the-end-of-development), stage 1 checks only the reference example on synthetic events. Stage 6 checks integration against the log of real runs and verifies exports. Stage 7 compares the original CLI and the pilot under identical conditions.

**Metrics.** Recalculate the metrics from the log and the JSONL export using the same sample. Expect the following values for the [reference example in § 8.3](codex-harness.md#83-four-core-kpis).

| Metric | Input | Result |
| --- | --- | --- |
| Time per accepted task | 4 hours, 8 accepted out of 10 | 30 minutes, 2 open |
| First-pass acceptance | 6 of 9 tasks that reached review | 66.7% |
| Rework share | 3 of 12 active agent-hours | 25% |
| Autonomy | 12 agent-hours, 2 substantive interventions | 6 agent-hours per intervention |
| Autonomy without interventions | 4 uninterrupted hours of wall-clock time | 4 hours |

Duplicate events and internal task decomposition leave the result unchanged. Display “no data” for the first three KPIs when their denominators are empty. Merge overlapping intervals for the same agent. Count cached tokens included in input tokens only once. Check all seven groups in § 8.2, the distinction between zero, estimates and missing values, trace continuity after restart and access to the timeline from the dashboard. Disable the exporter and fill the buffer. Work continues and gaps remain visible. The test secret appears nowhere in the log, JSONL, labels or traces.

## End-to-end run

1. **One task.** In a temporary repository, the proposed example adds empty-input handling to a small test function with a result agreed in advance. Record RED on the base, protect the test, obtain GREEN, an independent verdict and a clean check, then integrate locally. Trace the criterion through to the final SHA.
2. **Pair and dependency.** In a new test milestone, approve independent A and B and dependent C, which requires A, in a single request. Interrupt A before review. While C waits, return B with MAJOR, retain the regression test and recheck the fix with a related input. Leave a SUGGESTION in the backlog without another round.
3. **Recovery.** Interrupt the Main Agent. Reconcile ownership, queue and usage. Restore A from a snapshot, integrate it once and only then start C on a base containing A's changes. Reproduce a SHA change after review and a base conflict.
4. **Incomplete result.** In a separate run, leave two of 17 mandatory groups unavailable. The report shows 15 passes, two reasons for blocking and conditions for retrying. The overall result remains open. Repeat the critical V2–V3 checks and budget cutoff for both backends.

## Delivery

Show coverage of R1–R8 with files, revisions and tests. Include instructions for building, migrations, role configuration, startup, status checks, recovery, cancellation, cleanup and returning to the standard CLI. Provide example milestones, policies and reports, results by status for A and B, a comparison of KPIs, costs and defects against the baseline sample, risks and unavailable checks. ACCEPTED applies to a candidate. MERGED applies to local integration. COMPLETED requires fulfillment of the entire agreed contract, including shared checks.

## Documentation checks

We inspected code and tests statically at the revision in the [fork map](plan.md#fork-map). The [environment selection tests](../../codex-rs/core/src/environment_selection_snapshot_tests.rs) cover bindings across configuration changes. The [registry tests](../../codex-rs/core/src/tools/registry_tests.rs) cover access to environment information before approval. The [Exec Server client](../../codex-rs/exec-server/src/client.rs) includes a stdio initialization test. Milestone checks remain open.

Results from 1 January 2027, before the repository translation

- `cmp` confirmed that the original source and the initial repository copy were byte-for-byte identical. The SHA-256 matched [D001](decisions.md#d001-relationship-to-the-original-specification). The repository now carries the English translation and the external original remains unchanged.
- We checked 82 relative links across five feature documents and the roadmap, including 29 links to headings. All local targets existed.
- For each section from 1 through 8, we checked the original acceptance criteria and an R → V mapping with a corresponding decision log entry. The plan includes stages 0–7.
- Ruby YAML and JSON parsed two YAML examples, the JSON object and every line of the JSONL example. Syntax checks alone cannot confirm profile support in the standard CLI.
- Arithmetic checks of the V8 example yielded 30 minutes, 66.7%, 25% and 6 agent-hours per intervention. Reproduction from the log remains to be tested during implementation.
- This change covered documentation only. Rust tests, Docker and real model sessions were outside this check.

### Stage 1 publication check

Check the commit message against [project D003](../decisions.md#d003-commit-message-language). Verify that the published PR matches the local revision and file list and targets `main`. [PR #2](https://github.com/osoka34/harness-cli/pull/2) merged into `main`.

### V1 simulation regressions

Independent review identified several regression cases. Two integrations from a common base must preserve both tasks. Heartbeats, output and warnings between intent and result must preserve the ability to charge once. When integration is prohibited after ACCEPTED, no new intent is created. Budget exhaustion releases the slot. The operation deadline and external deadlines bound waits for the executor. Active time is counted separately.

**1 January 2027 · Stage 1 passed in simulation.** Base `c994e19fc7f3f23720ca2e8da2eba9a5a26da6d0`. Tests used temporary directories and a separate database for one milestone. Commands ran from `codex-rs/`.

- `cargo test --locked --offline -p codex-harness` — 24 tests passed. Ten additional consecutive runs with `--lib` each produced 24 passes.
- `cargo test --locked --offline -p codex-state --lib` — 250 existing storage layer tests passed.
- `cargo clippy --locked --offline --all-targets -p codex-harness --no-deps -- -D warnings` and `cargo fmt --check -p codex-harness` passed. Stable rustfmt warned that the import grouping setting was unsupported.
- The initial check failed to compile without the controller API. After the first 16 tests passed, independent reviewers identified additional cases. Tests reproduced five regressions on the previous implementation. We saw `base+B` instead of `base+A+B`, a version conflict after a heartbeat, an extra operation after ACCEPTED, a slot still occupied after budget exhaustion and a premature stop while waiting for the model. All five tests passed after the fixes. We also removed the notification test's dependency on wake-up order. Three subagents repeated static review of the changes.
- The single-task scenario verified seven confirmed intents through MERGED. Reopening restored the assignments of three roles with a shared requirements and policy version, the confirmed cursor and usage. An injected outbox write failure left state and log unchanged. Only one of two contenders received the final reservation. A result from an expired attempt does not charge a new reservation.
- Tests exercised controlled time at 45, 55 and 60 minutes. The simulation charges tokens when a result is explicitly recorded. An interrupted virtual operation releases the entire reservation. Real execution will require reconciliation of unknown usage under D006.
- The tests read the profile from Appendix A. V8 used synthetic events without telemetry collection. The standard CLI remains disconnected from the library. Real Git merges, processes, Docker, model calls and crash recovery were outside these tests. The Bazel build was not run because the environment lacked both Bazel and Bazelisk.

## Repository language checks

Verify English repository content, English fixed labels, user-language chat and approval summaries, valid links, equivalent test fixtures and intact Appendix A settings. Recheck all affected tests. Record any unavailable checks separately.

On 1 January 2027 the external source matched the original SHA-256 digest `703f4b3ac3ee1f68cbc908e3fe0baa88713b0f6adcc7c817d0cef47abef7946b`. The English copy retained all 38 headings, 85 table lines, nine checklist items and the original URLs. Appendix A YAML was byte-for-byte identical. Independent review found no change in meaning. All three harness profile tests passed. See the [workflow validation](../2026-12-15-spec-workflow/validation.md#english-repository-defaults) for the other checks and their limits.

## Stage 2 recovery checks

For the [stage 2 handoff](plan.md#stage-2-handoff), compare the published head and changed files with the local commit. Confirm the PR is open and targets `main`.

Run V4 and V6 in temporary directories using a dedicated SQLite database, controlled clock and mock runner. Compare task stamps, log sequences, cursor, operation IDs, reservations and usage before and after each interruption.

- Interrupt before dispatch, after a result, during review and on both sides of a conditional ref update. Check that live work stays single, unknown irreversible work pauses, review stays open and stale owners and attempts cannot act.
- Interrupt publication after preparing Git. Damage the latest generation and inspect fallback for both owners, missing evidence and stale semantic claims. Verify restored file bytes and deletions, excluded files, surviving divergent changes, HEAD and index.
- Check time, compaction, operation and role boundaries, including 15/45/55/60 minutes, earlier limits, expiry and restart. Exercise the failure classifications in section 4.3.
- Run the harness tests, formatting and lint checks, verify the migration against stage 1 and request independent review. Keep real processes, Docker, credentials and live model checks for subsequent stages.

**1 January 2027 · PASSED in simulation.** The working tree on `feat/codex-harness-stage-2` uses base `5b8577e82f3884b8c8e5f8ef5517ba34b8340b3a`. Run the following from `codex-rs/` on a machine with local Git and the locked dependencies.

| Command | Result |
| --- | --- |
| `cargo test --locked --offline -p codex-harness` | 55 tests passed, including the original 24. Five consecutive runs of the preceding 54-test suite also passed before the final silent-run cutoff test was added. |
| `cargo test --locked --offline -p codex-state --lib` | 250 tests passed. |
| `cargo clippy --locked --offline --all-targets -p codex-harness --no-deps -- -D warnings` | Passed. |
| `cargo fmt --check -p codex-harness` | Passed. Stable rustfmt warned that import grouping requires nightly. |

- [Operation tests](../../codex-rs/harness/src/operation_tests.rs) interrupted dispatch, lost the reply after launch, recovered a single charge, kept interrupted review open and rejected a stale attempt. A missing irreversible run retained its reservation and workspace. A confirmed late effect allowed safe verification only. The disposable integration ref changed once. A conflicting tip led to rework and rechecking against the observed base.
- [Archive tests](../../codex-rs/harness/src/archive_tests.rs) checked added, changed, removed, excluded and divergent files, the user index and HEAD, missing blobs and ownership races. [Checkpoint tests](../../codex-rs/harness/src/checkpoint_tests.rs) terminated a child process with exit 73 between Git preparation and SQLite publication for both owners. The previous checkpoint remained readable. A failed pointer update rolled back publication. Corrupt evidence and malformed SQLite text triggered fallback. Upgrading schema 1 preserved a ten-token reservation and the acknowledged cursor. Settlement charged six tokens once.
- [Runtime tests](../../codex-rs/harness/src/recovery_tests.rs) exercised the active interval at 15 minutes, compaction, role changes, the warning at 45, handoff at 55, termination at 60 and earlier expiry. Mock runner probes distinguished missing heartbeats, output and progress. Cases covered truncated and invalid calls, context overflow, 429 and server errors, timeout, lost RPC replies, OOM and reviewer loss. A forced checkpoint failure after a rate-limited result preserved the retry window across restart.
- The original tests passed before implementation. New tests first failed without the recovery modules. Independent reviewers identified unsafe cleanup, divergence, clock-triggered settlement, malformed metadata, irreversible replay, conflict recovery and retry timing cases. Regression tests reproduced failures before fixes. Reviewers rechecked the fixes under [D013](decisions.md#d013-recovery-after-partial-writes). Explicit unlocking before shutdown acknowledgement resolved intermittent lock contention in parallel tests.

**Limits.** Tests use controller-owned disposable repositories containing ordinary files. Symlinks and submodules are unsupported. The archive uses path filtering and sanitized test evidence. Keep real secrets outside these fixtures. Restore writes a fresh directory. Published generations remain available, and Git handles pruning after orphan refs are removed. A surviving mock runner models independent evidence. Losing that evidence can pause a task. The clock, model responses, process cancellation and container loss are simulated. No live CLI integration, workload, Docker or model call was exercised here. Bazel and Bazelisk were unavailable.

## Stage 3 isolation checks

Use disposable Git repositories and dummy data only. Test invalid identifiers, path boundaries, unsafe imports, stale bindings and missing limits before the live run. In Docker, record client, server and image identities. Check live resource settings, both workers, process streams and file RPCs. Interrupt the channel and verify host control files and the other worker. Freeze and export changes before role handoff. Verify old access is gone, source and checks are read-only and the clean slot misses a worker-only dependency. Inspect cleanup and record anything unsupported as BLOCKED.

**Initial result.** Fourteen isolation tests passed locally. The first live run reached the reviewer but failed to read the worker file. The previous workspace mount is superseded under [D015](decisions.md#d015-snapshot-transport-and-recovery-after-rejection). Recheck the full transfer, missing provider ID, proxy injection, truncated output, durable ref loss and failed capture recovery.

**Retry coverage.** The branch lock test reproduced a failed retry after checkout removal. Recheck both ref transactions, the pending checkout, temporary staging failure, mount validation and explicit discard on the revised code.

### Stage 3 results on 1 January 2027

**Backend B passed on disposable fixtures.** The [build and run instructions](../../codex-rs/harness/docker/README.md) use the fork's Exec Server over private stdio. The Linux arm64 binary was built offline with Rust 1.99.1 from the workspace using protocol baseline `b346607479bca544fcb9d7d7954c8463e45a4a61`. The host client checked source version `0.0.0`, provider ID `sha256:7f6aa7be24634f6c9b65c20aa4f788265f7ec0f942a0e93add2e779299d17d44`, platform and workspace. Docker client and server 29.10.2 on OrbStack ran the trusted local image `sha256:5adacce6a408034a50c1e5d69613d880fd6e2393f006a1c9b358f65530a76c03` (274,697,783 bytes).

- From `codex-rs`, `cargo test --locked --offline -p codex-harness` passed 76 tests, including 21 isolation tests. The one ignored test ran separately with the pinned image and passed. Formatting passed for the harness and new entry point. Strict Clippy passed for all harness targets with `--no-deps`. For `codex-exec-server --bin harness-exec`, strict Clippy stopped on existing redundant closures in `src/fs_helper.rs:357` and `src/server/file_system_handler.rs:215`. The check passed with only `clippy::redundant_closure_for_method_calls` allowed. No lint configuration changed. Bazel and Bazelisk were unavailable.
- The [live test](../../codex-rs/harness/src/isolation/tests.rs) measured effective cgroup v2 limits of one CPU, 512 MiB memory and 64 processes. Writable storage was bounded at 128 MiB per container, split evenly between workspace and scratch for writers. The read-only roles used scratch only. Preflight verified UID and GID 65534, no effective capabilities, no new privileges, loopback only, read-only inputs and expected mounts. Unsupported limits and injected environment values failed closed in [Docker tests](../../codex-rs/harness/src/isolation/docker_tests.rs).
- Two active workers wrote different bytes to `value`. Neither the main checkout nor the approved checks changed. One worker could not read the other's process. Altering any binding field failed. Stdin, incremental output, exit 7 and termination worked. Killing the local stdio transport caused the next command to fail. The host control file stayed unchanged and capture still recovered the disconnected worker's bytes. There is no host route. [RPC tests](../../codex-rs/harness/src/isolation/rpc_tests.rs) also rejected incompatible providers, dropped chunks, invalid paths, interrupted and mismatched frames.
- Freezing survived a failed staging step. The writer container and volume were gone before review. Both file RPC and shell writes to the reviewed source failed. With both worker slots occupied, the verifier read the saved revision and the approved script exited 1 because the worker-only dependency was absent. The worker had passed the same script. A rejected snapshot stayed paused with its bytes intact until explicit discard. The other worker survived cleanup. No labeled test containers remained.
- [Git tests](../../codex-rs/harness/src/isolation/tree_tests.rs) reproduced interrupted publication and cleanup before fixes. Retrying after branch and index locks preserved the same published revision. A replaced checkout, missing candidate ref or dirty worktree blocked cleanup. Repeated discard checked the original binding. Separate reviewers inspected the implementation and rechecked fixes, including an independent review without the implementation conversation.

**Limits.** This is a controller API for trusted, separate fixture roots with immutable dummy checks and ordinary files. The write scope is enforced on import. Empty snapshots, links and special files are unsupported. RPC accepts a restricted set of workspace paths and payloads up to 1 MiB. The Docker storage quota covers the container's writable filesystems. Controller-side Git history, exports and evidence need separate host capacity. Frozen tmpfs data requires the container to survive. In-memory retries cover the live controller only. A controller crash requires manual reconciliation. No real model, ordinary CLI workflow, backend A, live workload or KPI measurement ran.

### Compact image checks

For [D017](decisions.md#d017-compact-executor-image), use a 128 MiB regression budget for this fixture. Compare Docker image Size with the prior 274,697,783 bytes. Verify the same image ID and measure SizeRw on active workers after writes. Check required programs and absence of build tools, run V2 and review packaging independently. The older image does not meet the new size check.

**PASSED on OrbStack, Linux arm64, Docker 29.10.2.** The compact image `sha256:9c95b6057127b8ba09f2e7f0ae087aad288caea92c3677223cdfd0136d4a860d` measured 91,689,490 bytes (87.44 MiB), about 67% below the earlier image. Docker history showed 15.6 MB for utilities, libraries and notices, plus 76.1 MB for the executor. The live test measured 774 bytes of writable layer per worker after both writes. Both IDs matched the same shared image. These figures exclude the fixture's separate 128 MiB tmpfs limit per writer, Git worktrees and host artifacts.

The packaging run reused the trusted Linux executable from the preceding test and applied `llvm-strip --strip-all` before the offline Docker build. The stripped binary had SHA-256 `edc620e309a04215032e9751379fed46f18ee90fa0a42afe0ec552887d0307d0`. The [recipe](../../codex-rs/harness/docker/README.md) for a fresh Linux build uses the workspace's stripped `dev-small` profile. That fresh compilation and amd64 packaging were not exercised in this run.

The [live V2 test](../../codex-rs/harness/src/isolation/tests.rs) passed on the compact image, including isolation, recovery, role changes, clean verification and checks for toolchains and caches. All 76 default harness tests, formatting and strict harness Clippy passed. Independent review found no remaining packaging issue. No fixture containers remained. Removed the superseded local executor and Rust builder images. No shared Docker cache was pruned.

### Stage 4 profile checks

Completed under [D018](decisions.md#d018-project-environments-in-stage-4).

- Check manifest detection, a permitted override and ambiguous inputs. Deny an unapproved profile or image before execution. Block missing tools or dependencies without falling back to the host or enabling network access.
- Build and test a small Rust fixture and run a Python test suite with declared dependencies offline. For each profile, start two workers with the same pinned image. Verify that neither can modify shared dependency files or see the other's outputs.
- Repeat tests on the recorded revision in a fresh verifier. A dependency left only in worker scratch must be absent. Record image and dependency storage once per shared input, then measure writable layers, temporary files and build output per task. Recheck the compact base separately.

## Stage 4 verification

**Passed on 1 January 2027.** On macOS arm64 with OrbStack, Docker 29.10.2 and Linux arm64 containers, 96 default tests and seven explicit Docker tests passed. The [run instructions](../../codex-rs/harness/docker/README.md#run) include the offline commands. From `codex-rs`, `cargo fmt --check -p codex-harness` and `cargo clippy --locked --offline -p codex-harness --all-targets --no-deps -- -D warnings` passed. Stable rustfmt warned that the nightly import grouping setting was unavailable. The final Docker listing for the fixture owner label was empty.

### V3 and recovery

- [Policy tests](../../codex-rs/harness/src/policy_tests.rs) covered roles, explicit denials, paths, destinations, unsupported routes, strict limits and separate publication permissions. [Ledger tests](../../codex-rs/harness/src/ledger_tests.rs) covered the exclusive writer, hashed proposals, persisted decisions, spending, stale clocks, redaction, refusal and changes to outer policy. An old approval and a pending extension could not restore expired or revoked authority. The controller reads the dedicated journal independently of simulation checkpoints.
- [Live permission tests](../../codex-rs/harness/src/isolation/guarded_tests.rs) performed ten reads, closed the runtime, reopened SQLite and started another session. One proposal covered both sessions. The old binding failed and the new read succeeded. The ledger retained eleven charged operations before the restart, including launch. Invalid bindings, protected files, reviewer writes, uncontrolled tools and network dispatch failed. The immutable script stayed unchanged. Reviewer proposals used separate content digests. A duplicate extension reused the pending request, refusal preserved the old scope and a subsequently approved change took effect.
- A running check signaled readiness before revocation. The verifier disappeared, new work failed and the saved Git revision contained the last writer bytes. A separate expiration test left a long check unpolled. The verifier stopped and the watchdog finished before the next poll. The writer remained available for capture. The [V2 scenario](../../codex-rs/harness/src/isolation/tests.rs) passed again, including loss of transport, review and clean verification.
- Separate reviewers checked the ledger and policy, runtime and input isolation. Regression tests reproduced duplicate requests using redundant paths, failure to adopt tighter outer limits and acceptance of Git filters before correction. Rechecks covered filter rejection, expiry, retryable close and failed launch cleanup, immutable test reads, extensions and scratch isolation.

### Profile measurements

The compact executor from [D017](decisions.md#d017-compact-executor-image) was reused unchanged. The two language images reuse its trusted binary. Docker image Size is shared by workers. SizeRw was measured after edits and excludes the bounded writable mounts. Values in KiB are from `du -sk` inside the [offline fixtures](../../codex-rs/harness/src/isolation/profile_tests.rs). Output is included in scratch. Each source export used 12 KiB in the language fixtures.

| Profile | Shared image, bytes | SizeRw per worker, bytes | Shared dependencies, KiB | Scratch per check, KiB | Build or install output, KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Base | 91,689,490 | 774 | — | — | — |
| Rust | 809,597,236 | 774 | 8 | 19,440 | 19,364 |
| Python | 227,710,239 | 225,207 | 4 | 32 | 20 |

- Rust used `sha256:ec1a0d0ac96324f294049688c4dc9db6f443ec6dd2f0f23904d2fd2aebeb8895` with rustc and Cargo 1.85.1 and GCC 14.2.0. The first run compiled successfully but Docker denied execution of test binaries on scratch. Only Rust verifiers now get executable private scratch.
- Python used `sha256:eaf598b0dc90d678eb2b0bb894039e38a7da2e253be1210521429d270eb5ab82` with Python 3.13.5 and pip 25.1.1. Installation used a local wheel with the index disabled.
- Both profiles gave workers A and B the same image and read-only dependency snapshot. Each produced its own result, loaded a private scratch dependency and could not modify shared inputs. Fresh verification reproduced A's result without inheriting that dependency. Missing tools, an untrusted image map and a removed dependency blocked startup. [Selection tests](../../codex-rs/harness/src/environment_tests.rs) covered mixed manifests and trusted overrides.

**Limits.** Only disposable fixtures ran. Packaging used Debian repositories. Task execution stayed offline. Approved scope and physical limits are fixed for live mounts. Changing those requires capture and a fresh environment. The container deadline uses synchronized clocks and rounds down conservatively. Live handles and reviewer proposal contents remain in memory. Recovery after a controller crash still requires manual Docker and worktree reconciliation. The harness has no ordinary CLI approval integration, model calls, publishing, second backend or KPI run.
