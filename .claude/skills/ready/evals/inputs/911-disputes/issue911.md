# ratect#911: /ready: give the fix loop a stopping rule the data supports

## Why

`/ready` (`.claude/skills/ready/SKILL.md`) runs the bug review and the two-axis review. Step 4 then re-runs both over every round of fixes, "until a pass changes nothing". The question was whether that is more review than the findings justify. This issue records what November's reviews actually found, and the changes the data supports. Some of those changes differ from what I expected going in.

## Evidence

**Source:** every `code-review` (bug review) and `mattpocock-skills:code-review` (two-axis) invocation in this repo's Claude Code session transcripts from 2026-11-01 to 2026-11-16:

- 98 bug reviews and 34 two-axis reviews, across 33 branch labels.
- `/ready` landed on 2026-11-09, so about half the window predates it. The loop it formalised was already the practice.
- The two-axis reports were recovered from their reviewer subagents' handbacks.

**Classification:** subagents classified each finding by severity:

- **behaviour:** wrong runtime behaviour, a leak, a wrong exit code;
- **test:** a missing test, or one that can't fail;
- **prose-false:** a doc, comment or message that says something untrue;
- **spec:** doesn't do what the issue asked;
- **cosmetic:** wording, style or structure, with nothing untrue.

They also labelled each pass as the initial review or a fix round, from its brief.

**Limits:**

- These are findings as reported, not as confirmed. Whether each one was fixed or rejected afterwards wasn't traced.
- The pass and severity labels are judgement calls.
- Worktree sessions sometimes carry the wrong branch label.
- Reviews run inside subagents (e.g. `implement`) aren't in the data.

### Bug review, by pass

| Pass | Passes | With a behaviour finding | behaviour | test | prose-false | spec | cosmetic | Findings per pass |
|---|---|---|---|---|---|---|---|---|
| initial | 37 | 27 | 87 | 54 | 111 | 17 | 64 | 9.0 |
| fix round 1 | 26 | 21 | 58 | 31 | 69 | 13 | 45 | 8.4 |
| fix round 2 | 18 | 9 | 28 | 21 | 56 | 11 | 27 | 7.9 |
| fix round 3+ | 14 | 4 | 5 | 27 | 39 | 2 | 18 | 6.5 |

3 more passes didn't fit these kinds: 28 findings, 7 of them behaviour.

### Two-axis review

- 34 reviews, 383 findings: 11.3 per review.
- 31 of the 34 were initial reviews; 2 were fix rounds and 1 a whole-branch pass.
- By severity: cosmetic 190 (50%), prose-false 79, spec 57, test 35, behaviour 15.

### What it shows

1. **The fix loop's stopping rule is never met.** Only 1 of 98 bug reviews returned no findings, and findings per pass fall only from 9.0 to 6.5 by round 3. The loop ends by judgement, not because a pass came back clean.
2. **Rounds 1 and 2 still earn their cost.**
   - Fix round 2 found 28 behaviour findings in 18 passes. Examples:
     - a `services up` take-down that could remove a newer instance;
     - #880's lock deletion ping-pong wrecking another holder's clone;
     - `shared_cache_root()?` aborting project-scoped cache cleanup.
   - Running fix rounds at lower effort, or stopping after round 1, would have missed these.
3. **Round 3+ mostly finds prose that the previous fix made false.**
   - Of 91 findings, 5 are behaviour, and all 5 are on two mechanisms the earlier rounds had already raised:
     - #885's inherited git environment (one finding notes it was raised a third time);
     - the services take-down set.
   - That repetition is the case step 4's design-stop already describes, but it didn't fire.
   - Most of the rest is prose-false (39) and test (27).
4. **Fixes generate the next round's findings.** Agents reading the later rounds kept reporting the same pattern: a fix leaves a stale doc comment or claim behind, which the next round then reports.
5. **Docs-only changes still need the bug review.**
   - The 14 docs-only bug reviews were mostly prose-false (65 of 103 findings).
   - But the #877 entry-lock note's review found the two-holder lock-release hazards that became #880.
   - So skipping the bug review for prose, which I'd suggested before measuring, would have missed a real bug.
6. **The two-axis review mostly finds cosmetic issues, and the skill's own text over-asks for it.**
   - Half its findings are cosmetic. Its behaviour findings (15) are a twelfth of the bug review's (185).
   - Step 4 tells both reviews to re-run over each fix round, but in practice the two-axis review ran in 2 fix rounds out of 58 bug-review fix rounds.

## Suggested changes

1. **Give the fix loop a stopping rule it can meet.**
   - Keep the bug review on every fix round, at `high`, through round 2.
   - From round 3:
     - re-review only if the previous round had a behaviour or test finding;
     - otherwise fix its prose and cosmetic findings and end the loop with the step-4 rename and stale-prose sweep, not another review.
   - A behaviour finding in round 3+ on a mechanism an earlier round already fixed triggers the design-stop, explicitly.
2. **Sweep before re-reviewing, not only between passes.** After each round's fixes, the author re-reads every comment and doc sentence that names the changed code before asking for the next pass. Most round-2+ prose-false findings were made false by the round before.
3. **Run the two-axis review once per unit of work, over the whole branch, not in the fix loop.** This writes down what already happens (31 of 34 runs were initial).
   - Brief it to report cosmetic findings separately.
   - Fixing a cosmetic finding doesn't open a new bug-review gap unless the fix changes code.
4. **Keep the bug review on docs-only changes** (#877/#880 above). Its effort level for docs-only changes is untested; leave it at `high` until there's data.
5. **Unmeasured, lower priority:** split the review rules into reviewer checks and author habits (e.g. "verify a claim before writing it", "anchor on the closing brace"). Every pass carries the whole list into both reviewers' context.

## Done when

`.claude/skills/ready/SKILL.md` carries changes 1–4 (or this issue records why one was rejected), and guideline 15 still matches it.

