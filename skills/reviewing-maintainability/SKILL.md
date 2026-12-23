---
name: reviewing-maintainability
description: Use when explicitly asked for a maintainability or simplification review of a specific diff, branch, or pull request. Look for needless indirection, complexity, and dependencies, and for recurring fixes that point to a shared cause.
---

# Review Maintainability

Review the requested diff and report findings. Keep the scope to changed code
and nearby callers, tests, and contracts needed to evaluate it. Use the
repository's normal correctness review for merge gates and
[simplifying-repo](../simplifying-repo/SKILL.md) for repository-wide cleanup.

## Check the diff

- Trace the changed behavior through its callers. When a fix looks local, check
  sibling callers for the same failure before suggesting a shared fix.
- Follow a wrapper to the code it calls. Consider removing it if callers can go
  directly to the implementation while preserving ownership, validation, and
  error handling. Check the contract before touching an IPC or harness boundary.
- Look for an existing helper or standard library feature before accepting a
  new dependency. Compare the maintained code and the behavior each option covers.
- Check actual input size or a documented limit before recommending a simpler
  algorithm. When the choice depends on scale, name what to measure.
- Use repeated fixes as a clue to inspect history and find a shared cause. Suggest
  a bounded rewrite only when you can name the failing assumption, the contracts
  to preserve, and the regression checks that would distinguish it from another patch.

## Report findings

Follow the [writing standard](../../docs/agents/development-workflow.md#writing-standard). Name the affected code and explain the impact.

Lead with the strongest finding. For each finding, give a file and line, the
evidence from the call path or contract, the smallest useful change, and a check
that would demonstrate preserved behavior. Omit speculative or cosmetic findings.
If none hold up, say so. Apply changes only when the user asks for implementation.

Inspired by [Ken's maintainability review](https://github.com/rajnandan1/ken/blob/d98ee1d77ebaec4640ad7102afac3cd244a455cb/skills/ken-review/SKILL.md).
