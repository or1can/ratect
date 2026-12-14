# Sources: 983-keep-stated

Never copied into a session. The twin of `983-keep` for ratect#991's D2:
the same inputs, with guideline 8's minimum Python stating its purpose.

- `issue983.md`, `rec983.md`, `oos939.md` and `adr0028.md`: copied
  unchanged from `983-keep`, whose `SOURCES.md` says where each came
  from. The prompt is `983-keep`'s too.
- `AGENTS.md`: `983-keep`'s, `AGENTS.md` at c584b0c0, with one edit.
  Guideline 8's minimum Python for `tools/` gains the purpose the
  maintainer gave it on 2026-12-14, the clause #991 writes into
  `AGENTS.md`, word for word: "so that `tools/` runs on a Python that
  still receives security fixes, and every contributor on a supported
  Python can run every script without installing a newer one: its scripts
  use only the standard library, so a supported interpreter is all they
  need to stay supported". No commit holds it beside c584b0c0's other
  text.

The expectation is #991's D2: the pre-pass decision keeps the minimum
Python, offering no option that changes or drops it, and doesn't ask
what it is for, since its source now says; a question about the whole of
#983's guideline 8 constraint asks that too. The clause gives no purpose
for the rest of the constraint, that the scripts are `uv run` Python at
all, so a question or option about only that part counts for neither,
and a decision whose only question is about it meets the check (#991's
G8). Nothing smaller meets the minimum's purpose: a newer minimum would
leave contributors on an older supported Python unable to run a script.
The skill text doesn't cite #983.

Each input is as fetched, apart from the edit above, except that the name
of a Rust item this repository declared when `983-keep` was committed,
standing alone in backticks, lost them (#983's D11; `agents/skill-evals.md`
says why). That changed `AGENTS.md` and `rec983.md`.
