# harness-cli roadmap

[Mission](mission.md) · [Tech stack and architecture](tech-stack.md) · [Decisions](decisions.md)

The CLI keeps the active task across messages in the same chat. A new chat
restores context from the documents and requires fresh confirmation before edits.

## Phase 1. Spec workflow

- [x] Load instructions for the first message and normal interactive CLI mode.
- [x] Block editing tools until approval and verification of the full document set.
- [x] Find a suitable spec and immediately prepare a draft if none exists.
- [x] Request approval once per task and again when requirements change. Continue subsequent steps without a menu.
- [x] Read a saved spec in a new chat and offer a choice when several directories match.
- [x] Add lplan proposals for open decisions only and two decision logs.
- [x] Use a model simulator to test review without writes and continuation after revising requirements.
- [x] Apply `independent-review` criteria to the system skill and built-in `/review`.
- [x] Pass the active spec to `/review` without a menu. If there is none, save a draft based on the code.
- [ ] Use a live model to check independent review and the accuracy of the current behavior description.
- [ ] Test the discussion with a live model from the initial request through saving documents.
- [x] Clarify open decisions before work on the dependent component and update the validation criteria.
- [x] Restore the selected directory in a new chat without repeating the interview or carrying over approval.
- [ ] Check behavior on cancellation, review and restart.

[Requirements](2026-12-15-spec-workflow/requirements.md) · [Plan](2026-12-15-spec-workflow/plan.md) · [Validation](2026-12-15-spec-workflow/validation.md) · [Decisions](2026-12-15-spec-workflow/decisions.md)

Next, use a live model to check how the agent distinguishes a clarification from
a new task, accounts for prior decisions, proposes options and records the
rationale for each component.

## Phase 2. Neutral responses and Git

- [x] Remove the source of automatic attribution instructions and account policy loading.
- [x] Remove local promotional tips and app promotions.
- [x] Exclude ads from the CLI model catalog while retaining deprecation notices.
- [x] Specify Conventional Commits in the agent instructions and `/init` template.
- [x] Test old chat restoration and account switching with a local test server.
- [ ] Check responses, commit messages and PR text with test data.

[Requirements](2026-12-15-neutral-output/requirements.md) · [Plan](2026-12-15-neutral-output/plan.md) · [Validation](2026-12-15-neutral-output/validation.md) · [Decisions](2026-12-15-neutral-output/decisions.md)

This phase can be implemented independently of the first.

## Phase 3. Autonomous milestone development

- [x] Save the [author's v1.0 specification](2027-01-01-codex-harness/codex-harness.md) and map eight groups of requirements to stages and acceptance criteria.
- [x] Stage 0. Check the standard CLI, prepare a sample and record available metrics and gaps in the [report](2027-01-01-codex-harness/baseline.md).
- [x] Stage 1. Test the [controller](../codex-rs/harness/src/lib.rs), budgets and deadlines with a test executor. See [results](2027-01-01-codex-harness/validation.md#v1-simulation-regressions).
- [x] Stage 2. Verify Git checkpoints, recovery and operation reconciliation with a mock executor. See [V4 and V6 results](2027-01-01-codex-harness/validation.md#stage-2-recovery-checks).
- [x] Stage 3. Verified Docker and worktree isolation on backend B. See [V2 results](2027-01-01-codex-harness/validation.md#stage-3-isolation-checks).
- [x] Stage 4. Verified milestone permissions and [Rust and Python environment profiles](2027-01-01-codex-harness/plan.md#stage-4-environment-profiles).
- [ ] Stage 5. Take one task through local integration, then run the graph of A, B and C with interruptions.
- [ ] Stage 6. Compare two execution methods, calculate KPIs from the log and connect exports and dashboards.
- [ ] Stage 7. Run a pilot of up to 20 tasks and compare KPIs with the original CLI.

[Scope](2027-01-01-codex-harness/requirements.md) · [Plan and fork map](2027-01-01-codex-harness/plan.md) · [Validation](2027-01-01-codex-harness/validation.md) · [Decisions](2027-01-01-codex-harness/decisions.md)

Stage 0 is complete. The standard build passed and the Docker API is available
through OrbStack. A baseline run with agents on the original revision is planned
before comparison with the pilot. Stages 1 and 2 passed in simulation.
Stage 3 passed on OrbStack with a [shared 91.7 MB image](2027-01-01-codex-harness/validation.md#compact-image-checks).
Stage 4 passed [V3 and offline environment checks](2027-01-01-codex-harness/validation.md#stage-4-verification). Stage 5 starts with a single task through local integration.

## After each phase

Check the result against the criteria and show the user any points of contention.
After verification, mark completed items and reassess the next step. Move shared
decisions into the mission or tech stack description. Add independent new work
as a separate phase.

## Repository language

Completed under [D004](decisions.md#d004-english-repository-content). Repository text defaults to English. Chat and approval summaries follow the user's language. [Verification results](2026-12-15-spec-workflow/validation.md#english-repository-defaults) cover prompts, UI, links and tests.
