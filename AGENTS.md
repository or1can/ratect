# Ratect AI Agent Guide

This file provides context, instructions, and guidelines for AI agents working on the Ratect project.

## Project Overview

Ratect is a Rust-based implementation of the [Batect](https://github.com/batect/batect) task execution engine. Its goal is to provide a fast, lightweight CLI for running development tasks in Docker containers, defined in configuration: `batect.yml` for the Batect-compatible `ratect-compat` binary, and a native `ratect.toml` for `ratect` (since its 0.3.0).

## Architecture

Ratect is a **Cargo workspace** with four crates (the
[two-binary split](decisions/0001-two-binaries.md) landed in 0.20.0):

- **`ratect-compat`** (`ratect-compat/src/main.rs` only): the CLI binary that
  implements all of the [Batect Parity](ROADMAP.md#batect-parity) work — a strict,
  flag-for-flag and field-for-field drop-in replacement for the (now-unmaintained)
  `batect` binary. Handles argument parsing (via `clap`) and orchestrates the
  high-level flow (loading config, initializing the Docker client, starting the
  engine) by calling into `ratect-core`. Nothing else lives here — this crate is
  deliberately thin, since `ratect-core` is what any other binary (namely `ratect`,
  below) shares too.
- **`ratect`** (`ratect/src/main.rs` only): the forward-looking CLI, free to diverge
  from Batect's interface — subcommands (`ratect run <task>`, `ratect tasks list`)
  since 0.2.0, and since 0.3.0 its **own `ratect.toml` config format** (`-f`
  defaults to it; `config::load_project_native`, not `load_project`) — see
  [decisions/0003](decisions/0003-ratect-native-config-format.md). Thin for the
  same reason `ratect-compat` is: argument parsing, then `config::load_project_native`
  + `TaskEngineSettings` + `ui::create_event_sink`. Conventions to keep when adding
  a verb — Docker-connection options live in the flattened `DockerArgs` struct and
  attach to the subcommands that actually connect (never globally, so no verb accepts
  a flag it ignores — a deprecated one, hidden and warned about until its removal,
  being the one exception); `OutputStyleArg`/`CacheTypeArg` are *this binary's own*
  mirrors of the `ratect-core` enums, intentionally duplicated from `ratect-compat`'s
  rather than shared (each binary's accepted value names are part of its own
  interface, and `clap` stays out of `ratect-core`); and the `Command` enum's
  variant order *is* the `--help` order, grouped by purpose (run/tasks/services ·
  caches/includes/resources · config/doctor · completions) — `clap` can't render
  group headings for subcommands, so only the docs carry the labels and the order
  alone conveys them here. Beyond `run`/`tasks`: `services` (`up`/`down`/`list`),
  `caches`, `includes`, `resources`,
  `doctor`, `config` (`validate`, and `convert` for migrating a `batect.yml` —
  which defaults its *source* to `batect.yml` rather than `-f`'s `ratect.toml`
  default, since that's what it writes, and writes no-clobber via `create_new`
  plus a temp-file rename so an interrupted `--force` can't truncate a
  hand-edited file), and `completions` (see the `clap_complete` dependency note).
  User docs are [`docs/ratect-cli.md`](docs/ratect-cli.md) plus the format's own
  [`docs/ratect-config-reference.md`](docs/ratect-config-reference.md), both
  separate from `ratect-compat`'s [`docs/ratect-compat-cli.md`](docs/ratect-compat-cli.md)
  and [`docs/ratect-compat-config-reference.md`](docs/ratect-compat-config-reference.md) — two interfaces and
  two formats, not two spellings of one, so a change to either only ever touches
  its own page.
- **`ratect-core`** (library crate, `ratect-core/src/`): all the reusable logic, with
  no CLI-specific code. Both binaries depend on it.
  See [`docs/how-it-works.md`](docs/how-it-works.md) for the full request-to-container
  pipeline; the notes below are per-module gotchas, not a full walkthrough.
  Each module carries its own notes as a `//!` doc comment — what it does, the
  gotchas, and the decisions that are easy to undo by accident. Read the module,
  not this file; `cargo doc --open -p ratect-core --all-features --document-private-items`
  renders them all, the private and `schema`-gated ones included. What lives
  where:

  | Module | Responsibility |
  | --- | --- |
  | `config.rs` | Two text formats, one model: `batect.yml` (YAML) and `ratect.toml` (TOML), includes, expression/path resolution, `extends` |
  | `yaml.rs` | The one `noyalib` configuration every read of a `batect.yml`-format file into the config model goes through — an unquoted scalar read as a string keeps its text as written, and a null is still refused |
  | `git_include.rs` | `type: git` includes — the `~/.ratect/incl` clone cache and its staleness sweep |
  | `image_reference.rs` | Docker's image-reference grammar — what `docker tag` would refuse, and why — checked against every `--tag-image` value at argument parse and every tag before a build |
  | `include_trust.rs` | CONTEXT.md's whole **Boundary** — `Boundary` carries both the containment (which directory an include or a container's paths must stay inside) and the grants (`Bundle`'s `trust`) — plus the native-only nested-Git gate and the refusals that cite them. `check_may_declare_git`/`boundary_contains` are the two "may this be read at all" checks the loader and shell completion both call directly, so neither hand-combines the nested-Git and containment checks itself |
  | `cache.rs` | `volumes` `cache` mounts → a named volume or host directory (`resolve_cache_mount`), and — a separate concept, same module — the `CacheStore` behind `ratect caches`/`ratect-compat --clean`/`--clean-cache`: what cache storage exists, its project/shared scope rule, and how to list or remove it |
  | `expressions.rs` | Batect's `$VAR`/`${VAR:-default}`/`<name` expression syntax |
  | `container_spec.rs` | What a container's runtime spec is, and what a build's is — `ContainerSpec`/`derive_spec` (from a container's config plus a task's `run`/dependency's `customise` overlay) and `BuildSpec`/`derive_build_spec` (for `build_image`'s own call) — shared vocabulary between `engine.rs` and `docker.rs`, owned by neither |
  | `docker.rs` (+ `ratect-core/src/docker/`) | All `bollard`/daemon interaction, behind the fakeable `ContainerRuntime` trait — connection selection (`--docker-host`/`-context`/`-tls*`) split into its own submodule, `connection.rs`, no reference to `ContainerRuntime` at all; BuildKit progress rendering in `build_output.rs`, stdin forwarding in `stdin.rs` |
  | `daemon_class.rs` | What kind of daemon a connection reached — Rootless, UsernsRemap, Desktop or RootfulLinux — as a pure function over its security options, Ratect's host OS and the transport; `ContainerRuntime::daemon_class` is where callers get it, see [0011](decisions/0011-container-identity.md) |
  | `ssh_agent.rs` | `build_ssh`'s in-process ssh-agent (RFC 9987) — kept extractable, see [0005](decisions/0005-build-ssh-keyring-placement.md) |
  | `user.rs` | Host user lookup, the `/etc/passwd` generators for `run_as_current_user`, and `identity`'s pure edits of an image's own files |
  | `identity.rs` | What `identity` does to a created container, through `ContainerRuntime`'s file calls: whether it adopts the host user, checking and rewriting `/etc/passwd` and `/etc/group`, creating the home where nothing exists, handing over what a mount made, and claiming root-owned caches ([0011](decisions/0011-container-identity.md)) |
  | `proxy.rs` | Proxy variable detection and propagation, the host-gateway entry a rewritten URL needs, and the loopback-bound proxy it can't fix |
  | `interrupt.rs` | Termination-signal (Ctrl+C, `SIGTERM`, `SIGHUP`) tracking — the signal half only; the engine decides what it means |
  | `engine.rs` (+ `ratect-core/src/engine/services.rs`) | Task lifecycle, prerequisites, dependency graph, cleanup; and foreground `services up`, which brings a service instance up through the same create/ready stages, or attaches to or replaces one, and takes it down ([0026](decisions/0026-service-instances.md)) |
  | `panic_hook.rs` | The panic hook both binaries install first — it says a panic is a Ratect bug, with the version, platform and where to file it — and `run_main`, which makes a panic end the process |
  | `exit_code.rs` | What a failed run exits with — the one mapping both binaries share, since `docs/ratect-cli.md` promises their codes are identical |
  | `labels.rs` | The `eu.orican.ratect.*` ownership labels, see [0002](decisions/0002-runtime-ownership-labels.md) — a task run's, and a service instance's ([0026](decisions/0026-service-instances.md)) |
  | `resource_names.rs` | The Docker names a task execution's containers and network are created under — Batect's `<project>-<container>-<suffix>`, one suffix per run; names for people, never parsed (the labels say who owns what) — and a service instance's fixed ones, where the daemon's refusal of a taken container name is the guard against anything else holding one ([0026](decisions/0026-service-instances.md)) |
  | `registry_auth.rs` | Resolving private registry credentials via real Docker credential helpers — the `RegistryCredentialResolver` trait, its `DockerCredentialHelperResolver` production implementation, registry-hostname extraction (for pull), and `config.json` registry-key enumeration (for build, which resolves every configured registry rather than one). A filesystem-and-subprocess concern kept out of `docker.rs`, which wires both into `pull_image`/`build_image` |
  | `service_instances.rs` | A service instance found, listed and taken down by its labels — `ratect services list`/`down`, and the take-down `services up` ends with ([0026](decisions/0026-service-instances.md)) |
  | `resources.rs` | What previous runs left behind and how it's removed — `ratect resources list`/`clean`'s selection, per task run and by its lock's state, and removal, generic over its own `ResourceInventory` (the container/network inventory slice of `ContainerRuntime`, which requires it as a supertrait) and the lock read, `RunStates` |
  | `run_lock.rs` | The task run lock in `~/.ratect/runs`, held by each task run that can take one — taking it, its file and boot identity, and the shared-lock probe that reads a task run dead, alive or unknown ([0025](decisions/0025-task-run-lock.md)) |
  | `diagnostics.rs` | `Finding` and the checks that produce one without a daemon connection of their own — `ratect doctor`/`config validate`'s shared checks; the binary keeps the daemon findings and the one-line `<file> loads` result. Also the wording of the remapped-daemon hazards a run warns about and `doctor` reports |
  | `convert.rs` | `ratect config convert`'s translation — one native file per source file, never one merged result: the `include` rewriting and Git-include pinning that implies, the per-document round-trip proof, and where each `ConversionCheck` goes |
  | `written_for.rs` | A native project's written-for version (`ratect_version`) and the check `ratect` runs against it — before loading for a TOML root, after for a YAML one — plus the table of breaking changes that check consults ([decisions/0015](decisions/0015-native-project-records-its-written-for-version.md)) |
  | `ui.rs` (+ `ui/`) | The output layer: typed events in, four output styles out |
  | `schema.rs` | The two committed JSON schemas (non-default `schema` feature) |

- **`dockerignore`** (library crate, `dockerignore/src/`): a from-scratch Rust port of
  Docker's own `.dockerignore` matching (`github.com/moby/patternmatcher`, which
  Docker's documentation cites as the reference implementation) — deliberately **not**
  a `.gitignore`-compatible matcher, since Docker's actual rules differ in confirmed,
  non-obvious ways (e.g. a bare pattern with no wildcard only excludes at the build
  context root, not at every depth). No dependency on any ratect-specific type, kept as
  its own crate rather than a `ratect-core` module specifically so it could be
  extracted and published independently later — not committed to yet. Verified against
  upstream's own test suite, carried over as this crate's tests. `moby/patternmatcher`
  is Apache-2.0 licensed (same as Ratect) — see this repo's [`NOTICE`](NOTICE) file and
  the attribution doc comments at the top of `dockerignore/src/lib.rs` and
  `dockerignore/src/pattern.rs`.

## Key Dependencies

**A dependency's rationale, where it needs one, is a comment above its own declaration**, in the
`Cargo.toml` that declares it — why it is there, which features are on and why,
what was rejected instead, and what would let it be dropped. That is the file
you are in when adding, removing, or re-featuring one, which is exactly when the
reasoning matters. See
[decisions/0006](decisions/0006-code-and-documentation-locality.md).

Two things worth knowing without opening a `Cargo.toml`:

- **`bollard` is consumed through a `[patch.crates-io]` fork** pinned in the
  root `Cargo.toml`, whose comment explains the branch rules — cut from the
  upstream branch its comment names, rebased and never merged into, with the
  patch naming a tag on its head so a rebase can't leave a released
  `Cargo.lock` pointing at a commit no ref reaches. A patch only applies while the
  fork's version satisfies the crate's own requirement, so a version bump can
  retire one with only a Cargo warning (`patch … was not used in the crate
  graph`) to show for it.
- **`ssh-key` and its companions are Ratect's only cryptographic dependency
  outside TLS** (`rustls` and its `ring` provider, client keys included) and
  `sha2`, which only derives directory names; taken knowingly ([decisions/0005](decisions/0005-build-ssh-keyring-placement.md)),
  and both accepted `cargo audit` advisories belong to that tree — see
  [`.cargo/audit.toml`](.cargo/audit.toml), which carries their justifications.

Dependencies are split across the four `Cargo.toml`s along CLI-vs-core lines: a
runtime dependency only a binary needs (`clap`, `clap_complete`,
`tracing-subscriber`) is in that binary's alone, and every other runtime
dependency is in `ratect-core`'s, plus each binary's that uses it directly
(`anyhow`, `tokio`, `tracing`), and `dockerignore`'s own two (`regex`,
`path-clean`) are in its own as well; a dev-dependency is in the crate whose
tests use it. Guideline 3 says why.

## Tooling & CI

- **Documentation checks**: the [`claims`](https://github.com/or1can/claims)
  Claude Code plugin (enabled in `.claude/settings.json`, configured for this
  repo in `claims.toml`). It runs on every commit as a git `pre-commit` hook,
  declared in `.pre-commit-config.yaml`, once `pre-commit install` has been
  run in the clone; until then commits go unchecked, and a Claude Code session
  with the plugin enabled says so when it starts. **Before marking a finding
  checked, or when the hook blocks a commit, read
  [`agents/claims.md`](agents/claims.md)** — where the checks run, how this
  repo configures them, and how a mark is written.

  **`executable-claims` denies execution by default, gated on a local,
  git-ignored grant** (`claims.local.toml`, sibling to `claims.toml` —
  never commit it; `.gitignore` already excludes it), so committed config
  can't authorise a command on its own. The grant must exist before
  committing: a fresh clone hits this immediately on this repo's markers.
  Add, once per machine:

  ```toml
  [executable-claims]
  allowed = [
      "cargo run -q -p ratect-compat -- -f ratect-compat/tests/fixtures/smoke.yml --list-tasks",
      "cargo run -q -p ratect-compat -- -f examples/jvm/batect.yml --list-tasks",
      "cargo run -q -p ratect-compat -- -f examples/jvm/batect.yml -o quiet --list-tasks",
      "cargo run -q -p ratect -- tasks list -f examples/rust/ratect.toml",
      "cargo run -q -p ratect -- tasks list -f examples/getting-started/ratect.toml",
  ]

  [check-cli-flags]
  denied = ["tools/changelog-section.py --help"]
  ```

  **A new `<!-- verify: -->` marker's command goes in three places**: the
  `claims` job in `.github/workflows/ci.yml`, the list above, and your own
  grant. Until it does, CI fails on it, which is deliberate: someone has to
  have read what the marker runs.

- **Formatting/Linting**: `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` must pass; both are enforced in CI (`.github/workflows/ci.yml`), so formatting and lint fixes don't show up in later changes, and a code change is a change to logic.
- **Dependency Audit**: `cargo audit` runs in CI against `Cargo.lock`, which is committed to the repo (binary crate convention, not gitignored). One shared lockfile covers the whole workspace. Accepted advisories live in [`.cargo/audit.toml`](.cargo/audit.toml) — currently two, RUSTSEC-2023-0071 (the Marvin timing attack in `rsa` 0.9.x, which nothing compiles any more but `Cargo.lock` still lists through `ssh-key` 0.6's weak `rsa?/std` feature) and RUSTSEC-2026-0387 (timing variability in `crypto-bigint` 0.5.x, whose fix no stable `ssh-key` can use yet; ratect#664 tracks retiring both). **Every entry there carries a written justification**: what the advisory covers, why it's accepted rather than fixed, what mitigates it meanwhile, and what would let it be removed — an ignore without that is indistinguishable from silencing the check, and `cargo audit` prints nothing about what it skipped. An advisory with a fixed release available never belongs there, since we don't ship a vulnerable version that a stable release fixes — upgrade instead — unless no stable release of what depends on it can take the fix, or the affected version is in `Cargo.lock` without being compiled (a CI step checks that it stays so), and its entry says so.
- **Tests**: `cargo test --workspace` runs in CI, covering unit tests per module (pattern matching in `dockerignore`, config parsing/resolution, expression interpolation, build-context tar construction, interactive-TTY eligibility, user-mapping generation, and task engine logic — dependency cycles, prerequisite dedup, sidecar/dependency resolution, dependency readiness (health-wait/setup-command ordering and failure paths), environment merging, image resolution — via a fake `ContainerRuntime`) and CLI argument/behavior tests in `ratect-compat/src/main_tests.rs` (mounted from `main.rs`)/`ratect-compat/tests/cli.rs`. `ratect-compat/tests/cli.rs` also has end-to-end tests (`#[ignore]`d by default, run explicitly via `cargo test --workspace --test cli -- --ignored`) that exercise a real Docker daemon against the fixtures under `ratect-compat/tests/fixtures/` — one per feature (sidecars, dependency readiness, environment/config variables, image building, `.dockerignore`, interactive mode, user mapping, hostnames/ports, proxy, `--use-network`). These also run as their own `docker-integration` CI job (`--workspace --test cli` picks up `ratect`'s own `ratect/tests/cli.rs` too, against its own `ratect/tests/fixtures/`). See the fixture files themselves for what each one proves.

  A separate `worked-examples` CI job runs `build`/`test`/`run`/`lint`/`shell` against a real Docker daemon for every project under [`examples/`](examples/) (`shell`'s own invocation appends `-- -c '...'`, since it's interactive by design and would otherwise hang CI waiting on a TTY that never arrives; `full-stack`, `getting-started` and `identity`, whose task names differ, each get their own section of the job running their own tasks; `identity`'s asserts each written file's owner from the host, and `full-stack`'s brings its service group up, checks what it serves and prints, and takes it down with `SIGINT`) — the real, checked-in hello-world projects [`docs/worked-examples.md`](docs/worked-examples.md) `{{#include}}`s its config from directly, so the published page can't silently drift from something that no longer actually runs (see that page's own note on `command` having no shell). Not `#[ignore]`d/opt-in like the fixture tests above: every pull request into `main`, and every push to it, runs it, since `examples/` is small and its whole point is staying provably current.
- **Windows is compiled, never tested.** Every `ci.yml` job but one runs on Linux; that one, `windows-check`, runs `cargo check --workspace --all-targets --all-features` on `windows-latest` under `-D warnings`, so `cfg(not(unix))` code at least builds. `uv run tools/check-windows-build.py` runs that command from a Mac or Linux machine, cross-checking with your own toolchain rather than CI's latest stable. Unix-only code, tests included, goes behind `cfg(unix)`, and a test of a non-Unix fallback compiles there but never runs anywhere — a ticket criterion resting on one should say so.
- **Where a fixture lives — by *layer*, not by binary.** The two fixture sets look lopsided (about a hundred under `ratect-compat/tests/fixtures/`, about twenty under `ratect/tests/fixtures/`), but that's correct, not debt. Most of `ratect-compat`'s fixtures don't test the *flat CLI* at all — they drive `ratect-core`'s engine/Docker behaviour (sidecars, readiness, build options, devices, proxy, tmpfs, the SSH-agent socket, …) against a real daemon, with the CLI as a mere harness. That behaviour is proven *once*: exhaustively in `ratect-core`'s own fake-`ContainerRuntime` unit tests, and end-to-end here. So the rules:
  - **Core engine/Docker behaviour → a `ratect-compat` fixture.** It's the permanent home because `ratect-compat` is permanently `batect.yml`-format (compatibility requires it — see `ROADMAP.md`), so those fixtures never have to change format, and its thin CLI exercises the whole stack. Don't re-prove the same behaviour through `ratect`'s CLI — that re-tests the engine via a second driver for no added confidence; `ratect` proves *its* CLI reaches the engine with one representative e2e (`run_executes_a_task_via_docker`) and inherits the rest — except native-only engine behaviour, such as service groups, which a `batect.yml` can't declare, so only `ratect` can drive it and its own e2e tests prove it.
  - **A binary's own CLI surface → that binary's fixtures.** `ratect`'s set is small *because it should be*: its subcommand surface (`tasks.yml`), its own verbs (`caches`/`resources`, which `ratect-compat` doesn't have), and the one per-binary piece of the ownership labels, the version each binary stamps onto what it creates (`labels.yml`). From 0.3.0 it also has fixtures in `ratect`'s *own* config format — which is the deeper reason the two sets are never merged into a shared directory: a file can't be both a valid `batect.yml` and a valid `ratect`-native config, so a "common" fixtures dir would have to fork exactly when that format lands (the very next release). The fixtures belong to the format, and the format is `ratect-compat`'s permanent territory. CI runs the non-Docker suite as `cargo test --workspace --all-targets --all-features` — the `--all-features` part is what runs `ratect-core`'s `schema` module tests (see the module list above); plain `cargo test --workspace` skips them, so run `cargo test -p ratect-core --features schema` after touching anything in `config.rs`. When a config type changes, regenerate *both* committed schemas (`batect.yml`'s and `ratect.toml`'s) with `RATECT_UPDATE_SCHEMA=1 cargo test -p ratect-core --features schema schema::` and commit the result alongside, so the schemas editors validate against can't drift from what Ratect accepts — the test fails, with that same command in its message, if you don't.
  - **One documented exception: a fixture with no test at all.** `ratect-compat/tests/fixtures/manual-terminal-resize.yml` backs a manual-only repro — a live terminal's own reflow rendering isn't something any headless harness here, `portable-pty` included, can reproduce or assert against. Its own header comment carries the steps; don't read its lack of a `#[ignore]`d test as orphaned or delete it as dead weight.
  - **[`examples/`](examples/) is neither fixture set — it's user-facing, not test-owned.** A real per-ecosystem project (Rust, Go, Node.js, Python, Gradle/JVM) that [`docs/worked-examples.md`](docs/worked-examples.md) `{{#include}}`s its config from — plus `getting-started/`, the tutorial's own project, which `docs/getting-started.md` includes slice by slice, and `identity/`, which `docs/file-ownership.md` includes the same way — so what's documented is always exactly what's on disk. It doesn't belong under either `tests/fixtures/` directory because it isn't proving engine/Docker behaviour or a binary's CLI surface — that's already covered by the two sets above — it's proving that a real, cloneable project actually works, which is a different claim with a different audience. Verified anyway, by its own CI job (see Tests above), because a doc that claims something runs and doesn't check it is exactly the gap that job was built to close.
  - **The format twins are `ratect-core`'s, not either binary's.** `ratect-core/tests/twins/<case>/` holds hand-written `batect.yml`/`ratect.toml` pairs that say the same thing; `ratect-core/tests/format_twins.rs` requires each pair (and `config convert`'s output for the YAML side) to evaluate to the same `Config`, except at a difference listed in its `DIVERGENCES`, which pins both values (or, with `ANY`, says one isn't worth pinning) and cites the issue or reference page that makes it deliberate. It also fails while any property in either committed schema appears in no case, unless its `UNCOVERABLE` list says why none can (a `type: git` include, which would clone into the real `~/.ratect/incl`). `ratect-core/tests/written_for_fields.rs` goes further on the TOML side. It checks every string in a TOML twin against the written-for detectors' list of expression fields, so it requires some twin to set each place the native schema admits a free-form string *to a string*, unless its `NOT_SETTABLE` list says why none can. It also fails on a place the schema admits any value at, and on a schema keyword its walk doesn't read, since either could hide such a place. Two rules follow. **A change to a format-dependent branch** (`ConfigFormat::batect_shaped_containers` and the `batect_shaped` flags it feeds, `ConfigFormat::Native`/`Compat`, `include_trust::restricting`) **carries a test for each side**, so neither format's behaviour regresses unseen, in one test where possible — `a_compact_volume_is_literal_in_a_yaml_include_and_evaluated_in_toml` is the shape. **A change that adds a config property adds a twin using it**, so a field the two front ends resolve differently can't drift unnoticed — the coverage test enforces that, though only for a new property, not a new value of an existing one — **and a change to an existing field's meaning updates the twins that use it**, which nothing enforces. A native-only field goes on the TOML side only, with a `DIVERGENCES` entry. Don't build a case from a `ratect-compat` fixture or conformance project: they prove engine behaviour, and an edit to one shouldn't fail a test here.
- **Coverage**: `cargo llvm-cov --workspace --show-missing-lines --summary-only` (requires `rustup component add llvm-tools-preview` and `cargo install cargo-llvm-cov`) reports exact uncovered lines per file — use it to find gaps, not to chase a percentage. `cargo llvm-cov --workspace --html` writes a browsable report to `target/llvm-cov/html` (add `--open` to open it). CI runs that `--html` form and uploads the report as a `coverage-report` artifact (non-gating).

## Current Status & Roadmap

Ratect is currently a **Work in Progress**. For a detailed list of supported features and our future plans, please refer to the [ROADMAP.md](ROADMAP.md) file.

## Guidelines for AI Agents

### Working principles

Reproduced verbatim (headings demoted to fit this document) from
[andrej-karpathy-skills](https://github.com/multica-ai/andrej-karpathy-skills/blob/main/CLAUDE.md),
MIT-licensed — see [`NOTICE`](NOTICE) for the attribution — so anyone working in
this repo has them without installing anything. Unlike the numbered guidelines below, none of these was written after
something went wrong in Ratect — they are general habits, and where the two ever
disagree the specific one wins. Everything after them is this repo's own — the
change loop, and two places they meet a repo rule; don't read any of it as an
exception to them.

Behavioral guidelines to reduce common LLM coding mistakes. Merge with
project-specific instructions as needed.

**Tradeoff:** These guidelines bias toward caution over speed. For trivial
tasks, use judgment.

#### 1. Think Before Coding

**Don't assume. Don't hide confusion. Surface tradeoffs.**

Before implementing:
- State your assumptions explicitly. If uncertain, ask.
- If multiple interpretations exist, present them - don't pick silently.
- If a simpler approach exists, say so. Push back when warranted.
- If something is unclear, stop. Name what's confusing. Ask.

#### 2. Simplicity First

**Minimum code that solves the problem. Nothing speculative.**

- No features beyond what was asked.
- No abstractions for single-use code.
- No "flexibility" or "configurability" that wasn't requested.
- No error handling for impossible scenarios.
- If you write 200 lines and it could be 50, rewrite it.

Ask yourself: "Would a senior engineer say this is overcomplicated?" If yes, simplify.

#### 3. Surgical Changes

**Touch only what you must. Clean up only your own mess.**

When editing existing code:
- Don't "improve" adjacent code, comments, or formatting.
- Don't refactor things that aren't broken.
- Match existing style, even if you'd do it differently.
- If you notice unrelated dead code, mention it - don't delete it.

When your changes create orphans:
- Remove imports/variables/functions that YOUR changes made unused.
- Don't remove pre-existing dead code unless asked.

The test: Every changed line should trace directly to the user's request.

#### 4. Goal-Driven Execution

**Define success criteria. Loop until verified.**

Transform tasks into verifiable goals:
- "Add validation" → "Write tests for invalid inputs, then make them pass"
- "Fix the bug" → "Write a test that reproduces it, then make it pass"
- "Refactor X" → "Ensure tests pass before and after"

For multi-step tasks, state a brief plan:
```
1. [Step] → verify: [check]
2. [Step] → verify: [check]
3. [Step] → verify: [check]
```

Strong success criteria let you loop independently. Weak criteria ("make it work") require constant clarification.

---

**These guidelines are working if:** fewer unnecessary changes in diffs, fewer rewrites due to overcomplication, and clarifying questions come before implementation rather than after mistakes.

#### The change loop

**For any change:** specification → suite red → code → suite green → write
prose.

Derive the red **and** the code from the specification, independently. When the
two disagree, the fault may be in the red, the code, or the specification.

Specification first, because otherwise there is nothing to derive from
independently — a red written from unstated intent is the code by another
route. Usually one sentence, not a document; where the handoff or an ADR
already settles it, cite that rather than restate it.

For an update to a dependency whose behaviour this repo's prose or tests
describe, the specification is what changes observably: run the cases that
prose and those tests rely on, plus those in its changelog, through the old
build and the new one, before writing prose, and before running `ready` on a
bump already committed, such as a Renovate PR, so the author finds the
specification rather than reviewers one round at a time. The dependency's
release notes don't settle the specification, whatever the sentence above
says of a handoff. When a finding shows the run missed a case, add that case
and others of its kind, and re-run them through both builds before fixing
the finding, so the author, not the next round's reviewers, finds the rest of
that kind.

Write the prose from the specification and the code **as delivered** —
re-read and re-run, not remembered; it is also how you reload both. "The code"
includes whatever the prose *names*: a sentence about something is written with
that thing open.

When a finding refutes prose, a review's or a claims check's, claim less
before rewording it: point at the thing, or say only what is false, since
each rewording is a new set of claims to refute.

Red is omitted only where the change alters no behaviour; say so out loud when
it is.

#### Where these meet Ratect's own rules

Two of the principles above sit next to a repo rule that reads like its
opposite. Neither is an exception:

- **Simplicity first** governs *code*. Explanatory prose is governed by
  [0006](decisions/0006-code-and-documentation-locality.md), which asks for more
  of it deliberately — a module here is often mostly doc comment, and that is
  not the 200-lines-could-be-50 case.
- **Surgical changes** and guideline 16's "fix the class, not the instance"
  agree: when the class is the defect, the class is what you must touch, and a
  sweep that comes back clean changes nothing. What neither licenses is
  improving code you happened to read on the way.

**Constant gardening.** Read strictly, "touch only what you must" says to leave
every defect you notice in passing, and things left that way rot. So the
rule here is the opposite of leaving it — when you are already working in an
area and you spot something wrong, fix it then, because that is the cheapest
this fix will ever be and nobody is coming back for it.

This does not conflict with surgical changes, because the thing that rule is
actually protecting is the **diff**, not the defect. Give the gardening its own
commit (guideline 13), so every changed line still traces to one intent and the
unrelated fix can be reviewed, bisected or reverted on its own. Fold it into the
feature commit and you have the problem the rule warns about; land it separately
and you have a tidier repo and a reviewable history. What stays out of scope is
work you cannot finish or verify to the same standard as the change you came
for — note that in `TODO.md` instead.

### Repo-specific guidelines

1.  **Idiomatic Rust**: *(Retired.)*
2.  **Async/Await**: *(Retired.)*
3.  **Dependency Management**: Keep each `Cargo.toml` clean, so each dependency is one we need and can justify and the third-party attack surface stays small, and dependencies updated, which spreads the cost of migrating across many small upgrades — and in the right crate (CLI-only deps in the binaries' `Cargo.toml`s, everything else in `ratect-core`'s), because `ratect-core` is a library, not a CLI: a CLI dependency such as `clap` there would invite parsing and handling CLI options in the core. If a library becomes deprecated or unmaintained, propose a migration to a better alternative.
4.  **Configuration Consistency**: A `batect.yml`-format file keeps Batect's meaning wherever it is read, so a Batect project runs unchanged: `ratect-compat` is a drop-in replacement, and a `.yml` in a native project may use no native field ([decisions/0021](decisions/0021-native-field-follows-its-file.md)). When extending the parser in `ratect-core/src/config.rs`, a field Batect doesn't have goes in `ratect.toml`'s format, not the YAML one; a field both formats already accept, such as `allow_host_paths`, is unaffected.
5.  **State Management**: In `ratect-core/src/engine.rs`, state (like executed tasks) is shared using `Mutex` to ensure thread safety across async tasks. Be mindful of locking logic, because task execution depends on this state wherever work must be ordered or runs concurrently.
6.  **Verification**: After making changes, verify them by:
    -   Running `cargo build --workspace` to ensure compilation.
    -   Executing `cargo run -p ratect-compat -- -f ratect-compat/tests/fixtures/smoke.yml --list-tasks` to check config parsing, which should print:

        <!-- verify: cargo run -q -p ratect-compat -- -f ratect-compat/tests/fixtures/smoke.yml --list-tasks -->
        ```
        Tasks in ratect-test:
        - list-volume-task
        - prereq-task
        - prerequisites-only-task
        - shared-prereq
        - test-task
        ```

    -   Running a sample task (e.g., `cargo run -p ratect-compat -- -f ratect-compat/tests/fixtures/smoke.yml test-task`) to verify the execution engine and Docker integration. (The repository root's `batect.yml` is Ratect's *own* dev-task config — we build Ratect with Ratect, dogfooding the tool: `cargo run -p ratect-compat -- build`/`test`/`lint`/`fmt` run each in a pinned Rust container with the Cargo registry and build output as `cache` volumes. A root `ratect.toml` mirrors it in the native format, so the same tasks also run through the `ratect` binary (`cargo run -p ratect -- run build`), dogfooding *both* binaries and their two config formats; `ratect-core`'s `the_two_root_dev_configs_agree` test resolves both files and fails if they drift, so an edit to one must be mirrored in the other. That's precisely what the root path *should* hold — this project's own dev tasks — which is why test fixtures deliberately live under `tests/fixtures/` instead, never at the root, so the two are never confused.)
    -   **Touching a doc comment: run `uv run tools/check-doc-links.py`**,
        not just `cargo doc`, which exits 0 on a link that renders as
        literal brackets: a link to an item that isn't public from there,
        such as a `pub(crate)` one. The script deletes cargo's `doc` output
        directory, dependencies' pages included, and rebuilds this
        workspace's pages without them.
    -   **Touching Rust code: run `uv run tools/check-windows-build.py`**,
        which runs CI's Windows Check from a Mac or Linux machine, so code
        that only compiles behind `cfg(unix)` fails before its PR opens.

7.  **Changelog Maintenance**: After completing a task that changes the project's features, dependencies, or structure, ensure that `CHANGELOG.md` is updated in the "Unreleased" section, following the "Keep a Changelog" standard, since the release's GitHub notes are taken from this section and Keep a Changelog gives entries a known shape without defining our own — tersely: state *what* changed, from an upgrading user's perspective, not the rationale, prior state, or implementation detail behind it (that belongs in the change's own GitHub issue, or `RELEASES.md`'s short entry — see guideline 8). Don't repeat a pointer to either on every bullet; a reader who wants that context already knows where to look. A change that breaks existing behavior goes in its own `### Breaking` subsection, listed first under the heading it lands in, so it can be found without reading anything else. An entry that applies to one binary only starts with `**ratect only:**` or `**ratect-compat only:**`, which is what `tools/changelog-section.py` reads to leave it out of the other binary's release notes; `**ratect.toml:**`, below, also means `ratect` only. Anything else reaches both, including a "(ratect only)" further along an entry, which qualifies only the flag or clause it follows, so a partly binary-specific entry stays unmarked. `ratect`'s `every_entry_leading_with_a_ratect_verb_is_marked` test fails on an entry leading with a `ratect` verb that has no marker and doesn't name `ratect-compat`. A `### Breaking` entry that changes what a `ratect.toml` file means or accepts — not one that only changes how a Batect-format (YAML) file is read, even one a native project includes, whose meaning is Batect's — starts with `**ratect.toml:**` and adds a row to `ratect_core::written_for::BREAKING_CHANGES` in the same commit — that row is what makes `ratect` refuse a project written before the change until someone has reviewed it ([decisions/0015](decisions/0015-native-project-records-its-written-for-version.md)). `ratect`'s `every_marked_breaking_change_has_a_written_for_row` test fails if the two disagree. The `worked-examples` CI job runs `examples/` through `ratect`, so a new row fails it until each example has been reviewed against the change and its `ratect_version` raised.
8.  **Version Lifecycle**: A release's scope is tracked as GitHub Issues under one Milestone whose own state is the release's readiness gate, named for its version while open and matching its `CHANGELOG.md` heading by the time it closes (e.g. `ratect-compat 0.27.0 · ratect 0.6.0`) — see [decisions/0008](decisions/0008-tracking-release-scope-with-github-issues.md). When cutting a release, it's not just a version bump: every issue in the Milestone closed first, then the `X.Y.Z-dev` → `X.Y.Z` bump commit, moving `CHANGELOG.md`'s `Unreleased` entries under that version's own dated heading (the pipeline's release notes can't be extracted before this lands — see below), and tagging it `<binary>/vX.Y.Z` (prefixed since `ratect` and `ratect-compat` are on independent version lines that would otherwise collide — bare `vX.Y.Z` tags are pre-split history). **Pushing that tag is what publishes the release** — see [decisions/0010](decisions/0010-release-binary-distribution.md) for the `cargo-dist`-based pipeline (`.github/workflows/release.yml`) this triggers: it builds every target's binaries, generates a CycloneDX SBOM, attests every binary/SBOM/checksums-manifest, and creates the GitHub Release itself (body = that release's `CHANGELOG.md` section less the entries marked for the other binary, via `tools/changelog-section.py`, which fails the job if no heading names that binary and version) — no separate hand-creation step. **Merge no `.github/workflows/` change while a release run is in flight, and none between pushing the two tags and both runs finishing.** `GITHUB_TOKEN` may not publish a release whose tagged commit's workflow files differ from `main`'s (the REST "Update a release" rule: that needs a token authorised to modify workflows, which it never is), and the failure is a bare `HTTP 403: Resource not accessible by integration` from the `host` job, after every build has succeeded. **If a release's `host` job fails that way, follow [`agents/releasing.md`](agents/releasing.md).** It's published as a normal release, not a pre-release, whatever its `0.x` version: SemVer's `0.` already says the interface may change, and a flag applied to every release distinguishes nothing. `--prerelease` is reserved for an `-rc.N`-suffixed tag, which dist detects on its own. There's one shared `CHANGELOG.md`, whose release headings name every version in that release (`## [ratect-compat 0.22.0 · ratect 0.2.0]`) and whose entries carry a guideline 7 marker only when they don't apply to both — see [decisions/0001](decisions/0001-two-binaries.md#consequences) for why it isn't split per binary. Starting the next version's development is a separate, later commit that bumps every crate back to a `X.Y.Z-dev`. Neither bump is ever folded into a feature commit, so a release bump isn't muddied with feature work.

    **Cutting a release also checks `tools/`' minimum Python**, the oldest version still supported upstream, so that `tools/` runs on a Python that still receives security fixes, and every contributor on a supported Python can run every script without installing a newer one: its scripts use only the standard library, so a supported interpreter is all they need to stay supported (Python's end-of-life dates are on [its devguide](https://devguide.python.org/versions/)). Once that version has reached end of life, raise the minimum in its own commit: every `tools/*.py` script's `requires-python` header and version check, `MINIMUM` in `tools/test_python_minimum.py`, the `python-version` minimum in `.github/workflows/ci.yml` and `release.yml`, and the `tools/` section of `CONTRIBUTING.md` (not its pre-commit paragraph, whose 3.11 is `claims`' own minimum). That test fails until all of those agree with `MINIMUM`. It lives here, not in a test, because a date-based failure would fail a required check on every pull request from that day, and on every re-run of an older commit.
9.  **ROADMAP.md / RELEASES.md Maintenance**: the two files follow different edit rules, which is why they *are* two files. `ROADMAP.md` is forward-looking and freely rewritten as scope changes or ships — not just merging or deleting a bullet, but collapsing a whole section once it's actually done: a section here describing something that's *shipped* is a bug, not documentation — link to where that's actually tracked (`docs/`, `decisions/`, a code doc comment) instead of restating it, as [Batect Parity](ROADMAP.md#batect-parity) does. `ROADMAP.md` keeps each retired section's heading as a one-line stub, gathered under its own Retired headings section at the end of the file, so links written before that section shipped or moved — including ones in already-released `CHANGELOG.md`/`RELEASES.md` entries, which are append-only — still resolve.

    `RELEASES.md` itself is append-only history — never delete an entry, since a clone of this repo should still show what every release was without GitHub being reachable — but since [decisions/0008](decisions/0008-tracking-release-scope-with-github-issues.md) a new entry is a short, one-paragraph retrospective pointer (the release's theme, and a link to its closed GitHub Milestone, which lists every issue that shipped), written once after the release ships. It is no longer a live document edited across the release (scope written before building, then struck through and summarised after) — that live tracking is now the Milestone's own open/closed issue state. Entries from before this change keep their old `~~strikethrough~~`-plus-done-summary form, untouched; don't rewrite them to match the new convention, and don't add scope to them going forward. The append-only guarantee protects a version once it *ships* (tagged, bumped off `-dev`) — not while it's still being written, so an in-progress `-dev` entry already under the old convention is rewritten once, wholesale, into the new short form when that release ships (see `decisions/0008`'s Status).
10. **User Docs Maintenance**: When a change affects user-visible behavior (CLI flags, config schema, runtime behavior, Batect parity), update the relevant file(s) under `docs/` in the same change — don't let them drift from the code. If you find the code doesn't match what's documented, fix whichever one is wrong rather than leaving the mismatch.
11. **Logging vs. Output**: [decisions/0017](decisions/0017-output-streams-and-styles.md) is the rule; this is its summary. Use `tracing::{info,warn,error,debug}` for diagnostics only — Docker API breadcrumbs, what resolved to what, a best-effort retry that then succeeded — these go to stderr and respect `RUST_LOG`. Anything a user with `RUST_LOG` unset would be worse off without is *output*, printed on its stream and never routed through `tracing`: the task's own output and a verb's listing on stdout; progress (via the `ui` event sink, on the progress console), notices (the interrupt notice, the `--no-cleanup*` reminder), warnings, and errors — a cleanup that left something behind is one of those, not a notice — on stderr. `main.rs`'s single top-level fatal error is the long-standing instance of that rule — printed directly on the stderr `Console` (`Console::stderr(color_mode).error(..)`, which also renders the bold-red marker), *not* through `tracing::error!`, so it stays visible under `RUST_LOG=off` and `-o quiet`; don't revert it, and don't add the next notice as a `tracing::warn!`. From the engine or `docker.rs`, a notice, warning or error is a `TaskEvent::Notice`/`Warning`/`Error` posted to the event sink, which every logger prints on stderr whatever the style; `exit_code::already_reported` is the list of failures — a run's, and a verb's it printed itself — `main` prints no second `Error:` for. An event is never both printed and logged above `debug`.
12. **Commit Messages**: Use the Conventional Commits format (`type: summary`, e.g. `feat:`, `fix:`, `chore:`), which gives commits a structure most developers already know, without defining our own. Keep the summary concise; add a body only when it clarifies non-obvious motivation, and focus the body on *why* the change was made rather than restating the diff. Every commit is signed off (`git commit -s`), for provenance without a CLA — the [DCO](https://developercertificate.org) attestation CONTRIBUTING.md describes and CI enforces on pull requests.

    **`main` requires a pull request**, so no code reaches it without its checks passing, rather than resting on someone remembering to run them — a repository ruleset (`main branch protection`) blocks deletion, force-pushes, and every direct push, with no bypass for anyone including repo admins, and requires most of the CI suite (including the DCO sign-off check and Claims Marks; not Claims, Worked Examples, Windows Check or Coverage Report) to pass before merge, for every change, not just Renovate's — work on a branch, open a PR, let CI run, then merge (no minimum reviewer count is required, so a solo change can merge as soon as its own checks pass).

    **Squash merging is disabled**, both in the ruleset and at the repo level — it flattens a branch's own commit history into one, discarding whatever story separate commits told (see guideline 13's own reasoning for keeping genuinely separable behaviors as separate commits in the first place). Use a merge commit or rebase merge instead; squashing individual commits *on a branch* before opening a PR, to tell a cleaner story, is still fine and encouraged — the distinction is who does the squashing and when, not whether a tidy history matters.
13. **Commit Packaging**: a release that's one theme (like most 0.x releases so far) lands as a single `feat:` commit. A release bundling several genuinely separable behaviors (e.g. 0.6.0's networking + proxy work) should instead split into one `feat:` commit per behavior, each with its own tests and doc updates — easier to review and to `git bisect`/`git revert` than one large commit. The version bump and any docs-only release summary stay separate commits either way (see 8).

    **Atomic within a PR.** A PR is usually one change, so a commit inside it
    that *corrects* another commit inside it is not history — it is a draft
    left in the record. Fold it. The test: does understanding one change
    require reading a later commit that changes the story? A `feat:` describing
    a contract three later commits revise fails it; so does a doc commit
    asserting an invariant the next two correct. Across PRs and over time,
    corrections to earlier work are expected and stay separate — that is
    ordinary history, not a draft. What stays separate *within* a PR is
    genuinely discrete work: ratect#98 carried three unrelated pre-existing
    bugs found on the way, each its own commit, each independently revertable.
    A commit's `CHANGELOG.md` entry travels with it and has to stand alone — a
    bullet saying "same reason" breaks the moment the bullet it referred to
    lands in a different commit.

    **Every commit must build and pass its tests**, which is what `bisect`
    actually needs and what "easier to bisect" above silently assumes. Check
    it rather than assume it — a loop of
    `git checkout <sha> && cargo check --workspace --all-targets` over
    `git rev-list main..HEAD` is a minute's work.

    **Restructuring is verifiable, so verify it**, which shows the
    rewritten branch as a whole lost, altered or added nothing. Branch the
    old head first; the rewritten branch's final tree should then equal the pre-rewrite one
    (`git diff <backup> HEAD` empty), or differ only by changes you can
    enumerate and justify. `git rebase -i` drives fine non-interactively with
    a scripted `GIT_SEQUENCE_EDITOR` — a two-line script that `cat`s a
    prepared todo into `$1` — so reordering and folding need no terminal, and
    "interactive rebase isn't available" is not a reason to leave a history
    unsplit.

    **A scripted `reword` replaces the whole message, sign-off included.**
    `git commit -s` wrote that trailer; a prepared message file won't have it
    unless you put it there, and the result compiles, tests clean and fails
    the DCO check instead. Check trailers after any rewrite — `git log
    --format='%h %(trailers:only)' origin/main..HEAD` — rather than finding
    out from a required status.
14. **Architecture Decision Records** ([`decisions/`](decisions/)): a decision's why is kept where it can be linked to instead of re-explained, and the home for it is decided by whether it's **cross-cutting or version-scoped**. A decision referenced from more than one place — the two-binary split, the labels namespace, the native config format — becomes an ADR — a new `decisions/NNNN-slug.md`<!-- example --> file (`NNNN` the next number in sequence) with `Status`, `Context`, `Decision`, `Alternatives considered`, and `Consequences` sections; `RELEASES.md`'s own entry for that release then just links to it, same as it links to the release's Milestone. A decision that belongs to one release stays **inline** in that release's own GitHub issue (its "Implementation Decisions" section — see [decisions/0008](decisions/0008-tracking-release-scope-with-github-issues.md)) — don't extract it. Practical trigger: a decision earns an ADR the moment it's about to be referenced from a *second* place; most never cross that line. ADRs are append-only like the versioned lists once the release implementing them ships — supersede and link forward, never delete; before that, a refinement found while implementing one is folded into the record, because implementing a decision is what uncovers its flaws, its status line saying what changed and naming the rework issue, which goes in the same Milestone. See [`decisions/README.md`](decisions/README.md) for the full convention.
15. **Review before push**, so that no unreviewed change ships. Run `/ready`
    before each push, and before reporting work as done or opening its PR:
    it reviews the whole change as committed, the branch since its
    merge-base with `origin/main`, with both the bug review and the two-axis
    review, and briefs both reviewers with
    [`agents/review-brief.md`](agents/review-brief.md), the checks they
    apply and how they class a finding. Commit as you go; a review's fixes
    are commits too, folded once it is settled (the `ready` skill says how).
16. **Fix the class, not the instance — and say what you swept.** A review
    finding is a *sample*. Before fixing it, ask what else in the codebase has
    that shape and go and look; then report the sweep, including when it comes
    back clean — a negative result is information, and it saves the next
    reviewer re-deriving it. A review that only surfaces siblings of something
    already fixed is **failure demand**: work created by not having finished the
    job the first time.

    For prose specifically, the `claims` plugin's `restatement` check runs
    automatically before each commit (or on demand via `check-claims`)
    rather than relying on sweeping from memory: it lists what some other
    file still says verbatim after you corrected it here — staged or not. It
    is one pass, not the sweep: it matches the words you deleted, so it finds
    quotation and misses paraphrase, and a summary paraphrases what it
    summarises. A clean run buys you the verbatim case and nothing more.

    Two things to hold on to. A range changes what is *diffed*, never what is
    *searched*, which is always the current checkout — so pointing it at
    `main..HEAD` answers "did that correction leave anything still asserted
    today". And **read the phrase it prints, not the line number**: it can
    report the right file and line while matching a different, perfectly
    true phrase on it. A hit at the correct location for the wrong reason
    looks exactly like a catch.

    - **Prefer the structural fix when the local one leaves the invariant
      unstated.** When one area keeps producing findings, suspect the design:
      check each against the design record, since one that shows the record
      wrong is a design flaw, one the record is silent on a design gap, and
      one that only argues with a decision a dispute.
    - **A repeated process error is a defect in the process, not in the
      attempt.** Resolving to be more careful is not a fix: change the method,
      then write it down here. Standing method — **stage explicit paths, never
      `-A`, whenever more than one commit is planned, and rebuild a mis-split
      pair with `reset --soft` rather than `--amend` or an interactive rebase.**
      Explicit paths keep two planned commits from being swept into one, and
      `reset --soft` keeps the recovery from squashing the pair it is
      splitting. Where a slip is mechanical, the method is a check rather
      than a rule: `.claude/settings.json` makes an amend, force-push,
      rebase or hard reset ask first and denies `--no-verify`, and
      `.claude/hooks/unfiltered-check-output.py` refuses a check piped
      straight into a filter. Both read the command as typed, so they catch
      a slip, not a workaround.
    - **Not every finding is a class, and saying so is part of the job**, so
      nobody sweeps for it again.

## Agent skills

Contributor/agent-process reference docs (not user-facing, so not under
`docs/`) live in [`agents/`](agents/).

### Issue tracker

GitHub Issues (via `gh`), on or1can/ratect. See `agents/issue-tracker.md`.

### Triage labels

Default canonical label strings, unchanged. See `agents/triage-labels.md`.

### Settling design

Design and implementation review is three tools around one **design record**
per issue — why three, and what each must not do, is
[decisions/0028](decisions/0028-design-and-implementation-review.md):

1. **`settle-design`**, at the end of triage, before the issue moves to
   `ready-for-agent` or `ready-for-human`: makes the design clear,
   actionable and achievable, and writes the record.
2. **`check-design`**, before implementation starts: does the record still
   hold, given what is known now? It does not critique the design.
3. **`ready`**, before push (guideline 15): does the change meet the
   record, its spec and this repo's standards, and does it have bugs?

`settle-design` and `ready` brief their reviewers with
[`agents/review-brief.md`](agents/review-brief.md). The `mattpocock-skills`
plugin's `triage`, `implement` and `implement-spec` skills can't call any
of them, so `.claude/hooks/design-review-reminder.py` adds a reminder when
a prompt starts one of them: `triage` to run `settle-design`, and
`implement` or `implement-spec` to run `check-design`.

### Measuring a skill change

Before changing `settle-design`, `check-design` or `ready`, measuring such a
change, or adding an eval case for one, read `agents/skill-evals.md`, so a
change to one is made knowing whether and how to measure it, and a case is
added the way the tool reads it.

### Writing skills and agent docs

Before writing or changing a skill under `.claude/skills/`, a doc under
`agents/`, or this file, load `mattpocock-skills:writing-for-agents`: its
own trigger fires only sometimes, and this makes loading it the default.

State what each rule in those files is for, outside this file's Working
principles and the eval inputs under `.claude/skills/*/evals/`, so that
`settle-design` and its reviewers can test the rule by its purpose rather
than its wording. Put the rule first, and its purpose after it, in the same
sentence or the next, since a run that meets a case the wording didn't
foresee has no cue to look for a purpose kept elsewhere. Take the purpose
from the rule's source (an issue, an ADR or a commit) or from the
maintainer, never from yourself, since an inferred purpose can justify the
constraint it is meant to test.

Name that source, or the maintainer, in the body of the commit that adds the
purpose or changes what it says. Leave out of the text a reference that only
says where a rule or its purpose came from, so a run reads each rule and
what it is for, without references it has no use for, and someone
challenging the rule finds its source through git. Keep one that a reader
applying the rule would follow, such as a link to the ADR that says how
something works.

Where an example helps, give one of what to do. Add no story of a past
session and no measured evidence behind a rule: those go in the comment of
the code that enforces it, or else in the body of the commit that adds or
changes it, so a run applies the rule rather than a past story it could
match instead, and why the rule exists can still be found.

### Domain docs

Single-context: `CONTEXT.md` at the repo root; ADRs in `decisions/` (this
repo's own established location, not `docs/adr/`). See `agents/domain.md`.

### Claims checks

Before marking a `claims` finding checked, or when the claims hook blocks a
commit, read `agents/claims.md`: where each check runs, how `claims.toml`
configures it, and how a mark is written.

### Releasing

When a release's `host` job fails with `HTTP 403` and leaves a draft, read
`agents/releasing.md` for the recovery steps.

### Probing daemon classes

Before saying a daemon class (rootful Linux, rootless, userns-remap) can't
be probed or tested on this machine, read `agents/probing.md`: each one
runs on a Mac.

### User docs

The `docs/` directory is the user-facing documentation tree, as distinct
from `ROADMAP.md`, `RELEASES.md`, `decisions/` and this file, which are
for contributors, and from `CHANGELOG.md`, which holds the user-facing
release notes. How to write a page there — the two config references'
deferral rule, the three kinds of example, the captured-output rules,
the ownership guidelines — is `agents/docs.md`.
