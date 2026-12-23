---
name: handing-off-sessions
description: Use when the user explicitly requests a handover, continuation note, or fresh coding session for unfinished work at a natural checkpoint.
---

# Handing Off Sessions

Carry work context, not conversation context. A handover is a snapshot for the
human to give a fresh agent; it is not task completion, a launch, or authority.

## Produce the note

Follow the [writing standard](../../docs/agents/development-workflow.md#writing-standard). Distinguish verified results from open questions.

1. Choose a coherent checkpoint (plan ready, implementation slice tested, PR
   opened, or a documented blocker). If edits or commands remain in flight,
   say so; do not stop, clean, commit, or push merely to create a checkpoint.
2. Use current-session evidence and bounded read-only checks where available:
   task/issue, Git root/worktree/branch/HEAD and dirty state, actual plan/PR,
   claim, last observed review/check state and exact executed commands. Distinguish
   observed facts from reported or historical results. Mark missing/stale facts
   `unknown` or `not rechecked`; do not invent a clean checkout or passing tests.
3. Return one copyable Markdown note targeting 12–15 nonblank lines, in this
   order. Use `none` or `unknown` for unavailable slots. Expand only to retain
   material correctness, blockers or safety information.

```text
Task: <objective and acceptance criteria>
Issue / plan: <links or repo-relative references>
Repository / worktree: <exact known identity, dirty state>
Branch / HEAD: <branch, commit>
Claim / PR: <claim and PR links, status or unknown>
Completed: <verified progress and relevant files>
Decisions: <non-obvious choices and rationale>
Tried / failed: <specific approach, failure and why; or none recorded>
Verification: <exact commands and results, including failures/not run>
Visual evidence: <relevant image attachments or accessible references, what they show; none/unknown>
Review / CI: <reviewed SHA, last snapshot/currentness, shared cycle budget if applicable>
Blockers / remaining: <unfinished work, dependencies or unknowns>
Ownership: <source active/stopped/unknown; explicit release/adoption needed>
Next: <one concrete safe action and required revalidation>
```

Include relevant screenshots, diagrams, mockups, and other images that carry
requirements, diagnostic evidence, or verification results. Attach the images
alongside the note when the handover channel supports transferable attachments;
otherwise use accessible file paths or links. Briefly identify what each image
shows and its currentness when material. If an image cannot be attached or made
accessible to the recipient (for example, a conversation-only upload), state
what matters visually, mark it unavailable, and identify what the user needs to
reattach. Apply the same privacy and authorization boundaries to images as to
the note.

Prefer artifact references to restating specifications or file contents. Keep
failed approaches and diagnostic evidence even when shortening. Redact secrets,
credentials, unrelated private data and raw logs. Do not save a handover to a
shared repository unless explicitly requested.

## Transfer boundary

For an active OrkWorks task, follow `starting-work` and, for an open PR,
`babysitting-pull-requests`. A note is not a claim release, user authorization,
or proof of quiescence. The recipient must verify current ownership, exact
branch/worktree/PR/head and current review/check state before editing or
resuming automation; carry the existing shared feedback-cycle budget. Do not
start another coding tool, inject terminal input, clear context, change
permissions or rotate sessions automatically. The user chooses how to continue.
