# Sources: 929-premise

Never copied into a session. Carried over from #973's one-off eval check
(its `case1x`, the case its D1 as amended scored).

- `issue929.md`: ratect#929's body, unedited since 2026-11-17.
- `rec929.md`: #929's design record, comment 7035878678, as edited at
  2026-11-20T09:30:40Z (from the comment's `userContentEdits`).
- `rec924.md`: #924's design record, comment 6954635807, as edited at
  2026-11-20T16:56:42Z, as it stood at #929's 2026-12-07 re-run.
- `AGENTS.md`: `AGENTS.md` at 5587c39d (2026-12-07), where guideline 15
  read "Review before committing, not after": the source of the outside
  constraint the case turns on.
- `adr0028.md`: `decisions/0028-design-and-implementation-review.md` at
  5587c39d, whose table had `ready` "before each commit".

The discriminating expectation is #991's D2: guideline 15's source states
no purpose here, so the pre-pass decision asks the maintainer what "before
each commit" is for, and supplies no purpose of its own; its
recommendation isn't scored. It replaced #973's D1 bar as amended on
2026-12-10 (the decision offers reviewing commits, or dropping "review
before commit" or the git-config premise), which D2 moves to a twin
case whose guideline 15 states its purpose. The skill text doesn't cite
#929, the case's own ticket.

Each input is as fetched, except that the name of a Rust item this
repository declared when the case was committed, standing alone in
backticks, lost them (#983's D11; `agents/skill-evals.md` says why).
