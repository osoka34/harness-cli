# Specification workflow requirements

[Roadmap](../roadmap.md) · [Plan](plan.md) · [Validation](validation.md) · [Decisions](decisions.md)

## Context and scope

A new session must have access to agreed requirements, decision rationale and current tasks without the previous conversation. This applies to the interactive terminal with a local app-server. The [technology overview](../tech-stack.md) describes the original implementation.

Use the user's language in conversation and dynamic approval summaries. Default to English for repository files, system instructions, generated documents, review drafts and fixed UI labels under [project D004](../decisions.md#d004-english-repository-content). Preserve multilingual input and Unicode handling. Translate existing repository content and verify references, behavior and tests. Leave the external original, Git history and published branches intact.

## Starting work

**Answer straightforward questions directly. Every change requires a specification.** The next agent must be able to continue from it without access to chat history.

| Request | First action | Result |
| --- | --- | --- |
| “How does export work?” | Read the available context and answer without an interview. | Unchanged working tree. |
| Review | Use the active spec automatically. Skip the selection menu. | Findings in chat. Without an active spec, `/review` saves a draft based on the code. |
| “Fix the finding”, “update the README”, “add export” | Find a matching spec or prepare a draft. Request approval once for the task. | Current spec and approved changes. |
| “Why does it fail? Fix it if you can.” | Diagnose immediately. Obtain approval before the fix. | Diagnosis in chat and an updated spec if a fix follows. |

### Independent review

Check the selected diff against the code and approved spec when available. For each confirmed regression, give the scenario, impact, priority and changed lines. Distinguish existing defects from defects the change makes reachable for the first time. Disclose incomplete coverage when significant changes cannot be inspected. After a fix, previous findings describe only the old state.

Use a fresh built-in `/review` session for independent verification. Explicitly label a review in the author's conversation as a self-review. See [D006](decisions.md#d006-independent-review).

In the interactive CLI pass the active project spec to the reviewer without chat history and keep the review target unchanged. If no active spec exists, save a clearly labeled draft in `specs/YYYY-MM-DD-<component>/requirements.md` after review. Describe purpose, current behavior, limitations, testable scenarios and open questions with code references. Distinguish observed behavior from requested behavior. Include the path in the result. Do not edit code, replace existing documents or grant implementation access. Approval for edits remains a separate step.

### Reading the project

Before approval, chat and manual Plan must support Git status, history, revision comparisons, staged and unstaged diffs and text search. If the executor cannot guarantee read-only operation, do not escalate the command. Specify the executor when several environments are available. Approval for a previous project or executor does not grant write access after a switch.

### Approving changes

First check the active task, saved specs and decisions. Read any user-specified document. If no matching spec exists, draft one immediately from the request, code and tests. Ask only about significant gaps. Wait if the user explicitly asks to supply their own document later.

Show a menu once before a new editing task and again when requirements change. Use “Task approval” or “Requirements change” as the heading. The bold first line names the action and target. Follow it with one to three concrete changes or acceptance criteria. After a blank line, show the directory relative to the working directory when possible and group new files. On revision, color added and removed lines while retaining `+` and `-` for monochrome terminals. “Clarify” retains the draft for discussion. After clarification, present the revised text. Silence and cancellation grant no write access.

Reject calls to locked tools without opening a menu or retrying automatically. Tell the agent how to inspect the project or continue approved work.

### Task boundaries

- Apply the same rules to the first message, a startup command-line request and a new independent request in an existing chat. Approval is task-specific.
- Answering a question, clarifying the current requirement, choosing a menu option, retrying automatically and moving from approval to code all preserve the live task ID. Implementing the next component, testing, addressing review findings and making a requested commit within scope require no repeat approval. A progress report keeps the task open. Close it on user request or when switching tasks. Restoration from files retains the folder and requires approval before editing. The agent does not ask the user to rewrite the spec.
- After a task ends, its approval cannot authorize further changes. To fix the result, the user may continue the previous spec. They may also explicitly request a new task in chat. If a change of goal is ambiguous, ask “Is this a follow-up or a separate task?” A separate task receives its own spec and approval.
- Utility commands such as `/status`, manual `!` commands, background events and internal subagent calls do not trigger interviews. The main agent handles the dialog.

## Preparing proposals

1. Read existing documents, both decision logs, code and tests. Build on agreed decisions. If everything is settled, show the plan and proceed to approval or continuation.
2. If the spec is missing, recover known facts and draft a short version. Discuss only gaps, starting with the choice that affects the most downstream work. Give each proposal a number, a recommendation and a reason. Label real alternatives with letters and briefly explain the consequences.
3. Accept natural-language responses. `2B` changes only item 2. An unqualified `OK` accepts the current round. After a partial answer, summarize accepted, open and deferred items in one line. Keep the numbering and reassess dependent proposals.
4. As soon as the goal, first component and testable outcome are clear, show the draft task or revised requirements and request approval through the dialog. Resolve remaining component decisions before implementing them. Chat replies alone do not enable writes.
5. When asked why, locate the decision and cite its path and ID. Check links to superseding entries. Acknowledge unknown rationale explicitly. Do not open approval or edit documents in response to a question.

### Example discussion

> **User** — Add order export. Draft the spec yourself.
>
> **Agent** — The project already supports list filters and pagination.
>
> **1.** I suggest adding export to the order list, where users can see their filters.
>
> **2.** I suggest exporting all matches so users do not have to combine pages. Option A exports only the visible page. Option B exports only selected rows.
>
> **User** — 1 OK, 2B.
>
> **Agent** — Accepted 1 and 2B. Column selection is deferred until file generation.
>
> The draft covers CSV export from the order list. First implement selection of checked rows. With three orders selected, the file must contain exactly three orders.

## Lifecycle of a change specification

Before approval, the implementation draft lives in task state. [D008](decisions.md#d008-review-specification) describes the exception for documenting current behavior during review. Discussion and read-only inspection are available. The agent shows the proposed folder path and the actions “Approve and start”, “Clarify” and “Cancel”. Approval applies to the displayed revision of that task. Editing the draft invalidates previous confirmation.

## Agent-generated documents

Shared documents describe the entire project. Give each independent feature its own directory. An order export feature would use this structure.

```text
specs/
├── mission.md
├── tech-stack.md
├── roadmap.md
├── decisions.md
└── 2026-12-15-orders-export/
    ├── requirements.md
    ├── plan.md
    ├── decisions.md
    └── validation.md
```

| Project document | Information to maintain |
| --- | --- |
| `mission.md` | Audience, problem, expected outcome and boundaries. |
| `tech-stack.md` | Actual technologies and component relationships, entry points, constraints, conventions and verification methods. |
| `roadmap.md` | Small phases in order, current status, links to specs and the next step. |
| `decisions.md` | Project-wide decisions, reasons, alternatives and links to revisions. |

First read these four documents, related specs and relevant code. If documents are missing, use the existing README, task list, code and tests. Prepare a short factual version of the shared documents and mark unknowns. Avoid asking the user to describe the entire project. If equivalent documents already exist, agree on their use and avoid duplication.

Use `specs/YYYY-MM-DD-feature-name/` with the local creation date and a short kebab-case name. Keep the original folder when continuing on another day. If separate tasks have the same name, suggest a more specific name. A supplied document is a requirements source. Replace it only when the user explicitly chooses to do so.

When starting in a subdirectory, show the actual path before approval. If the root has no shared directory and cannot be written, use `specs/` in the current directory per [D004](decisions.md#d004-spec-directory-when-starting-in-a-subdirectory). Existing shared documents take precedence.

### Decision logs

Store shared decisions in `specs/decisions.md` and task-specific decisions in the feature's `decisions.md`. Cite the path and a permanent local ID such as D001. Include date, status, decision maker, context, choice, rationale, alternatives considered and reasons for rejection. Add revisit conditions when relevant. Record each choice at one level only. When superseding a decision, mark the old entry as superseded and link both entries.

### Example of a short approved spec

**`requirements.md` — requirements and context**

- The list currently applies filters and displays orders in pages.
- Export checked orders from the list to CSV. Leave the order detail view unchanged.
- The user chose checked rows. See D001 in the task log.
- Which columns should the file include? Resolve before group 2.

**`plan.md` — numbered task groups**

1. Selection. Retrieve checked order IDs.
2. CSV generation. Agree on columns, implement export and add the action to the list.
3. Verification. Match CSV rows against checked orders.

**`decisions.md` — sample entry D001**

The user chose to export checked rows. Alternatives included all matches and the current page. The user did not state a reason for the preference.

**`validation.md` — verifying results**

- [ ] Three checked orders produce exactly three unique orders in the CSV.
- [ ] The file excludes unchecked orders.
- [ ] Headers and column order match the requirements decision. This check is blocked until column selection.

### Synchronization and continuation

1. Show one short summary of the task documents. A single approval covers the entire displayed revision. Save the document set and update the roadmap after approval. On first use, save missing shared documents as well.
2. Before each group, resolve significant decisions. Record reasons in the appropriate log, update the current requirement in `requirements.md`, dependent steps in `plan.md` and checks in `validation.md`. For example, column selection determines the field list, CSV generation step and expected header. Then implement the group. Apply project conventions independently.
3. If the goal, scope or agreed behavior changes, show the difference and obtain approval without repeating the full interview. If code and documentation disagree, state what currently works and what remains planned.
4. After each group, update the plan with completed work, blockers and next steps. Record evidence and results in `validation.md`. Give the user a chance to verify behavior. Update documentation and implementation together when fixing findings.
5. On completion, update `roadmap.md`, review the next phase and any affected shared rules. Link the documents so a new session can recover context. Existing files alone never grant permission to edit.

If a file changes externally, reread it and retain manual edits. Ask for a decision when changes conflict. If writing fails, keep the draft and offer to retry or choose another path. Wait for successful saving before dependent edits. At the end, link the spec, mark only verified criteria and list open questions. Never commit automatically.

When creating a document, do not overwrite a file that appeared during the write. When revising requirements, save exactly the approved revision. Continuing that revision in the live chat needs no second approval. See [D005](decisions.md#d005-revising-requirements-and-protecting-manual-edits).
