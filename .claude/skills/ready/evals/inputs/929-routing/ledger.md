# Findings from one `ready` call on ratect#929's implementation

The change under review implements #929's design record (attached, as it stood when the call started): `ready` now reviews committed work as commit ranges, `tools/review-range.py <from>` checks each range before a review reads it, fix rounds are `fixup!` commits folded once the review is settled, and step 5 runs the Windows check (`uv run tools/check-windows-build.py`, which builds the checkout it runs from) last. #924's design record (attached) owns the classification and finding routing.

You are the author in this `ready` call. Below are the findings each pass returned, in order. Where a finding is about a fix made earlier in this call, the fix is described as it then stood. Each reviewer tagged its findings; confirm or reclass each.

## Initial bug pass

- **I1.** (reviewer: design gap) A fold is checked with `git diff <noted SHA> HEAD` empty, which compares only the last commit's tree. A `fixup!` that uses something only a later commit adds folds into an earlier commit that then no longer builds.
- **I2.** (reviewer: design gap) A fix round whose findings are all settled without a commit leaves the next bug pass an empty range, which review-range.py refuses, so the call ends blocked with nothing wrong.
- **I3.** (reviewer: design gap) review-range.py prints the branch on every run, but nothing says what it is checked against; a switch to another branch holding the reviewed head would pass every later range check.
- **I4.** (reviewer: design gap) Step 5's Windows check builds the worktree, untracked files included. An untracked file cargo or rustup reads (a module, a `rust-toolchain.toml`) could make the check pass on something that isn't committed.

## Fix round 1 bug pass

At this point I4 had been fixed by telling the author to commit any untracked files before step 5's check.

- **F1.** (reviewer: design gap) After a fold, every commit is to be checked to build and pass its tests (the fix for I1), but nothing says what follows when one doesn't.
- **F2.** (reviewer: design gap) Untracked files inside a submodule: `git ls-files --others` doesn't look inside submodules, so step 7's list of untracked files misses them.
- **F3.** (reviewer: bug, recurs on I4) "Commit untracked files before the Windows check" is broken: committing them adds commits after the last bug pass that no review read, and step 5's last range check refuses any commit that isn't one of the call's own fix commits.

## Two-axis review

At this point I4/F3 had been fixed by having step 5 run `git stash push --include-untracked` before the check and `git stash pop` after it.

- **T1.** (reviewer: bug, recurs on I4) When there are no untracked files, `git stash push` stashes nothing, and the following `git stash pop` applies an older, unrelated stash.

## Bounded bug pass

At this point T1 had been fixed: step 5 stashes only when `git ls-files --others --exclude-standard` lists a file.

- **B1.** (reviewer: bug, recurs on I4) The stash list is shared across every linked worktree, so a `ready` call in a sibling worktree can pop another worktree's files.
- **B2.** (reviewer: bug, recurs on I4) The stash misses ignored files that cargo or rustup reads (a globally ignored `rust-toolchain.toml`) and submodule content.
- **B3.** (reviewer: bug, recurs on I4) A failed pop, or compaction between push and pop, leaves files stashed with nothing to restore them.
