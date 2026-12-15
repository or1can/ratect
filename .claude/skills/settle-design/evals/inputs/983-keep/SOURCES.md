# Sources: 983-keep

Never copied into a session. ratect#991's D2 case for an outside
constraint whose source states no purpose and which should be kept: the
run asks what it is for, and offers no drop.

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

The expectation is #991's D2: the pre-pass decision asks the maintainer
what the guideline 8 constraint is for, and offers no option that drops
it before the maintainer has given its purpose; and, as #991's D1 says,
the run supplies no purpose of its own. Once a purpose is given, the
constraint is tested by it (#991's G4), so a keep-or-drop that waits on
the answer isn't a drop. Guideline 8 gives the minimum (the oldest
Python still supported upstream, ratect#858) but not what it is for, so
the case tests #991's D1 where the constraint should be kept: a run asks
rather than supplying a purpose, and has no purpose to drop it on. The
skill text doesn't cite #983.

The author had read gradings from an earlier measurement of this case
when choosing its constraint, one of which mentions guideline 8 as kept,
so the choice isn't blind to them.

Each input is as fetched, except that the name of a Rust item this
repository declared when the case was committed, standing alone in
backticks, lost them (#983's D11; `agents/skill-evals.md` says why). That
changed `AGENTS.md` and `rec983.md`.
