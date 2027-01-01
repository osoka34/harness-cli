# Decisions on neutral responses and Git

[Requirements](requirements.md) · [Plan](plan.md) · [Validation](validation.md)

## D001. Preserve user signatures

15 December 2026 · Accepted · Scope set by the user, approach chosen by the agent

The user asked to remove automatic attribution and advertising from tips and
responses. We disabled mandatory attribution when generating instructions. We
preserved the original commit and PR text, author signatures, technical names
and addresses. Stripping mentions throughout the text could distort information
the author explicitly supplied or alter setup commands.

## D002. Commit message format

16 December 2026 · Accepted · Format chosen by the user, types chosen by the agent

The user wants consistent messages following Conventional Commits. The standard
defines `feat` and `fix` and allows additional types. For the harness, we chose
`feat`, `fix`, `refactor`, `perf`, `docs`, `test`, `style`, `build`, `ci`, `chore` and `revert`.
The prefix distinguishes behavior changes from refactoring or maintenance.

The rule applies as soon as the agent suggests a message in chat. When generating
AGENTS.md through `/init`, the agent may reuse compatible component names from
Git history. Older subjects without a type should never serve as examples.
We leave Git hooks uninstalled to preserve the manual commit workflow. Preserve
signatures under [D001](#d001-preserve-user-signatures).

## D003. Promotional tips from the model catalog

16 December 2026 · Accepted · Agent implementation

After we removed local promotional tips, a GPT-6.1 ad reappeared at CLI startup.
It came from the model catalog's `availability_nux` field, which the terminal
displayed in place of a regular tip. We drop this field when preparing the
catalog for the TUI so the rule still applies when the server updates the text.
A filter based on the model name would miss the next promotion. Model selection,
migration information, the end-of-support date and service announcements remain
available.
