# Spec workflow decisions

[Requirements](requirements.md) · [Plan](plan.md) · [Validation](validation.md) · [Project decisions](../decisions.md)

## D001. Proposals only for gaps in the spec

16 December 2026 · Accepted · User decision

The agent starts with the current requirements and decisions. If there is no spec,
it drafts one based on the project. For each significant gap, it proposes a concrete
option, explains why and offers alternatives where possible. If the decisions are
already in place, it moves on to the plan.

We initially considered a series of questions in the style of Grill Me. This would
make users repeat information already in the documents. We adopted the
[lplan approach](https://github.com/lucasmeijer/lucas-skills/blob/main/skills/lplan/SKILL.md).
The number of proposals depends on how many decisions remain open. A fixed quota
would encourage unnecessary discussion for simple changes.

## D002. Selecting an option and authorizing edits

16 December 2026 · Accepted · Agent implementation

A short reply of `2B` selects only option B for the second item. Other open items keep
their numbers. The original approach could also treat earlier items as accepted.
Here that would attribute decisions to users who might never have considered them.

Edits require approval of a short spec through the standard approval process.
Selecting an option leaves the write restriction in place. Once approved, work
can continue in the same chat. Discuss details that do not affect the first
step before working on the component that depends on them.

## D003. Migrating older specs

16 December 2026 · Accepted · Agent implementation

Older projects already have six files. Report missing decision logs when reading
the spec. After approval, create only the missing logs. If there is no verified
rationale, include only the heading. Reconstructing motives from current code
would present speculation as historical fact.

When resuming, check that the document set is complete and the requirements
are unchanged. Adding rationale to a log leaves the approved scope intact.
A change in behavior requires updated requirements and fresh approval.

See [project decision D001](../decisions.md#d001-where-to-record-decisions).

## D004. Spec directory when starting in a subdirectory

16 December 2026 · Accepted · Agent implementation

In `workspace-write` mode, write access may be limited to the current subdirectory.
Keep the Git root for reading the project. If there is no shared `specs/` directory
and the agent cannot create one at the root, propose `specs/` in the current
writable directory. Show the path before approval. When starting again from the
same directory, reuse the existing directory even if permissions have expanded.

A shared directory at the root takes precedence. If it is read-only, tell the user
before starting the dialog. Creating a parallel copy could hide manual edits and
decision history. Approval does not expand environment permissions.

## D005. Revising requirements and protecting manual edits

16 December 2026 · Accepted · Agent implementation

Previously, approval recorded the old version of `requirements.md`, and the agent
edited the text in the next action. When work resumed, the system treated its
own update as an external edit. The agent now shows the diff and submits the
full revision along with the source version. One approval covers saving that
revision and continuing work on it.

To protect files another author adds between the check and the write, the
executor creates new documents with a separate `fs/writeFileChecked` operation.
An older executor will reject an unknown operation. If we added an optional flag
to the existing request, an older executor could ignore it and overwrite
another author's file.

## D006. Independent review

16 December 2026 · Source suggested by the user, adaptation chosen by the agent

From [Paweł Huryn's independent-review](https://github.com/phuryn/product-engineering/blob/main/ai-shipping/skills/independent-review/SKILL.md)
we adopted a fresh context, a check of the change's scope, an analysis of the
consequences and a follow-up check of fixes. The built-in `/review` already starts
a separate session without the implementation history. It can use the same model
and project settings, so it lacks the full isolation of an external process.
The skill and the session need the same review criteria.

Review only the selected target. Findings about pre-existing code should have
no effect on the verdict for the patch. Critical pre-existing issues can be
mentioned separately. A review request does not authorize automatic fixes,
writing a report to disk or publishing changes. We therefore left out the
original external launcher and release cycle.

## D007. Initial question on an early edit attempt

16 December 2026 · Superseded by [D010](#d010-one-approval-per-task)

A rejection message alone is insufficient if the model calls a write tool again.
At the permission check, use the shared `begin_spec` dialog and task memory.
Concurrent calls must open at most one dialog. The answer selects the source of
the requirements. Do not retry the original call after the answer because
approval and document saving are still pending.

## D008. Review specification

16 December 2026 · User decision

The user wants to examine current behavior personally before deciding what
to change. We dropped the proposed spec selection step before review. Use the
active task for the same project. If there is none, immediately save a description
based on the code so the user can return to it after the chat ends. Keep defects
and comments in the review report.

This adds one exception to [D006](#d006-independent-review). After review, the
harness may create only a new requirements draft. The separate reviewer leaves
the project untouched. The implementation plan and decisions will follow when
the user approves future changes. Saving the draft does not imply acceptance
of current behavior.

## D009. Continuing in a new chat

16 December 2026 · Accepted · Agent implementation

The user wants to resume work from the documents without repeating the interview.
Browsing a directory leaves the task unchanged because the agent may be comparing
multiple specs or answering a question. To resume, the agent explicitly specifies
the directory in `spec_context` with `resume=true`. The selection persists only
if `requirements.md` is nonempty and the chat has no active task. This adds
no new user commands.

Store a reference to the directory and reread the documents on the next request
to pick up manual edits. Approval is specific to a chat. A restored task requires
confirmation through `submit_spec` before edits. For long documents, show the
beginning with the scope and the end with current progress. Showing only the
beginning caused the agent to miss recent blockers and the next step.

During a CLI test with eight documents, the response length limit cut out
the middle of the JSON. The end of the decision log appeared inside
`tech-stack.md` in the model's context. The files on disk were unchanged.
We therefore check the size of the entire serialized response and shorten
each excerpt individually if necessary. Paths to shortened documents remain
available for reading through `inspect_project`.

## D010. One approval per task

21 December 2026 · User decision

The agent sometimes closed a task after a single step. The next step in the same
directory required another approval. Attempting to run a blocked command could
also trigger a question about the spec source even when reading the project.

Remove the source selection step. The agent finds the spec and prepares a draft
if needed. The menu appears for a new task involving edits and for revisions to
the requirements. Keep the task across messages. Resubmitting the same spec
directs the agent to verify it through `continue_spec`. This checks the files
on disk and prevents a matching path alone from granting permission. D009 applies
in a new chat.

## D011. Approval dialog content

21 December 2026 · User request, layout chosen by the agent

A question counter and a single colored paragraph made it hard to tell what
work the agent was asking the user to approve. Put the action on the first line,
the details in a short list and the paths below it. The title distinguishes
new work from a revision. Keep the text readable in clients without formatting.
In the terminal, style lines before wrapping so emphasis survives width changes.
Reuse the existing blocking `submit_spec` question to preserve keyboard controls,
confirmation behavior and write permissions.
