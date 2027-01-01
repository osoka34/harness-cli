# Codex Harness decisions

[Requirements](requirements.md) · [Project decisions](../decisions.md)

## D001. Relationship to the original specification

1 January 2027 · Accepted · Agent chose the format

The user supplied a complete specification outside the working copy. `requirements.md` defines the scope of the documentation work. The linked `codex-harness.md` contains the product requirements. A link to a local file in Downloads would leave other checkouts without access to the specification. The repository must therefore contain the full requirements.

The initial copy included the entire v1.0 source. The SHA-256 of that source was
`703f4b3ac3ee1f68cbc908e3fe0baa88713b0f6adcc7c817d0cef47abef7946b`.
This checksum records the original text at the time of verification. Under [project D004](../decisions.md#d004-english-repository-content), the repository now contains an English translation. The external original remains unchanged. Each run will have its own versions and hashes for policy, tests and code.

## D002. Control and execution

1 January 2027 · Accepted · User decision in the specification, §§ 1, 4

The Main Agent makes planning and failure-handling decisions. The Implementer changes the code. The Independent Reviewer derives criteria independently and checks the result. Rust code controls transitions, budgets, the event queue and external actions. It can wait for an event without making model requests and reject a stale command after a restart. Recovery requires no fourth LLM role.

## D003. Two ways to isolate execution

1 January 2027 · Accepted · User decision in the specification, § 2

Keep A (Codex in a container) and B (central sessions and Exec Server) under one contract. If the route fails, stop the operation. Falling back to the host or switching backends automatically would violate the agreed boundaries. In B, the central process retains model authorization. A requires a separate authorized channel. The audit of B on the fork determines the implementation order. Comparing resource use requires measurements.

## D004. Approval in two modes

1 January 2027 · Accepted · User decision in the specification, § 3 and task scope

The standard CLI follows [D009 and D010](../2026-12-15-spec-workflow/decisions.md#d009-continuing-in-a-new-chat) for continuing work in chat. An explicitly started milestone receives separate, revocable approval with a version, hash and expiration date. It covers subsequent sessions within the original objective and remaining budget. On recovery, the controller checks current restrictions at every level. This allows revocation without prompting again for every routine action. A specification file or checkpoint alone grants no permissions. Local integration and publication require separate permissions.

## D005. Acceptance is tied to a revision

1 January 2027 · Accepted · User decision in the specification, §§ 5, 7

The Reviewer records scenarios before seeing the Implementer's report. Protected test versions and an independent clean run expose missing tests and results from a different tree. A successful exit code alone is insufficient. The controller distinguishes an accepted candidate from an integrated result. When the base changes, it checks the resulting tree. Code changes require another review. MINOR and SUGGESTION items go to the backlog so that preferences do not prolong the work.

This extends [D006 on independent review](../2026-12-15-spec-workflow/decisions.md#d006-independent-review) only for milestones. Standard `/review` retains its existing scope. During a milestone the Reviewer prepares tests in a separate area and submits them through the controller.

## D006. Recovery from state and evidence

1 January 2027 · Accepted · User decision in the specification, §§ 4, 6

Store the task phase separately from execution state. SQLite records intents, events and delivery. Git holds snapshots and the runner provides evidence. The agent's semantic record supplements these data. Keep standard compaction. Git, SQLite and an external command cannot share a transaction, so verify objects before publishing a pointer. If the outcome is ambiguous, reconcile it with the actual result. A blind retry could execute the operation twice.

## D007. Comparable results

1 January 2027 · Accepted · User decision in the specification, § 8 and Appendices A–B

Calculate metrics from the local event log for unique tasks in a fixed sample. Exports and dashboards may be unavailable. Record a reason for missing data and distinguish measurements from estimates. This prevents duplicate delivery, task splitting or missing prices from artificially improving the metrics. The Appendix A profile sets the initial experimental conditions. Its figures neither establish actual usage nor authorize a run.

## D008. Baseline run before controller development

1 January 2027 · Accepted · User chose the scope, agent chose the method

This iteration covers only stage 0. Check standard operation with the regular build and the fork's local tests using dummy data. For comparison with future runs, prepare a reproducible temporary Git repository with independent tasks A and B and task C dependent on A. Record baseline inputs and acceptance criteria before starting controller work.

These checks require no paid run or access to live credentials. Timing a synthetic test cannot measure autonomous development time. Leave unavailable KPIs unset and record the reason and future measurement procedure under D007. Assign verification of the materials to reviewers independent of their authors.

## D009. Metrics integration at the end of development

1 January 2027 · Accepted · User decision

The user clarified that § 8 should be integrated last. For stage 1, Appendix B calls for checking formulas on synthetic events. This tests the arithmetic without enabling metrics collection. In stage 6, connect calculations to real events and integrate exports and dashboards. In stage 7, compare the pilot against the baseline on comparable tasks under D007. Keep the baseline run tied to the revision and sample in the [stage 0 report](baseline.md).

## D010. Separate controller for simulation

1 January 2027 · Accepted · Agent decision within stage 1

Use a separate Rust/Tokio library to test transitions without enabling autonomous mode. The test explicitly supplies a temporary SQLite path for one milestone and controls the clock. For the local scenario, store consistent state as a single snapshot in the same transaction as the event log and outbox. This simplifies checks of shared reservations and dependencies between tasks. Revisit separate tables for real artifacts and operations when implementing recovery under D006. Changing the shared CLI history database would unnecessarily affect standard sessions. Tests receive no real permissions and store no user evidence. Decide the location and retention period for persistent files before using them.

## D011. Operation versions and simulated integration

1 January 2027 · Accepted · Agent decision following independent review of D010

When two results were prepared in parallel from the same base, the second integration could discard the first. In simulation, calculate the final revision inside the transaction using the current base. Real Git integration under D005 will require rechecking the changed tree. Progress notifications change the task version, so check the attempt number and the stored intent version at completion. Using the overall task version for completion caused a concurrent heartbeat to invalidate the result. When local integration is disabled, the simulation ends the task at ACCEPTED. Under § 6.3, the active session time budget excludes waits for tools and the model. Agent-hours have a separate definition in § 8.3.

## D012. Stage 2 recovery boundary

1 January 2027 · Accepted · Agent decision under D006 and D010

Keep the existing single-owner controller and test clock. Give the recovery simulator exclusive access to that controller and a disposable Git repository. The mock runner supplies independent observations keyed by operation ID. A lost response cannot establish whether a command ran. Check current evidence, permissions and deadlines before scheduling again. Preserve unresolved reservations and pause ambiguous irreversible effects. Use a disposable integration ref to exercise conditional updates without moving the user's branch.

Keep immutable checkpoint generations in a separate SQLite migration. Prepare internal Git refs with a private index and store sanitized evidence by digest before publishing a generation. Rebuild into a fresh directory to preserve divergent work. Keep live usage, attempts and acknowledged events authoritative even when recovering older code. Restoring a whole historical database would roll these facts back. Retain all published generations in the simulator. Revisit retention, credentials and process isolation before real workloads.

## D013. Recovery after partial writes

1 January 2027 · Accepted · Agent decision following independent review of D012

Bind the dedicated repository and evidence directory to one database before cleanup. A second database could otherwise classify the first owner's valid snapshots as orphans. Compare the workspace to the exact generation that authorized dispatch. An intervening manual snapshot must not silently change the intended input.

Record a confirmed late irreversible effect separately from the workflow phase. The next session may check the effect safely. Repeating it could duplicate work, while accepting the late result could close an incomplete review. Preserve retry decisions with failed settlements in the same journal transaction. A disconnect during later checkpoint publication previously lost the server's retry delay. Count restart downtime only against wall time.

## D014. Isolated execution for stage 3

1 January 2027 · Accepted · Agent decision under D003

Evaluate B with the fork's Exec Server library, a private stdio entrypoint and a client restricted to process and file RPCs. The fork's low-level stdio constructor and start helper are crate-private. Selecting a general CLI environment would introduce unrelated routes. Keep only the controller's binding and no local transport. Pin both ends to the same source build and require an immutable Docker image ID.

The linked worktree's administrative file points to shared Git state. Keep it on the controller and export ordinary files from a verified revision. Give the implementer a bounded, private writable copy. Freeze writes before export, validate the archive and retain the original work on failure. Recreate a read-only reviewer and an independent verifier from the recorded snapshot. Reserve capacity for a verifier so worker saturation cannot block it. Record interruptions explicitly rather than assuming a detached process survived.

## D015. Snapshot transport and recovery after rejection

1 January 2027 · Accepted · Agent decision refining D014

On OrbStack the first live run lost the working copy during export. Docker copied the underlying empty directory for a direct workspace tmpfs. A focused experiment recovered the expected file from a paused container using an anonymous local volume backed by bounded tmpfs. Use that volume and remove it with its owning container. Reject empty, unexpected or missing mounts. Keep rejected work frozen until an explicit controller discard of the exact revoked writer. Verify the durable candidate ref before removing its branch. Do not silently release a slot by deleting unrecorded work.

Check the executor's provider ID against the fork protocol baseline and Linux target in addition to the trusted image ID. Source version 0.0.0 alone is ambiguous. Suppress Docker client proxy injection and check the resulting environment before starting the container.

## D016. Interrupted capture and cleanup

1 January 2027 · Accepted · Agent decision refining D015

A temporary Git lock can interrupt capture or branch removal. Freeze before creating host staging files, publish both refs in a single transaction and remember pending checkout or cleanup work in the live controller. Retain the revoked binding across a failed discard. Retrying from the beginning after removing a container or checkout would lose the ownership evidence needed for cleanup. Keep each exported source directory only for the lifetime of its container. Require nonempty source and checks mounts.

## D017. Compact executor image

1 January 2027 · Accepted · User constraint and agent implementation choice under D014

The user wants small containers with the tools needed for the task. The previous recipe referenced a 1,575,461,922-byte Rust image to obtain libraries already present in the pinned Debian slim base. Build the trusted Linux executable outside Docker, strip symbols and use Debian slim only to select the required utilities and runtime dependencies. Assemble the shared image from scratch. Include the utilities required for V2 and leave workload-specific tools to the corresponding workload. Do not copy a project, build cache or compiler into an executor. Treat the fixture size budget as a regression check, independent of the per-task storage policy.

## D018. Project environments in stage 4

1 January 2027 · Accepted for planning · User decision on timing, agent proposal for the design

The user deferred project environments to stage 4. Keep the compact base from [D017](#d017-compact-executor-image) and start with separate Rust and Python profiles. A universal image would carry unused tools into every task. Installing tools per worker would repeat downloads and make clean verification harder to reproduce. Share pinned tools and immutable dependencies per profile while isolating writable outputs. Handle profile selection alongside permissions because repository files cannot authorize new tools or mounts. Revisit Node.js and custom profiles when a workload needs them.

## D019. Stage 4 approval boundary

1 January 2027 · Accepted · Agent decision under § 3 and D018

Give the trusted controller one explicit approval request per milestone and persist its versioned policy and decisions in controller-owned SQLite storage. Keep that authority separate from simulation checkpoints. Reapply current outer restrictions, cumulative consumption and absolute time on recovery. Bind each allowed project environment, source scope and immutable check inputs to that decision. Extensions are versioned requests. A pending request cannot grant access.

Keep raw executor access private to the harness. Dispatch typed file operations and fixed approved checks through verified bindings. Disable arbitrary terminals and uncontrolled channels, including project hooks, rather than trying to infer the effects of shell strings. Limit the visible repository export and keep untrusted test execution separate from editable files. Keep reviewer proposals separate from the immutable approved test version. Interrupt active work on revocation or expiry and retain available state. Stage 4 exposes this through a harness API. Ordinary interactive CLI approvals remain unchanged.

## D020. Offline project checks

1 January 2027 · Accepted · Agent decision under D017 and D018

Reuse the pinned executor in separate minimal Linux images with the profile's required tools. Pin local image IDs, source revision and approved suite and dependency content in the controller. Supply dependencies read-only, with private temporary output. Builds and tests run without network access. The compact shell fixture retains its size check. Measure profile sizes independently. Use disposable fixtures and exclude real credentials, production and publishing.
