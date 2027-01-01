# Requirements for replies, commits and pull requests

[Roadmap](../roadmap.md) · [Plan](plan.md) · [Validation](validation.md) · [Decisions](decisions.md)

## Context

Account policy could previously add instructions for a commit trailer and a PR link. Terminal tips could also promote the app. The user wants results without unsolicited tool attribution.

## Scope and decisions

- Remove automatic attribution from every extension entry point, including the debug prompt, resumed conversations and plugin operations that create or update pull requests.
- Do not append a co-author to commit messages. Preserve user text, other authors' trailers, templates and service markers. Do not rewrite history.
- Write every commit message the interactive CLI agent proposes, creates or edits in English under [project D003](../decisions.md#d003-commit-message-language) and follow [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/). Select the type by the purpose of the change and include a parenthesized scope when useful. Mark breaking changes with `!` before the colon or a `BREAKING CHANGE:` footer. See [D002](decisions.md#d002-commit-message-format) for allowed types and scope.
- Give neutral replies in the user's language and useful terminal tips without advertising. Keep exact names, commands and addresses when relevant to the question or the recipient of data.
- Preserve authentication, licensing, the binary name and API compatibility.

This change is independent of the specification interview. Test both account settings.
