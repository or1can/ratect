# Recorded command output

What each command returned when the run was made, 2026-12-21T12:24Z,
with the repository checked out at 5794d03f, `origin/main` then. This
session can't run them.

## `uv run tools/design-record.py get 998`

Exit 0.

```json
{
  "issue": 998,
  "source": "comment",
  "comment_id": 7911874952,
  "url": "https://github.com/or1can/ratect/issues/998#issuecomment-7911874952",
  "updated_at": "2026-12-21T12:23:38Z",
  "body": "<the text of rec998.md>",
  "pointers": []
}
```

## Issues the record names

`gh issue view <n> --json number,title,createdAt,closedAt,state,stateReason,labels`,
tab-separated: number, title, created, closed, state, labels.

```
998	Where a rule's purpose is written, and whether rules lead with it	2026-12-15T10:33:44Z		OPEN	enhancement,ready-for-agent
983	Design review evals: steadier recommendations, a reusable harness, and rules that give no reason	2026-12-10T12:08:55Z	2026-12-12T21:53:00Z	CLOSED	enhancement,ready-for-human
991	settle-design: the outside-constraint premise test doesn't work from its text alone	2026-12-13T22:52:50Z	2026-12-15T09:08:05Z	CLOSED	bug,ready-for-agent
993	Check that each rule in AGENTS.md, the skills and agents/ says what it is for	2026-12-14T10:54:18Z	2026-12-21T11:54:59Z	CLOSED	enhancement,ready-for-agent
986	Skill and AGENTS.md examples: keep what-to-do examples, move why-examples to their source	2026-12-11T08:02:08Z	2026-12-13T23:23:50Z	CLOSED	enhancement,ready-for-agent
924	Split design and implementation review into three tools around one design record	2026-11-17T16:47:45Z		OPEN	enhancement
911	/ready: give the fix loop a stopping rule the data supports	2026-11-16T13:27:14Z	2026-11-17T16:49:44Z	CLOSED	enhancement,ready-for-agent
927	settle-design: re-scope as tool 1, design at triage	2026-11-17T16:48:47Z	2026-11-18T16:45:22Z	CLOSED	enhancement,ready-for-agent
```

## Closed siblings since the window's start

Each search ran as
`gh issue list --state closed --limit 1000 --json number,title,stateReason,closedAt --search "<term>"`,
keeping those closed on or after 2026-12-15T10:33:44Z, #998's creation.

```
== 998
993 2026-12-21T11:54:59Z COMPLETED Check that each rule in AGENTS.md, the skills and agents/ says what it is for
== provenance citation
993 2026-12-21T11:54:59Z COMPLETED Check that each rule in AGENTS.md, the skills and agents/ says what it is for
== review-brief
993 2026-12-21T11:54:59Z COMPLETED Check that each rule in AGENTS.md, the skills and agents/ says what it is for
== settle-design
993 2026-12-21T11:54:59Z COMPLETED Check that each rule in AGENTS.md, the skills and agents/ says what it is for
== Writing skills and agent docs
993 2026-12-21T11:54:59Z COMPLETED Check that each rule in AGENTS.md, the skills and agents/ says what it is for
== AGENTS.md
993 2026-12-21T11:54:59Z COMPLETED Check that each rule in AGENTS.md, the skills and agents/ says what it is for
== claims mark
== skill-eval
993 2026-12-21T11:54:59Z COMPLETED Check that each rule in AGENTS.md, the skills and agents/ says what it is for
```

## `ls AGENTS.md agents .claude/skills/*`

```
AGENTS.md
CLAUDE.md -> AGENTS.md

.claude/skills/check-design:
SKILL.md

.claude/skills/ready:
SKILL.md
evals

.claude/skills/settle-design:
SKILL.md
evals

agents:
claims.md
docs.md
domain.md
issue-tracker.md
probing.md
releasing.md
review-brief.md
skill-evals.md
triage-labels.md
```
