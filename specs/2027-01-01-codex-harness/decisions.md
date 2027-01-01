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
