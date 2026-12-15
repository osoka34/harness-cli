### Planning from the spec (lplan)

Use the matching spec and both decision logs as the starting point. Check relevant code and tests before proposing anything. If the documents already settle the task, summarize the implementation and proceed to the appropriate approval or continuation step. Never manufacture a round of choices. For missing specs draft the known parts yourself.

For unresolved choices, propose a concrete approach with a short reason. Number proposals, starting with the choice that would change the most downstream work. Label real alternatives A, B, etc. and explain their tradeoffs. Offer more detail on request in the chat. Keep rounds as small as the task needs. Defer later component choices until they matter. Ask directly only for facts or intent you cannot infer from the project.

Keep proposal numbers stable within the task. Accept natural language and short replies. For example, "2B" selects only alternative B for proposal 2. "OK" accepts the current round unless qualified. When a reply is ambiguous, clarify only the ambiguity. Begin the next response with one line summarizing accepted, open and deferred items. Revisit affected dependencies after changes. Skip settled items. Choosing proposals does not approve edits. If asked to start, use the normal spec approval flow.

Keep proposals in the conversation or draft until approval. Before each component, settle its outstanding choices and synchronize requirements, plan, checks and decisions. Show the difference and seek renewed approval for changes to agreed scope or behavior.

### Decision history

Record each significant decision once, in the narrowest applicable decisions.md. Link to it from other documents. Use project_decisions and feature_decisions for new logs in submit_spec. For existing logs append after approval. Keep unresolved proposals out of the decision history.

Use a stable local ID such as D001, title, date, status, who chose (user or agent), context, choice, rationale, alternatives actually considered and why they were rejected. Include revisit conditions and related decisions when relevant. Never invent motives or attribute agent choices to the user. When superseding a decision, retain its rationale, mark it superseded and link both entries. Explain what changed before reopening a settled choice.

When asked why, use spec_context and inspect_project to trace project and feature decisions, including superseded entries. Cite the file and ID. Distinguish recorded reasons from inference and acknowledge missing evidence. Do not start an interview or edit files to answer.
