# Codex Harness — Specification for Autonomous Milestone Development

Version 1.0 · The target system is an existing Codex fork with custom prompts.

## Task for Codex

Implement managed milestone execution in the existing fork. The user approves the specification, access boundaries and budget. The Main Agent assigns tasks, waits for events, investigates failures and reports which results have been verified. Workers operate in isolated environments. Each accepted change is tied to a verified code revision. After a restart, work can resume without repeating completed actions.

**Start with one end-to-end scenario.** In a test Git repository, take one small task through definition, RED, implementation, review, clean verification and local integration. Then add a second independent task, stop one worker and verify recovery. Run the entire milestone once these scenarios have been verified.

### Scope

- Read the repository instructions and record the fork's starting commit. Locate model calls, child session creation, tool registration, command execution, file operations, approvals, compaction, resume and telemetry. Map the actual integration points to paths and symbols.
- Preserve custom prompts, authentication, normal interactive mode and uncommitted changes. Require explicit activation of the new mode. Extend existing Rust/Tokio mechanisms where appropriate. The type, table and method names proposed below describe contracts. Map them to the fork's code.
- Work through the stages in the plan at the end of this document. First add a check for the expected behavior, then implement it and check for regressions. For each stage, provide the diff, commands, results and limitations. If Docker or a service is unavailable, mark the corresponding checks as blocked.
- This document describes the product. It grants no permission to push, publish, access production, read keys or elevate privileges.
- Sections 1–8 record the **agreed decisions**. The **initial parameters** and implementation details, including numbers, sample names and API formats, are configurable. Appendix A lists the defaults for the experiment. These values represent neither measurements nor limits confirmed by the user.

### Running example

The milestone contains 20 tasks. Three independent tasks can run concurrently. A fourth waits for the first two to be integrated. With a concurrency limit of 3, the scheduler allocates three worker slots. Each active task gets its own worktree and container. The Reviewer can take the same slot after the Implementer. While one worker fixes a defect, other tasks continue within shared limits. Reserve a separate slot for clean verification if needed. The user receives a single final report and a list of unresolved questions.

## 1. Three roles and the Main Agent

### 1.1. Responsibilities

| Participant | Decisions and actions | Output |
|---|---|---|
| Main Agent — Architect + Supervisor | Agrees on requirements with the user, builds the dependency graph, assigns workers, resolves disputes and investigates failures before and after review | Plan, decisions on exceptions, milestone report |
| Implementer | Writes code and unit tests, runs checks and fixes confirmed defects | Revision, verification log, known limitations |
| Independent Reviewer | Derives counterexamples and acceptance tests from requirements, checks the submitted result and reproduces observed failures | Verdict on a specific revision, findings and evidence |
| Rust controller | Executes control commands, checks permissions and budgets, manages state, the queue, Docker and Git, and decides whether to allow each transition | Persisted state and reproducible transitions |

The controller is a software component. Recovery requires no fourth LLM role. The Main Agent can assign multiple implementers and reviewers. You can start with one worker slot and run the roles sequentially.

### 1.2. Agent inputs

All roles use the same version of the agreed requirements. Each role has its own context. The Reviewer first receives the specification, base revision and acceptance criteria. The Reviewer records the scenarios to check before reading the Implementer's report, then receives the exact revision, diff and evidence. The system does not automatically copy the Implementer's chat history into the Reviewer's context. Store facts and decisions separately from the model's internal reasoning.

A task card contains a stable identifier, goal, scope of changes, dependencies, mandatory requirements, checks, Git base and references to the policy and budgets. The following example illustrates the format.

```yaml
id: TASK-017
milestone_id: M-01
spec_version: 1
goal: Verify parallel processing of two files
depends_on: [TASK-012]
scope:
  write_paths: [src/converter, tests/unit]
  excluded: [deploy, tests/acceptance]
requirements:
  - id: REQ-17
    required: true
    observable: Two distinct jobs are in the processing phase at the same time
    check_id: AC-17
    evidence: Activity intervals for both jobs and their identifiers
```

The controller checks that dependencies exist and that the graph has no cycles. A task becomes READY once its required predecessors have been integrated. The scheduler accounts for the overall limit, available resources and known overlaps between the files tasks will change. Tasks with conflicting contracts can run sequentially. If one task is blocked, pause only the tasks that depend on it.

### 1.3. The Main Agent waits for events

Give the Main Agent the operations `spawn_worker`, `spawn_reviewer`, `wait_for_event`, `get_task_state`, `get_task_logs`, `get_task_diff`, `resume_worker`, `restart_worker`, `update_task`, `split_task` and `merge_task`. All mutating operations are requests to the controller, which checks permissions, the state version and the idempotency key.

Do not poll the LLM while waiting. The controller wakes the Main Agent on a significant event, a deadline or a user request. Routine heartbeats and compiler output stay in the software layer. On wake-up, provide a summary and links to details. Persist a cursor for processed events so the agent can resume waiting after a restart.

**Acceptance 1.** In the test graph, A and B are independent and C depends on A. A fails before review. The Main Agent receives an event, B finishes and C waits. Once A is integrated, C takes a base that includes A's changes. The model call count stays constant while the agent waits for events.

## 2. Containers and Git worktrees

### 2.1. Two supported execution modes

| | A. Full Codex in a container | B. Central Codex with Exec Server |
|---|---|---|
| Where the agent runs | A custom Codex instance runs in the container with the prompt for its role | Independent sessions and model clients run in the central process |
| Worker container contents | Agent runtime, tools, source files and dependencies | Executor for commands and file operations, source files and dependencies |
| Authentication | Use a trusted gateway or limited, temporary credentials that project subprocesses cannot access | Model credentials stay in the central process |
| Key check | Keep the home directory, long-lived keys and controller privileges off the worker | Verify routing for every tool and ensure execution fails if the connection drops |

Keep one execution contract for both modes. **Suggested order** — verify B in the current fork first, then implement A using the same contract. If B requires substantial rework, start with A and document the capability gap. Make mode selection explicit. Do not switch modes automatically on failure. Verify each mode independently. Measure any memory or time savings.

For B, check the fork for `codex-rs/exec-server`, `ExecServerClient`, `ToolEnvironments`, `TurnEnvironment`, environment selection and session binding mechanisms. If using App Server and experimental APIs, verify the schema against the specific build. Pin compatible client and executor versions. Prefer a private stdio channel if both sides support it, or use a private authenticated connection. Do not expose RPC to a public network.

At a minimum, the backend must prepare an environment, bind a session, start a process, forward stdin, receive streamed output and an exit code, read and modify files, check status, stop processes and remove the environment. The controller owns the binding `(task_id, attempt_id, role, session_id) → environment_id`. Workers cannot choose arbitrary addresses, other sessions or the host. A missing binding, lost RPC connection or unsupported tool must stop execution with an explicit error. Local fallback is prohibited.

### 2.2. One worker container per active task

1. The controller records the base revision of the milestone branch. It creates a unique task branch and a separate linked worktree outside the main working directory. For example, create a new branch with `git worktree add -b task/M-01/TASK-017 ../worktrees/M-01-TASK-017 <base_sha>`. Validate identifiers and path roots. Pass actual Git invocations as argument arrays.
2. Give the container only this task's files, scratch space and allowed inputs. A direct bind mount of the dedicated worktree is allowed if its administrative `.git` file is protected. If you cannot ensure this, export a snapshot without Git metadata to a separate volume and import the verified changes back. The worker must have no access to the shared Git directory or main checkout.
3. Prepare an unprivileged environment with limits on CPU, RAM, processes, disk and network access. Exclude the Docker socket, control APIs, SSH agent, host keys and other workers' directories. Mount reference data and approved tests read-only. Verify that the limits actually apply. If a required limit is unsupported, return BLOCKED before launch.
4. When handing off between roles, stop issuing new commands to the previous session, wait for or stop its child processes, revoke access, capture a snapshot and grant fresh permissions to the next role. The Reviewer gets read-only source access. Send build output to a separate temporary area. If you cannot guarantee the permission change in the same container, recreate it from the same image and the recorded snapshot.
5. For final automated acceptance, start a clean container from a pinned image. Supply the exact revision and approved tests. Exclude mutable caches and artifacts from previous roles. This check requires no LLM.
6. After acceptance, the controller integrates the changes through the queue in section 5. Save the results before removing resources and remove only those owned by the task. On failure, preserve unfinished work until recovery or an explicit decision to discard it.

Containers share the tooling image. Plan disk capacity using the actual size of worktrees, volumes, caches, logs and writable layers. Do not allocate 20 containers in advance. Control concurrency through the number of active environments. Free a worker slot or reserve a verification slot for clean checks to avoid stalling the queue when the pool is full.

**Acceptance 2.** Two workers modify files with the same name and see only their own changes. Workers cannot write to control files outside the task boundaries. The test uses dummy data. After RPC disconnects, the command does not run locally. After a role change, the old process cannot write to the workspace. A clean build exposes an undeclared dependency left in the worker container.

## 3. A single approval per milestone

Before work starts, present the user with a single request covering the scope of work, expected results, allowed actions, accessible paths and network destinations, resource limits, validity period, stopping conditions and publication terms. Save the version and hash of the approved policy. Approval covers all routine sessions, restarts, reviews and fixes within those boundaries. The user may revoke it early.

### 3.1. Calculating effective permissions

Intersect all restrictions in this order — host and organization → project → milestone → task → role. For numeric limits, apply the strictest applicable bound and account for budget already spent. Denials take precedence. Deny unknown actions by default. On recovery, recheck current policies and expiration.

| Resource or action | Main Agent | Implementer | Reviewer |
|---|---|---|---|
| Refine the plan within the agreed goal | Yes | Propose | Propose |
| Read the specification and task source files | Yes | Yes | Yes |
| Edit code and unit tests in scope | No | Yes | No |
| Prepare and extend acceptance tests | Approve the version | Read | In a separate area |
| Check and run tests | Request | Yes | Yes |
| Raise and resolve findings | Arbitrate | Respond and fix | Yes |
| Request local integration | Yes | No | No |
| Manage Docker, the shared Git repository and permissions | Only through permitted controller operations | No | No |

The Reviewer publishes a new test version through the controller. Approved versions are immutable. The Main Agent cannot weaken a mandatory criterion or expand the agreed goal. Changing the contract requires a user decision and a new version. Run test programs in isolation as well.

### 3.2. Permission Engine decisions

- **ALLOW** — The action is permitted in the current environment. Rerunning unit tests after an edit is one example.
- **DENY** — The action violates a hard boundary. Do not start the operation. Record the reason without exposing secrets.
- **REQUIRE_APPROVAL** — The requested change is one the user has authority to approve. Pause the dependent operation and show the permission changes, affected tasks and duration. Do not repeat identical requests. Existing restrictions remain in effect until the user responds.

When external policy permits an action but the user has yet to approve it, require a separate decision for expanding scope, budget or network access, accessing secrets or production, pushing, merging into a protected branch or deploying. Approve local integration into the milestone branch separately from publication.

Check policy before dispatching a tool and enforce it in the OS and container. Cover commands, file APIs, patches, terminals, MCP, plugins, hooks, the browser and external tools. Do not pass untrusted project instructions to the host for execution. Disable channels that workers could use outside these controls. Use a mode without interactive approvals only when isolation is in effect. On revocation, stop new actions, interrupt prohibited operations and save the available state.

**Acceptance 3.** Ten allowed reads and a session restart require no new prompts. Attempts to change an approved test, access another worker's environment or contact a prohibited address fail. A checkpoint cannot renew expired approval. Test one scenario where access is revoked during execution.

## 4. Automatic recovery and state tracking

### 4.1. State model

Track the work phase separately from the reason for suspension. If the Reviewer fails, the task can return to review without repeating implementation.

```text
PENDING → READY → PROVISIONING → TEST_DESIGN → IMPLEMENTING
                                                 ↓
                   REWORK ←────────────────── REVIEWING
                      └──→ IMPLEMENTING          ↓
                                             VERIFYING
                                                 ↓
                                             ACCEPTED → INTEGRATING → MERGED
```

- TEST_DESIGN includes recording tests and verifying RED. VERIFYING includes the final clean run. A failed code check sends the task back to REWORK. An infrastructure failure triggers RECOVERING.
- Store the diagram's `phase` separately from `run_state`, whose values are `QUEUED, ACTIVE, RECOVERING, PAUSED, BLOCKED, FINISHED, FAILED, CANCELLED`. For a pause, save the `reason`, such as STUCK, BUDGET_EXHAUSTED, APPROVAL_REQUIRED, REVIEW_PENDING or UNKNOWN_OUTCOME.
- ACCEPTED means a specific candidate has passed independent acceptance. MERGED means local integration is complete. For a deliverable without a merge, FINISHED at ACCEPTED is allowed if the plan explicitly provides for it. Use COMPLETED as a final report label only when the contract is fulfilled. Compute milestone status from mandatory tasks and shared checks.
- The controller validates transitions. If code changes after acceptance, approval of the old revision does not carry over to the new version. The end of a model response alone does not change acceptance status.

### 4.2. Storage and delivery

For local mode, use SQLite with migrations, a single writer and asynchronous event ingestion through a bounded Tokio queue. Wait for confirmation that the intent has been persisted before starting an external action. In one transaction, update the current state, append an event to the immutable log and queue a notification for delivery. Check the expected version. An event from an old attempt must never overwrite the state of a newer attempt.

| Entity | Minimum data to persist |
|---|---|
| milestones, tasks, dependencies | Specification and policy versions, limits, DAG, phase, state, reason, record version, Git base, branch, worktree |
| sessions, attempts | Role, model, prompt version, environment, owner, attempt number, heartbeat, activity, progress, budget spent |
| task_events | Unique event_id, sequence number, UTC time, references to the task, role, attempt and operation, event type, sanitized data |
| operations | operation_id, idempotency key, action type, state, external run ID, time, output and result reference |
| checks, findings, artifacts | Revision, test version, inputs, hashes, status, severity, evidence, links to regression tests |
| checkpoints, approvals, outbox | Snapshots, user decisions and expiration dates, events for delivery, recipient cursor |

Store the log outside worker containers. Support investigation queries for milestone status, the task timeline after sequence number N, the last successful check, the current operation and the reason work stopped. Keep raw prompts, environment variables, secrets and full stdout out of routine events.

The following example shows a connection loss after a command. Event names are illustrative. An event records an observation. The controller determines the operation's actual state by checking the result.

```jsonl
{"seq":41,"task_id":"TASK-017","attempt_id":"a2","operation_id":"op9","type":"OPERATION_INTENT","check_id":"AC-17"}
{"seq":42,"task_id":"TASK-017","attempt_id":"a2","operation_id":"op9","type":"PROCESS_STARTED","run_id":"run-84"}
{"seq":43,"task_id":"TASK-017","attempt_id":"a2","operation_id":"op9","type":"RPC_DISCONNECTED","outcome":"UNKNOWN"}
{"seq":44,"task_id":"TASK-017","attempt_id":"a2","operation_id":"op9","type":"RESULT_RECOVERED","run_id":"run-84","exit_code":0}
```

For brevity, the example shows only the relevant fields. Cross-check exit code 0 against the check's actual result, the completeness of its output and the revision. Leave the check open if evidence is missing.

### 4.3. Failure handling

1. The controller distinguishes connection loss, command failure and an incorrect result. For external actions, it records `INTENT → RUNNING → SUCCEEDED / FAILED / UNKNOWN`. A failure can occur between recording intent and receiving confirmation.
2. For UNKNOWN, check the external identifier, artifact, Git ref or container state. A safe retry is allowed after reconciliation. If the outcome of an irreversible operation is unclear, stop that operation and notify the Main Agent. A log alone cannot guarantee exactly-once execution of an external command.
3. Automatically retry only permitted, safe actions within the retry limits. Use backoff with jitter and respect Retry-After. Persist failed attempts.
4. For an unusual failure, including a crash before review, send the Main Agent an event with the phase, error, diff, checkpoint, remaining budget and links to logs. The agent chooses whether to continue, start with a clean context, assign another worker, split the task, seek clarification or stop. The controller validates the decision.
5. If the Main Agent itself crashes, restore its checkpoint, queue and cursor at runtime startup. Prevent the previous and new owners from issuing commands concurrently. Reconcile live operations before resuming scheduling.

| Event | Action |
|---|---|
| Response truncated at a limit | Do not execute an incomplete command. Find the last confirmed operation and reduce the size of the remaining step |
| Context overflow | Save the available state, compact the context or continue in a new session |
| Invalid tool call | Reject before execution, return a structured error and limit retries |
| 429, 5xx, timeout | Check for an existing result, then apply the safe retry policy |
| RPC disconnect during a long test | Check the run ID and output. Wait for a live process, retrieve a completed result or record the interruption |
| OOM or container crash | Save diagnostics, check the workspace and restore the environment within the existing limits. Escalate repeated OOM failures to the Main Agent |
| Git conflict | Stop integration for this task, prepare a fix on the current base and verify the result again |
| Lost Reviewer session | Restore the sequence of checks. Keep the review open until complete |

In upstream Exec Server, closing a direct WebSocket connection can terminate associated processes. Do not assume a benchmark will survive. If long operations must outlive the connection, provide a persistent runner with its own log and access by run ID. Otherwise, make safe interruption and re-execution explicit in the report.

Track `last_heartbeat`, `last_activity` and `last_progress` separately. Several missed heartbeats trigger diagnostics. Silence alone does not establish that a running benchmark has hung before its deadline.

**Acceptance 4.** Inject interruptions before dispatching an operation, after execution but before recording the result, during review and during integration. After restart, verify that there are no duplicate commits, restarts of still-running work or false acceptances. Handle redelivered events idempotently.

## 5. TDD, independent review and formal acceptance

### 5.1. Verification contract

Before implementation, map every mandatory requirement to an observable result, procedure, inputs, expected value or threshold, environment type and evidence to retain. Include functional, integration, regression, property-based, concurrency, resource and performance checks as needed. If a requirement is ambiguous, ask the Main Agent for clarification before substituting a criterion.

1. **RED.** The Reviewer records an independent scenario and demonstrates the expected failure on the base revision. A dependency error or unavailable test environment cannot establish RED. If the base revision already meets the condition, record that fact and reconsider the need for changes with the Main Agent. Do not deliberately break the code.
2. **GREEN.** The Implementer makes the minimal change, adds unit tests and runs available checks. Approved acceptance tests are write-protected.
3. **REFACTOR.** Rerun mandatory checks after refactoring. Tie the full result to the new snapshot.
4. **REVIEW.** The Reviewer checks the code and deliverable artifact, reproduces defects and saves the original failure as a regression test when automation is possible. After a fix, the Reviewer checks both the original and related scenarios. Incomplete reviews remain open.
5. **VERIFY.** The controller runs the approved suite in a clean environment and checks completeness and revision identity. For a requirement that cannot be automated, record the agreed manual procedure, who performed it and the evidence supporting the decision.

Checks receive PASSED, FAILED, SKIPPED or BLOCKED. Missing results remain pending. Mark each deferred check with its reason and the condition for resuming it. Full acceptance requires PASSED for every mandatory check.

**Examples.** For parallel conversion, record overlapping processing intervals for two different files. The configured worker count establishes only available capacity. For memory, measure peak usage through the end of the footer write and test several buffer growth boundaries. If 15 of 17 mandatory groups pass, the report must show the two remaining groups and an open overall status.

### 5.2. Revisions and the integration queue

Store the candidate identifier, source tree hash, specification and test suite versions, image digest, artifact hashes, commands stripped of secrets, inputs, exit codes and results. Identify the revision under review for each finding. The test runner produces evidence independently of the Implementer's response.

```text
accept(candidate) =
    requirements_mapped_and_approved
    AND all_required_checks_present_and_passed_for(candidate)
    AND review_approved_for(candidate)
    AND no_open_blocking_findings
    AND evidence_matches(candidate)
```

Before review, the controller builds a local candidate from permitted changes without blindly staging all files. On acceptance, integrate the exact tree that was verified. Serialize target branch changes in the queue. Check that the branch tip is current, run integration tests on the proposed result and only then update the branch while checking the expected old SHA. If the base has changed, rebuild the result and verify it again. Conflict resolution that changes code creates a new candidate and requires review. Record the final SHA separately. Leave the user's main checkout untouched and do not push automatically without permission.

**Acceptance 5.** Automated controller tests reject a passing but incomplete suite, a report from an old revision, a modified test suite, an unverified artifact and an unfinished review. Two successful tasks that conflict at merge time cannot cause an unverified branch update.

## 6. Hybrid checkpoints and bounded sessions

Preserve built-in Codex compaction. Add an independent Checkpoint Manager that can resume a task even after losing the chat, worker and container. It also serves the Main Agent.

### 6.1. Contents and ownership

| Component | Owner and storage | Contents |
|---|---|---|
| Technical State | Controller, SQLite | Phase, attempt number, environment, policy versions, remaining time and tokens, operations, last event ID, mandatory checks |
| Semantic State | Agent via save_checkpoint, JSON in SQLite | Goal, verified progress, decisions made, remaining actions, open findings and next safe step |
| Code State | Git Manager | Base revision, snapshot tree and commit in an internal ref |
| Evidence | Runner and artifact store | Hashes, links to sanitized logs, test inputs, results and known limitations |

The `save_checkpoint` tool call supplies only semantic state. The controller adds technical data and checks reported progress against the evidence. For example, a worker could submit the following record.

```json
{
  "objective": "Verify parallel processing",
  "completed": ["Added a two-file scenario"],
  "decisions": ["Measure time inside the processing function"],
  "remaining": ["Check processing of a short file and a long file"],
  "open_findings": ["F-12"],
  "next_action": "Rerun AC-17 on the current snapshot"
}
```

For the Main Agent, also save the plan version, dependencies, assignments, pending responses, integration queue and event cursor. Tie each claim to the current attempt. After a crash, mark stale semantic information and show the differences from the last complete snapshot.

### 6.2. Triggers and publication

| When | What to save |
|---|---|
| Every 15 minutes of active work | Full checkpoint if anything has changed |
| Before compaction, a role change or handoff to the Reviewer | Full checkpoint |
| Before a long operation | Technical state, code, ID and intent |
| After a long operation and after a check | Result, evidence and updated checkpoint |
| As the deadline approaches and at normal shutdown | Full snapshot and next step or final outcome |
| On a crash | Last valid snapshot, available facts and recoverable code. Mark missing components |

1. Briefly block writes to the revision being captured. Record the event boundary and the list of unfinished processes. Do not publish a mixture of files from different points in time.
2. Snapshot permitted tracked and new files, accounting for deletions. Exclude secrets, caches, builds and administrative files. Use a separate Git index and internal refs of the form `refs/checkpoints/<milestone>/<task>/<sequence>`. Leave HEAD, the working branch and the user's index untouched. Do not publish snapshots to external remotes.
3. Prepare artifacts, verify hashes and check that the Git object exists. Publish references, the event number and a new pointer to the valid checkpoint in one SQLite transaction. Retain the previous version. Git, files and SQLite do not share a transaction. Clean up objects orphaned by a failure through a separate verifiable procedure.
4. During recovery, check permission expiry, actual budget usage, hashes and operations started after the checkpoint. Preserve divergent local changes before rolling back. If the latest snapshot is corrupt, choose the preceding valid one. Resuming from an older snapshot neither refunds spent tokens nor extends permissions.

### 6.3. Time limits

The initial target session length is 45–90 minutes. The proposed first run lasts one hour. At minute 45, report the time remaining. At minute 55, request a checkpoint and launch no further long operations. At minute 60, cancel the session. The timer handler must operate independently of model responses. Terminate child processes, confirm that they stopped and save the available state. Timers apply to the session. The task can continue in a subsequent session within the existing limits.

Distinguish elapsed time, active work and time spent waiting for the model, tools and user. Use a monotonic clock while the process runs. For restart, persist the absolute UTC deadline and cumulative usage. Before a long command, reserve time for verification and shutdown. If time is insufficient, pass the next complete step through a checkpoint. The proposed context thresholds are 60% to start preparing and 80% to look for a suitable point for compaction or a new session. Apply these only when a context usage estimate is available.

**Acceptance 6.** Stop the test process after writing the Git object and before publishing the checkpoint. The previous snapshot must remain readable. Delete the disposable container and session, restore a new worker from controller data and verify the hashes, budgets and next step. Repeat for the Main Agent and for a connection loss while saving.

## 7. Stop Policy — acceptance, stopping and escalation

Stop work as soon as the agreed outcome has been verified. The budget sets an upper bound. Exhausting it does not imply success. The Reviewer must not expand the scope through design preferences raised in review.

### 7.1. Sensitivity at each level

Sensitivity determines what consequences and evidence are sufficient to trigger a response. Assess the impact on the agreed contract, data integrity, access boundaries and reproducibility. The cost of a fix alone does not determine severity.

| Level | Trigger threshold | Example and boundary case | Action |
|---|---|---|---|
| CRITICAL | Concrete signs of a risk of irreversible data loss, silent corruption, secret disclosure or an access boundary violation. A credible signal is enough for a protective pause | A converter overwrites its input file. An error in a disposable cache with intact source files falls below this threshold on its own | Immediately stop the dangerous action and affected jobs, preserve the facts and notify the Main Agent. Prohibit automatic retries pending verification |
| MAJOR | Confirmed violation of at least one mandatory criterion, a material error in the result or a code defect that prevents reproduction of the required result | A required API field has the wrong name. Memory measurement ends before the footer. An unavailable external test environment results in BLOCKED and requires diagnosis | Block acceptance of the revision. Return the specific finding for REWORK if budget remains |
| MINOR | An observable local defect with little impact. Mandatory requirements, data integrity and reproducibility are preserved | A typo in an explanatory comment. The same typo in a required field name would be MAJOR | Record it in the backlog. Do not start a new round solely for this issue |
| SUGGESTION | Behavior meets the specification. The proposal offers an alternative solution or optional optimization | Refactoring readable code, improving speed beyond the agreed threshold | Save the proposal separately. The Main Agent creates a new task within the agreed scope |

Credible suspicion of a CRITICAL issue triggers a protective pause marked PENDING_VALIDATION. Count it in confirmed defect metrics only after verification. For an ordinary unconfirmed finding, the Reviewer supplies verifiable evidence or requests investigation. The Main Agent resolves disputes based on requirements, records the rationale and preserves the original assessment. The user must approve exceptions to mandatory requirements.

Each finding has an ID, revision, level, status, reference to a requirement or specific risk, expected and observed results, evidence, discovery stage and link to a regression test. Statuses distinguish suspected, confirmed, fixed, rechecked, reopened and rejected findings. Lifting a block requires rechecking the finding or documenting its rejection.

### 7.2. Decision order

1. **Safety and authority.** On revocation, cancellation or critical risk, stop the relevant actions. If a shared resource is at risk, pause all affected tasks. Restarting cannot lift prohibitions.
2. **Verified result.** Record acceptance when all conditions in section 5 are met. Findings limited to MINOR and SUGGESTION do not extend the work. Subsequent integration still requires valid permissions.
3. **External blocker.** Save completed work and list unavailable checks, the cause and the condition for resuming. If cold benchmarks require a maintenance window, finish the permitted portion and leave full qualification open.
4. **Budget and lack of progress.** When time, tokens, attempts or rounds run out, save a checkpoint and the reason. If only verification of the last permitted fix remains, allow it within the remaining verification and time budgets. If the same error recurs or progress stalls, report STUCK to the Main Agent. Only the user may increase the outer budget.
5. **Correction.** A confirmed blocking finding or a mandatory test failure caused by code justifies a new round. Communicate the specific cause and scenario. Build a new revision and check the original and related cases.

The first review starts when the finished implementation goes to the Reviewer. The initial verdict determines eligibility for first-pass acceptance. Test design before implementation does not count as the first review. The pilot allows up to three cycles of fixes and rechecks after the first review. Technical retries of reads or model requests do not consume review rounds. Counters belong to the task and persist across session changes. Build a recurrence fingerprint from the error type, check and normalized cause with timestamps removed. Rerunning the same command with a changed, useful result does not count as a loop.

**Acceptance 7.** A task with a single SUGGESTION and passing mandatory checks is accepted on the first pass. A MAJOR finding requires a fix. A credible critical threat immediately stops the dangerous operation. An unavailable external check yields BLOCKED. Once a limit is reached, there must be no endless restarts, new paid calls beyond budget or false COMPLETED status.

## 8. Operational Metrics — measuring Harness performance

Compare configurations using the results of independently accepted tasks. Before changing the process, collect baseline measurements on a comparable set of tasks. If historical data is incomplete, flag the gaps and conduct a separate control run.

### 8.1. Data source and delivery

The controller records events with timestamps, durations and links along the hierarchy `project_id → milestone_id → task_id → attempt_id → session_id`. Include `agent_id`, role, model, operation identifier and, when available, `check_id`, `finding_id` and `trace_id`. Store the fork version, Harness configuration hash, prompt versions for each role, acceptance rules, image digest and model parameters. Record the input task set and random seeds for checks separately.

- **SQLite** stores the history of tasks, events and decisions. Provide sanitized JSONL export and a reproducible calculation of results for a selected milestone.
- **OpenTelemetry** links spans for the milestone, tasks, attempts, roles, LLM requests, tools, builds, checks and merges. On restart, connect the resumed work to the previous attempt using saved context or a span link.
- **Prometheus** receives aggregate counters, histograms and gauges. Restrict labels to short lists of roles, operations, outcomes and severity levels. Keep task IDs, full URLs, dynamic paths and error messages out of labels.
- **Jaeger and Grafana** display traces and dashboards. If an exporter is unavailable, continue persisting local state. Bound the export buffer and show gaps. Support local operation without the external stack.

Keep raw prompts, code, keys, secret variable values and raw command arguments out of routine telemetry. Store sensitive evidence separately with access controls and a retention period. If a measurement is missing, record null and the reason. A measured value of 0 differs from an unknown value.

### 8.2. Seven metric groups

| Group | Required measurements when a source is available |
|---|---|
| Time | Milestone wall time, active agent time, inference, tools, review, queues, time waiting for approval and for the user |
| Inference | Input, cached and output tokens, request count, model, quantization of local models, TTFT, generation speed, context usage and compactions |
| Reliability | Truncated responses, invalid tool calls, gateway errors, retries, duplicate actions, RPC disconnects, OOM events, crashes, hangs, successful recoveries, rollbacks |
| Autonomy | Approval requests, clicks, substantive interventions, wait time, longest uninterrupted interval of autonomous work |
| Quality | First-pass acceptance, confirmed defects by severity and stage, reopened and rejected findings, unfinished reviews |
| Rework | Time and tokens spent on fixes, linked to findings and regression tests. Count an interval covering multiple defects only once |
| Resources & Cost | Peak memory, CPU/GPU, disk and caches, API cost, local energy consumption and its cost, marked measured or estimated with the basis for estimates |

Verify how the selected provider defines its counters. If input tokens already include cached tokens, count them only once. If pricing or billing data is missing, do not assign a zero cost to the API. Additional metrics include the fraction of cached tokens, requests and tokens per accepted task, and tokens per fixed defect.

### 8.3. Four core KPIs

Before the experiment, fix the interval boundaries and calculation version. For the pilot, an agent's active time is the union of its work intervals, including time waiting for a model or tool it invoked and excluding idle time in queues and time waiting for a human. Combine overlapping intervals for a single agent. Sum intervals across agents as agent-hours. Measure wall time as a single interval from start to completion or the reporting cutoff. Stage durations may overlap.

| KPI | Formula and interpretation |
|---|---|
| Time per accepted task | Total elapsed campaign time / number of unique independently accepted tasks. Also show unfinished, blocked and yet-to-be-integrated tasks |
| First-pass acceptance | Tasks accepted at first review without a return for fixes / tasks that reached first review. Show incomplete reviews in the denominator separately |
| Rework share | Agent time spent fixing confirmed defects / total active agent time. The normal first RED → GREEN cycle is excluded from rework |
| Autonomy | Total active agent-hours / number of substantive human interventions. With no interventions, show the actual uninterrupted wall-clock hours of autonomous work |

Count each task once within the agreed set. Guard against artificially inflating productivity through repeat acceptance or splitting a task into internal subtasks. If the denominator is zero for any of the first three metrics, show “no data.” Count approval clicks that leave the work unchanged separately from human decisions that change the course of execution.

**Worked example.** In 4 hours, 8 of 10 tasks are accepted and 2 remain open. Of the 9 that reached first review, 6 passed on the first attempt. Agents worked a total of 12 hours and spent 3 of them fixing defects. The user changed the course of work twice. The expected KPIs are 30 minutes per accepted task, 66.7% first-pass acceptance, 25% rework and 6 agent-hours per intervention. For a separate run with no interventions and 4 hours of uninterrupted work, report 4 hours of autonomy.

### 8.4. Comparing configurations

In Grafana, show a milestone overview, stalled tasks and queues, cost and time by role, review quality and recovery quality. Link the task card to the corresponding trace and timeline. For the pilot, compare the baseline and new configurations using identical base revisions, checks, resources and acceptance rules. Change one factor at a time, such as worker count, mode A/B, the Reviewer prompt or checkpoint strategy. Record cold and warm cache conditions, model version, provider limits and variation across repeated runs.

**Acceptance 8.** The log reproduces the four figures in the worked example. A duplicate event leaves the result unchanged. An empty sample causes no division by zero. Exporter failure does not stop a task. A test secret never appears in events, metric labels or traces.

---

## Appendix A. Default profile

The following example illustrates a Harness configuration schema proposed for implementation in the fork. It cannot be used as a ready-made configuration file for stock Codex. Version the schema and check for unknown fields, negative values, incorrect units and inconsistent deadline ordering. Show the user the effective permissions before launch. The numeric values are for the pilot.

```yaml
schema_version: 1
milestone:
  id: M-01
  target_branch: milestone/M-01
  max_wall_time: 8h
  max_tokens: 5000000
  max_concurrent_tasks: 3
  max_active_containers: 3
  allow_local_integration: true
  allow_push: false
  allow_protected_merge: false
  allow_deploy: false

execution:
  backend: central_exec_server
  supported_backends: [central_exec_server, codex_in_container]
  host_fallback: false
  workspace: git_worktree_per_task
  reuse_task_container_for_review: true
  require_verified_role_handoff: true
  final_verification: clean_container
  container:
    privileged: false
    docker_socket: false
    cpu_cores: 2
    memory_mib: 4096
    pids_limit: 256
    disk_mib: 8192
    network_default: deny
    allowed_hosts: []

permissions:
  approval_scope: milestone
  enforce_role_policy: true
  deny_unknown_actions: true
  allow_scope_expansion_without_approval: false

task:
  max_wall_time: 2h
  llm_request_timeout: 3m
  default_tool_timeout: 10m
  inactivity_probe_after: 5m
  heartbeat_interval: 15s
  missed_heartbeats_before_probe: 3

session:
  soft_deadline: 45m
  checkpoint_deadline: 55m
  hard_deadline: 60m
  max_active_time: 60m
  max_tokens: 200000
  context_prepare_fraction: 0.60
  context_handoff_fraction: 0.80
  checkpoint_active_interval: 15m
  min_valid_checkpoints_to_keep: 2

recovery:
  llm_max_retries: 5
  initial_backoff: 2s
  max_backoff: 120s
  jitter: true
  malformed_call_max_corrections: 3
  max_container_restarts: 2
  max_session_restarts: 3
  unknown_irreversible_outcome: pause

stopping:
  max_rework_rounds: 3
  max_followup_reviews: 3
  max_consecutive_failures: 5
  max_repeated_error: 3
  blocking_severities: [CRITICAL, MAJOR]
  non_blocking_action: backlog
  on_exhaustion: escalate

telemetry:
  store: sqlite
  jsonl_export: true
  otel: true
  raw_prompts: false
  raw_tool_output: false
```

Three identical errors or five consecutive failures of a work step without progress put the task in PAUSED with reason STUCK and notify the Main Agent. Track internal network retries for a single request with a separate counter. A limit of three follow-up reviews allows four verdicts including the first. Apply whichever session, task or milestone limit is reached first. Track active session time separately. Its limit can be set below the session's wall time.

The profile's network restrictions apply to the workload. Prepare an image with the required dependencies for the pilot. Design the control channel to the executor and model authentication separately from tool access to the internet. For mode A, verify in advance that the permitted model channel is available. If a long check needs more than 10 minutes, assign it a separate agreed timeout within the outer budget. When workers compete for budget, reserve it through a shared operation before launch and reconcile it against actual usage. Never spend the same remaining balance more than once.

## Appendix B. Implementation and delivery plan

| Stage | What to implement | Condition for advancing |
|---|---|---|
| 0. Audit and baseline | Fork map, current scenarios, acceptance and metric definitions, test task set | Normal mode verified, baseline figures obtained or explicitly marked unavailable |
| 1. Controller | Storage, migrations, states, log, queue, budgets, test backend and clock | Synthetic events verify transitions, deduplication, timeouts and KPIs |
| 2. Persistence and recovery | Git snapshots, semantic state, cursors, Main Agent recovery, operation reconciliation | Interruption tests from sections 4 and 6 pass |
| 3. Isolation | One backend, worktree, resource boundaries, fallback prohibition, role handoff and clean verification | Two tasks are isolated. RPC loss never triggers execution on the host |
| 4. Permissions | Unified policy and RBAC, expiration, revocation, permission expansion | Negative tests pass before enabling autonomous mode |
| 5. Full cycle | Three roles, RED/GREEN, review, stop policy, integration queue | End-to-end scenarios pass for one real task and then for a three-task graph |
| 6. Second backend and observability | Same contract for the second mode, OTel export, dashboards and comparison | Test record for each backend, reproducible report and list of limitations |
| 7. Pilot | Up to 20 tasks, fixed configuration, controlled failures and baseline comparison | Completed tasks, reasons for open items, and quality, cost and autonomy metrics verified |

The first end-to-end scenario in stages 0–2 can use a stub executor. Enable real autonomous workloads after verifying the boundaries. Use a controllable clock for independent timing tests. By default, tests must require no paid model requests. Also run an authorized smoke test with a real model if available. Clearly distinguish results from simulation, real Docker and a real LLM.

### End-to-end acceptance run

- [ ] Approve the test milestone once. Include A and B without dependencies and C dependent on A.
- [ ] Confirm that the Reviewer recorded an independent RED before implementation. Verify that the Implementer cannot write to approved tests.
- [ ] Interrupt A before review, continue B and verify that C did not receive a stale base. Restore A from a checkpoint.
- [ ] Return a MAJOR finding for B. Record the original failure, add a regression test and recheck the fix with the original and a related input. Leave a SUGGESTION in the backlog without starting another cycle.
- [ ] Interrupt the Main Agent and restore it from the event queue. Verify that there is no second owner, duplicate charge or repeated merge.
- [ ] Complete local integration of A and start C. Verify outcomes for a base conflict and a SHA change after review.
- [ ] In a separate run, leave two mandatory checks blocked. Confirm that the overall status remains open and that there are no pointless retries.
- [ ] Test budget cutoff, approval revocation, RPC loss and cleanup limited to owned resources. Repeat critical boundary tests for both backends.
- [ ] Cross-check SQLite, the report and the metrics. Record the configuration, actual commands and evidence while preserving data confidentiality.

### Deliverables

1. A list of fully and partially implemented requirements from sections 1–8, linked to changed files, tests and revision.
2. Instructions for building, migrating, enabling the mode, configuring roles, launching, inspecting state, recovering, cancelling, cleaning up and returning to normal Codex operation.
3. A sample milestone, sample policy and report, and verification results for both backends with separate PASSED, FAILED, SKIPPED and BLOCKED outcomes.
4. A baseline comparison covering the four KPIs, costs and defects. Identify measured, estimated and currently unavailable results.
5. Remaining risks and outstanding checks. Do not declare the entire project ready on the strength of one local scenario.

### Background and references for auditing the fork

This specification draws on the user's original document “Harness improvements for the next iteration” and decisions made in discussions about custom Codex. The MOEX L3 examples test the approach. Implementing the converter itself is outside the scope of this specification.

- [Codex Exec Server — protocol, connection lifecycle, file and process operations](https://github.com/openai/codex/blob/main/codex-rs/exec-server/README.md)
- [Codex Permissions — boundaries for local tools and external integrations](https://learn.chatgpt.com/docs/permissions)
- [Git worktree — shared and per-worktree metadata](https://git-scm.com/docs/git-worktree)
- [Docker bind mounts — permissions and implications of writes to mounted directories](https://docs.docker.com/engine/storage/bind-mounts/)
- [Docker resource constraints — enforcing limits](https://docs.docker.com/engine/containers/resource_constraints/)

Upstream references change as the implementation evolves. Record the commit examined and the fork's actual differences in the audit report.
