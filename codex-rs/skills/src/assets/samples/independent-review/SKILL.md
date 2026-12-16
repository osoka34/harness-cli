---
name: independent-review
description: Review a code change or recheck a fix against a Git target and optional spec. Use for code review and independent second opinions, without applying fixes or publishing results.
license: MIT. See LICENSE.md.
---

# Independent review

Review only on request. Establish the target and any applicable spec. In chat, resolve ambiguity about the spec before reviewing. Proceed without one when unavailable or declined. Never require a new spec for a review.

Use the harness's existing fresh review session when available. Give a fresh reviewer only the target, applicable spec, usage constraints and requested focus. Leave out the author's conclusions, prior verdicts and suspected bugs unless the user specifically asks to verify them. Never start a nested reviewer or external CLI. If you have the implementation conversation, label your assessment a self-review. Do not claim independent clearance.

Apply the [review criteria](references/review.md). In a restricted chat use the available read-only repository tools. If the criteria file cannot be opened, disclose the limitation and check the actual diff against its base, tracing each regression to a reachable trigger and concrete harm.

In chat, report confirmed findings first in descending priority (P0 blocker through P3 minor), with file and line, trigger, impact and a minimal remedy. State what you checked and any gaps. Use the host's structured format when required.

Stop after the report. A request to fix findings follows the normal spec approval process. Verify each claim before changing code. When asked to recheck, start from the revised state and verify affected paths again. Never carry a clean verdict across edits.
