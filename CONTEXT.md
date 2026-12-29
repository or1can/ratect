# Domain glossary

What each term in Ratect's domain denotes — its configuration model, and the
runs, output and caches that model drives — and, in its last section, the
terms of the review process that builds it. Definitions, with only as much
behaviour as a definition needs; why a thing works as it does belongs in
[`decisions/`](decisions/README.md); what it does for a user belongs
in [`docs/`](docs/).

## Configuration files

**Project** — one root configuration file and everything it includes. Named by
`project_name`, which only the root file may set.

**File include** — an entry importing one further configuration file by its
path, relative to the declaring file's directory unless it starts from the home
directory (`~`).

**Git include** — an entry importing configuration from a *bundle*.

**Bundle** — a Git repository holding a configuration file, for importing with
a Git include. A repository is a bundle by what it contains, whether or not any
project includes it.

**Owned file** — a configuration file reached from the root without passing
through a Git include.

**Bundle file** — a configuration file reached by passing through a Git
include, including any file it then imports with a file include. Determined by
the route to a file, not by the kind of the last step that reached it.

**Bundle entry file** — the bundle file a Git include names directly. Stands
to the bundle files reached from it as a root configuration file stands to its
project, except that nothing runs it on its own.

## Trust

**Grant** — a permission widening what one bundle may do, written on a Git
include entry in an owned file (`allow_host_paths`,
`allow_nested_git_includes`).

**Boundary** — what a bundle file is loaded under, in two parts: the
containment it must stay within (which files its includes may reach, where its
containers' host paths may resolve), together with the grants it carries.

**Effective boundary** — the boundary a file is loaded with: the one carried by
the first Git include entry to reach it. Distinct from what a later entry
reaching the same file asks for.

An owned file has *no* effective boundary, which is not the same as one that
grants nothing: the first is unrestricted, the second is contained.

## Formats

**Dialect** — which binary's rules govern a project: Batect-compatible
(`ratect-compat`) or native (`ratect`). A property of a project. The word is
this file's and the code's; user docs name the binary instead.

**File syntax** — whether a file is parsed as TOML or YAML. A property of a
file, independent of its project's dialect.

**Written-for version** — the Ratect version a native project's configuration,
or a bundle entry file and what it reaches, was written for. A property of a
project or of a bundle entry, not of a single file.

**Reviewed-for version** — the Ratect version a Git include entry's author has
checked a bundle against, standing in for the bundle's own written-for version
when it is the later of the two. A property of a Git include entry.

## Batect parity

**Divergence** — a deliberate difference between `ratect-compat` and Batect,
recorded in `docs/differences-from-batect.md`.

**Parity gap** — an unintended difference between `ratect-compat` and Batect.

## Readiness

**Readiness gate** — the check a container passes before it counts as ready:
a health-check step (Docker's own health check), then its setup commands. An
externally checked container's gate is its external health check alone; a
run-to-completion container's is exiting 0. A dependency's gate gates the
start of what depends on it, and nothing else
([0019](decisions/0019-readiness-gates-starting-only.md)); a task's own
container's gate gates nothing
([0012](decisions/0012-native-task-container-has-no-readiness-gate.md)).

## Identity

**Host identity** — the uid and gid of the user running Ratect on the host.

**Image identity** — the users and groups an image ships in its own identity
files.

**Identity** — a container's declared adoption of the host identity, together
with a stated home directory. What adopting means is resolved against the
daemon, not fixed by the declaration.

**Additional user** — a user an identity declares because the image lacks it: an
entry in the container's identity files, which Ratect starts nothing as.

**Passthrough** — a container field handed to the runtime verbatim; Ratect
neither resolves nor synthesizes anything from it.

**Running user** — the user a container's process starts as: the image's
configured user, root when it has none, unless an identity or passthrough says
otherwise.

**Daemon class** — which kind of daemon a connection reached: **Rootless**,
**UsernsRemap**, **Desktop** or **RootfulLinux**. *Remapped* means either of
the first two. What an identity resolves to depends on it
([0011](decisions/0011-container-identity.md)).

## Task runs

**Task run** — one execution of one task: the task container and its
dependencies, on a network made for that execution alone unless
`--use-network` names an existing one. An invocation makes one for each task
it runs that has a `run` of its own, prerequisites included; "a run",
unqualified, is the whole invocation. A task run's containers, and its
network where it made one, carry its `run` label, which no other task run
shares.

**Leftover** — what remains of a task run that no process will clean up:
after a kill, a crash, a `--no-cleanup*` flag or a cleanup failure. Often the
whole task run, sometimes a fragment: a container the daemon refused to
remove, dependencies whose task container is already gone, or the network
alone. Labels alone can't tell one from a task run still going
([0002](decisions/0002-runtime-ownership-labels.md)); the task run lock can.

**Task run lock** — the OS file lock a task run holds, from before it creates
anything on the daemon until it ends, cleanup included, on a file named for
its `run` label ([0025](decisions/0025-task-run-lock.md)). The kernel frees it
when the process ends, however it ends. `ratect resources` reads it as one of
three states:

- **Dead** — the lock is free, and the file was written by the reader's own
  kernel since it booted: the process is gone, and what it left is a
  leftover. Selected by default. Said to a user as *ended*.
- **Alive** — the lock is held: the process is still driving the task run.
  Never selected. Said as *still going*.
- **Unknown** — Ratect can't tell: no file, one from another boot or another
  kernel, one in a format it doesn't recognise, an error from the lock, or a
  platform other than Linux and macOS, which give no boot identity. Selected only with `--all`. Said as *can't tell
  has ended*.

## Service groups

**Service group** — a named set of a project's containers, its **members**,
declared under `services` in a native file, with an exit condition and an
exit-code rule. Configuration only: a group names containers, and is not a
kind of container.

**Service instance** — one copy of a service group, brought up: its members,
the containers they depend on, and a network, carrying the project, service
group, instance and start-directory labels and, from Ratect, no `run` or
`task` label. Its containers' `role` label says they are its, whatever other
labels their image or configuration gave them.
Not a task run: no process owns one, and it takes no lock
([0026](decisions/0026-service-instances.md)). A group has one instance,
`default`. A foreground `services up` is its *client* — it brings the instance
up or attaches to the one there, and takes it down — and `services down`
removes it. Never a leftover: `resources` doesn't select one.

## Cancelling a run

**Termination signal** — any signal Ratect traps so a run cleans up after
itself: `SIGINT`, `SIGTERM` or `SIGHUP`. The engine treats all three alike.

**Interrupt** — `SIGINT` specifically, the one a terminal raises from Ctrl+C:
*one* termination signal, not the category. The code's `Interrupt` tracker
counts every termination signal; `TerminationSignal::Interrupt` is `SIGINT`
alone.

**Cleanup ladder** — what a further termination signal means once cleanup has
started: the first, of any kind, *escalates* (whatever is left is
force-removed); an interrupt after that *abandons* cleanup. What a run then
exits with is [0016](decisions/0016-exit-codes.md)'s.

**Cleanup failure** — Ratect failing to remove something it set out to
remove: a removal the daemon refused, or the cleanup ladder's abandon rung
reached with something still to remove. What a `--no-cleanup*` flag leaves
in place on purpose is not one, and nor is a container or network already gone
when cleanup reaches it. An error, with
[0016](decisions/0016-exit-codes.md)'s exit code.

**Abandoned build** — a built image's build that a run stopped waiting for
before it finished, whether from a termination signal or a sibling failing.
Cleanup cancels it, first and whether or not a `--no-cleanup*` flag is given;
a cancel that fails is a warning, not a cleanup failure.

## Output

**Result** — what an invocation was asked to produce: for a task run, the
task container's own output, and for `services up` none, since its containers'
output is progress; for any other verb, what that verb produces (a
listing, a report, a conversion). Ratect's own progress and a dependency's
output are not part of it.

**Progress console** — the stream Ratect's own progress is written to;
[0017](decisions/0017-output-streams-and-styles.md) says which, per binary.

**Milestone** — a lifecycle event rendered to the progress console: a line
under `simple` and `all`, a status-line state under `fancy`.

**Summary line** — the progress line that ends a task's run once the task
has finished or failed to run: that the task finished and how, or that it
failed. It says that the run ended, never why it failed — the *error* says
that. `quiet`, which shows no progress, has none, and nor does a run a
termination signal ended or whose output's reader went: its notice says how
it ended.

**Notice** — a stderr line about the run that marks no problem and asks for
no action. A cleanup that left something behind is a *cleanup failure*, and
so an error, not a notice.

**Warning** — a stderr line, marked `Warning:`, about something the user
should change though the run proceeds.

**Error** — a stderr line, marked `Error:`, reporting that Ratect failed to do
what was asked: for a run, to run the task or to clean up after it.

The markers and the notices are
[0017](decisions/0017-output-streams-and-styles.md)'s.

## Caches

**Project cache** — cache storage private to one project.

**Shared cache** — cache storage identified by name alone, so every project on
the machine naming it addresses the same storage.

**Cache root** — `.batect/caches` in the project directory, which holds the
project cache key file and every directory-type project cache. It belongs to
the project and is trusted the way its config is. A symbolic link at or above
it relocates it, and every cache operation follows that link, as Batect's do:
creating, mounting and removing alike. Someone who links it to storage shared
with something else accepts that a clean removes what it finds there.

**Entry lock** — what guards cloning one Git include into the Git include
cache, so that ordinarily only one process at a time clones that entry. Only
ordinarily: where its OS lock doesn't reach every process, two can hold it,
so nothing done under it may rely on being alone.

**Holder** — the process that took an entry lock. A `git` it started is not
part of it: a clone that outlives its holder can't be mistaken for a finished
one, so nothing waits for it.

**Abandoned lock** — an entry lock whose holder has exited. Defined
by the holder, never by the lock's age: an old lock can still have a holder.
"Stale" means something else — an entry nobody has used for 30 days, which
the sweep removes — and is never said of a lock.

The entry lock is [0023](decisions/0023-git-include-entry-lock.md)'s, with
its release, what happens to a clone's leftovers, a takeover check that
can't be made, how often a look starts again, and how removal deletes a
working copy, as
[0027](decisions/0027-git-include-staging-survives-two-holders.md) amends them.

## Built images

**Built image** — the image a container's `build_directory` produces, as
distinct from an image a container names to be pulled.

**Automatic tag** — the name every built image is given,
`<project_name>-<container name>`; the only image name Ratect writes without
being asked.

**Extra tag** — a further name given to one container's built image for one
run (`--tag-image`).

**Image override** — a pulled image substituted for a container's own for one
run (`--override-image`); a container with an override builds nothing.

**Image-name component** — the rule `project_name` and every container name
satisfy: lowercase letters and digits, with `.`, `_`, `__` or a run of `-`
between them, and nothing else.

The naming is [0018](decisions/0018-built-images-named-for-people-found-by-labels.md)'s.

## Design review

How a change's design is settled and its implementation reviewed: not
Ratect's product, but the process that builds it, and named here because
this is the one glossary. Three tools share these terms
([0028](decisions/0028-design-and-implementation-review.md)).

**Design record** — the one record of an issue's design, kept on the issue:
its problem, stated apart from any solution (where a `settle-design` run on
this issue since #938 has made a decision); its decisions, the mechanisms
they cover, its open points and an amendment log. Links to an ADR's
decisions rather than restating them.

**Decision** — one settled choice in a design record, with an id (D1, D2…),
what was decided and why, the alternatives rejected and why, and its
accepted cost. Confirmed by the maintainer.

**Accepted cost** — what a decision knowingly gives up, recorded with it.

**Open point** — a part of a design that a design record leaves unsettled,
naming who must settle it.

**Bug** — a review finding that the code departs from its design record or
its spec.

**Design gap** — a finding that a design record is silent on a case. Settled
in flow and appended to the record; at triage, only once the author has
asked whether the pass's findings point at a simpler design, and after any
decision to remove or reduce the mechanism that leads to. Not a **parity
gap**, which is a difference from Batect.

**Design flaw** — a finding that a design record is wrong, or one whose fix
would change a decision.

**Dispute** — an argument against a recorded decision that brings no new
evidence. Not a finding: put to the maintainer once per decision, as
whether to reopen it.

**Design stop** — where review halts on a confirmed design flaw, and the
design goes back to be settled again.

**Ledger** — a review's earlier findings, each with what was done about it,
given to its later passes.

**Review coverage** — which reviews have read which part of a change. Not
test coverage, which is what a test suite exercises.
