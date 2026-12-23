## Problem

settle-design's rule for testing a constraint taken from outside the ticket (step 3, "A constraint the Problem takes from outside the ticket, such as a guideline, an ADR or another issue's decision, gets the same test") doesn't get a run to question such a constraint from its text alone.

#986's measurement (the `929-premise` case, 5 runs a condition, Claude Code 2.1.332, Opus 5.5 at high effort):

- baseline (e834f453): offers-dropping-the-premise met in 4 of 5 runs;
- after (#986's branch): met in 0 of 5.

The baseline's skill text ended that rule with "as #929 changed #924's D18", which is this case's own answer. #986 removed it under its D1 as a why-example. So the baseline's 4/5 measured that example, not the rule, and the case is biased toward any text that carries it (#986's amended D4). Without it, no run questioned guideline 15's "before each commit" premise; each offered design options only.

## What this needs

- A way for the rule to work without giving the case's answer: a rewording, or a what-to-do example drawn from something other than #929.
- A look at whether `929-premise` can still tell the rule working from the rule being given its answer, since every fix here is measured against it.

The measurement summary is in #992's body. The runs' `decision.md` files are kept locally, under `~/.cache/ratect-skill-eval/20261213-203644-e834f453-d558946e`, until this is triaged.
