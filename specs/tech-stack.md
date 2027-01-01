# harness-cli tech stack and architecture

[Mission](mission.md) · [Roadmap](roadmap.md)

## Stack and constraints

- The main implementation lives in the Rust workspace `codex-rs/`. The terminal UI
  uses Ratatui. Requests to app-server are typed, with schemas generated from Rust.
- Reuse the existing Plan and Default modes, question mechanism and approval dialog.
  Support normal manual use of Plan and clients without the new protocol fields.
- Store documents in Git as Markdown. The agent reads them from the current working
  copy. Task data in the documents does not grant permission to edit files.
- Tests use Cargo and the existing UI snapshot checks. Verify external Git and PR
  operations with test data.

## Harness fixtures

The `codex-harness` crate provides the controller simulation, Git and SQLite
recovery fixtures and an explicit [isolation API](../codex-rs/harness/src/isolation/mod.rs).
Its Docker fixture uses the fork's separate `harness-exec` binary over private
stdio. The standard CLI remains disconnected. Run `cargo test --locked -p codex-harness`
from `codex-rs/`. The [live tests](../codex-rs/harness/docker/README.md) require
pinned base, Rust and Python images and a local Linux Docker daemon with cgroup v2.
The [permission engine](../codex-rs/harness/src/policy.rs) and [approval ledger](../codex-rs/harness/src/ledger.rs)
guard typed operations through [Runtime](../codex-rs/harness/src/isolation/guarded.rs).
The controller stores each milestone's permissions and cumulative charges in
a dedicated SQLite directory separate from simulation checkpoints.

## How the current version works

| Area | Current behavior |
| --- | --- |
| Input | The [terminal UI](../codex-rs/tui/src/chatwidget/input_submission.rs) prepares the user's request. The [app-server client](../codex-rs/tui/src/app_server_session.rs) uses separate methods to start work and review. |
| Review | The [review task](../codex-rs/core/src/tasks/review.rs) passes the active spec to a separate reviewer. If there is no active spec, in normal interactive CLI mode the [handler](../codex-rs/core/src/tools/handlers/spec_review.rs) takes the description from the report, creates a new `requirements.md` and returns the path. The draft stays on disk without approval. |
| Modes | [Context assembly](../codex-rs/core/src/context/world_state/collaboration_mode.rs) adds the [spec workflow instructions](../codex-rs/collaboration-mode-templates/templates/spec.md) after the model settings for the first message and Default mode in the CLI. Manual [Plan](../codex-rs/collaboration-mode-templates/templates/plan.md) supports reading and discussion. Exec and subagents work without a dialog. |
| Proposals | The interactive CLI loads the [built-in lplan template](../codex-rs/collaboration-mode-templates/templates/lplan.md) alongside the instructions. The model compares proposals with accepted decisions and interprets plain-text replies. |
| Logs | `spec_memory.rs` builds eight paths. Shared decisions live in `specs/decisions.md` and local decisions in the feature directory. For long logs, the reader takes the latest entries up to 6000 bytes. When space is tight, `spec_context` shortens excerpts while respecting UTF-8 boundaries and the final JSON size. |
| Resuming work | [Task memory](../codex-rs/core/src/tools/handlers/spec_memory.rs) stores the directory selected through `spec_context`. The `restored` status gives access to current documents without another interview. Implementation requires approval in the current chat. |
| Approval | The [spec handler](../codex-rs/core/src/tools/handlers/spec_workflow.rs) asks for a choice through the standard question dialog. Approval stays in the current chat. Each turn starts with read access and gains edit permission after spec verification. |
| Task memory | [Chat state](../codex-rs/core/src/tools/handlers/spec_memory.rs) stores the task ID, phase and data in `thread_extension_data`. The current turn holds a reference to the permission while it runs. The permission expires when the task ends or is interrupted. Only documents persist in Git. |
| Tools | [Registration](../codex-rs/core/src/tools/spec_plan.rs) determines the available tools. Before confirmation, the [registry](../codex-rs/core/src/tools/registry.rs) allows only explicitly authorized handlers. Reading and saving the spec use the selected environment's file system and respect its restrictions. |
| In-chat review | [inspect_repository](../codex-rs/core/src/tools/handlers/spec_repository.rs) runs predefined Git operations and searches in the selected environment with read-only access. |
| Writing documents | The [executor](../codex-rs/exec-server/README.md) supports `fs/writeFileChecked`. It creates new files exclusively and checks the previous requirements content against the open file. Saving through a remote executor requires a version that supports this method. |
| Git and PRs | The [attribution extension](../codex-rs/ext/git-attribution/src/lib.rs) no longer requests the account setting. The [history handler](../codex-rs/ext/git-attribution/src/world_state.rs) cancels earlier attribution instructions. |
| Tips | [Tip selection](../codex-rs/tui/src/tooltips.rs) uses server announcements and local tips. [Model catalog loading](../codex-rs/tui/src/app_server_session.rs) excludes promotions from `availability_nux` and retains model replacement information. |

To inspect the instructions, run `cargo run --bin codex -- debug prompt-input`
from `codex-rs/`. For manual verification, run the dialog in a separate test
project. Instructions are enabled by default. Explicitly setting
`include_collaboration_mode_instructions = false` disables the interview and approval check.
