# Codex Harness specification

[Product requirements](codex-harness.md) · [Plan](plan.md) · [Validation](validation.md) · [Decisions](decisions.md) · [Roadmap](../roadmap.md)

## Objective

The author supplied `~/Downloads/codex-harness-spec.md` for `harness-cli`. This specification incorporates the complete product requirements and scope by reference to [Codex Harness](codex-harness.md). Preserve the external original. The controller iteration covers only stage 1 of Appendix B. Assign implementation to subagents and independent verification to different subagents.

## Starting point

The interactive CLI supports specification-driven work and neutral output. It stores documents under `specs/`, requests approval in chat and restores context. Stage 0 mapped integration points, linked all eight sections to stages and checks, completed the [audit and baseline](baseline.md) and prepared a reproducible A/B/C fixture. It exercised available CLI scenarios and Exec Server and checked Docker API connectivity. The report records measurement limitations and the baseline procedure. [PR #1](https://github.com/osoka34/harness-cli/pull/1) delivered these materials.

## Stage 1 deliverables and scope

- Preserve the author's meaning, terminology, constraints and priorities. Maintain the links, plan, decision log, results and roadmap. Distinguish experimental parameters from approved limits.
- Implement a minimal task loop in a separate Rust/Tokio library with a test backend, controlled clock and explicitly selected test database. Validate the Appendix A profile and reject invalid settings. Keep autonomous execution disconnected from the standard CLI.
- Implement SQLite migrations, a single writer, a bounded queue and atomic updates to state, event log and outbox. Test transition versions, stale attempts, duplicate delivery, persistence on reopen and rollback on failure.
- Test the dependency graph, available slots, path conflicts, separate phases and execution states, significant event delivery, competing budget reservations, usage reconciliation, timeouts and deadlines with synthetic events. Only test KPI formulas on synthetic inputs per D009.
- Use subagents for implementation and independent review. Resolve confirmed findings, rerun checks and record results and limitations.
- Record English commit messages in the shared project decisions. Check the change set, create an English Conventional Commit for stage 1, push the branch and open a PR against `osoka34/harness-cli:main`. Verify the published changes and share the link. The user handles the merge.
- Stop after stage 1. Stages 2–7, real workloads, paid model calls, metrics integration and changes to the original source specification are outside this iteration.

## Repository language change

Use English by default for repository content, including project instructions, system prompts, generated specifications, review drafts, documentation, examples, UI defaults and commit messages. Translate the in-repository product specification in full while retaining the external source and its historical provenance. Preserve decision IDs, requirements, algorithms, test coverage, links, code references and data formats. Keep chat responses in the user's language. Preserve multilingual input support and Unicode test intent. Check tracked files and new project files for remaining Russian text, validate references and run affected tests. Do not rewrite history, publish this translation or start stage 2 as part of this change.

## Open details

Decide how users enable the mode, where real artifacts persist, how long they are kept and who can access sensitive evidence before integrating those capabilities. Defer real workload decisions to the relevant stages of the plan.
