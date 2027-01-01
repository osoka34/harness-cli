# Plan to remove automatic attribution and advertising

[Roadmap](../roadmap.md) · [Requirements](requirements.md) · [Validation](validation.md) · [Decisions](decisions.md)

Code changes for groups 1 and 2 are in place. Verification in the built
application remains open. Paths are relative to `codex-rs/`.

## Group 1. Commits and pull requests

Previously, `ext/git-attribution/src/policy.rs` read `commit_attribution_enabled`
from account settings. The extension fetched the policy in advance and added
instructions for a co-author credit and a PR link. It now handles only traces
of old instructions in the history.

- In `ext/git-attribution/src/lib.rs`, remove policy loading, warmup and caching.
  Delete the obsolete `policy.rs` and clean up dependencies in `ext/git-attribution/Cargo.toml`.
- In `ext/git-attribution/src/world_state.rs`, keep detection of old instructions.
  Add nothing to a fresh chat. When restoring an old chat with an active
  attribution requirement, cancel it once with a neutral instruction. Check the
  old and new formats, repeated resumption and context compaction.
- Connect the simplified handler in `app-server/src/extensions.rs` and the debug
  prompt builder in `cli/src/main.rs`. Remove unnecessary parameters from
  `app-server/src/message_processor.rs` and `app-server/src/mcp_refresh.rs`.
  Leave other account settings requests unchanged.
- In `git-utils/src/baseline.rs`, change `BASELINE_COMMIT_MESSAGE` to the neutral
  `Initialize git baseline`. This separate internal snapshot has no role in
  attribution in the user's repository.
- Never add `Co-authored-by: Codex <noreply@openai.com>` or
  `Generated with [Codex](https://openai.com/codex/).` automatically. Preserve
  user-entered text, co-authors, `Signed-off-by`, templates and hidden PR markers.
  Leave history intact.

## Group 2. Responses and terminal tips

- Remove the product introduction from `protocol/src/prompts/base_instructions/default.md`
  and `models-manager/prompt.md`. In the CLI instructions through
  `core/src/session/world_state.rs`, require neutral responses without self-promotion,
  including when loading a model from the catalog. Keep precise technical names
  when needed for an answer. Avoid word filters on the finished text.
- In `tui/assets/tooltips.txt`, keep useful command tips and remove promotional
  links. In `tui/src/tooltips.rs`, exclude app promotions from priority selection
  and the random list. Check remote announcements and their preloading in
  `tui/src/lib.rs`. Keep important update and error notices.
- In `tui/src/app_server_session.rs`, exclude the promotional `availability_nux`
  field when preparing the terminal catalog. Preserve the replacement model
  information and end-of-support date.
  See [D003](decisions.md#d003-promotional-tips-from-the-model-catalog).
- Renaming the binary, packages or environment variables, replacing API addresses
  and changing authorization, `LICENSE` or `NOTICE` are outside scope. Keep
  recipient information visible when sending data.

## Group 3. Regression checks

1. Update extension, app-server and CLI tests and tip snapshots.
2. Check restoration of old sessions and messages from test tools.
3. Complete [manual acceptance](validation.md) and update the roadmap.

## Group 4. Conventional Commits

1. In `collaboration-mode-templates/templates/spec.md`, define the subject format,
   type selection and breaking change markers under [D002](decisions.md#d002-commit-message-format).
2. Align the AGENTS.md generation rules in `tui/assets/prompt_for_init_command.md` with that format.
3. In `cli/tests/login.rs`, check the final prompt and the absence of automatic attribution.
