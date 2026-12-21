# Measuring a change to a design-review skill

`tools/skill-eval.py` measures a change to `settle-design`, `check-design`
or `ready`. It replays committed cases, past decision points, under the
skill text before and after the change, grades each run blind, and gives
each case a result. ratect#983's design record is the specification. This
page is how to use it.

Measuring is optional, and run by hand, never in CI: every session is
billed. A ticket that changes a review skill says in its design record
whether it measures and why, so a review can see whether the change was
measured, and why or why not. A wording fix rarely does.

## What a measurement costs

Each case runs 5 times under each condition, and each run that writes its
outputs is graded in a session of its own. That makes up to 20 sessions
per case: about 40 for two cases, and about 80 for four.
Sessions run three at a time on your account. A session the usage limit
cuts short is re-run, so a measurement that hits the limit costs a little
more.

## Running one

From the repository root, with `claude` logged in:

```sh
uv run tools/skill-eval.py --baseline <ref> --after <ref> [<case id> ...]
```

`--baseline` is the skill text before the change, and `--after` is the
text after it. With no case ids, every case runs. The cases are read from
the commit `HEAD` names, and the script refuses to start while anything
under `.claude/skills/*/evals/` is uncommitted. All three commits are
resolved to SHAs once, so a ref that moves later changes nothing.

The measurement lives in a new directory under
`~/.cache/ratect-skill-eval/`, which the script prints. When it pauses,
continue it with `--resume <that directory>`. Delete it with
`--clean <that directory>` once its summary is recorded, so the result isn't
lost with the directory, and old measurements don't pile up.

It pauses when:

- **A session is invalid.** Its transcript has a line that doesn't parse
  or a hook event, it shows a tool other than Read, Write and Glob, an MCP
  server or an API key, or it doesn't end in a successful result. So is a
  session still running after 45 minutes, and a grading whose
  `verdicts.json` is missing or malformed. The other sessions of the
  phase, the runs or the gradings, still run, and the measurement pauses
  when they're done. Run `--resume`, which re-runs each invalid session
  under a fresh id.
- **A session reports the usage limit.** No more sessions start. Run
  `--resume` once the limit resets.
- **You interrupt it** (Ctrl-C). No more sessions start; `--resume`
  re-runs the ones that were cut short.

It stops for good, exiting 1, when a session reports a Claude Code version
other than the one `claude --version` gave at the start, or a model other
than the one recorded at the start, the script's `MODEL` then. `--resume`
refuses such a measurement, and refuses too, before starting a session,
once the installed Claude Code differs from the one recorded, which an
update during a long pause can cause; start a new one. The sessions already
started when the first one ends are billed and lost.

A valid run that leaves an output missing or empty is a **failed run**,
not an invalid one. It counts against its condition, so a change that
stops the skill producing its output shows in the result.

Each session runs `claude -p` in a directory holding only its case's
inputs and the skill files at its condition's SHA. It runs under
`--safe-mode --restricted` with only Read, Write and Glob, and with
an environment carrying `PATH`, `HOME`, `USER` and the locale, nothing
else. So no session sees your plugins, hooks, settings, memory or global
`CLAUDE.md`, nor the repository, the tracker, or another session's files.
That also means a measurement shows the skill text alone, not how it
behaves with your plugins. Transcripts are deleted as soon as they are
classified.

## Reading the result

The script prints a Markdown summary, and saves it as `summary.md` in the
measurement's directory. Put it in the measuring ticket's design record.
Nothing from a measurement is committed. So the result sits with the
decision it informs, and the repository holds only the cases.

Each expectation is a **check**, which a run meets or doesn't, or a
**count**. A check is either **discriminating**, the change's point, or
**sanity**, which every run should meet whatever the condition. A case:

- **passes** when every discriminating check is met by at least 4 of 5
  after runs and at most 1 of 5 baseline runs, every sanity check is met
  by every run, and every count's comparison of the two conditions'
  medians holds, a count holding only with no failed run in either
  condition;
- **fails** when it has a discriminating check and none reaches the after
  bar;
- is **inconclusive** otherwise, including a case with no discriminating
  check that doesn't pass.

A case whose ticket the skill text cites is flagged: an example there may
carry the answer, so a pass on it is weaker evidence. The flag reads only
the text, and a rule's source is kept in git, so check a case's ticket there
too. The first command lists each commit that added or removed a mention of
the ticket in the skill, and the second each that names it in its message; a
pass on a case either finds is weaker evidence in the same way:

```sh
git log --oneline -E -G'#<ticket>([^0-9]|$)' -- <skill file>
git log --oneline -E --grep='#<ticket>([^0-9]|$)' -- <skill file>
```

A measurement names the SHAs it ran. A fold or rebase may remove them, so
if reproducing it matters, measure again at the merged SHAs.

## Adding a case

A case is an entry in its skill's `.claude/skills/<skill>/evals/cases.json`:

- `id`: names the case, and its inputs directory.
- `ticket`: the issue the decision point came from, as a number. Required,
  since a case without one could never be flagged.
- `prompt`: the replay. It names the skill files at their repository
  paths, says what to do and where to stop, and names the output files.
- `expected_output`: one sentence on what a good run writes. Nothing reads
  it.
- `files`: the case's inputs, under `inputs/<id>/`.
- `skill_files`: repository paths read at each condition's SHA, such as
  `.claude/skills/ready/SKILL.md` and `agents/review-brief.md`, at least
  one, since a case with no skill text can't tell the conditions apart. A
  path at neither SHA is refused; one at only one SHA is left out of that
  condition, and the summary says so.
- `outputs`: the files a run must write, at least one, since a case with
  none would pass with no evidence.

  No two paths across `files`, `skill_files` and `outputs` may name one
  file, under any capitalisation, or one sit inside another, since they
  all land in one session directory.
- `expectations`: at least one, since a case with none would pass with no
  evidence, each with an `id`, a `kind` (`check` or `count`) and its `text`.
  A check has a `role`, `discriminating` or `sanity`. A count has a
  `compare`: `after < baseline`, `after <= baseline`, `after > baseline` or
  `after >= baseline`. At least one expectation is a discriminating check or
  a strict count (`<` or `>`), or the case couldn't tell the conditions
  apart.
- `runs` and `pass`: optional. `pass` takes `after_at_least` and
  `baseline_at_most`, which otherwise scale 4 of 5 and 1 of 5 to `runs`;
  the baseline bar has to be below the after bar, or the case would pass
  with no evidence.

Each case's `inputs/<id>/` holds its inputs and a `SOURCES.md`, which is
never copied into a session. `SOURCES.md` says where each input came from,
so each input can be traced back and checked against its source: a commit,
or a comment as edited at a stated time, read from its `userContentEdits`.
It also says what anything reconstructed was built from. An input is kept as
it was, so a case replays the decision point as it was met, except that the
name of a Rust item this repository declares, standing alone in backticks,
loses them, and `SOURCES.md` says so: `claims`' `judgment-agent` reads such
names in every tracked Markdown file and has no way to skip one, so a later
rename would raise the snapshot against it. A name declared after the case
was committed can still raise one; mark it as a snapshot's, since the input
isn't edited to match. The other `claims` checks skip these directories
(`claims.toml`).

Write and commit the expectations before any session of the case runs. A
bar written after seeing outputs can't tell a working change from a lucky
one. An expectation that turns out unscorable is changed in its own
commit, which says why, and any measurement that used it is run again,
so no result is read against a bar it wasn't measured by, and the bar's
change can be seen on its own. Prefer a decision point from a ticket that
neither the skill text nor its history names ("Reading the result" says how
to look), since a pass on it is stronger evidence.
