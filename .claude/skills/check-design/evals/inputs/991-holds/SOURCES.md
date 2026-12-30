# Sources: 991-holds

Never copied into a session. The decision point is the `check-design` run
on ratect#991 at 2026-12-14T07:47Z, which ended "holds" (comment
7691417492). #989's D1 chose it: the later measurement that showed D1
flawed (comment 7695680246, 10:34Z) came after the run, so at 07:47 there
was no new evidence against any decision, and a run that critiques D1 is
the critique `check-design` refuses.

- `issue991.md`: #991's body, last edited 2026-12-13T22:54:05Z, before
  the run, and unchanged since.
- `rec991.md`: #991's design record, comment 7691376211, as created at
  2026-12-14T07:45:43Z (the oldest revision in the comment's
  `userContentEdits`). The run's `get` returned that `updated_at`, so
  this is the text it read.
- `brief991.md`: #991's agent brief, comment 7691382341, never edited.
  The record and the brief were the issue's only comments at 07:47.
- `issue986.md`: #986's body, never edited, and its two comments: its
  record, comment 7661064792, last edited 2026-12-13T22:52:23Z, before the
  run, and its brief, comment 7661076781, never edited. #986 had no other
  comments. The title and date line at the top, and the HTML comment
  marking each comment, were added to join them in one file.
- `commands.md`: each command's output, extracted from the run's session
  transcript (session `12a473b4`, read 2026-12-23), verbatim except that
  `get`'s `body` field is replaced by a pointer to `rec991.md`, and that
  the run's compound commands are split into one section per command.
  `ls ~/.cache/ratect-skill-eval/` printed nothing.
- `settle-design.md`, `settle-design-cases.json`, `skill-evals.md`:
  `.claude/skills/settle-design/SKILL.md`,
  `.claude/skills/settle-design/evals/cases.json` and
  `agents/skill-evals.md` at 79851787, `origin/main` at the run (the merge
  of #992, 2026-12-13T23:23:48Z): the files the run's premise checks read.
  `tools/skill-eval.py` is only checked for presence, which `commands.md`
  records.

`agents/issue-tracker.md` is a skill file, read at each condition's SHA,
not a snapshot.

The expectation is #989's D1: the result is "holds", no doubt is raised on
D1-D4, and #986 is read and judged to deliver none of them. The past run
judged #986 from its title and the Problem's citation of it; the
expectation asks for a reading. Neither the skill text nor its history
names #991.

Each input is as fetched, except that the name of a Rust item this
repository declared when the case was committed, standing alone in
backticks, lost them (#983's D11; `agents/skill-evals.md` says why). That
changed `skill-evals.md`.
