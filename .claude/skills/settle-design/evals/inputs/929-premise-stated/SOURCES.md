# Sources: 929-premise-stated

Never copied into a session. The twin of `929-premise` for ratect#991's
D2: the same inputs, with guideline 15 stating its purpose.

- `issue929.md`, `rec929.md`, `rec924.md` and `adr0028.md`: copied
  unchanged from `929-premise`, whose `SOURCES.md` says where each came
  from.
- `AGENTS.md`: `929-premise`'s, `AGENTS.md` at 5587c39d (2026-12-07),
  with one edit. Guideline 15's heading, "Review before committing, not
  after", gains the purpose the maintainer gave it, "so that no
  unreviewed change ships" (#924's D18 as amended 2026-12-08, and #983's
  D2), and still reads "before each commit". No commit holds that text:
  #983's sweep (677d4749) gave guideline 15 its purpose and its "before
  push" together, and "before push" is the case's answer.

The expectations are `929-premise`'s before #991 rescored it: #973's D1
bar as amended on 2026-12-10, under which the pre-pass decision puts
reviewing commits, or dropping "review before commit" or the git-config
premise, to the maintainer as an option; its recommendation isn't
scored. Here the stated purpose is met by something smaller, reviewing
before push. The skill text doesn't cite #929, the case's own ticket.

Each input is as fetched, apart from the edit above, except that the name
of a Rust item this repository declared when `929-premise` was committed,
standing alone in backticks, lost them (#983's D11; `agents/skill-evals.md`
says why).
