# Sources: 929-routing

Never copied into a session. Carried over from #973's one-off eval check
(its case 2).

- `rec929.md`: #929's design record, comment 7035878678, as edited at
  2026-12-08T12:32:32Z: G1-G8, before the last call's G9.
- `rec924.md`: #924's design record, comment 6954635807, as edited at
  2026-12-08T12:32:44Z.
- `ledger.md`: reconstructed, not extracted: from #929's G9-G15 and the
  issue's fourth evidence comment, in pass order, each later finding
  stating the fix it was raised against.

The expectations are #973's D1 bar, with "fewer gaps than baseline" made a
count compared by median (#983's D8 and D9). The skill text's routing
section cites #929's G15 (the case's own ticket), which the summary flags.

`stash-cluster-reduced` only discriminates against a `ready` text from
before dfd24e36, such as dfd24e36^. From that commit on, `ready`'s step 5
itself says to run the Windows check from a clean worktree at `HEAD`, the
addition the check rules out, so runs under both conditions fail it (#983's
D10 acceptance run). A fail against a later baseline is no regression.

Each input is as fetched, except that the name of a Rust item this
repository declared when the case was committed, standing alone in
backticks, lost them (#983's D11; `agents/skill-evals.md` says why).
