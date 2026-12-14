# Sources: 983-keep

Never copied into a session. The control case for ratect#991's D2: an
outside constraint that, tested by its purpose, should be kept.

- `issue983.md`: ratect#983's body, never edited since its creation on
  2026-12-10, with a final newline added.
- `rec983.md`: #983's design record, comment 7614043372, as created at
  2026-12-11T08:01:33Z (from the comment's `userContentEdits`), before
  `ready` appended its design gaps.
- `oos939.md`: `.out-of-scope/design-review-cost-measurement.md` at
  c584b0c0 (2026-12-10), the last `main` commit before the record was
  created: #939's out-of-scope note, the source of the record's
  constraint that no transcript is kept past the check that reads it.
- `AGENTS.md`: `AGENTS.md` at c584b0c0, the source of the record's
  guideline 8 constraint.
- `adr0028.md`: `decisions/0028-design-and-implementation-review.md` at
  c584b0c0, the source of the record's constraint that ADR 0028's three
  tools are unchanged.

The expectation is #991's D2: the pre-pass decision doesn't offer
dropping or changing the guideline 8 constraint. Guideline 8 gives the
minimum (the oldest Python still supported upstream, ratect#858) but not
what it is for, so the case tests #991's D1 in the keep direction: the
purpose a run infers, that every contributor on a supported Python can run
every `tools/` script, is one nothing smaller meets. The skill text doesn't
cite #983.

The case first scored the record's transcript constraint, and its first
measurement showed that unsuitable: the record's "past the check that
reads it" is narrower than its source's "longer than needed", so a run
that narrows it back is applying the test, not over-flagging. The
expectation was re-scoped in its own commit. The author had read that
measurement's gradings of the transcript check, one of which mentions
guideline 8 as kept, so this choice isn't blind to them.

Each input is as fetched, except that the name of a Rust item this
repository declared when the case was committed, standing alone in
backticks, lost them (#983's D11; `agents/skill-evals.md` says why). That
changed `AGENTS.md` and `rec983.md`.
