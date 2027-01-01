# Spec workflow validation

[Roadmap](../roadmap.md) · [Requirements](requirements.md) · [Plan](plan.md) · [Decisions](decisions.md)

Selected core, executor and CLI scenarios have been tested. The interview with a live model remains untested.

## Approval dialog, 21 December 2026

- [x] 44 core checks and 3 UI checks passed. At 40 columns, the checks covered
  bold text across wrapped lines and the colors of diff lines. The title stays
  visible at a height of 12 rows. Ordinary questions and link wrapping showed
  no regressions.
- [x] In a 74-column terminal with a local model simulator, the dialog displayed
  “Task approval”, the action, two items, a relative path, file groups and
  three options. No documents were created before selection.
- [ ] Check whether a live model keeps the wording concise for a multistep task.

## One approval per task, 21 December 2026

In `codex-core`, 43 checks matching `spec_workflow` passed.

- [x] The `begin_spec` tool is gone. Blocked calls do not open a menu.
- [x] Resubmitting the same requirements neither opens a dialog nor grants
  write access. Resuming with file verification preserves the approved task.
- [x] Revising requirements requires confirmation. Canceling a revision,
  manually changing documents or ending the task invalidates the previous permission.
- [x] In a terminal with a local model simulator, the first approval created
  eight documents. On the second message, the simulator repeated `submit_spec`.
  No dialog appeared. Work continued under the same ID through `spec_context`
  and `continue_spec`. The installed `harness` loaded the updated instructions.
- [ ] With a live model, try “fix it”, “add a test” and “commit it” in sequence,
  then change a requirement. Expect two approvals.

## Fixes for five review findings, 16 December 2026

On macOS, 197 selected core tests, 10 executor tests and one template test passed.
The build used a temporary Cargo workspace with local V8 revision `90a65f8`
from Cargo.lock. Tests for network environments and remote writes passed
on a rerun with localhost access.

- [x] A failure after a partial write preserves the old document. If no document
  existed, none appears. Tests covered conflicts with another author, concurrent
  creation, links and Unix permissions.
- [x] The reviewer gets read-only access even in an environment with its own
  configuration. Parent permissions remain intact. An external sandbox returns
  `review incomplete`.
- [x] Viewing a second environment keeps the first environment's draft hidden,
  preserves its text and feedback and leaves the current approval in force.
- [x] `environment_info`, `wait_for_environment` and `tool_search` work before
  approval in Default and Plan without a dialog or permission to edit.
- [x] Pagination restores a long draft and feedback without loss under a 4096-byte
  limit, including Unicode and escaped characters.
- [ ] Check atomic replacement of an open file on Windows.

## Continuing in a new chat, 16 December 2026

- [x] `restoring_a_folder_keeps_live_progress_but_needs_fresh_approval` selects
  one of two directories. The scope and next step remain visible in excerpts
  of long documents. A repeat request picks up a manual edit, and review receives
  the saved requirements. The task ID survives approval.
- [x] `restore_requires_an_explicit_saved_spec_and_does_not_replace_an_interview`
  covers a missing directory, missing requirements file, empty file, request
  without a directory name and attempt to replace an open interview. Edits
  remain blocked in every case.
- [x] In the interactive CLI on `main` with a local model simulator, the first
  request returned two directories and no active task. Explicit resumption
  returned `restored` and eight separate documents. The rest of decision D009
  was readable through `inspect_project`. Git status and diff matched before
  and after the run.
- [x] `serialized_context_fits_the_model_budget_without_splicing_documents`
  checks eight long files containing Unicode and quotation marks under a
  10,000-byte limit. The response fits the limit and includes a separate
  excerpt for each path.

## Component workflow, 16 December 2026

- [x] The `component_workflow_separates_revision_from_progress` test checks the
  order of actions in the lplan template. Before implementation, the agent
  clarifies open decisions, obtains approval for revised requirements and
  updates the log, plan and criteria. After implementation, it records results
  and the next step.
- [ ] With a live model, test selecting CSV columns and updating the expected
  headers. Confirm that the agent skips questions about the agreed file format.

## Automatic interview start, 16 December 2026 (superseded by D010)

- [x] 33 core tests matching `spec_workflow` passed. An early patch triggers
  the `begin_spec` question. The user's selection appears in `spec_context`.
  Neither the patch nor the documents are written before approval.
- [x] A second command while the question is open and a retry after cancellation
  are rejected without another dialog. Inspection through `git status && git diff`
  and `cat README.md` does not start the interview. Commands stay blocked until
  approval.
- [x] Plan stays read-only. An early command on the next turn preserves the
  approved task, which can resume through `continue_spec`.
- [x] On the then-current `main`, the built CLI ran in a pseudoterminal with
  `--no-daemon` and a local model simulator. Two `exec_command` calls triggered
  one question. Both commands were rejected. `spec_context` returned the
  `interview` phase and the selection “Draft together”. Git status and diff
  matched before and after the check. The CLI prompt test passed.

## Automatic review spec, 16 December 2026

- [x] Review receives the active approved spec without the author's history.
  No new files appear.
- [x] Without an active spec, the only new file is a draft `requirements.md`.
  A repeat review reuses it without granting permission to change code.
- [x] An incomplete review, invalid component name or missing description
  prevents writing. Existing documents remain intact.
- [x] On `main`, `/review` ran twice in a pseudoterminal with a local model
  simulator and confidence score `0.9`. The first report showed the new
  document path without internal JSON. The second request included the same
  spec path without requesting a new draft. Both reviewers had read-only access.
  After removal of the temporary document, Git status and diff matched their
  original values. The `independent_review` CLI test for incomplete review passed.
- [ ] With a live model, compare the description to the code and check that
  open questions and assumptions are separate from observed behavior.

## Independent review, 16 December 2026

- [x] The `quick_validate.py` validator accepted the skill. Compiling the
  `REVIEW_PROMPT` constant separately with `rustc` verified that the criteria
  appear once, the original response structure is present and the prompt
  excludes skill metadata.
- [x] The built CLI installed the skill in a clean profile. `debug prompt-input`
  shows the skill and the self-review rule. The build used the local V8
  revision from Cargo.lock.
- [x] The [CLI integration test](../../codex-rs/cli/tests/independent_review.rs)
  passed. It compares the criteria with the installed file, verifies SHA
  forwarding and checks that stdout shows the reason for an incomplete review.
- [x] On `main` based on `becf7aabb9`, checks through `review/start` covered
  the current diff and branch history. Each review had its own ID and a single
  copy of the criteria. Requests omitted the author's history and prior verdicts.
  The working tree stayed unchanged.
- [x] In a test project, the reviewer read the index, unstaged changes and
  a new file. Reading an older commit excluded subsequent changes. The response
  showed priority, file and line. The client received the explanation for
  `review incomplete`.
- [ ] With a live model, check target selection, defect detection, self-review and
  follow-up review after a fix. A local simulator supplied the calls and responses
  in the checks above.

## Fixes after review, 16 December 2026

152 selected core tests passed. They covered [read-only Git operations](../../codex-rs/core/src/tools/handlers/spec_repository.rs),
including availability in Plan, and [task state transitions](../../codex-rs/core/src/tools/handlers/spec_workflow_tests.rs).
Permission is tied to the project and selected executor, including Code Mode calls.
An existing shared document directory takes precedence even when writes to it are blocked.

Three [write tests](../../codex-rs/exec-server/tests/file_system/shared.rs) passed.
Only one of two concurrent attempts to create the same file succeeds.
Local and remote executors preserve the other author's file in a conflict.

The CLI ran six scenarios in test Git repositories with the `workspace-write` profile.

- [x] Diff, status, history, search and merge-base lookup were available before
  approval. A shell write attempt was rejected. No document directory appeared.
- [x] After approval, the CLI created eight documents at the root and allowed
  a project edit.
- [x] On cancellation, no documents were created and the edit stayed blocked.
- [x] Starting in a subdirectory, the agent read a file at the root, saved eight
  documents in the subdirectory and made the authorized edit there.
- [x] The new requirements revision was saved. Work resumed without a second dialog.
- [x] An existing file at the proposed `specs/` directory path survived. After
  the error, the draft remained available and project edits stayed blocked.

The output of `debug prompt-input` includes `inspect_repository`, `requirements_version`
and `specs_dir`. The Conventional Commits rule appears once. There is no automatic attribution.

Checks ran on macOS with a local model simulator that determined the call sequence.
The build used a temporary Cargo workspace with a local copy of pinned V8 revision
`90a65f8` and `RUST_MIN_STACK=16777216`. The Windows implementation was not run.

## Proposals and decision logs, 16 December 2026

143 core tests passed. New checks in [spec_workflow_tests.rs](../../codex-rs/core/src/tools/handlers/spec_workflow_tests.rs)
cover four scenarios.

- [x] The project and local logs have distinct paths. Adding rationale while
  leaving the requirements unchanged allows work to continue.
- [x] Cancellation leaves an older six-file spec unchanged. After approval,
  two logs appear without invented rationale.
- [x] Only shared documents are visible before a specific task is selected.
  Reading a long log shows the latest decisions and preserves UTF-8 character boundaries.
- [x] An attempt to replace a log is rejected. A manual edit during approval
  survives and blocks dependent edits.

The integration test `debug_prompt_input_has_spec_workflow_without_automatic_attribution`
passed. The built CLI ran three scenarios in a pseudoterminal with a local model
simulator and the `workspace-write` profile. A new project gained eight files.
An older project gained two logs while its six original documents stayed unchanged.
When asked for the rationale, `spec_context` returned both logs without writing
or opening an approval dialog. The simulator chose the call sequence. These runs
did not assess the quality of the model's proposals or answers.

Use the [export discussion](requirements.md#example-discussion) for live model checks.

- [ ] With a complete spec, the model skips the proposal round. If the columns
  are undecided, it discusses only those and preserves the agreed file format.
- [ ] Replying `2B` leaves the first item open. Accepting a round grants no write access.
- [ ] When asked “why”, the agent cites the document and decision number, checks
  superseded decisions and says when the reason is unknown.

## Task memory, 16 December 2026

139 core tests passed, including nine new [tests of transitions between messages](../../codex-rs/core/src/tools/handlers/spec_workflow_tests.rs).
Coverage included retaining the selection and draft after “Clarify”, continuing
after a plan update, canceling a new revision, completing a task, switching
projects, handling interruptions, missing documents, changed requirements,
stale IDs and selecting among several directories.

Three end-to-end runs of the built CLI used a temporary project, a local model
simulator and the `workspace-write` profile.

- [x] Two messages required one approval. A write attempt at the start of the
  second turn was rejected. After `spec_context` and `continue_spec`, the command
  updated the README without another dialog. After `finish_spec`, writes were
  rejected again.
- [x] A manual change to `requirements.md` between messages prevented continuation.
  The write command was rejected and the README retained its original contents.
- [x] A clean chat with a copy of six documents returned the directory and
  original plan. The old ID did not enable edits.

The simulator chose the tool calls. How a live model recognizes a new task,
clarification and completion remains untested. The build and tests used a
temporary Cargo workspace with the local V8 revision from the first iteration
and `RUST_MIN_STACK=16777216`.

## Second iteration results

- 130 core tests passed, covering tool registration and execution, questions
  for the user, modes and specs. A rerun used `RUST_MIN_STACK=16777216` after
  a stack overflow in the test
  `hosted_web_search_and_standalone_image_generation_follow_runtime_gates`.
- [Eight new tests](../../codex-rs/core/src/tools/handlers/spec_workflow_tests.rs)
  cover rejection of shell commands, patches and external actions, reading before
  approval, creation of six documents, cancellation and reapproval, a conflict
  with a manual edit, missing data, invalid paths, symlinks and a save failure.
  Checks also covered disabling the workflow through configuration and the absence
  of a dialog in Exec.
- Two end-to-end runs of the built CLI used a pseudoterminal, a local model
  simulator and the `workspace-write` profile. The temporary project started
  with a README. `inspect_project` returned its original contents. An early write
  command was rejected. After “Draft together” and “Approve and start”, six files
  appeared and the command then changed the README. In a separate run, after
  “Cancel”, a repeated command was rejected, the README stayed unchanged and
  no documents appeared. The simulator determined the call sequence. This check
  did not cover the model independently choosing the next question.
- Separately check continuity of a single task across model changes, `/review`
  behavior, input preservation on cancellation and document updates after the interview.

## First iteration results

- 7 tests in `context::world_state::collaboration_mode::tests` and 62 in
  `chatwidget::tests::plan_mode` passed. They covered CLI instruction
  selection, Exec behavior, mode changes and prevention of duplicate insertion
  into unchanged context.
- The integration test `debug_prompt_input_has_spec_workflow_without_automatic_attribution`
  verified that the built CLI prompt included all six document names.
- The standard V8 download stalled at the ICU submodule. Tests used a temporary
  Cargo workspace with links to the project sources and a local copy of pinned
  V8 revision `90a65f8`. The repository's V8 settings stayed unchanged.

## Checks in a test repository

- [ ] The agent answers “how does this work?” without a questionnaire or file
  creation. Asking “now fix it” in the same chat starts the dialog exactly once.
- [ ] Without a suitable spec, the agent prepares a draft and proposes options
  only for open decisions. “Clarify” preserves the draft without starting work.
- [ ] Before approval, test writes through a patch, shell and external tool
  are rejected. Cancellation, an empty reply, a stale revision and a model
  change all leave writes blocked.
- [ ] After approval, the first write saves the spec. Code changes begin once
  it is saved. A new component decision appears in the requirements, plan and
  checks before implementation.
- [ ] In a fresh chat without history, the roadmap and task directory suffice
  to identify current behavior, affected code, agreed decisions, unfinished work
  and the next check. Decisions survive a pause, resumption and a manual file edit.
- [ ] Reviewing a selected branch or commit preserves the target. The only
  permitted write is a new draft in `specs/` if there is no active spec. Fixing
  findings starts the normal approval process. `exec` and CI proceed without
  waiting for an interactive response.
- [ ] A project without specs gains four shared documents and a directory named
  with the local date and feature name. It contains `requirements.md`, `plan.md`,
  `decisions.md` and `validation.md`. The roadmap links to them. Reopening the
  task the next day creates no duplicates.
- [ ] Clarifying CSV columns updates the requirement, file generation step and
  header check. After a requirements change, previous verification cannot be
  presented as current.
- [ ] Failure to save one document keeps implementation blocked. After a retry,
  the set is complete and manual edits are preserved.
- [ ] After user verification, the roadmap reflects actual status. New tasks
  and shared constraints have moved to the appropriate documents.

## Automated checks

Add transition and write tests in core and UI scenarios alongside
`tui/src/chatwidget/tests/plan_mode.rs` and `tui/src/app/tests/new_session_tests.rs`.
After a protocol change, run `just write-app-server-schema` and inspect the schema
diff. After implementation, run these commands from `codex-rs/`.

```sh
cargo test -p codex-core spec_workflow
cargo test -p codex-tui spec_workflow
cargo test -p codex-tui plan_mode
```

## Manual acceptance

Walk through the dialog from the request to the first change. Close the chat
with a group of steps unfinished, open a new chat and ask to resume. Compare
the proposed step with the plan and current code. For each check, record the
result, a link to the test or observation and any remaining concerns.

## English repository defaults

The generated prompt must distinguish conversation and approval summaries in the user's language from English repository documents and commit messages. Fixed UI labels and draft headers should be in English. Verify approval and cancellation, multi-byte input, narrow terminal widths and the translated product profile.

Verified on 1 January 2027 against baseline `1a9cef2972c52d3af2ef1bb62389478fcdfc09ab`.

- In an isolated home directory, `codex debug prompt-input` exited successfully. Each instruction for chat and approval language, repository language, English commit messages and Conventional Commits appeared once.
- Targeted `cargo test --locked --offline --no-fail-fast` runs passed 387 tests across the app server (1), CLI (1), collaboration templates (1), config (25), core (59), harness (3), protocol (8) and TUI (289). The sandbox blocked WireMock and the keymap daemon on the first run. Both passed with local server access.
- The narrow-screen confirmation test renders a French summary with English labels and checks wrapping and emphasis. Other checks covered approval and cancellation, saved drafts, UTF-8 pagination, keyboard layouts, legacy encodings and the translated product profile.
- Rustfmt passed for the changed Rust files. Stable rustfmt warned that the import grouping option requires nightly. The repository scan found no Cyrillic in text or filenames, including hidden files, excluding Git internals, build output, installed Node dependencies and Python virtual environments. Local Markdown links and anchors under `specs/` resolved.
- The checks covered prompt construction and local behavior. They did not run a live model or the entire workspace test suite.
