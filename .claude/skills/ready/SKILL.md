---
name: ready
description: Review a change until both reviews, the bug hunt and the two-axis conformance review, cover it. Use before each push, and before reporting work as done or opening its PR.
---

Two reviews find different things here, and neither replaces the other
(ratect#813). The **bug review** is the built-in `code-review` skill, which
hunts for behaviour that's wrong. The **two-axis review** is
`mattpocock-skills:code-review`, which checks the change against this
repo's standards and against its spec. Both answer to the bare name
`code-review`, so always invoke them by these names.

This is the third of the three tools in
[decisions/0028](../../../decisions/0028-design-and-implementation-review.md):
it reviews the implementation against the issue's **design record**, and
never changes a recorded decision, so the design doesn't loop through
`ready` reopening the choices `settle-design` settled (0028; the
maintainer, #993). When the change is a skill or an ADR,
whose implementation *is* its design, it checks conformance to the record
and hunts bugs, and does not critique a recorded decision again, so a
review of a change to `ready` doesn't re-run `settle-design`'s critique
(0028's Decision 4, the bootstrap rule). Every read and write of a record
goes through `uv run tools/design-record.py`, so that no hand-kept copy
of its trust filter and section rules exists (#927's D3); its `--help`
says which comment is the record and what `ready` may write to it.

A `/ready` call reviews **committed work**, as commit ranges
([Ranges](#ranges)), and **ends done** or **ends blocked**. Done means the
change may be pushed and reported as done. Blocked means neither: don't
push, don't report the work as done, so no change ships, or is reported
done, while a review or check still fails it (the maintainer, #993), and
skip straight to step 7 to report what blocked it. The maintainer is
**present** in an interactive session: ask, and wait for the answer, so no
step goes ahead on a question the maintainer hasn't answered (the
maintainer, #993). They are **absent** in a non-interactive session or a
subagent (inside `mattpocock-skills:implement`, say), where nothing asked
gets answered. A fix **changes code** if its diff changes anything but
prose. A comment or doc comment in a source file is prose; a test is code,
and so is a doc comment's code block (a doctest), a command a doc gives to
run (a code block, a `<!-- verify: -->` marker), and an instruction in a
skill or agent doc, which an agent carries out. A call's round, **ledger**
and the head each review read live in the session only, so **compaction**
mid-call ends the call blocked, and the next call starts over at step 1
(ratect#929's D8).

## Steps

1. **Take the whole change.** Commit the work first, so what a review
   read is recorded and can't drift from what was committed (dfd24e36):
   a tracked file that differs from `HEAD` blocks the call. Run
   `git fetch origin main`, take **B**, `git merge-base origin/main HEAD`,
   as a SHA, and run `uv run tools/review-range.py <B>`. Its range,
   B..HEAD, is the whole change, and every call reviews all of it: no
   review from before this call counts, whether an earlier call, a run by
   hand or one inside `mattpocock-skills:implement` (ratect#929's D1).
   Nothing records what a call read, so nothing can claim it.
   *Done when* the script has printed B..HEAD and the branch, and you
   have noted both; or the call has ended blocked.

2. **Read the record.** For a change with an issue, run
   `uv run tools/design-record.py get <number>`, and `get` again for each
   issue its `pointers` name: a mechanism's decisions live only in the
   record a pointer names. Read, too, any other record one of them names
   as settling part of the change, such as one linked by URL. Find the
   acceptance criteria: the agent brief's, or the issue body's own section
   where no brief was posted. A change with no issue is reviewed against an
   empty record (#924's D11), and has no criteria, so it is still reviewed
   before it ships (guideline 15), and one that turns out to need a design
   gets a ticket at [the design stop](#the-design-stop) (the maintainer,
   #993). If `get` exits 1, the issue holds more than one record, which
   `settle-design` and the maintainer resolve, not `ready`; if it exits 2,
   the record couldn't be read. Either way the call ends blocked, since a
   review with no record to read isn't one against the record.
   *Done when* you hold every record that governs the change, or know it
   has none, and its acceptance criteria, if any.

3. **Bug review, then its fix loop.** Invoke the built-in `code-review` at
   `high --max-findings all` over B..HEAD, as [Ranges](#ranges) says.
   Brief it, and every bug pass after it, with `agents/review-brief.md`
   and the records from step 2, and tell it to tag each finding with one
   of the brief's four classes, since each class sends a finding somewhere
   different (0028's Decision 3). For a change to a skill or an ADR, tell
   it too that the change is checked for conformance to the record and for
   bugs, and that a recorded decision isn't critiqued again (0028's
   Decision 4). For a change that drives the Docker daemon, brief it to
   read the daemon's own sources (moby and runc in the Go module cache)
   for side effects, since that is where a side effect is written down
   (the maintainer, #993), and probe each finding against a real daemon
   before ranking it, so a finding is ranked on what the daemon does, not
   on what a reviewer expects (the maintainer, #993): `agents/probing.md`
   says how, for each daemon class. This pass is round `initial`. Route
   every pass's findings, this one's and each fix round's, as [Routing
   findings](#routing-findings) says, before fixing any of them, so no fix
   is made for a finding whose class sends it elsewhere (the maintainer,
   #993); then fix what is to be fixed, test-first for behaviour, so each
   fix has a red that shows it fixed the finding (the maintainer, #993),
   and commit the round's fixes as [Fix commits](#fix-commits) says.

   Every fix a pass in this loop asks for is one of its round's fixes:
   docs, skill text and a fix to prose a finding showed false included. A
   docs-only change still needs the bug review (ratect#877), since a doc
   can be false, and a false doc is a bug (the maintainer, #993). A finding
   listed with why not (rejected, deferred, or a dispute) counts as no
   finding. After each round's fixes, sweep (below), then:

   | After round | If | Then |
   | --- | --- | --- |
   | any | the round fixed nothing: it made no commit | end the loop |
   | `initial`, `fix 1` | otherwise | bug pass over this round's range; next round |
   | `fix 2` | its fixes changed code | bug pass over its range; round `fix 3` |
   | `fix 2` | its fixes changed only prose | end the loop |
   | `fix 3` | — | end the loop (the cap) |

   A round's range starts at the head the previous bug pass read
   ([Ranges](#ranges)). Read "changed code" off fix 2's range, not off how
   its findings were classified, so the cap's decision rests on what the
   commits change, not on a finding's label (the maintainer, #993). The
   fixes of the round that ends the loop are read by a bug pass only if
   step 4's bounded pass runs, since its range starts where the loop's last
   pass ended; otherwise step 7 lists them. When the cap ends the loop,
   that is its accepted cost (ratect#911): the cap is there so a call ends
   in bounded time and tokens (the maintainer, #993).

   Every pass is at `high` (0028's Decision 5), so a pass finds what a
   lower level misses, at a cost the loop's cap keeps bounded (the
   maintainer, #993), with `--max-findings all` (ratect#929's D3), fix
   rounds and docs-only changes included, so no cap drops the finding
   about a round's fix. Brief every pass after `initial` with the
   **ledger**: each of this call's earlier findings, its confirmed class,
   and what was done with it (fixed, and how; appended as a design gap;
   rejected or deferred, and why; put to the maintainer as a dispute; or
   an addition kept where a reduction would answer it, and why).
   Tell it to hunt its range as before, not only the ledger's items; not to
   re-report a rejected finding or a dispute without new evidence, so a
   pass doesn't spend the loop on findings already settled; and to tag a
   finding that recurs on a mechanism in the ledger, so a recurrence is
   checked against the record as a candidate design flaw (the maintainer,
   #993). So a pass neither repeats settled findings nor only re-checks
   them (the maintainer, #993).
   *Done when* the loop has ended with each finding fixed or listed with
   why not, or the call has ended blocked at the design stop.

4. **Two-axis review, once,** after the loop ends: invoke
   `mattpocock-skills:code-review` over B..HEAD, the whole change, as
   [Ranges](#ranges) says, so spec and standards are checked on what ships
   (ratect#929's D2). Brief both its sub-agents as step 3 briefs a bug
   pass, except that its brief carries no ledger, since it checks
   different things from a bug pass, and ask for cosmetic findings
   separately, so they don't crowd out the findings on correctness: doing
   the wrong thing matters more than something cosmetic (the maintainer,
   #993). Its Spec sub-agent's spec is the records from step 2 and the
   acceptance criteria, not the issue body, since the record outranks the
   brief and the issue body, so the change is checked against what was
   decided (the maintainer, #993). Tell it that the record
   outranks the brief, acceptance criteria included, and that a
   disagreement between them is reported, not resolved by picking one side
   (`agents/issue-tracker.md`, "Reading a ticket"). With no issue, there
   is no spec to give it: its sub-agent skips, and the report says so.

   It runs once per call, after the loop and never inside it: if it ran
   before the loop, the loop's fixes could break the spec unchecked
   (ratect#911). Route its findings as below, then fix what is to be
   fixed, committed as [Fix commits](#fix-commits) says; these fixes don't
   go back into the loop, so the loop can end, while a fix that changes
   code still gets a reviewer (the maintainer, #993). A fix that changes
   no code is swept, not reviewed. If any fix changes code, run **one**
   bug pass at `high --max-findings all`, briefed with the ledger and
   outside the cap, over the range from the head the loop's last bug pass
   read, so it reads the loop's last round's fixes too. Route its findings
   as below too; sweep and commit its fixes, with no further loop.
   *Done when* each finding is fixed or listed with why not, and any
   bounded bug pass has run; or the call has ended blocked at the design
   stop.

5. **Check the Windows build,** last, with
   `uv run tools/check-windows-build.py`, which runs CI's Windows Check
   locally. Neither review compiles the `cfg(not(unix))` side of a gate,
   and Windows Check isn't a required status, so a break there is found
   after the PR opens unless it's found here (ratect#904). A change to
   nothing cargo reads (Rust sources, manifests, `Cargo.lock`, `.cargo/`
   config, a file a crate includes) and not to the check itself or CI's
   `windows-check` job skips it and says so, so a change that can't break
   the Windows build doesn't spend a build on it (the maintainer, #993). It
   builds the checkout it runs from, untracked and ignored files included,
   so run it from a clean one at `HEAD`, outside this checkout, sharing its
   build cache:
   `wt="$(mktemp -d)/ratect" && git worktree add --detach "$wt" HEAD && echo "$wt"`,
   which prints that worktree's path, then
   `CARGO_TARGET_DIR="$(git rev-parse --show-toplevel)/target" uv run <that worktree>/tools/check-windows-build.py`,
   then `git worktree remove <that worktree>`. If it fails, fix it, list
   the fix as unreviewed, and re-run once, so the call ends in bounded time
   (the maintainer, #993). If it still doesn't exit 0, for whatever reason,
   including one the change didn't cause, the call ends blocked. A fix is
   committed as [Fix commits](#fix-commits) says.

   Then check the range a last time. Run `review-range.py <B>` once more.
   And every commit after the head the last bug pass read
   (`git log <that head>..HEAD`) must be one of this call's own fix
   commits; any other came from somewhere other than a fix, and the call
   ends blocked (ratect#929's D5), so that no unreviewed change ships
   (guideline 15).
   *Done when* the Windows check exits 0 over the final `HEAD` or was
   skipped, the last range check passes, and the call ends done; or the
   call ends blocked.

6. **Size the claims work,** before reporting the work as done or opening
   its PR. Run `git fetch origin main`, then
   `pre-commit run --hook-stage pre-push claims-unmarked > "/tmp/claims-$(git rev-parse --short HEAD).log" 2>&1`
   and read the whole log. Its unmarked count is the one to quote: the commit
   hook's list covers only the last commit.
   *Done when* the count comes from a run over the current `HEAD`.

7. **Report**:
   - whether the call ended done or blocked, and if blocked, the design
     flaw, the record `get` couldn't give, or the failing check;
   - the branch and its tip, B, and the range each review read, with the
     last file and hunk it reported; and, for a change with no issue,
     that the Spec sub-agent skipped;
   - what each review found, the class you confirmed for each, what was
     fixed, and what wasn't and why;
   - each design gap appended to a record, and each dispute put to the
     maintainer;
   - each addition kept where a reduction would have answered its
     finding, with its reason, and each cluster's routing question
     ([Routing findings](#routing-findings)) and its answer;
   - what each sweep re-read and fixed, and any grep it ran;
   - the fixes no bug pass read, `git log <head the last bug pass
     read>..HEAD`, and those the two-axis review didn't read,
     `git log <head it read>..HEAD` (ratect#929's D5);
   - the untracked files, `git ls-files --others --exclude-standard :/`, and
     each submodule's, `git submodule foreach --recursive
     'git ls-files --others --exclude-standard'`, as not part of the change
     and read by no review;
   - the Windows check's result, or that it was skipped;
   - the unmarked claims count.

## Ranges

Every review reads a **range**, `<from>..<to>`: the two SHAs
`uv run tools/review-range.py <from>` printed just before the review
started. Run it before every review, and once more at step 5's end, so
that no unreviewed change ships (guideline 15). On
any run, a call ends blocked on any exit but 0, with the script's message
as the reason, or when the branch it prints isn't the one step 1 noted,
since a switch to another branch holding the reviewed head would pass
every later range check (ratect#929's G11). `<to>` is the **head
that review read**; note it, since later ranges start there and step 7
reports it. A call's ranges chain (ratect#929's D3):

| Review | `<from>` |
| --- | --- |
| initial bug pass, two-axis review | B |
| every later bug pass: each fix round's, and step 4's bounded pass | the head the previous bug pass read |

So no commit falls between two bug passes' ranges. The bounded pass
starts at the loop's last bug pass, not at the two-axis review.

Give each review its range in place of its default, `origin/HEAD...HEAD`.
The built-in `code-review` takes no range as a target, so invoke it with
none and put the range in its brief as what it reviews; one that falls
back to its default reads the whole branch, more than its range, not
less. `mattpocock-skills:code-review` takes a fixed point: give it B, and
the range in its brief too. Brief each with
[`agents/review-brief.md`](../../../agents/review-brief.md)'s "Reading a
range", which ends each review reporting the last file and hunk header
of `git diff <from> <to>` it read. Check that against
`git diff <from> <to>` yourself: a review that stopped short of the end
didn't read its range, and the call ends blocked, naming the review and
where it stopped.

One session per worktree: two in one checkout share its `HEAD`, which no
range check can tell apart.

## Fix commits

Commit each round's fixes (`git commit -s`) before the range check of the
pass that reads them, sweep edits included (ratect#929's D6), so that no
unreviewed change ships (guideline 15):

- A fix to one commit in B..HEAD is a commit whose subject is
  `fixup! <that commit's full SHA>`.
- A fix with no single commit in the range to correct, such as a
  pre-existing bug found on the way, or one spanning several commits, is
  its own `fix:` commit, never folded, so it can be reviewed, bisected or
  reverted on its own (guideline 13; AGENTS.md's "Constant gardening").

These are the call's own fix commits, the only commits step 5's last check
lets follow the head the last bug pass read. If the claims hook blocks
one, it doesn't exist yet: fix what the hook found and commit again.

Once the call has ended done, the `fixup!` commits are **folded**, since a
fix to a commit in the same PR is a draft left in the record (guideline
13). Fold them onto the unchanged base B, before any rebase onto a newer
`origin/main`, so the folded branch is the one that was reviewed, and a
fold that changes anything more goes back to the maintainer (the
maintainer, #993): note `HEAD`'s SHA, then either run
`GIT_SEQUENCE_EDITOR=true git rebase -i --autosquash <B>` and check
`git diff <noted SHA> HEAD` is empty, or run `fold-approvals` and check
that `git diff <noted SHA> HEAD` changes only approval lines in
`claims.checked.toml`: each approved entry loses `review = "pending"` and
has `approved_by` written, its `by` unchanged. A fold discards a `fixup!`'s
message, so where its body names a rule's source, add that to the body of
the commit it folded into, by a `reword` that keeps the sign-off, so the
source can still be found through git. That diff checks the last commit's
tree only, and a fix folded into an earlier commit can use something only a
later one adds, so after every fold, also check that every commit in B..HEAD
builds and passes its tests, as guideline 13 says. If one doesn't, put the
branch back with `git reset --hard <noted SHA>` and ask the maintainer:
reworking the commits is a change to the branch, which needs another call.
[`agents/claims.md`](../../../agents/claims.md) says what to do when the
rebase stops or the diff isn't what it should be. A fold needs the
maintainer, since `.claude/settings.json` asks before a rebase and a
force-push. Without them, push the `fixup!` commits as they are: Claims
Marks fails a pull request while any is in it, so none merges unfolded.

## After a done call

Any change to the branch after a call ends done needs another call before
it is pushed, so no unreviewed change ships (ratect#929's D1, D7): a
new commit, a merge, a rebase that stopped (a conflict, an `edit` or
`break`) or used `-X`, and a `fixup!` holding anything beyond pending
entries in `claims.checked.toml`, such as `agents/claims.md`'s fix for
a rejected mark. These need none:

- a fold checked as [Fix commits](#fix-commits) says;
- a `fixup!` adding or changing only pending `claims.checked.toml`
  entries, which Claims Marks keeps from merging;
- a rebase onto a newer `origin/main` that never stopped, and GitHub's
  "Update branch" merge. Their interaction with `main`'s new commits is
  read by no review, an accepted cost, so that catching up with `main`
  doesn't cost a review (the maintainer, #993).

Nothing enforces this: it is the author's discipline (ratect#929).

## Routing findings

A reviewer tags each finding with one of `agents/review-brief.md`'s four
classes, read against the record; you confirm the tag, reclassing it where
the record says otherwise, so a class is checked against the record, by
whoever holds it, before it routes a finding (the maintainer, #993). The
brief defines the classes; the confirmed class decides the route (0028's
Decision 3):

- **Bug**: fix it if it's worth fixing, or list it with why not, so every
  finding ends fixed or accounted for in the report (the maintainer, #993).
- **Design gap**: fix it in flow, so the case is settled without a stop
  (the maintainer, #993), then append the case and how you settled
  it with `uv run tools/design-record.py append <number> gap --by ready`,
  which marks it as added at implementation, to the record that owns the
  mechanism: the issue a pointer names, where the change's own record
  points there for it (#924's D6). The report lists it, so the maintainer
  can reopen it. A change with no issue has no record to append to: the
  report lists the gap alone.
- **Design flaw**: don't fix it; it is the design stop (below), since its
  fix changes a decision, which only `settle-design` makes, so the design
  doesn't loop (0028; the maintainer, #993). A
  disagreement between the record and the acceptance criteria is one
  (#924's D9), whichever side the code follows.
- **Dispute**: fix nothing for it. Put it to the maintainer as "reopen
  D*n*?" once per decision, however many passes or calls raise it: with
  an issue, post the question on it, unless the issue already carries it
  for that decision, and with the maintainer present, ask it too. With no
  issue, the question is "reopen?", about whatever the finding would
  change, and the report carries it. So a dispute costs the maintainer's
  attention in place of a fix loop (#924's accepted costs).

**Ask the routing question first** (#924's D15), so a change can get
smaller, not only bigger (#973). Before settling a finding by adding,
with a fix that adds or a gap appended, ask whether removing or reducing
what it is about would answer it. Where one would, route it by what it
removes:

- nothing the record describes: an ordinary fix, with nothing appended,
  or keep the addition and give the reason it earns its place, in the
  ledger and the report;
- only gaps appended in this call: append a gap that replaces them
  (#973);
- anything else the record describes, such as a decision or an earlier
  gap: the record is heavier than its Problem needs, so the finding is
  confirmed as a design flaw (#924's D16), citing what it removes, and
  goes to the design stop.

**A cluster gets the question too.** A mechanism that draws findings in
two or more passes of one call, the two-axis review included, gets the
routing question as a cluster before that pass's findings are routed,
and again at each later pass that adds to it, so the signal that review
is pushing to fix a wrong design isn't lost (#924's D15). The report
gives each answer.

**A recurring finding is a candidate design flaw, not a design stop.** A
finding the reviewer tags as recurring on a mechanism in the ledger, or one
you see repeat what an earlier round fixed, is checked against the record:
one that argues against a decision is a dispute; one that shows the record
wrong is a design flaw; one that shows it silent is a design gap; and one
the record already answers, which the code doesn't yet meet, is a bug
(ratect#911). So a recurring finding is classed, as above, and reported,
rather than left unfixed and unreported from round to round (the
maintainer, #993).

### The design stop

It fires on a confirmed design flaw, and on nothing else. The code stays
as it is, so work stops only for a design that's wrong, and the code is
left for `settle-design`'s fresh run (the maintainer, #993). The flaw
goes back to `settle-design` through the maintainer, as a fresh run on
that mechanism at triage:

- **Maintainer present:** put the flaw to them, with the record entries it
  cites and the finding's evidence. If they confirm it, the call
  ends blocked, and they send the issue back to `needs-triage`, where
  `settle-design` runs on that mechanism. If they class it otherwise, route
  it by the class they give.
- **Maintainer absent:** the call ends blocked. Post the flaw on the
  issue, under an "Open point to settle first" heading, with the record
  entries it cites and the evidence, and move the issue to
  `ready-for-human` (ratect#911's blocked end), so no agent picks it up
  again before the maintainer sends it back.

A change with no issue that reaches the design stop gets an issue first,
since design work that needs a record needs one, and with no issue there
is no design to compare the change against (#924's D11; the maintainer,
#993).

## The sweep

Fixes make the next round's findings (ratect#911). So before every bug
pass after `initial` and before the call ends, re-read every comment, doc
sentence, error and log string that names what the round's fixes changed,
and fix what they made false. Every round sweeps. Sweep edits belong to
the round they were made in, so the loop can end, while a sweep edit that
changes code still gets a reviewer (the maintainer, #993).

If the fixes renamed an identifier or term, or changed what one means, also
run `git grep --untracked` over the whole checkout, not the diff, for the
old name and the old defining phrases. The reviews read only the diff
(ratect#906). Fix each hit or say why it stands; a shipped `CHANGELOG.md`
or `RELEASES.md` entry stands, since a released entry is append-only
(guideline 9). Grep matches spelling, not meaning, so a sentence asserting
the old meaning in other words needs reading around the hits, not another
grep. The `claims` `restatement` check doesn't replace this: it runs at
commit or through `check-claims`, keyed on text you deleted, and guideline
16 says what it misses.

## The bound

So a call runs at most five bug passes (four in the loop, one after the
two-axis review) and one two-axis pass, and the Windows check at most
twice. Only a present maintainer's answer can take unbounded time, and
that wait is theirs.

## Author habits

These are for you, while writing a fix; a reviewer can't act on them, so
they stay out of the reviewers' brief, `agents/review-brief.md`, which holds
the checks a reviewer applies.

- **Anchor an inserted item on the preceding item's closing brace, never on
  the new one's attributes.** A Rust item's doc comment sits *above* its
  `#[test]`/`#[derive]` attributes, so anchoring there splices the new item
  into the previous one's documentation — silently, and the compiler is
  happy. The `claims` plugin's `spliced-docs` check finds the ones that
  get through; it's advisory (never blocks a commit), so read each
  candidate rather than treating a report as a defect.
- **Re-read every string you added, in its final control-flow position.**
  Nothing type-checks a log or error message, so they stay as written while
  the code around them moves. An error should name something the user
  actually wrote (the reviewers' brief has why).
- **When a change alters observable behaviour, re-read that behaviour's
  whole doc section and *run* each claim against the binary.** Not grep —
  execute. Every claim: the example output, the flag descriptions, the "this
  does X" sentences. Capture real output and `diff` it rather than editing
  what looks wrong, since what looks wrong is exactly the set you already
  believe. Grep is the fallback for claims nothing can be run against (a
  roadmap entry, a design note); it is not the check (3ed7a0e5).

  To find which claims to re-read, the `claims` plugin's `stale-claims`
  check ranks prose by how much the code it names has moved since the
  claim was last touched. Treat a hit as "re-read this", never as "this
  is wrong" — it measures churn, so a true claim about a hot file looks
  suspicious. Don't record its candidate count anywhere: the number rises
  when code moves and falls when a doc is fixed, so it measures neither.
- **When a finding refutes prose that summarises a mechanism, claim less
  before rewording it**: point at the thing, or say only what is false.
  Each rewording is a new set of claims to refute (ratect#973).
- **Verify a claim before writing it, not after a reviewer questions it**,
  so a reviewer's time goes on what the author couldn't check (the
  maintainer, #993) — the review-time half of the change loop's
  write-prose step.
- **A claim copied from the handoff is unverified.** The handoff is a
  *specification* — what to build, and why it is worth building. It is not
  a source for what exists. So every name in it that you carry into a doc
  comment, an error, or a page under `docs/` gets run first: a flag against
  `--help`, a mode against the code that would implement it, a path against
  the filesystem. This is the change loop's "the code includes whatever the
  prose *names*", applied to the one input that most looks like it has
  already been checked (the correction in `RELEASES.md`'s 0.26.0 entry).
  Correct the handoff where it is still live; where it is already struck
  through, record the correction in its done-summary rather than editing
  history, so the error isn't carried forward, and shipped history isn't
  rewritten (guideline 9; the maintainer, #993).
- **Run a self-cleaning test twice, asserting external state (`docker volume
  ls`) rather than the exit code.** One run passes whether or not the
  cleanup matched anything — the first run starts clean by definition.
