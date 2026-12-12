# Design: coverage in `ready` step 1 (ratect#911, design stop at fix round 1)

Scope: only how a review's coverage and gap are worked out. Everything else
in ratect#911's settled design (revision 5) stands. Reopened because fix
round 1's bug pass found three more holes in it after round 1 had fixed two.

## Actors

- the author: edits, commits, runs reviews by hand or inside
  `mattpocock-skills:implement`, starts `/ready` calls;
- the bug review and the two-axis review: each run reads one state of the
  change;
- a `/ready` call: ends done, ends blocked, or restarts once after a design
  stop rework;
- the session: compaction, or a new session.

## State

Per review, **coverage** is the tree it last read in a run that counts, or
none. Its **gap** is the diff from that tree to the current working tree,
uncommitted and untracked files included. No coverage: the gap is the
whole change (branch since `git merge-base origin/main HEAD`, plus
uncommitted).

A tree is what was on disk when the review read it: HEAD plus every
uncommitted change, untracked files included, `.gitignore`d ones not. It
is recorded by id when a run starts reading, from a temporary index so
the real one is untouched:

    idx=$(mktemp -u) && GIT_INDEX_FILE=$idx git read-tree HEAD &&
      GIT_INDEX_FILE=$idx git add -A && GIT_INDEX_FILE=$idx git write-tree;
      rm -f "$idx"

The gap is `git diff <covered id> <current id>`, the current id made the
same way. Committing the reviewed changes unedited gives the same id, so
coverage holds; an edit before or after the commit shows in the diff.

Why a tree and not a commit: guideline 15 runs `/ready` *before* each
commit, so what a review reads is usually uncommitted, and committing
first would review after committing, which guideline 15 exists to prevent.
Why recorded by id (D2): a tree named only in prose can't be diffed once
HEAD moves, so an edit made after a review and then committed (to clear a
claims-hook finding, say) would look covered.

## What a run read

A run covers only what it read. The two-axis review
(`mattpocock-skills:code-review`) diffs `<fixed-point>...HEAD`, committed
history only, and the bug review's own diff leaves out untracked files.
So `/ready` briefs each review with its whole gap: the fixed point, plus
`git diff HEAD` for uncommitted changes, plus the paths of untracked
files. A run pointed at less (one file, a PR number, a committed range
while edits sat uncommitted) covers that and no more. A run inside a
subagent the session sees only as a summary counts only if the summary
names the tree it read.

A run counts only once each of its findings is fixed or listed with why
not; its fixes are then the gap.

Coverage belongs to a branch in a checkout. Switching branch or worktree
starts from that branch's own coverage (none, if no review read it this
session). A rebase onto, or merge of, a newer `origin/main` drops it: the
diff from the covered tree would carry everyone else's merged work.

## Which runs count

| Run | Counts? | Coverage it sets |
|---|---|---|
| outside any `/ready` call (by hand, inside `implement`) | yes, when it ends | the tree it read |
| inside a call that ends done | yes, at the end | the call's final tree, for both reviews |
| inside a call that ends blocked | no | unchanged from before the call |
| inside an attempt abandoned by a design-stop restart | no | unchanged from before the call |
| in an earlier session | no (a new session starts with none) | — |

So consecutive blocked calls all fall back to the coverage before the
first of them, and a restart's step 1 sees the coverage the call started
with: its gap is the call's original gap plus the rework, and the
triggering pass's findings on other mechanisms get read again by the
restarted `initial` pass.

A call after a blocked one, on the same branch, starts with the blocked
call's ledger, so its `initial` pass is briefed with what was already
rejected and why. Its "keep fixing" answers don't carry: revision 5 makes
them per call.

The Windows check is skipped when nothing cargo reads changed since it
last exited 0 on this branch, so a re-run call over an unchanged tree
can't turn a done change blocked on an outside fault.

## Interleavings checked

1. Done, commit unchanged, one-line edit, `/ready` again: gap is the
   one line (tree unchanged by commit).
2. Call A blocks after fix 1; call B blocks at Windows: C's gap is from
   the coverage before A.
3. Restart after rework: the restarted gap is everything the call
   started with, plus the rework; ledger reset as revision 5 says.
4. Bug review covered, two-axis not: step 2 is skipped (empty gap), step
   3 runs over its gap. Both covered: go to step 4.
5. Hand-run bug review, findings dispositioned, then a blocked call: the
   hand run still counts.
6. Done over uncommitted T; claims hook blocks the commit; author edits
   E, commits: the gap is E, from the recorded id.
7. Rebase onto newer main after a done call: no coverage, gap = whole
   change.
8. Switch to a gardening branch: its own (empty) coverage, gap = its
   merge-base diff.

## Decisions for the user

D1. Decided: a restart's gap is the call's whole original gap plus the rework
    (recommended: the abandoned attempt read code since reworked, and
    otherwise the triggering pass's other findings are dropped), not the
    rework alone. Cost: up to five more bug passes over code already read
    once in this call.

D2. Decided after design pass 1 broke the prose-only version: the tree is
    recorded by id, as above.
