# Spec workflow implementation plan

[Roadmap](../roadmap.md) · [Requirements](requirements.md) · [Validation](validation.md) · [Decisions](decisions.md)

Proposal-based planning, approval and task memory across CLI turns are implemented.
The first test scenario is “update the README”.

1. The [template](../../codex-rs/collaboration-mode-templates/templates/spec.md)
   describes how to maintain the documents. The [lplan rules](../../codex-rs/collaboration-mode-templates/templates/lplan.md)
   tie deferred questions to the steps that depend on them. New requirements go
   through `submit_spec`. Before implementing a component, the agent records
   the reasons for decisions and updates the plan and criteria. After implementation,
   it records the outcome and the next step. Start with `spec_context`. If there
   is no suitable spec, prepare a draft.
2. The [handler](../../codex-rs/core/src/tools/handlers/spec_workflow.rs) uses
   the standard blocking question with a separate response ID. `submit_spec`
   prepares the title, work items, path, list of new files and, for revisions,
   an excerpt of the requirements diff. The [terminal dialog](../../codex-rs/tui/src/bottom_pane/request_user_input/mod.rs)
   styles these lines before wrapping and retains standard navigation. The default
   option is “Clarify”. Approval with a note requires discussion. This required
   no protocol changes.
3. The [registry](../../codex-rs/core/src/tools/registry.rs) checks permission
   before running the handler. Until approval, the agent can read through
   `inspect_project`, `inspect_repository`, `spec_context` and `view_image`, ask
   questions, message the user and plan. Environment information, waiting for
   readiness and tool discovery are also available in Plan. Each discovered tool
   undergoes a separate check when called. Reject early writes without a menu.
   Redirect resubmissions of an approved spec to `continue_spec`.
   See [D010](decisions.md#d010-one-approval-per-task).
4. After approval, core verifies the original content. The executor creates
   each missing document only if the file is absent. It prepares the full
   revision in a temporary file in the same directory. Before atomically replacing
   an existing document, it checks the open file against the original version.
   Core rereads the full set before enabling edits. On failure, it retains the
   draft for a retry. The model updates the other existing documents.
5. [Task memory](../../codex-rs/core/src/tools/handlers/spec_memory.rs) keeps
   state in the current chat. The proposed revision and feedback are available
   before approval. Choosing “Clarify” keeps the draft in memory until the next
   message. To read the rest of a long field listed in `active_task.truncated_fields`,
   call `spec_context` with `draft_field` and the previous `next_offset` as the byte
   `offset`. Viewing another environment preserves the task and hides its draft.
   Approval is tied to the environment, project root, directory and requirements
   text. A new approval replaces the previous permission.
6. When work resumes, `spec_context` reads the state and documents. If several
   tasks match, the model asks which one to use. When the user continues the same
   task, `continue_spec` verifies the ID, directory and eight files. Progress updates
   in the plan and validation results are allowed. To revise requirements, the
   agent submits the full text and the `requirements_version` from `spec_context`
   to `submit_spec`. Continuation checks use the latest approved revision.
   Interrupting, replacing or closing a task revokes permission. Call `finish_spec`
   only when the user explicitly ends the task or moves to a separate one.
7. In a new chat, `spec_context` lists up to 100 directories. When the user asks
   to resume a specific task, the agent passes the exact directory name and
   `resume=true` to the same tool. If several tasks match, clarify the target
   first. The `restored` state keeps the selection in the chat until approval
   through `submit_spec`. In the response, `missing` lists fields for absent
   documents and `truncated` lists paths to shortened files. For long requirements,
   roadmaps, plans and validation documents, show the beginning and the end.
   For logs, show the latest entries. The agent reads further details through
   `inspect_project`. See [D009](decisions.md#d009-continuing-in-a-new-chat).
8. `submit_spec` creates missing logs. The `project_decisions` and `feature_decisions`
   fields contain Markdown for their respective levels. When migrating from six
   documents, create only a heading if the rationale is unknown. The agent appends
   agreed entries to existing logs after confirmation. Context retrieval, saving
   and continuation use the same list of documents.
9. When there are multiple environments, the agent specifies `environment_id`.
   Permission applies to the selected environment and project. Directory selection
   accounts for write access and existing documents. `spec_context` shows the
   project root in `project_root` and the document directory in `specs_dir`.
   See the selection rules in [D004](decisions.md#d004-spec-directory-when-starting-in-a-subdirectory).
10. The [independent-review system skill](../../codex-rs/skills/src/assets/samples/independent-review/SKILL.md)
    and the [built-in review prompt](../../codex-rs/prompts/src/review_request.rs)
    use [shared criteria](../../codex-rs/skills/src/assets/samples/independent-review/references/review.md).
    The build includes the skill. In the interactive CLI, review automatically
    receives the active spec. Core limits the reviewer to read-only access on
    each executor. If it cannot enforce this, it returns `review incomplete`
    with a reason and skips saving the draft. If there is no active spec, the
    reviewer describes behavior from the code and the harness saves a new
    `requirements.md` for inspection. See [D008](decisions.md#d008-review-specification).

The next step is to test proposals with a live model using the CSV export example.
The model interprets each new message. The CLI checks that the specified spec
belongs to the active task. The remaining UI and protocol changes follow.

Paths below are relative to `codex-rs/`. A plus sign (+) marks a proposed new file.

## Group 1. Dialog and approval

Use the existing Plan and Default modes. Plan already supports questions and
`<proposed_plan>` output. Standard Plan requires a complete plan, while Default
encourages assumptions and autonomous action. The interview needs separate
instructions that apply only for the duration of the task. Invoking `/plan`
manually retains its usual behavior.

| File | Change |
| --- | --- |
| `tui/src/chatwidget/spec_workflow.rs` (+), `tui/src/chatwidget.rs` | Keep the task dialog state, original input, path, draft revision and pending response. Show a summary before approval. |
| `tui/src/chatwidget/input_submission.rs`, `input_flow.rs` in the same directory | Distinguish new input, replies, queued messages and continuations. Restore input on cancellation. Prevent duplicate task submissions. |
| `core/src/tasks/review.rs`, `core/src/tools/handlers/spec_review.rs` | Preserve the original `ReviewTarget`, including branch and SHA. Pass the active spec separately from the target. Without an active spec, accept a draft with the report and save it without overwriting files. |
| `tui/src/chatwidget/streaming.rs`, `turn_runtime.rs`, `plan_implementation.rs` | Reuse existing Markdown and the confirmation dialog. Tie confirmation to a specific version and prevent bypasses through a new chat. |
| `tui/src/app/session_lifecycle.rs`, `core/src/session/approved_plan.rs` | When transferring an approved task to a clean session, pass the reference and revision. Verify that the file is accessible. |

## Group 2. Model and tool behavior

1. Start a new task with read-only access. In this state, the model can answer
   questions, find a spec or draft one from the code. Reject premature writes
   without opening a menu or retrying the call.
2. In Default, use the short spec instructions. Before approval, allow only
   sandboxed reads and conversation. Block writes through patches, arbitrary
   shell commands with write access, external actions and delegated edits.
   Skip any tool for which read-only isolation is unavailable.
3. After the user selects “Approve and start”, save the four feature files
   and the shared documents through a controlled spec write operation. Restrict
   it to the selected paths within the project. Check for symlink escapes
   and changes to the original file. Then continue with normal project permissions.
   Approval does not expand environment permissions.
4. Present open decisions in chat as numbered proposals with options. Wait for
   an answer. Update the spec before implementing anything that depends on the
   decision. Keep the task open across individual model responses.

| File | Change |
| --- | --- |
| `core/src/session/spec_workflow.rs` (+), `core/src/session/turn_input.rs`, `turn_context.rs` | Track task state in core. Check transitions by task ID and revision. If state is lost, return to read-only access and restore context from the documents. |
| `core/src/context/world_state/collaboration_mode.rs`, `core/src/session/world_state.rs` | Select instructions for the current phase after resolving model settings. Account for catalog overrides, model changes and context compaction. |
| `collaboration-mode-templates/templates/spec.md`, `collaboration-mode-templates/src/lib.rs` | Describe the interview, how to tell when enough information is available, document maintenance and behavior after approval. Check against `templates/plan.md` and `templates/default.md` in this package. |
| `core/src/tools/handlers/spec_workflow.rs`, `core/src/tools/handlers/mod.rs`, `core/src/tools/spec_plan.rs` | Register task reading, approval, continuation and completion. The model can propose a draft. Only the user can confirm it. |
| `core/src/tools/registry.rs`, `core/src/tools/router.rs` | Enforce permissions at execution time, including nested calls. Use an allowlist of operations and a read-only profile. Hiding a tool from the list is insufficient. |
| `tools/src/tool_config.rs`, `core/src/tools/handlers/request_user_input.rs` | Check that questions are available in both phases. Keep a plain-text fallback for Default when the feature is unavailable. |

## Group 3. Protocol and recovery

For future explicit task selection in the TUI, add an optional `specWorkflow`
field to `turn/start` with the task ID, action and revision. Keep the `review/start`
contract unchanged. Core determines the active spec. Treat document text as
user data. Confirmation commands in a document or model response cannot
change state.

- Prepare requests in `tui/src/app_server_session.rs` and
  `tui/src/app_server_session/user_message_submission.rs`.
- Define contracts in `app-server-protocol/src/protocol/v2/turn.rs`
  and `protocol/src/turn_input.rs`. Update struct construction sites and schemas.
- Handle requests in `app-server/src/request_processors/turn_processor.rs`.
  Clients without the new fields continue using the old contract.

## Group 4. Storage and validation

1. Document discovery is implemented in `core/src/tools/handlers/spec_memory.rs`.
   When resuming, the agent reuses the date and path of the existing task.
2. In `core/src/tools/handlers/spec_workflow.rs`, check the file set and versions
   before writing. Retain state for a retry after a partial write. Keep ordinary
   edits blocked until the full set passes verification.
3. In the `spec.md` template, specify the structure defined in the requirements
   and how to keep documents in sync. Test clarification of a single decision,
   resumption and moving to the next phase.
4. Run the [acceptance scenarios](validation.md) and present the results to the user.

## English repository defaults

Apply [project D004](../decisions.md#d004-english-repository-content) to the spec template, review draft, approval labels, default log headings and initialization prompt. Keep user-supplied summaries and notes intact. Check narrow-screen formatting, option dispatch, draft creation, prompts, Unicode fixtures and document links.

Completed on 1 January 2027. Updated the collaboration and initialization prompts, core spec handlers, terminal dialog and regression tests. [Verification](validation.md#english-repository-defaults) passed. Future repository drafts should follow D004.
