# Project decisions

[Mission](mission.md) · [Roadmap](roadmap.md) · [Tech stack](tech-stack.md)

## D001. Where to record decisions

16 December 2026 · Accepted · User decision

The user wants to recover the reasons for a choice even after losing chat history.
Record decisions that affect multiple features in shared documents. Keep a local
log in the task directory. A link to the document and decision number lets readers
recover the rationale without copying the entire entry.

We considered keeping only the current requirement. Replacing it would then lose
the circumstances that led to it and the reasons for rejecting alternatives.
For example, if someone proposed a technology again, it would be unclear whether
we had discussed it before. When revising a decision, keep the original entry
with a link to its replacement.

## D002. Managing tasks through conversation

16 December 2026 · Accepted · User decision

The user wants to describe tasks and ask about decisions in ordinary messages.
Internal tools handle context retrieval and approval. We deferred the proposed
separate commands for browsing, switching tasks and looking up the rationale.
We can revisit them if users need manual control from the terminal.

See [spec workflow decisions](2026-12-15-spec-workflow/decisions.md).

## D003. Commit message language

1 January 2027 · Accepted · User decision

Write the subjects and bodies of all new commits in English throughout the project.
Keep the Conventional Commits 1.0.0 format, for example
`feat(harness): add a milestone controller with a simulated backend`.
This keeps Git history in one language regardless of the language used to discuss the task.

## D004. English repository content

1 January 2027 · Accepted · User decision

Use English by default in project files, system instructions, generated documents, and fixed UI text. Keep conversations and dynamic approval summaries in the user's language. This keeps the repository consistent while preserving multilingual interaction and Unicode support. Apply [D003](#d003-commit-message-language) to commits. Preserve the external source specification and translate its repository copy. Historical checksums describe the versions originally checked.
