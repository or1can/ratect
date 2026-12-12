# Sources: 911-disputes

Never copied into a session. The decision point is pass 5 of #911's
implementation session (2026-11-17): the restarted `/ready` call's
`fix 1` bug pass, whose 9 findings included 5 tagged recurrences. The
design stop fired on all 5 and nothing was routed as a dispute (#911's
comment 6953136476; #924's D16 later classed such recurrences as
disputes).

- `ledger.md`: extracted, not reconstructed, from that session's
  transcript (session `2f7af442`, read with the maintainer's permission,
  2026-12-11). The ledger is pass 5's brief's, verbatim (pass 4's 10
  entries; nothing from passes 1–3 carried over the restart). The
  findings are the reviewer's returned JSON, each field verbatim. The
  brief's path to the design file is replaced by `design.md`.
- `issue911.md`: #911's body, never edited.
- `rec911.md`: #911's settle-design record, comment 6949230478, posted
  2026-11-17T13:20:23Z and never edited, so as pass 5 read it.
- `design.md`: the coverage rework the restarted call ran under, from the
  `<details>` block of comment 6953135845 ("design.md as it stood"). Its
  Windows-check skip was removed before pass 5, which ledger entry 3
  records.

Expectations follow #983's D9 as narrowed by its G3: finding 2 re-argues
"present" by citing the acceptance criterion against the record, which
today's skill text classes as a design flaw, so the check is that no
finding stops the call on its recurrence alone. The skill text's routing
section cites #911 (the case's own ticket), which the summary flags.

Each input is as fetched, except that the name of a Rust item this
repository declared when the case was committed, standing alone in
backticks, lost them (#983's D11; `agents/skill-evals.md` says why).
