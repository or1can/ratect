---
name: check-design
description: Check that an issue's design record still holds before implementation starts — one light pass, not a critique. Use before writing any code for a ticket.
---

A design record is written at triage, and code is written later, after
other issues have closed and the code the record describes has moved. This
skill asks, once, whether the record still holds given what is known now,
so a ticket isn't built to a decision something else has since undone. It
is not a second `settle-design`: re-running that before writing code
critiques a settled design all over again.

It is the second of the three tools in
[decisions/0028](../../../decisions/0028-design-and-implementation-review.md),
and runs before implementation starts. Its value is mostly what it refuses
to do. It does **not**:

- critique the design, run a reviewer, or loop: it makes one pass;
- grill, categorise, consult `.out-of-scope/`, or write a brief: those are
  triage's, so `check-design` stays one light pass, and triage's work is
  done once, at triage;
- change a recorded decision: a doubt goes back to `settle-design`,
  through the maintainer, so the design doesn't loop through `check-design`
  reopening the choices `settle-design` settled;
- apply a label, or start the implementation when its result isn't "holds",
  so no ticket is built to a record that doesn't hold; the label is the
  maintainer's call (step 5).

Every read and write of a design record goes through
`uv run tools/design-record.py`, so that no hand-kept copy of its trust
filter and section rules exists; its `--help` says which comment is the
record, what a record holds, and what `check-design` may write to it.

The maintainer is **present** in an interactive session: ask, and wait
for the answer, so no step goes ahead on a question the maintainer hasn't
answered. They are **absent** in a non-interactive session or a subagent,
where nothing asked gets answered.

## Steps

1. **Read the record and the brief.** Run `uv run tools/design-record.py get
   <number>`, and `get` again for each issue its `pointers` name, and for
   any other record one of them names as settling part of the ticket, such
   as one linked by URL: a mechanism's decisions live only in the record
   that owns it. Read the ticket with `gh issue view <number> --comments`,
   and find its acceptance criteria: the current agent brief's, or the issue
   body's own section where no brief was posted (`agents/issue-tracker.md`,
   "Which brief counts", says which comment is a brief, which brief is
   current, and how to read each comment's URL and date), so the check reads
   the criteria triage last meant to stand. Two or more current briefs end
   the check: skip to step 5 with a doubt recommending `needs-triage` that
   names each of them, since picking one decides which criteria stand, which
   is triage's, with the maintainer.

   Then run that doc's replacement check over every brief the current one
   replaces, directly or through another. A criterion it finds dropped is a
   doubt recommending `needs-triage`, naming the criterion and the brief it
   came from, so no criterion is lost between briefs without anyone
   choosing to drop it.

   Take as the **window's start** the earliest creation date of the
   issues whose records you read (`gh issue view <n> --json createdAt`).
   No record is written before its issue exists, so a sibling closed since
   any of them was written closes after that date. Not `updated_at`, which
   moves on every append, a gap another ticket's `ready` added included,
   and so would hide the siblings this check is for.

   A record that can't be checked ends the check: skip to step 5 with a
   doubt recommending `needs-triage` that names the record in place of a
   decision, appending nothing, so nothing is added to a record that
   `settle-design` hasn't settled or merged. That is any record step 1
   reads, a pointer's included, for which `get` exits 1 (its rules refuse
   it: several records, or legacy ones not yet merged, which `settle-design`
   merges), or which has nothing for `settle-design` to have settled:
   `source` `none`, or a record holding no decision, no pointer, and no
   statement that the ticket changes no mechanism, such as a comment posted
   when `ready` appended a gap to an empty record (every ticket goes through
   `settle-design` at triage). When any `get` exits 2, that record couldn't
   be read: say so and stop, with no result, and don't start the
   implementation until it can be, since a record that couldn't be read
   can't be compared against. Work with no issue at all has no record to
   check: say so and stop, since there is no design to compare against;
   implementation goes ahead.

   *Done when* you hold every record that governs the ticket, the
   window's start, the acceptance criteria, and the replacement check's
   result.

2. **Already done?** Search the tracker for siblings closed since the
   window's start, once for the ticket's own number, once for each issue
   a pointer names (siblings cite their parent), and once for each
   domain concept its mechanisms and criteria name, not only their files,
   so a sibling that delivered the change through other files is still
   found:
   `gh issue list --state closed --limit 1000 --json number,title,stateReason,closedAt --search "<term>"`.
   Keep those whose `closedAt` falls on or after it. One that, read in full,
   delivered the change this ticket asks for makes the result "already
   done".

   *Done when* each search, and what it found, is listed.

3. **Premise still true?** Check that each file, function, type, flag and
   command the brief or the record takes as existing now still exists
   (`git grep`, `ls`); one the ticket is to add, or rename something to,
   is no premise. A name found under another name is **moved**: it holds,
   and the report gives the new name. So a ticket isn't doubted for what it
   is to build, or for a rename that changed nothing. For a bug, rerun its
   reproduction, if the ticket gives one, and say whether it still fails, so
   a bug fixed since triage isn't fixed twice; one that no longer fails is
   "already done" where step 2 found the issue that fixed it, and otherwise
   a doubt recommending `needs-triage`, naming the reproduction. A premise
   that is gone is a doubt on the decision that rests on it. One no decision
   rests on, a name only the brief gives, is the brief's: the result is then
   a doubt recommending `needs-triage`, naming the criterion, so triage
   writes a brief that holds. None of these is a design gap.

   *Done when* each named thing is marked present, moved or gone, and the
   bug as reproducing or not.

4. **Does the record still hold?** Read the current code of each module
   the record names, its `//!` doc comment first, since a module's doc
   comment holds its notes on the decisions that are easy to undo
   (AGENTS.md's Architecture), and each sibling from step 2 that touches a
   mechanism the record covers, even one that didn't deliver this change, so
   a change to a mechanism the record covers is found, whoever made it. For
   each decision, ask whether it still holds given those: a sibling that
   changed the mechanism, code that no longer works the way the decision
   assumes. Ask whether any case the ticket will meet is one the record is
   silent on. And check each acceptance criterion against the decisions it
   cites and those it touches: the record outranks the brief, so a criterion
   that disagrees with a decision is a design flaw, and a doubt on that
   decision (`agents/issue-tracker.md`).

   This is a reading, not a review: bring evidence that is new since the
   record was written. An argument against a decision with no new evidence
   is a dispute, which the record's rejected alternatives usually already
   answer; don't raise it here.

   Ask the same of each rejected alternative's reason: does it still hold,
   given evidence dated on or after its decision's latest `amended DN,` line
   in the amendment log, or the record's creation where there is none? A
   reason that is gone makes that decision doubted, whatever the
   alternative's size: don't judge which design is simpler, which is
   critique.

   - A **design gap**, a case the record is silent on whose answer changes
     no decision, is appended without asking, since step 5's report lists it
     for the maintainer to reopen:
     `uv run tools/design-record.py append <number> gap --by check-design`,
     with the case and how it is settled on stdin.
   - A **doubted decision** is appended with
     `uv run tools/design-record.py append <number> doubt DN --by check-design`,
     with the new evidence on stdin. A gap whose answer would change a
     decision is a doubt on that decision.

   Write each to the record that owns the mechanism, which may be a
   pointer's, so no precedence rule between records is needed. If `append`
   exits 1, run `get` again before anything else: some of its refusals come
   after the write may have landed. If the entry is there, it is recorded.
   If not, and the refusal says the record moved since it was read, run
   `append` once more; otherwise, as for a legacy record whose decisions
   aren't numbered `**DN.`, step 5 reports that gap or doubt as unrecorded,
   with the refusal.

   *Done when* every decision is marked holds or doubted, with its
   evidence, and every gap is appended.

5. **Recommend, then wait.** The result is one of three, each with the label
   it recommends:
   - **Holds**: nothing doubted and the change not already delivered.
     The issue keeps its label, and implementation starts.
   - **Doubt**: recommend `needs-triage`, naming each doubted decision and
     why, or the record step 1 couldn't check, the current briefs or the
     dropped criterion it found, or the criterion or reproduction step 3
     found no longer holding, so that triage runs `settle-design` again on
     it, or writes a new brief. Implementation doesn't start.
   - **Already done**: recommend `wontfix` (already implemented), naming
     the issue that delivered it. Implementation doesn't start.

   Report the result, and whichever of these ran: the replacement check
   from step 1, each search from step 2,
   the premise checks from step 3, and each gap or doubt from step 4, with
   its record. For a doubt or "already done", with the maintainer present,
   they apply the label, since it decides what happens next, a fresh
   `settle-design` run or closing the ticket, and that is the maintainer's
   call: wait for them. With the maintainer absent, post the same report,
   whatever the result, as a comment on the issue
   (`gh issue comment <number>`), so the result is written down for them,
   and don't relabel: a doubt or "already done" then ends the work there,
   unimplemented. Never put a line that is exactly `## Design record` or
   `## settle-design record` in the comment outside a code fence: `get`
   would take the comment for a record, and from then on refuse the issue's
   record or, where it is the body's or there is none, read the comment in
   its place. Nor put a heading line whose text starts `Agent Brief`, at
   any level or case, outside a code fence: the comment would be taken for
   a brief, and become the current one.

   *Done when* the result is reported, and posted where the maintainer is
   absent.
