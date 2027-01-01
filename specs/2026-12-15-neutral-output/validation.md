# Validation of responses, commits and PRs

[Roadmap](../roadmap.md) · [Requirements](requirements.md) · [Plan](plan.md) · [Decisions](decisions.md)

Automated checks passed. Manual acceptance of responses and final commit
and PR text remains open.

## Model catalog, 16 December 2026

- [x] Two terminal catalog conversion tests matching `model_preset_from_api_model`
  passed. The model card excludes promotional text. The model stays in the list,
  and the replacement name and end-of-support date are preserved.
- [x] A fresh CLI session on `main` with a local model simulator displayed a
  keyboard shortcut tip at startup. No GPT-6.1 ad appeared. The model request
  contained the Conventional Commits rule and omitted the automatic attribution block.

## First iteration results

- 3 extension tests, 7 app-server integration tests, 15 tip tests and
  `reset_creates_fresh_baseline` passed. The server tests ran again with a local
  server allowed to ensure the network scenarios ran.
- The CLI test from the [interview checks](../2026-12-15-spec-workflow/validation.md)
  confirmed that the debug prompt contained no automatic attribution.
- Requests to the test server were checked. No real commits or PRs were created.

## Conventional Commits verification, 16 December 2026

All 14 tests in `cargo test -p codex-cli --test login` passed. The build used
a local copy of V8 at the revision from Cargo.lock in a temporary working directory.
The output of `target/debug/codex debug prompt-input` contains the rule once and
omits automatic attribution. This check covers the instructions the agent receives.

## Criteria

- [x] The integration test checks both subject formats, all 11 types, breaking
  change markers and the absence of automatic attribution.
- [ ] Asked to suggest messages for a new feature, a refactor and an update to
  maintenance files, the agent selects `feat`, `refactor` and `chore`, respectively.
  The agent creates commits only on explicit request. A breaking change includes
  `!` or `BREAKING CHANGE:` in the message.
- [ ] In a test project with free-form commit history, `/init` specifies
  Conventional Commits in the new AGENTS.md.
- [ ] With the server setting both enabled and disabled, a fresh prompt leaves
  attribution optional. Restoring an old session cancels the prior requirement.
  Test commits, amendments, PR creation and PR updates add no automatic
  attribution and preserve other authors' signatures.
- [ ] Ordinary responses and tips contain no ads. Setup instructions for a
  specific provider retain the correct names, commands and addresses.
- [x] Neither the debug prompt nor the server requests the setting for automatic
  attribution. Restoring the history again does not duplicate the instruction
  canceling the old requirement.
- [x] The internal Git snapshot contains no promotional attribution.
- [ ] The PR template, hidden markers and user-provided `Signed-off-by` remain unchanged.
- [ ] Important notices and data recipient information remain visible.

## Automated checks

Check model requests and arguments to test Git tools without publishing a real PR.
Update `ext/git-attribution/src/git_attribution_tests.rs`,
`app-server/tests/suite/v2/git_attribution.rs`, `cli/tests/login.rs` and tip tests.
After implementation, run these commands from `codex-rs/`.

```sh
cargo test -p codex-tui tooltips
cargo test -p codex-git-attribution
cargo test -p codex-app-server git_attribution
cargo test -p codex-cli --test login
```

## Manual acceptance

Compare the agent's proposed messages with the user's original text. Check
an ordinary response, a technical question about a specific provider and startup
tips. Record results and findings before closing the phase.
