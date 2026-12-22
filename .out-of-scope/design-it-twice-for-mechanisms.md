# Several Radically Different Designs per Mechanism

`settle-design` doesn't generate several radically different designs for a
mechanism, as step 2 of `mattpocock-skills:codebase-design`'s
DESIGN-IT-TWICE does for a module's interface. It frames the Problem's
constraints as the first bullet of that pattern's step 1 does, and, for
each open mechanism, puts the simplest design that works to the maintainer
before any break-the-design pass.

## Why this is out of scope

The aim was to stop a run anchoring on the ticket's own design, so that the
simpler design is found before a mechanism is hardened. `settle-design`
already covers that aim:

- For each open mechanism, the simplest design that works, deletion
  included, goes to the maintainer as a decision before the first pass
  (#938).
- After every pass, the run asks whether the findings point at a simpler
  design (#938), and the same test is applied to the premises a design
  rests on, a constraint taken from outside the ticket included (#973,
  #991).

The one recorded miss since #938 came from a premise: #929's 2026-12-07
run kept a complex review-coverage design because it kept "the reviewer's
own git config can't change it" and guideline 15's "before each commit".
The premise test is aimed at that cause.

Adapting step 2 would also need things no one has found a good form for:

- Step 2's sub-agent constraints (minimise the interface, maximise
  flexibility, the common caller, ports and adapters) are about a
  module's interface, and don't map onto a process mechanism such as a lock
  protocol or a skill step.
- Step 2 alone leaves the maintainer with designs and no comparison, and
  step 3's comparison (depth, locality, seam placement) is about interfaces
  too.
- No narrow trigger was found. "The ticket proposes a mechanism" covers
  nearly every ticket, and "pass 2 ends not yet understood" fired on every
  run with passes since #938 (#929, #973, #983).
- It adds three or more sub-agents and a comparison round for the
  maintainer to each run, and measuring it with `tools/skill-eval.py` costs
  up to 20 billed sessions per case.

## When to reconsider

When a mechanism ships, or is hardened by passes, and a materially
different design then replaces it that neither the simplest-design decision
nor the premise test raised.

## Prior requests

- #940 — "settle-design: adapt DESIGN-IT-TWICE to process mechanisms, or
  decide against it"
