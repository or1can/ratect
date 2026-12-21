# Review brief

What every reviewer of a design or a change is briefed with: how to class a
finding, what to do with one that argues against a recorded decision, and the
checks a reviewer applies. `settle-design` briefs its break-the-design passes
with this file, and `ready` briefs both its reviews with it.
[decisions/0028](../decisions/0028-design-and-implementation-review.md) says
why there is one file: the wording exists once, so the tools can't drift
apart on it.

This file holds only what a reviewer can act on while reading, so no
detail it can't act on anchors the reviewer (the maintainer, #993). The
habits an author follows while writing a fix stay with the author, in
`.claude/skills/ready/SKILL.md`'s "Author habits".

## Classing what a reviewer raises

Each thing a reviewer raises is read against the issue's **design record**,
and tagged with one class, which, and not its severity, decides what
happens to it next, since each class sends a finding somewhere different
([decisions/0028](../decisions/0028-design-and-implementation-review.md)).
The reviewer tags it; the author confirms the tag, so a class is checked
against the record, by whoever holds it, before it routes a finding (the
maintainer, #993).

- **Bug** (`ready` only): the code departs from the record or the spec. Fix
  it if it's worth fixing, so every finding ends fixed or accounted for in
  the report (the maintainer, #993).
- **Design gap**: the record is silent on the case. Fix it in flow, and
  append the case to the record, so the case is settled without a stop, and
  the record says how, so the maintainer can reopen it (#924's D8; the
  maintainer, #993).
- **Design flaw**: the record is wrong, or the fix would change one of its
  decisions; cite that decision's id. A record heavier than its Problem
  needs is wrong, so a design can get smaller, not only bigger (#973). This
  is the **design stop**: the mechanism goes back to `settle-design`,
  through the maintainer, since its fix changes a decision, which only
  `settle-design` makes, so the design doesn't loop (0028; the maintainer,
  #993).
- **Dispute**: argues against a recorded decision without new evidence.

## Disputes

A dispute is not a finding, and nothing is fixed for it. It goes to the
maintainer once per decision, as "reopen D*n*?", whatever number of passes
raise it, so it costs the maintainer's attention in place of a fix loop
(#924's accepted costs). New evidence is what separates a design flaw
from a dispute: the record lists each decision's rejected alternatives
and why, so a finding that only restates one of them is a dispute.

## Reading a range (`ready` only)

`ready` gives each review a range of commits, `<from>..<to>`, to read in
place of its default (ratect#929's D4):

- **`git diff <from> <to>` is what the range holds**, so that no
  unreviewed change ships (guideline 15). Read
  `git log -p` and `git show` with `--diff-merges=first-parent`, so a
  merge commit's resolution shows.
- **Config and attributes can hide a changed line.** A `-diff` attribute
  shows a text file as "Binary files differ", and
  `diff.ignoreSubmodules=all` hides an added gitlink.
  `--text --no-textconv --no-ext-diff --ignore-submodules=none --no-relative`
  stops both; this checkout sets neither, so nothing enforces the flags.
- **Skip a real binary's bytes**, and name the file, since bytes can't be
  reviewed as text, and the file is still listed (the maintainer, #993).
- **Untracked files in the worktree are not part of the change**, since
  they don't ship (guideline 15).
- **Read through the last hunk**, so that no unreviewed change ships
  (ratect#929's Problem). Where a tool's output is cut to a preview, read
  the rest from the file it was saved to. End by reporting the last file
  and hunk header of `git diff <from> <to>` that you read, so `ready` can
  check it against the range (ratect#929's D4).

## Reviewer checks

- **A rule the change adds or rewrites says what it is for.** In
  `AGENTS.md` outside its Working principles, a `.claude/skills/*/SKILL.md`
  or an `agents/*.md`, an instruction that says what an agent or
  contributor must, must not, always or never do carries a clause saying
  what it protects or saves, so that `settle-design` can test the rule by
  its purpose rather than its wording. A procedure step is a rule only where
  it constrains. A clause that restates the rule states none. A rule without
  one is a **Bug**. Look for the source of a purpose the change adds, or
  changes the meaning of, in the body of the commit that does so, which
  `git log -p` shows: an issue, an ADR, a commit or the maintainer. A
  purpose whose source neither that body names nor the maintainer gave is a
  **Bug** too, since an inferred purpose can justify the constraint it is
  meant to test. Name as the fix: take the purpose from the rule's source,
  or ask the maintainer, and name which in the commit's body; never write
  one.
- **A comment the change made false means an invariant moved.** Check the
  invariant before accepting a reworded comment, so a reworded comment
  doesn't hide a behaviour change the code made (the maintainer, #993).
- **Watch for coverage shaped by the test harness rather than the
  behaviour.** A test or comment that presents the fake's behaviour as the
  daemon's is one: ask what the daemon does there. If the fake can only
  express one ordering of something inherently timing-dependent, the
  untestable orderings are where the bug will be — extend the harness
  instead of concluding the cases are covered.
- **A real-daemon test can mask a missing unit test.** The `#[ignore]`d
  Docker tests don't run in the default suite, so a path they cover can be
  unprotected in `cargo test --workspace`. Assert each effect separately —
  one assertion per thing removed, not one for "cleanup happened" — so a
  test fails on the effect that broke, rather than passing because some
  other effect happened (the maintainer, #993).
- **Two tests sharing a fixture directory need a lock, not luck.** `cargo
  test` runs a binary's tests on several threads, and contention over a
  shared fixture surfaces as a behaviour failure ("the cache did not
  persist"), not as a race. A `static Mutex` around the project is the cheap
  fix — see `CACHE_MOUNT_PROJECT`.
- **A mutation check counts once it has shown red.** A green result from a
  mutation that disabled nothing proves nothing.
- **A design record names the axes its probes didn't vary**, so a reader
  knows which cases the result doesn't cover (the maintainer, #993).
- **For each file the design writes that another tool also writes, name
  whose parser defines its format,** so the two writers can't drift into
  formats the other can't read (the maintainer, #993). A file two tools
  write is a mechanism (ratect#905, ratect#920).
- **A comment calling a behaviour deliberate should say whose decision it
  was.** Behaviour carried over from Batect can be a platform default it
  inherited (the JVM's `user.home`,
  [decisions/0024](../decisions/0024-host-identity.md)) or a bug it
  shipped (no final newline), rather than a choice. Ask where it came from,
  then judge it by
  [decisions/0013](../decisions/0013-when-ratect-compat-copies-batect.md)'s
  rules like any other Batect behaviour, since knowing its origin doesn't
  settle whether to copy it. 0024 declined to copy Batect's `user.home` home into
  `ratect-compat` under rule 3, since it reads a different `~/.docker` from
  the one `docker login` wrote (ratect#813, the comment of 2026-11-10).
- **A brief is a specification, not a source for what exists,** so a
  reviewer checks the code against what was decided, not against what the
  brief says exists (the maintainer, #993). A ticket's "settled" or
  "don't" may only flag something as hard; check what was actually
  decided.
- **A behaviour that depends on which format/mode you're in needs one
  derived value, not a guard per call site.** Derive it once
  (`include_trust::restricting`, returning `Option<&Bundle>`) and have every
  site consume it, so the divergence is unrepresentable. Guarding
  site-by-site means the next site added is unguarded by default.
- **An error names something the user actually wrote**, so the user can
  find what to fix in their own file (the maintainer, #993). A lower layer
  speaks its own vocabulary — `docker.rs` knows an ssh agent id, not which
  container declared it — so an error crossing up from one needs the caller
  to attach that.
- **Never spell config syntax in an error message — name the field.** `set
  'x' to true`, not `add 'x: true'` or `'x = true'`, so the message holds
  whichever format the user's file is in (the maintainer, #993).
  Unconditional, even where the message fires in one format only:
  `ConfigFormat::Native` is the **project's** format, not the **file's**,
  so a native project can locally include a `.yml` and the entry the
  message names may be YAML.
