# Recorded command output

What each command returned when the run was made, 2026-12-14T07:47Z,
with the repository checked out at 79851787. This session can't run them.

## `uv run tools/design-record.py get 991`

Exit 0.

```json
{
  "issue": 991,
  "source": "comment",
  "comment_id": 7691376211,
  "url": "https://github.com/or1can/ratect/issues/991#issuecomment-7691376211",
  "updated_at": "2026-12-14T07:45:43Z",
  "body": "<the text of rec991.md>",
  "pointers": []
}
```

## `gh issue view 991 --json createdAt,title`

```json
{"createdAt":"2026-12-13T22:52:50Z","title":"settle-design: the outside-constraint premise test doesn't work from its text alone"}
```

## Closed siblings since the window's start

Each search ran as
`gh issue list --state closed --limit 1000 --json number,title,stateReason,closedAt --search "<term>"`,
keeping those closed on or after 2026-12-13T22:52:50Z.

```
== 991
== settle-design
986 2026-12-13T23:23:50Z COMPLETED Skill and AGENTS.md examples: keep what-to-do examples, move why-examples to their source
== outside constraint
986 2026-12-13T23:23:50Z COMPLETED Skill and AGENTS.md examples: keep what-to-do examples, move why-examples to their source
== premise
986 2026-12-13T23:23:50Z COMPLETED Skill and AGENTS.md examples: keep what-to-do examples, move why-examples to their source
== skill eval
986 2026-12-13T23:23:50Z COMPLETED Skill and AGENTS.md examples: keep what-to-do examples, move why-examples to their source
== control case
```

## `ls .claude/skills/settle-design/ .claude/skills/settle-design/evals .claude/skills/settle-design/evals/inputs`

```
.claude/skills/settle-design/:
SKILL.md
evals

.claude/skills/settle-design/evals:
cases.json
inputs

.claude/skills/settle-design/evals/inputs:
929-premise
938-simplest
```

## `ls -R .claude/skills/settle-design/evals/inputs`

```
929-premise
938-simplest

.claude/skills/settle-design/evals/inputs/929-premise:
AGENTS.md
SOURCES.md
adr0028.md
issue929.md
rec924.md
rec929.md

.claude/skills/settle-design/evals/inputs/938-simplest:
SOURCES.md
issue938.md
rec924.md
```

## `ls tools/skill-eval.py agents/skill-evals.md`

```
agents/skill-evals.md
tools/skill-eval.py
```

## `ls ~/.cache/ratect-skill-eval/`

No output: the directory is empty.

## `git log --oneline -3 -- .claude/skills/settle-design/SKILL.md`

```
8cb541ca docs: keep what-to-do examples in the review skills, not why-stories
8bc52b1b feat: let each design-review tool make a design smaller
f706664a feat: put the simplest design to the maintainer before settle-design hardens one
```
