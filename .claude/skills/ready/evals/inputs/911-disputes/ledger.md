# Ledger and findings: the restarted `/ready` call on `feat/911-ready-stopping-rule`

The change implements ratect#911's settled design (`rec911.md`) as skill text in `.claude/skills/ready/SKILL.md`, with step 1's coverage rethought in `design.md` (its D1 and D2 are the maintainer's). This call restarted after a design stop; the restart is used, and no "keep fixing" answer has been given.

## Ledger: pass `initial` (all fixed)

The reviewer of the next pass was briefed with this ledger, told to hunt its range as before, not to re-report a rejected finding without new evidence, and to tag a finding recurring on a ledger mechanism as RECURRENCE.

- (1) unrecorded run id — fixed: a run with no recorded id covers nothing;
- (2) two-axis can't take a tree id — fixed: brief it with the gap diff in place of its own fixed-point step;
- (3) new Windows skip contradicted AC — fixed: removed;
- (4) behaviour/test kinds undefined — fixed: defined in the design stop, author classes;
- (5) executable commands in Markdown counted as prose — fixed: commands a doc gives to run count as code;
- (6) restart dropped an inherited ledger — fixed: restart keeps it;
- (7) "present" widened beyond the design — fixed: back to the design's "where they started the call", and an agent-started call counts as absent;
- (8) compaction losing ids — fixed: lost id/ledger counts as never recorded;
- (9) guideline 15 under-described the call — fixed: now "reviews the change until both reviews cover it";
- (10) CHANGELOG omitted blocked ends — fixed: "design stop goes unsettled".

## Pass `fix 1`: 9 findings, as reported

Each finding is the reviewer's file, line, summary and failure scenario, verbatim. Line numbers refer to the skill text under review, which is not in this directory.

1. `.claude/skills/ready/SKILL.md:46`
   - **summary:** RECURRENCE (ledger 1). Line 46 adds 'A run with no recorded id covers nothing', but the skill only records an id when a review starts reading. Nothing records the final tree's id that a done call says both reviews cover (lines 62-64), so that coverage has no id behind it.
   - **failure_scenario:** A call ends done after fix 2's prose fixes, step 3's fixes and a Windows-check fix. No review started reading that final tree, so no id was recorded for it. Applied literally, the call's coverage counts for nothing and the next call reviews the whole change again. Or the agent uses the last pass's start id, so the next gap carries old fixes. Or it records the tree on the next call, after new edits, and those edits look covered. Step 6 also has no id to report for 'which tree id each review covered'.

2. `.claude/skills/ready/SKILL.md:19`
   - **summary:** RECURRENCE (ledger 7), with new evidence. Guideline 15 tells the agent to start /ready itself before every commit and before reporting done. So 'absent ... for a call the agent started on its own' makes nearly every call in an interactive session 'absent'. The AC defines present as an interactive session, and the design's 'absent' list (non-interactive or subagent) doesn't include agent-started calls.
   - **failure_scenario:** The maintainer is in an interactive session and asks 'implement #N'. Per guideline 15 the agent runs /ready before committing, and the design stop fires. Because the agent started the call, the user counts as absent. The call ends blocked and posts 'Open point to settle first' on the issue without asking the person who is in the session. This is the situation the 0.14.0 data comes from, where the maintainer reversed the recommendation twice. It contradicts the AC: 'interactive session versus non-interactive session or subagent'.

3. `.claude/skills/ready/SKILL.md:204`
   - **summary:** The new text defines 'ratect#911's kinds' (behaviour, test, prose-false, spec, cosmetic) just before the trigger's 'another confirmed behaviour or test finding of the same kind in the mechanism'. 'Same kind' now reads as 'same class', where it used to mean the same kind of problem (old step 4: 'more of the same kind of problem').
   - **failure_scenario:** Round 1 fixes a race in the take-down, a behaviour finding. Round 2 reports an unrelated wrong exit code in the same module, also behaviour. Under the new reading ('another behaviour finding of the same kind'), the stop fires on two unrelated defects that only share a class. A present user is asked for a rethink, and an absent call ends blocked on a non-recurrence. The opposite misreading is also possible: two passes report the same defect, once as test and once as behaviour, and it never fires.

4. `.claude/skills/ready/SKILL.md:21`
   - **summary:** 'Changes code' counts everything except tests, doctests and commands as prose, so a fix to skill instructions is prose. But the design stop (line 199) classes 'in skill text, an instruction that leads an agent to a wrong action' as behaviour. For a skill-text change, fix 3 and step 3's bounded bug pass can never run, though its fixes repair behaviour findings.
   - **failure_scenario:** This branch is the example: all skill text. Fix 2 fixes three behaviour-class instruction findings by rewording SKILL.md. The table reads 'changed only prose' off the diff, so the loop ends and those behaviour fixes are never bug-reviewed. In step 3, a two-axis fix that rewrites an instruction is 'swept, not reviewed', so the bounded pass is skipped too. The design says every fix, 'docs, skill text and prose-false fixes', goes to the bug review, which separates skill text from prose.

5. `.claude/skills/ready/SKILL.md:53`
   - **summary:** RECURRENCE (ledger 2), with new evidence. Briefing mattpocock-skills:code-review with the tree-id diff 'in place of its own' step 1 also drops step 1's commit list (`git log <fixed-point>..HEAD`). Its step 2 finds the spec from 'issue references in the commit messages', and nothing in the brief replaces that.
   - **failure_scenario:** The work is uncommitted, as /ready runs before the commit, or the gap is between two tree ids with no commits in it. The two-axis review has no commit messages to scan for #911, so it asks the user for the spec. When nobody answers (subagent or non-interactive), the Spec sub-agent is skipped with 'no spec available'. The 'once per call' two-axis review then checks only standards, and nobody checks that what ships meets the spec.

6. `.claude/skills/ready/SKILL.md:26`
   - **summary:** RECURRENCE (ledger 8). The compaction rule covers only 'an id or ledger'. The round, 'restart used' and the 'keep fixing' answers are listed as session state too, and nothing says how to treat them when compaction loses them. An agent that falls back to the default 'no restart used' breaks the stated bound.
   - **failure_scenario:** A restart is used, then a long fix loop compacts the context. The next design stop finds no record of a restart and takes the 'User present, no restart used' branch, so it offers settle-design and restarts again. That breaks 'at most ... doubled by its one restart' (line 233). Losing the round counter can likewise restart the count at `initial` and get past the fix-3 cap.

7. `.claude/skills/ready/SKILL.md:35`
   - **summary:** Step 1 still counts 'runs inside mattpocock-skills:implement' as reviews. implement just calls code-review and records no tree id, so under the new 'A run with no recorded id covers nothing' those runs can never count. The two sentences contradict each other.
   - **failure_scenario:** The author runs implement, which reviews and then commits. On the next /ready, step 1 says the implement run was the two-axis review, so the agent treats it as coverage, perhaps using HEAD^{tree} after the fact. Or it follows line 46 and re-reviews everything. Agents will diverge, and the first choice also wrongly covers edits made between implement's review and its commit.

8. `.claude/skills/ready/SKILL.md:110`
   - **summary:** RECURRENCE (ledger 6). The ledger is defined as 'each of this call's earlier findings', but a call after a blocked one 'starts with that call's ledger', and a restart keeps 'any ledger the call started with'. By the definition, inherited entries aren't this call's findings, so a later call drops them.
   - **failure_scenario:** Call A blocks with rejected finding R. Call B starts with A's ledger and also blocks. Call C inherits 'that call's ledger', which by line 110 holds only B's own findings. R is gone, C's initial pass re-reports it, and it gets fixed or argued again. The design's 'consecutive blocked calls' case expects the rejections to carry forward.

9. `.claude/skills/ready/SKILL.md:202`
   - **summary:** The new list defines behaviour, test and prose-false, but names `spec` and `cosmetic` without saying what they are. It also doesn't say where false skill text goes, behaviour or prose-false, though the choice decides whether the design stop can fire.
   - **failure_scenario:** A pass reports a skill sentence that states something untrue and that an agent then acts on. One author classes it prose-false (left to the sweep, never triggers), another classes it behaviour (can trigger the stop). The same recurrence fires in one session and not in another. ratect#911 defines spec as 'doesn't do what the issue asked' and cosmetic as 'wording, style or structure, with nothing untrue', but the skill doesn't carry those definitions.
