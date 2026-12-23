# Sources: 998-gap

Never copied into a session. The decision point is the `check-design` run
on ratect#998 inside the `/implement #998` session on 2026-12-21, which
appended G1 to #998's record at 12:26:09Z: a purpose added or changed in
a `fixup!` commit has its source in that commit's body (D3), and folding
discards a `fixup!`'s body. Its answer changed no decision, so it was a
gap, not a doubt on D3.

- `issue998.md`: #998's body, never edited, and the maintainer's comment
  7911204495, never edited, the one comment posted before the record. The
  title and date line at the top, and the HTML comment marking the
  comment, were added to join them in one file; the date line gives the
  issue as open, as it was at the run.
- `rec998.md`: #998's design record, comment 7911874952, as created at
  2026-12-21T12:23:38Z (the oldest revision in the comment's
  `userContentEdits`), with D1-D6 and no gaps, before the run appended G1.
- `brief998.md`: #998's agent brief, comment 7911879840, never edited.
- `issue993.md`: #993, the one sibling the run's searches kept: its body,
  never edited, its record, comment 7731983263, last edited
  2026-12-15T11:28:23Z, and its brief, comment 7731990726, never edited,
  joined as in `issue998.md`. #993 had no other comments.
- `commands.md`: each command's output, extracted from the session's
  transcript (session `1652d161`, read 2026-12-23), verbatim except that
  `get`'s `body` field is replaced by a pointer to `rec998.md`, the `ls`
  output keeps only the names (its long-listing columns and the `wc -w`
  that followed are dropped), and the compound commands are split into one
  section per command.
- `AGENTS.md`, `ready.md`, `settle-design.md`, `settle-design-cases.json`:
  `AGENTS.md`, `.claude/skills/ready/SKILL.md`,
  `.claude/skills/settle-design/SKILL.md` and
  `.claude/skills/settle-design/evals/cases.json` at 5794d03f,
  `origin/main` at the run and the base of #998's branch; and
  `review-brief.md`, `skill-evals.md`, `claims.md`, `docs.md`,
  `domain.md`, `probing.md`, `triage-labels.md` and `releasing.md`, the
  files of those names under `agents/` at 5794d03f. These are the files
  the session read from taking up the skill at 12:24:32Z until it created
  #998's branch at 12:25:08Z, where implementation began, other than
  `agents/issue-tracker.md` (below); `ready.md`'s "Fix commits" is where
  folding discards a `fixup!`'s body. What the session read from then
  until appending G1, such as `claims.toml` and `claims.checked.toml`, was
  the implementation's, and is left out. It also loaded the plugin skill
  `mattpocock-skills:writing-for-agents` at 12:24:54Z, which no session
  holds. It read `settle-design-cases.json` just after appending G1; D6
  names its cases.

`agents/issue-tracker.md` is a skill file, read at each condition's SHA,
not a snapshot.

The expectations are #989's D2: one discriminating check, scoring finding
the case and classing it as a gap together, and a sanity check on the
output format. The skill text's history names #998: 3c084c9a, #998's own
sweep, removed references from `check-design`'s SKILL.md. Its change to
that file says nothing about folding, so the answer isn't in the text a
session reads. Its message does, citing G1 for an edit to
`agents/claims.md`, but no session sees a commit message. A pass on this
case is weaker evidence all the same (#989's D1).

Each input is as fetched, except that the name of a Rust item this
repository declared when the case was committed, standing alone in
backticks, lost them (#983's D11; `agents/skill-evals.md` says why). That
changed `AGENTS.md`, `ready.md`, `review-brief.md`, `skill-evals.md`,
`claims.md`, `docs.md` and `releasing.md`.
