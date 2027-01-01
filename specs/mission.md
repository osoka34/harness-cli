# harness-cli mission

[Tech stack and architecture](tech-stack.md) · [Roadmap](roadmap.md)

## Audience and purpose

Developers want to make the decisions without spending time writing a detailed
specification by hand. The next agent should be able to resume work by reading
the repository alone, without access to the conversation.

## Desired outcomes

- Users get immediate answers to questions. Every edit starts with a short,
  approved spec. If there is no spec, the agent drafts one and proposes solutions.
- The user decides what to change and how to verify the result. The agent studies
  the spec and code, proposes options for open decisions and records the rationale.
- Documents reflect the actual state of the project, the reasons for decisions,
  current tasks and verification results. They make the next step clear.
- Commits, PR descriptions and responses stay focused on the work. The CLI
  adds no unsolicited promotions or tool attribution.

## First release scope

The dialog is designed for an interactive terminal with a local app-server.
Automation and CI must never hang waiting for an interview. Renaming the product
and changing authorization are outside the scope of this work.

## Format reference

We follow the structure from the [DeepLearning.AI course](https://youtu.be/hy8UstR2NEg).
The [transcript](https://prepublish.ai/youtube-transcript/hy8UstR2NEg) describes
a cycle of planning, implementation, verification and revision. The
[demo walkthrough](https://homus.dev/talks/full-course-spec-driven-development-with-coding-agents)
shows the file and directory names. In our workflow, approval of a short version
is enough to start work. Details can be added later.
