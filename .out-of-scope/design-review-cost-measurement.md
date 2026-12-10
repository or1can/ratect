# Measuring Design and Review Cost per Ticket

Ratect has no tool that measures, from Claude Code session transcripts, what
each ticket's triage, `settle-design`, implementation and `ready` cost in
tokens, maintainer messages and review passes.

## Why this is out of scope

No decision is waiting for the figures. [#939's design
record](https://github.com/or1can/ratect/issues/939#issuecomment-7593985397)
gives the reasoning. In short:

- `settle-design`'s two-pass cap (#924's D13) is checked from what its runs
  write into design records, not from token counts.
- No design record holds an expected cost to compare a ticket's actual cost
  against.
- A repeatable tool needs transcripts kept for longer than a ticket lives,
  past Claude Code's 30-day default, and the maintainer doesn't want them
  kept longer than needed.

#938's design record accepted having no token budget for `settle-design`
until #939 was done. #939's D1 keeps that cost, with no end.

The request came after sessions running design review reached their usage
limits quickly. If that happens again, measure then, by hand, from recent
transcripts, as #938 did; its design record's Problem gives the method.

## Prior requests

- #939 — "Measure design and review cost per ticket, to calibrate
  settle-design's passes"
