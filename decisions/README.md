# Architecture Decision Records

Contributor-facing records of the **cross-cutting** decisions that shape Ratect —
the ones referenced from more than one place, that don't belong to any single
version's [`RELEASES.md`](../RELEASES.md) entry. This is *not* user documentation
(that's [`docs/`](../docs/)) and not a changelog (that's
[`CHANGELOG.md`](../CHANGELOG.md)); it's the "why" behind the load-bearing
choices, kept where they can be linked to instead of re-explained.

## What earns an ADR (and what doesn't)

The line is **cross-cutting vs. version-scoped**:

- **Cross-cutting → an ADR here.** A decision that transcends one release and
  gets cross-referenced from several places — the two-binary split (every entry
  leans on it), the runtime-ownership labels (`resources`, `schema`, `doctor`,
  the docs domain all touch it), the native config format (config + includes +
  the migration verb). Filing these under one version's bullet buries them; a
  linkable record doesn't.
- **Version-scoped → stays inline in that release's own GitHub issue** (its
  "Implementation Decisions" section — see
  [decisions/0008](0008-tracking-release-scope-with-github-issues.md)). Don't
  extract these — it buys nothing and scatters the reasoning away from the
  work it explains. Before [0008](0008-tracking-release-scope-with-github-issues.md),
  this lived inline in `RELEASES.md`'s own per-version entry instead, using
  the **"Scope, settled before building:" / "As built:"** subsection pattern
  (see the shared-cache and nested-Git-gate entries, both predating that
  decision) — retired alongside the live scope-then-strikethrough convention
  it was written for.

Practical trigger: a decision earns an ADR the moment it's about to be
referenced from a *second* place. Most decisions never cross that line.

We deliberately **do not backfill exhaustively** — an ADR is point-in-time by
nature, so a mix of "recorded here" and "still inline in its release's issue or
`RELEASES.md` entry" is the expected state, not debt. The seed set below is only the genuinely foundational,
multiply-referenced decisions.

## Format

Each record is `NNNN-short-slug.md`, numbered in logical/foundational order (not
strictly creation order, since the seed set is curated). Keep the roadmap's dense,
reasoning-rich voice — an ADR has room for headers, so it should read *more*
clearly than the bullet it replaces, not less. Sections:

- **Status** — `Accepted — shipped (<version>)`, `Accepted — planned (<version>)`,
  `Superseded by [NNNN]`, etc.
- **Context** — the forces and constraints that made a decision necessary.
- **Decision** — what was chosen, in enough detail to implement against.
- **Alternatives considered** — what was rejected, and *why* — the part that
  stops the question being re-litigated later.
- **Consequences** — what this commits us to, including the awkward parts.

When a decision is superseded, mark the old record's status and link forward;
never delete one (same append-only spirit as `RELEASES.md`'s entries).

Append-only protects a decision once the release that implements it ships.
Before that, while the release is still `-dev`, a refinement found by
implementing the decision is folded into the record itself rather than
written up as a new one. The status line says what changed and when, and how
it read before, and it names the issue for the rework the change implies.
That issue goes in the same release's Milestone, so the release can't be cut
with the record ahead of the code ([AGENTS.md](../AGENTS.md) guideline 8
closes every Milestone issue first). [0016](0016-exit-codes.md) is the first
record refined this way.

A shipped record whose text is found to be false, while its decision
stands, is corrected in its Status rather than edited where it is wrong:
a `Corrected since (<the issue, or what found it>):` paragraph says what
changed and what holds now, and the body stays as written. A correction
that changes the decision is a supersession instead.
[0023](0023-git-include-entry-lock.md) is an example.

## Index

| # | Decision | Status |
| --- | --- | --- |
| [0001](0001-two-binaries.md) | Two binaries (`ratect` + `ratect-compat`) on a shared core | Accepted — shipped (0.20.0) |
| [0002](0002-runtime-ownership-labels.md) | Runtime-ownership labels (`eu.orican.ratect.*`) | Accepted — shipped (ratect-compat 0.22.0 · ratect 0.2.0) |
| [0003](0003-ratect-native-config-format.md) | `ratect`-native config format (TOML) | Accepted — shipped (ratect 0.3.0) |
| [0004](0004-git-include-host-path-trust.md) | Trusting a Git include's host paths (`allow_host_paths`) | Accepted — implemented |
| [0005](0005-build-ssh-keyring-placement.md) | Where `build_ssh`'s ssh-agent keyring lives | Accepted — implemented (ratect-compat 0.25.0) |
| [0006](0006-code-and-documentation-locality.md) | Where code and its documentation live | Accepted — adopted incrementally |
| [0007](0007-where-agent-process-docs-live.md) | Where contributor/agent-process docs live | Accepted — adopted immediately |
| [0008](0008-tracking-release-scope-with-github-issues.md) | Tracking release scope with GitHub Issues, not RELEASES.md | Accepted — adopted immediately |
| [0009](0009-adopt-claims-plugin.md) | Adopting the `claims` plugin for documentation checks | Accepted — adopted immediately |
| [0010](0010-release-binary-distribution.md) | Automated release pipeline: prebuilt binaries, SBOM, provenance | Accepted — implemented (ratect-compat 0.28.0 · ratect 0.7.0) |
| [0011](0011-container-identity.md) | Container identity: state the intent, add to the image (`ratect` native) | Accepted — shipped (ratect 0.13.0) |
| [0012](0012-native-task-container-has-no-readiness-gate.md) | A task's own container's readiness gate | Accepted — implemented (ratect 0.10.0, ratect-compat 0.31.0) |
| [0013](0013-when-ratect-compat-copies-batect.md) | When `ratect-compat` copies Batect, and when it diverges | Accepted — adopted (parity triage, #284) |
| [0014](0014-config-checked-at-load-evaluated-per-task.md) | Config is checked at load, and evaluated per task | Accepted — shipped (ratect-compat 0.32.0 · ratect 0.11.0) |
| [0015](0015-native-project-records-its-written-for-version.md) | A native project records the Ratect version it was written for | Accepted — shipped (ratect-compat 0.32.0 · ratect 0.11.0) |
| [0016](0016-exit-codes.md) | What an invocation exits with | Accepted — shipped, with both refinements (ratect-compat 0.33.0 · ratect 0.12.0) |
| [0017](0017-output-streams-and-styles.md) | Output: what each stream is for, and how a style shapes it | Accepted — shipped (ratect-compat 0.33.0 · ratect 0.12.0) |
| [0018](0018-built-images-named-for-people-found-by-labels.md) | Built images are named for people and found by labels | Accepted — naming shipped (ratect-compat 0.33.0 · ratect 0.12.0); lifecycle planned (ratect 0.17.0) |
| [0019](0019-readiness-gates-starting-only.md) | A dependency's readiness gates only the start of what depends on it | Accepted — shipped (ratect-compat 0.33.0 · ratect 0.12.0) |
| [0020](0020-bundle-records-its-written-for-version.md) | A bundle records the Ratect version it was written for | Accepted — shipped (ratect-compat 0.33.0 · ratect 0.12.0) |
| [0021](0021-native-field-follows-its-file.md) | A native field follows its file, on include entries as on containers | Accepted — shipped (ratect-compat 0.33.0 · ratect 0.12.0) |
| [0022](0022-written-for-refusal-says-what-applies.md) | A written-for refusal says which changes touch the project | Accepted — shipped (ratect-compat 0.33.0 · ratect 0.12.0) |
| [0023](0023-git-include-entry-lock.md) | A Git include's entry lock proves its holder dead, and correctness doesn't depend on it | Accepted — shipped (ratect-compat 0.33.0 · ratect 0.12.0); Decisions 5 and 7 superseded, and 4 and 6 refined, by [0027](0027-git-include-staging-survives-two-holders.md) |
| [0024](0024-host-identity.md) | Host identity: what Ratect needs from the host user | Accepted — shipped (ratect-compat 0.34.0 · ratect 0.13.0) |
| [0025](0025-task-run-lock.md) | A task run holds a lock, and `resources` removes what the lock proves dead | Accepted — planned (ratect-compat 0.35.0 · ratect 0.14.0) |
| [0026](0026-service-instances.md) | A service instance belongs to no process | Accepted — planned (ratect 0.14.0) |
| [0027](0027-git-include-staging-survives-two-holders.md) | No holder touches another clone's staging directory, so two holders of an entry lock cost only a duplicate clone | Accepted — planned (ratect-compat 0.35.0 · ratect 0.14.0) |
| [0028](0028-design-and-implementation-review.md) | Design and implementation review: three tools around one design record | Accepted — planned (ratect 0.14.0) |
