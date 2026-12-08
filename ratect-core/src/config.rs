// Copyright 2026 Orican Ltd.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Data models for the configuration — **two text
//! formats, one model**. Every entry point comes in a pair: `load_project`/
//! `load_from_file` (Batect-compatible, YAML via `noyalib`) and their `_native`
//! siblings (`ratect`'s `ratect.toml`, TOML via `toml`, with `.yml`/`.yaml`
//! includes still parsed as YAML *by extension*). A binary picks a format by
//! *which function it calls*, so the private `ConfigFormat` policy enum never
//! leaks into the public API; `ConfigFormat::parse` is the single dispatch point,
//! and both parsers feed the same `ConfigFile`, so nothing downstream knows which
//! format a file came from. Several things ride on that policy — the native-only
//! `extends` pass, the nested-git-include gate and its error redaction, expressions
//! in `image`, the `ratect-bundle.toml`-before-`batect-bundle.yml` probe for a
//! pathless git include, and the object-only *documented* schema (the parser
//! itself stays string-tolerant, which is what lets one set of hand-written
//! `Deserialize` impls serve both formats). **`extends`** (native only; a
//! container declared in a YAML file using it is *rejected*, not ignored — see
//! `reject_native_fields`) is a load-time pass over
//! unevaluated containers — mechanically `child.or(parent)` over the
//! already-`Option` fields, so a set field replaces and an unset one inherits,
//! single-parent, transitive, cycle-checked. `inherit_container_fields`
//! destructures the parent exhaustively on purpose: a new `Container` field that
//! forgets to inherit is a compile error, not a silent gap. It records which
//! container supplied each path-bearing field (`Suppliers`), and that is
//! load-bearing — evaluation resolves an inherited relative path against the
//! *supplier's* own file, rather than re-anchoring it to the child's.
//! See [decisions/0003](https://github.com/or1can/ratect/blob/main/decisions/0003-ratect-native-config-format.md).
//! Two Batect behaviours worth knowing, both found by running real-world bundles
//! and both applying to *either* format's YAML: a top-level key starting with `.`
//! is an **extension** (it exists only to hold a YAML anchor and is skipped
//! before the schema sees it — `parse_yaml_config_file` reads the file straight
//! into `ConfigFile` through a key filter, so every error the deserializer
//! raises keeps its line, column and path, and the parser has resolved
//! anchors before any key is skipped), and a **leading `~`** in a host path
//! expands to the home directory (component-wise, matching Batect's
//! `PathResolver.resolveHomeDir`, so `~user/…` stays literal).
//! `task_names_for_completion` is a deliberate *non*-load for shell
//! completion: names only, follows local and already-cached-git includes,
//! never clones or errors.
//! `Config::load_from_file` parses the root file and resolves
//! `include` (local files and Git bundles — see
//! [Includes](https://github.com/or1can/ratect/blob/main/docs/includes.md)), merging every loaded
//! file's `containers`/`tasks`/`config_variables` into one `Config`, returned inside a
//! `LoadedConfig` alongside a `container_base_paths` map (each container name → its
//! own origin file's directory). `load_from_file` itself refuses a
//! `ratect`-native field in a YAML file, while that file is parsed
//! (`reject_native_fields`). `load_project` wraps the load — existence
//! check, `load_from_file`, the format's remaining field rejections, `check_values`,
//! `extends`, and the rules that need inheritance applied — into the one call a
//! binary actually wants, returning a `LoadedProject`; it exists so `ratect` and
//! `ratect-compat` can't get the ordering or the missing-file error wording out
//! of step with each other. **Loading evaluates no expression**
//! ([decisions/0014](https://github.com/or1can/ratect/blob/main/decisions/0014-config-checked-at-load-evaluated-per-task.md)):
//! it judges what the file says, and a field that may hold an expression only
//! when it holds a literal. `LoadedProject::evaluate` is where a `$VAR` or
//! `<var` is evaluated — stopping at the first failure, or with
//! `evaluate_whole_project` collecting every one, for `config validate` and
//! `doctor` — for the containers and tasks a caller names, with the
//! caller's `--config-var`/`--config-vars-file` overrides — per-container,
//! against each container's own origin directory rather than a single shared
//! one, so an included file's relative paths resolve against *its own* directory
//! while `batect.project_directory` still always resolves to the root's. Merging
//! `--config-vars-file` with individually-supplied variables stays the caller's
//! job — only the caller knows what its own flags are called.
//! `run_as_current_user.home_directory` is used as written, as Batect reads it
//! (#462), and never resolved against a base path: it's a container-side path,
//! validated to start with `/` instead. `PortRange`/`PortMapping`,
//! `DeviceMapping` (`devices`), and `VolumeMount` (`volumes` — `Local`/`Cache`
//! variants, 0.18.0, plus `Tmpfs`, 0.21.0) all have hand-written `Deserialize`
//! impls so an entry can be either Batect's string form (`"local:container[/protocol]"` /
//! `"local:container[:options]"` — `VolumeMount`'s string form is always
//! `Local`; there's no compact string form for `Cache`/`Tmpfs`) or the expanded
//! object form. A `VolumeMount::Local`'s host path is resolved when evaluated
//! (against its declaring file's directory, same as `build_directory`) — and,
//! except for the string form in a Batect-format file, which Batect reads as a
//! plain string (#379), evaluated as an expression first; a `Cache`'s `name`/
//! `container` are plain strings, not `Expression`s, matching Batect — nothing
//! to resolve here at all, since `--cache-type` and the project's own cache
//! key (needed to actually resolve one) aren't known until `engine.rs`/
//! `cache.rs`. A `Tmpfs`'s `container`/`options` are likewise plain strings —
//! nothing to resolve here either, matching Batect's own `TmpfsMount` typing.
//! `Capability`
//! (`capabilities_to_add`/`capabilities_to_drop`) and `ImagePullPolicy` are fixed
//! enums validated at parse time — `Capability`'s list is a deliberate *superset* of
//! Batect's own (unmaintained) one, not a strict port, see its doc comment.
//! `Task.run` is `Option<TaskRun>` (0.14.0, see docs/task-lifecycle.md) — still
//! requires at least one of `run`/`prerequisites`. `dependencies` (task-level
//! sidecars, distinct from `Container.dependencies`) requires `run` and is
//! rejected without it; `customise` requires `run` too but is merely inert
//! without it, matching Batect. `container_names_in_task` lives here (moved from
//! `engine.rs`) since both the `no_proxy` exemption list and `customise`'s
//! graph-membership check need the same transitive-dependency walk.
//! `format_task_list` is the single source of `--list-tasks` formatting.
//! `Container.command` (a container's own default `CMD` override, symmetric with
//! `Container.entrypoint`) was missed when 0.13.0's container runtime options
//! landed — `run.command` covered the task's own container, but a dependency had
//! no way to set a command of its own at all, silently defaulting to the image's
//! own `CMD` regardless. Closed once noticed, threading through
//! `ContainerRuntime::start_background_container` (a new `command` parameter,
//! reusing `docker.rs`'s existing `build_cmd`/`tokenize_command_line`) the same
//! way `run_container`'s already did. `forbid_telemetry`
//! (`Config`/`ConfigFile`) and `config_variables.<name>.description`
//! (`ConfigVariable`) are recognized but inert (0.19.0), the same "no
//! effect" treatment already given `--upgrade`/`--no-update-notification`/
//! `--no-wrapper-cache-cleanup` (0.17.0, `main.rs`) — parsed and, for
//! `forbid_telemetry`, carried onto the merged `Config` from the root file
//! (an included file setting it to `true` is refused, as Batect refuses it;
//! `false` is allowed), but never read anywhere else.

use anyhow::{Context, Result};
use indexmap::IndexMap;
use path_clean::PathClean;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use crate::include_trust::{
    self, Boundary, Bundle, BundleId, EffectiveGrants, Grants, HostPathField,
};
use crate::ui::{printable, LoadOutput, Text};
use crate::user::AdditionalUser;

/// Batect's one built-in config variable, resolvable via
/// `<{batect.project_directory}` without being declared in `config_variables` — always
/// the absolute path of the directory containing the root config file, even
/// in an included one. Braced
/// only, as in Batect: an unbraced name ends at its first `.`, so
/// `<batect.project_directory` reads a variable named `batect` (#384). See
/// [`config_variable_values`].
const PROJECT_DIRECTORY_VAR: &str = "batect.project_directory";

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub project_name: String,
    pub containers: IndexMap<String, Container>,
    pub tasks: IndexMap<String, Task>,
    pub config_variables: Option<IndexMap<String, ConfigVariable>>,
    /// Recognized but inert — Ratect collects no telemetry, so there's
    /// nothing to forbid. Accepted purely so a real Batect config using it
    /// doesn't fail to load under [`Config`]'s `deny_unknown_fields`, the
    /// same "no effect" treatment already given `--upgrade`/
    /// `--no-update-notification`/`--no-wrapper-cache-cleanup`.
    pub forbid_telemetry: Option<bool>,
    /// The project's service groups, merged across its TOML files — see
    /// [`ServiceGroup`]. Always empty in a Batect-compatible project, and
    /// then not serialized, so a `Config` with none serializes as it did
    /// before groups existed.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub services: IndexMap<String, ServiceGroup>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
// `Default` is what lets `expand_external_health_checks` build its generated
// companion from the handful of fields that actually matter to it, rather
// than spelling out every field of a struct this wide. Sound because every
// field is an `Option`: the default is "nothing set", which is exactly what
// an omitted field already means everywhere else here.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Container {
    /// Inherit every field from another container by name, then override only
    /// the fields set here — `ratect`'s native replacement for YAML anchors.
    ///
    /// Shallow and per-field: a field set here replaces the inherited one
    /// outright (nested maps are not merged into), and a field left unset is
    /// taken from the named container. Single-parent, and may chain (`a`
    /// extends `b` extends `c`). An inherited relative path stays anchored to
    /// the *parent's* own file.
    /// `ratect`-native only — a YAML-declared container may not use it,
    /// whichever project includes it (ratect#214; see
    /// `reject_native_fields`) — and skipped from the
    /// committed schema, which is `batect.yml`'s. See
    /// [decisions/0003](../../decisions/0003-ratect-native-config-format.md).
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub extends: Option<String>,
    /// The image to run, in Docker's own `name:tag` form. Exactly one of
    /// `image` or `build_directory` is required. No expression support here:
    /// Batect resolves none, so one is rejected when the file loads rather
    /// than resolved.
    ///
    /// The paragraph above is the *compat* schema's `description` (only a doc
    /// comment's first paragraph becomes one, per `schema.rs`'s summarizer), which is
    /// why the rejection is stated there rather than here. `ratect.toml` does
    /// resolve expressions in this field, and `make_native` overrides the
    /// text to say so; the rejection itself is
    /// `reject_image_expressions_in_compat`.
    #[serde(default, deserialize_with = "deserialize_image")]
    pub image: Option<String>,
    /// Controls whether an `image` container's image is pulled fresh or
    /// only when missing locally — Docker's own pull semantics
    /// ([`TaskEngine::resolve_pulled_image`](crate::engine::TaskEngine)).
    /// On a `build_directory` container, this instead controls whether the
    /// build's own base image is force-pulled before building (`docker
    /// build --pull`) — `Always` forces it, `IfNotPresent` leaves Docker's
    /// own local-cache-if-present build behavior alone — matching Batect's
    /// second, distinct use of this same field
    /// ([`TaskEngine::resolve_image`](crate::engine::TaskEngine)). `None`
    /// defaults to [`ImagePullPolicy::IfNotPresent`], matching Batect's own
    /// default, for either use.
    pub image_pull_policy: Option<ImagePullPolicy>,
    /// The directory containing the `Dockerfile` to build an image from,
    /// resolved relative to the directory of the file declaring it.
    /// Supports expressions. Exactly one of `image` or `build_directory` is
    /// required.
    #[serde(default, deserialize_with = "deserialize_optional_expression")]
    pub build_directory: Option<String>,
    /// How a message names `build_directory` when it lies inside the
    /// checkout of the Git-included bundle that supplied it — that bundle's
    /// `Boundary::describe_in_checkout`, quotes included — rather than by the
    /// `~/.ratect/incl` clone-cache path it resolved to, which nobody wrote
    /// (#639). Set by evaluation, which is where the bundle is known; `None`
    /// for any other `build_directory`, which is named as it is.
    ///
    /// Never written in a config file and never read from one
    /// (`serde(skip)`), like `reports_readiness_for`: it exists because the
    /// build check that names the directory runs where only the evaluated
    /// container is at hand.
    #[serde(skip)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub build_directory_in_bundle: Option<String>,
    /// Build arguments (Docker's own `--build-arg`) for a
    /// `build_directory` build, matched to the Dockerfile's own `ARG`
    /// instructions. Values support expressions. Ignored for an `image`
    /// container.
    #[serde(default, deserialize_with = "deserialize_expression_map")]
    pub build_args: Option<HashMap<String, String>>,
    /// The Dockerfile to build, as a path relative to `build_directory`'s
    /// own root — Batect's `dockerfile` field. Defaults to `"Dockerfile"`
    /// at `build_directory`'s root when omitted, matching Batect and
    /// Docker's own default. A plain string, not an
    /// [expression](#expressions) — matching Batect's own `String` (not
    /// `Expression`) typing for this field, unlike `build_directory`
    /// itself. Only meaningful alongside `build_directory`; like
    /// `build_args`, silently ignored for an `image` container (see
    /// `TaskEngine::resolve_image`).
    pub dockerfile: Option<String>,
    /// The build stage to stop at, for a multi-stage `FROM ... AS <name>`
    /// Dockerfile — Docker's own `--target` build option, and Batect's
    /// `build_target` field. A plain string, not an
    /// [expression](#expressions) — same reasoning as `dockerfile`. Only
    /// meaningful alongside `build_directory`; silently ignored for an
    /// `image` container, same as `dockerfile`/`build_args`.
    pub build_target: Option<String>,
    /// Exposes secrets to a `build_directory` build via BuildKit's
    /// secret-mount mechanism (a Dockerfile's `RUN
    /// --mount=type=secret,id=<key>`), without persisting them into the
    /// built image's layers — keyed by the `id` such a `RUN` instruction
    /// references. A [`BuildSecret::Path`]'s value supports
    /// [expressions](#expressions) and is resolved the same way as
    /// `build_directory`; a [`BuildSecret::Environment`]'s value is a
    /// literal host environment variable *name*, not itself an expression
    /// — matching Batect's own typing for both. Only meaningful alongside
    /// `build_directory`, same as `dockerfile`/`build_target`/`build_args`.
    pub build_secrets: Option<HashMap<String, BuildSecret>>,
    /// Makes SSH keys available to a `build_directory` build, for a
    /// Dockerfile's `RUN --mount=type=ssh` instructions. Each entry is one
    /// agent, named by an `id` a `RUN` instruction can select
    /// (`--mount=type=ssh,id=<id>`), and ids must be unique across the list
    /// (checked when the file loads). An entry with no
    /// `paths` forwards the host's own running ssh-agent via
    /// `SSH_AUTH_SOCK`; an entry with `paths` serves those private key
    /// files instead, which is what works in CI where no agent is running.
    /// See [`SshAgent`], and [Image building](https://github.com/or1can/ratect/blob/main/docs/ratect-compat-config-reference.md#image-building).
    pub build_ssh: Option<Vec<SshAgent>>,
    /// Host bind mounts (`local`) and/or named cache volumes (`cache`) — see
    /// [`VolumeMount`]. A `local` mount's host path is resolved when
    /// [evaluated](LoadedProject::evaluate); a `cache` mount's Docker volume
    /// name/host directory is resolved later, once `--cache-type` and the
    /// project's own cache key are known — see [`crate::cache`].
    pub volumes: Option<Vec<VolumeMount>>,
    /// Other containers that must be started and ready before this one
    /// starts — see also a task's own `dependencies`, which apply to one
    /// task only.
    pub dependencies: Option<Vec<String>>,
    /// Environment variables to set inside the container. Values support
    /// expressions, and a number or boolean is accepted: in a YAML file as
    /// its text as written, as in Batect (`12.6000` stays `12.6000`), and in
    /// a TOML file as its string form.
    #[serde(default, deserialize_with = "deserialize_scalar_string_map")]
    pub environment: Option<HashMap<String, String>>,
    /// Runs the container as the host's own user rather than the image's
    /// default, so files it writes to a mounted volume aren't root-owned.
    // Batect-format files only: a TOML file uses `identity` instead, and
    // `ConfigFormat::reject_run_as_current_user_in_toml` refuses this there.
    #[serde(default, deserialize_with = "deserialize_run_as_current_user")]
    pub run_as_current_user: Option<RunAsCurrentUser>,
    /// Extra network aliases this container is reachable by, beyond its own
    /// name. Plain strings, no [expression](#expressions) support — matching
    /// Batect, which types this as `Set<String>`, not `Set<Expression>`.
    pub additional_hostnames: Option<Vec<String>>,
    /// Extra `/etc/hosts` entries (hostname -> IP), Docker's own
    /// `--add-host` mechanism. Plain strings, no expression support — same
    /// reasoning as `additional_hostnames`.
    pub additional_hosts: Option<HashMap<String, String>>,
    /// Publishes container ports to the host. Accepts both of Batect's
    /// forms — a `"local:container[/protocol]"` string (with port ranges,
    /// `"from-to:from-to[/protocol]"`) and the expanded object form
    /// (`{local, container, protocol}`) — see [`PortMapping`]. Validated
    /// (matching ranges, positive ports) at config-parse time, as `volumes`
    /// is.
    pub ports: Option<Vec<PortMapping>>,
    /// Overrides the health check configuration baked into the image — see
    /// [`HealthCheckConfig`]. Applied at container creation; a dependency
    /// container with a health check (from here or from its image) must
    /// report healthy before its dependents start.
    pub health_check: Option<HealthCheckConfig>,
    /// Commands run inside the container (via `docker exec`) after it
    /// becomes healthy; a dependency's must succeed before its dependents
    /// start — see [`SetupCommand`]. Plain strings, no [expression](#expressions)
    /// support — matching Batect, which doesn't type these as expressions
    /// either.
    pub setup_commands: Option<Vec<SetupCommand>>,
    /// Runs this dependency to completion instead of leaving it detached —
    /// Kubernetes-style init-container behavior, expressed as a plain node in
    /// the existing dependency graph rather than a separate concept. A
    /// dependency with this set to `true` is started, run to completion (not
    /// detached), and considered ready once it exits with status 0; a non-zero
    /// exit fails the task run the same way a health-check or `setup_commands`
    /// failure does today. Mutually exclusive with
    /// `health_check`/`setup_commands` — neither concept applies once a
    /// dependency runs to completion. `ratect`-native only, like `extends` — a
    /// YAML-declared container may not use it, whichever project includes it
    /// (ratect#214; see `reject_native_fields`) — and,
    /// unlike `extends`, meaningless on a task's own `run` block, which has no
    /// `dependencies` of its own to place this on in the first place. Inert,
    /// not rejected, on a container a task names as its `run.container` —
    /// the rule decisions/0012 gives `health_check`: a task's own container
    /// always runs to completion anyway, and the same container may be
    /// another task's dependency, where the flag applies.
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub run_to_completion: Option<bool>,
    /// Checks this container's readiness from *outside* it, for an image with
    /// no shell or check tooling of its own — see [`ExternalHealthCheck`],
    /// which is also where the mechanism (a generated `run_to_completion`
    /// companion, not a new readiness path) is described. Mutually exclusive
    /// with `health_check` (two answers to one question), `run_to_completion`
    /// (which has already exited by the time anything could connect to it) and
    /// `setup_commands` (which would run before the check had passed, since
    /// the companion is a sibling of this container rather than a gate on it).
    /// The check alone decides readiness: an image's own `HEALTHCHECK`, which
    /// Docker still runs, isn't waited on (ratect#269).
    /// `ratect`-native only, like `run_to_completion` — a YAML-declared
    /// container may not use it, whichever project includes it (ratect#214;
    /// see `reject_native_fields`).
    ///
    /// Inert on a task's own `run.container`, exactly as `health_check` is:
    /// nothing waits on a task's own container becoming ready, since
    /// running it *is* the task. Not rejected, so the same container being
    /// one task's main container and another task's checked dependency is
    /// an ordinary thing to write.
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub external_health_check: Option<ExternalHealthCheck>,
    /// This container's readiness is reported as the named container's,
    /// not its own — set only on the companion
    /// `expand_external_health_checks` generates, naming the container that
    /// companion checks.
    ///
    /// Never written in a config file and never read from one
    /// (`serde(skip)`): a user declaring it would be claiming another
    /// container's readiness. It exists because the *engine* has to know —
    /// the whole point of ratect#202 is that an external health check is
    /// reported as a health check on the container it checks, so the
    /// companion's own lifecycle is an implementation detail no output
    /// style should narrate. Deliberately phrased as "reported as", not "is
    /// generated": it says what the engine must do, so nothing downstream
    /// has to reason about where the container came from.
    #[serde(skip)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub reports_readiness_for: Option<String>,
    /// Overrides the image's own `WORKDIR`. A plain string, not an
    /// [expression](#expressions) — matching Batect's own `String` (not
    /// `Expression`) typing for this field. Overridden by the task-level
    /// `run.working_directory`, when set — see [`TaskRun::working_directory`].
    pub working_directory: Option<String>,
    /// The command to run inside the container, in place of the image's own
    /// default `CMD`. Tokenized into literal argv the same way `entrypoint`
    /// is (`docker.rs`'s `tokenize_command_line`) — not an
    /// [expression](#expressions), and not run via a shell, matching
    /// Batect's own `Command`-typed `command` field. One that can't be
    /// tokenized fails the load, as in Batect, even on a container no task
    /// uses. Applies as-is
    /// to a dependency/sidecar container; for a task's own container,
    /// overridden by the task-level `run.command`, when set — see
    /// [`TaskRun::command`]. Symmetric with `entrypoint` below, and added
    /// alongside it in spirit — this field was missed when `entrypoint` and
    /// the rest of 0.13.0's container runtime options landed, since
    /// `run.command` already covered the task's own container and the gap
    /// (no way to set a dependency's own command at all) wasn't noticed
    /// until later.
    pub command: Option<String>,
    /// Overrides the image's own `ENTRYPOINT`. Tokenized into literal argv
    /// the same way `command` is (`docker.rs`'s `tokenize_command_line`) —
    /// not an [expression](#expressions), and not run via a shell, matching
    /// Batect's own `Command`-typed `entrypoint` field, and checked when the
    /// file loads the same way. Overridden
    /// by the task-level `run.entrypoint`, when set — see
    /// [`TaskRun::entrypoint`].
    pub entrypoint: Option<String>,
    /// Docker labels (`key: value`) applied to the container. Container
    /// level only — no task-level `run` override, matching Batect (its
    /// `TaskRunConfiguration` has no equivalent field). Plain strings, no
    /// [expression](#expressions) support — matching Batect's own
    /// `Map<String, String>` typing.
    pub labels: Option<HashMap<String, String>>,
    /// Linux capabilities to add beyond Docker's own default set — Docker's
    /// `--cap-add`. Container level only, matching Batect (no task-level
    /// `run` override in either). No [expression](#expressions) support —
    /// matching Batect's own `Set<Capability>` typing.
    pub capabilities_to_add: Option<HashSet<Capability>>,
    /// Linux capabilities to drop from Docker's own default set — Docker's
    /// `--cap-drop`. Same typing/scope as `capabilities_to_add`.
    pub capabilities_to_drop: Option<HashSet<Capability>>,
    /// Runs the container with extended (nearly all host) privileges —
    /// Docker's `--privileged`. `None`/absent behaves like `false`,
    /// matching Batect's own default. Container level only, matching
    /// Batect (no task-level `run` override in either).
    pub privileged: Option<bool>,
    /// The size of `/dev/shm`, in bytes — Docker's `--shm-size`. Accepts
    /// Batect's own size-string format (`"128"`, `"128b"`, `"128k"`,
    /// `"128m"`, `"128g"` — a bare number means bytes; see
    /// `parse_byte_size`) or a non-negative integer (also bytes), already
    /// converted to bytes here rather than deferred like `dockerfile`/
    /// `build_target`'s plain strings, since Docker's own API wants a byte
    /// count, not a string. `None` inherits Docker's own default (64 MiB).
    /// Container level only, matching Batect (no task-level `run` override
    /// in either).
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema::byte_size_schema")
    )]
    #[serde(default, deserialize_with = "deserialize_shm_size")]
    pub shm_size: Option<i64>,
    /// Host devices to make available inside the container — Docker's
    /// `--device`. Plain strings/objects, no [expression](#expressions)
    /// support — matching Batect's own `String` (not `Expression`) typing
    /// for `DeviceMount.localPath`. Container level only, matching Batect
    /// (no task-level `run` override in either).
    pub devices: Option<Vec<DeviceMapping>>,
    /// Runs an init process (Docker's own tini-based one, e.g. reaping
    /// zombie processes and forwarding signals) as PID 1 inside the
    /// container, ahead of the actual command — Docker's `--init`.
    /// `None`/absent means `false`, sent to Docker explicitly as Batect does,
    /// so a daemon configured with `"init": true` doesn't apply. Container
    /// level only, matching Batect (no task-level `run` override in either).
    pub enable_init_process: Option<bool>,
    /// Docker's logging driver (`--log-driver`), e.g. `"json-file"`,
    /// `"syslog"`, `"none"`. `None` leaves Docker's own daemon-configured
    /// default alone, rather than baking in a literal default here — unlike
    /// Batect, which defaults this to `"json-file"` in its own config model
    /// (immaterial in practice: that's also Docker's own out-of-the-box
    /// default when nothing else is configured). Container level only,
    /// matching Batect (no task-level `run` override in either).
    pub log_driver: Option<String>,
    /// Driver-specific options (Docker's `--log-opt`, repeatable) for
    /// `log_driver` — meaningless without it, same as Docker's own CLI.
    /// Container level only, matching Batect (no task-level `run` override
    /// in either).
    pub log_options: Option<HashMap<String, String>>,
    /// The signal sent when stopping this container during cleanup, instead of
    /// Docker's own default signal (usually `SIGTERM`) — Docker Compose's own
    /// `stop_signal` field name. Only changes what a task's own cleanup sends:
    /// the other place Ratect stops a container, [`crate::resources::remove`],
    /// works from a label scan with no `Container` config to read, so it keeps
    /// Docker's own defaults. `None` leaves Docker's own default signal alone,
    /// unchanged from today's behavior. `ratect`-native only, like
    /// `run_to_completion` — a YAML-declared container may not use it,
    /// whichever project includes it (ratect#214; see
    /// `reject_native_fields`).
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub stop_signal: Option<String>,
    /// How long to wait, after the stop signal, before Docker escalates to
    /// a forceful kill during cleanup — Docker Compose's own
    /// `stop_grace_period` field name. `None` leaves Docker's own default
    /// timeout alone, unchanged from today's behavior — this is purely
    /// additive, not a change to what an unconfigured container does. A
    /// further termination signal during cleanup never waits on this value:
    /// it force-removes the container instead (`TaskEngine::until_interrupted`
    /// races the graceful removal itself, not this timeout). Durations use Batect's Go-style
    /// string format: `"2s"`, `"1m30s"`, `"500ms"`, `"0"` — rounded *up* to
    /// whole seconds, which is the granularity Docker's own stop timeout
    /// has. `ratect`-native only, like `stop_signal` above.
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(default, with = "duration_string")]
    pub stop_grace_period: Option<std::time::Duration>,
    /// Per-resource limits for this container — Docker's `--ulimit`, one
    /// [`Ulimit`] per resource. `None`/absent leaves the daemon's own
    /// defaults alone, which is what every container got before this field
    /// existed. Container level only, like `devices` (no task-level `run`
    /// override). `ratect`-native only, like `stop_signal` above — a container
    /// declared in a Batect-format (YAML) file may not use it, whichever
    /// project includes it (ratect#214,
    /// `reject_native_fields`).
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub ulimits: Option<Vec<Ulimit>>,
    /// Nameservers for this container — Docker's `--dns`. Each must be an IP
    /// address, checked when the file loads by `validate_dns_servers`:
    /// Docker's API rejects anything else too, but only at container
    /// creation, as a JSON decoding error that names no field. Plain strings
    /// here rather than `IpAddr`, so that check runs after a Batect-format
    /// file's own native-only rejection rather than pre-empting it. On the
    /// task's own network Docker's embedded resolver stays the container's
    /// nameserver and forwards to these, so inter-container name resolution
    /// is unaffected. `None` leaves the
    /// daemon's own choice alone. Container level only, like `devices` (no
    /// task-level `run` or `customise` override — DNS is an environment
    /// concern, not one that varies by which task uses the container).
    /// `ratect`-native only, like `ulimits` above (ratect#105).
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub dns: Option<Vec<String>>,
    /// Search domains for this container — Docker's `--dns-search`. Same
    /// scope and native-only status as `dns` above; forwarded verbatim.
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub dns_search: Option<Vec<String>>,
    /// `resolv.conf` options for this container (`"ndots:2"`, …) — Docker's
    /// `--dns-option`. Same scope and native-only status as `dns` above;
    /// forwarded verbatim.
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub dns_options: Option<Vec<String>>,
    /// Takes this container off the task's own network — Docker's
    /// `--network host`, `none` or `container:<name>`, one [`NetworkMode`].
    /// `None` joins the task's network (or `--use-network`'s) under its own
    /// name, as every container did before this field existed; setting it
    /// changes nothing about which network any *other* container joins.
    /// Checked when the file loads by `validate_network_modes`: a
    /// `container:<name>` target must be one of this container's own
    /// `dependencies` (the graph that already orders startup, so no second
    /// ordering is invented), and the fields that only mean anything on the
    /// task's network are refused alongside it. Container level only, like
    /// `dns` above. `ratect`-native only, like `ulimits` above (ratect#106).
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub network_mode: Option<NetworkMode>,
    /// The user this container runs as, and its `setup_commands` exec as — a
    /// passthrough ([decisions/0011](../../decisions/0011-container-identity.md)):
    /// handed to the runtime verbatim, which resolves a name against the
    /// image's own files, so a name the image lacks is the runtime's own
    /// start error. `None` leaves the image's own user alone. Container level
    /// only, like `devices`. `ratect`-native only, like `ulimits` above.
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub user: Option<NameOrId>,
    /// The primary group [`user`](Self::user) runs with. Meaningless without
    /// one, so `validate_passthrough_identity` refuses that. Same scope and
    /// native-only status as `user`.
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub group: Option<NameOrId>,
    /// Supplementary groups — Docker's `--group-add`. Needs no
    /// [`user`](Self::user): they add to whichever user the container runs
    /// as. Same scope and native-only status as `user`.
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub groups: Option<Vec<NameOrId>>,
    /// Gives this container a guaranteed home, whatever its image says — see
    /// [decisions/0011](../../decisions/0011-container-identity.md), which
    /// says what that takes on each kind of daemon. Refused beside
    /// [`user`](Self::user), [`group`](Self::group) or an enabled
    /// `run_as_current_user`, each another identity source, by
    /// `validate_identity`. Same scope and native-only status as
    /// `user`.
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub identity: Option<Identity>,
}

impl Container {
    /// Whether `image` is an expression, given whether the file that
    /// declared it is Batect-format (see `ConfigFormat::batect_shaped_containers`).
    /// Batect reads `image` as a plain string, so a Batect-format file's is
    /// used as written — and refused if it *holds* a reference
    /// (`reject_image_expressions_in_compat`); `ratect.toml` evaluates it.
    pub fn image_is_expression(batect_shaped: bool) -> bool {
        !batect_shaped
    }
}

/// A container's [`Container::identity`]. Only `ratect.toml` can write one, so
/// `home` is always an expression, evaluated like any other, and its shape is
/// judged as a literal at load and as an expression when evaluated
/// ([decisions/0014](../../decisions/0014-config-checked-at-load-evaluated-per-task.md)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Identity {
    /// The home directory, a path inside the container.
    pub home: String,
    /// Users the image lacks, which something in the container expects to find
    /// by name or id. They are only entries in its identity files: Ratect starts
    /// nothing as one, and makes no directory for one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub additional_users: Vec<AdditionalUser>,
}

impl<'de> Deserialize<'de> for Identity {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename = "Identity", deny_unknown_fields)]
        struct AsWritten {
            home: String,
            #[serde(default)]
            additional_users: Vec<AdditionalUser>,
        }

        let written = AsWritten::deserialize(deserializer)?;
        Ok(Identity {
            home: checked_expression(written.home)?,
            additional_users: written.additional_users,
        })
    }
}

/// One value of a container's [`Container::user`], [`group`](Container::group)
/// or [`groups`](Container::groups): a name or a numeric id, written as a
/// string or a bare integer. Held as the text the runtime is handed, so
/// `1000` and `"1000"` are the same value. Parsing refuses what is neither (a
/// negative number, a flag, a float), ahead of a Batect-format file's own
/// native-only rejection, which refuses it too. A string's shape is judged
/// after that rejection, by `validate_passthrough_identity`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct NameOrId(String);

impl NameOrId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for NameOrId {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct NameOrIdVisitor;

        impl serde::de::Visitor<'_> for NameOrIdVisitor {
            type Value = NameOrId;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a name or a numeric id, as a string or a non-negative integer")
            }

            fn visit_str<E: serde::de::Error>(
                self,
                value: &str,
            ) -> std::result::Result<Self::Value, E> {
                Ok(NameOrId(value.to_string()))
            }

            fn visit_u64<E: serde::de::Error>(
                self,
                value: u64,
            ) -> std::result::Result<Self::Value, E> {
                Ok(NameOrId(value.to_string()))
            }

            fn visit_i64<E: serde::de::Error>(
                self,
                value: i64,
            ) -> std::result::Result<Self::Value, E> {
                u64::try_from(value)
                    .map(|value| NameOrId(value.to_string()))
                    .map_err(|_| E::invalid_value(serde::de::Unexpected::Signed(value), &self))
            }
        }

        deserializer.deserialize_any(NameOrIdVisitor)
    }
}

/// A container's [`Container::network_mode`] — written as the one string
/// Docker's own `--network` takes for each: `"host"`, `"none"` or
/// `"container:<name>"`, where `<name>` is another container in this config
/// (not a Docker container name — `engine.rs` swaps in the running
/// container's id, since Ratect's containers are anonymous).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum NetworkMode {
    /// Shares the host's own network namespace.
    Host,
    /// No networking beyond a loopback interface.
    None,
    /// Shares the named container's network namespace.
    Container(String),
}

impl TryFrom<String> for NetworkMode {
    type Error = String;

    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        match value.as_str() {
            "host" => Ok(NetworkMode::Host),
            "none" => Ok(NetworkMode::None),
            _ => match value.strip_prefix("container:") {
                Some(name) if !name.is_empty() => Ok(NetworkMode::Container(name.to_string())),
                _ => Err(format!(
                    "'{}' is not a network mode: expected 'host', 'none' or \
                     'container:<name>'",
                    printable(&value)
                )),
            },
        }
    }
}

impl From<NetworkMode> for String {
    fn from(mode: NetworkMode) -> Self {
        match mode {
            NetworkMode::Host => "host".to_string(),
            NetworkMode::None => "none".to_string(),
            NetworkMode::Container(name) => format!("container:{name}"),
        }
    }
}

/// One entry in a container's `devices` list — a host device path made
/// available inside the container (Docker's `--device`), optionally under a
/// different container-side path and/or with non-default cgroup
/// permissions. Accepts both of Batect's forms — a
/// `"local:container[:options]"` string and the expanded object form
/// (`{local, container, options}`) — mirroring [`PortMapping`]'s
/// string-or-object handling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceMapping {
    pub local: String,
    pub container: String,
    /// Docker's cgroup permissions string (e.g. `"rwm"` — read/write/mknod).
    /// `None` lets Docker apply its own default.
    pub options: Option<String>,
}

impl DeviceMapping {
    /// Parses Batect's `"local_path:container_path[:options]"` string form
    /// — ported from Batect's own `DeviceMountConfigSerializer.deserializeFromString`.
    fn parse_string(value: &str) -> Result<Self> {
        let invalid = || {
            anyhow::anyhow!(
                "Device mount definition '{}' is invalid. It must be in the form \
                 'local_path:container_path' or 'local_path:container_path:options'.",
                printable(value)
            )
        };
        if value.is_empty() {
            anyhow::bail!("Device mount definition cannot be empty.");
        }
        let mut parts = value.splitn(4, ':');
        let local = parts.next().ok_or_else(invalid)?;
        let container = parts.next().ok_or_else(invalid)?;
        let options = parts.next();
        if parts.next().is_some() {
            // A fourth colon-separated segment — Batect's own regex (each
            // segment is `[^:]+`, no further colons allowed) rejects this
            // too.
            return Err(invalid());
        }
        // An empty segment anywhere — including a present-but-empty
        // options segment (`dev:dev:`), which Batect's `[^:]+` rejects too.
        if local.is_empty() || container.is_empty() || options == Some("") {
            return Err(invalid());
        }

        Ok(Self {
            local: local.to_string(),
            container: container.to_string(),
            options: options.map(|s| s.to_string()),
        })
    }
}

/// Reads an object-form field that may be left out but, when given, must
/// hold a `T` — so a null is rejected, where a bare `Option<T>` would read
/// it as left out. For the optional fields of [`object_fields`]' structs.
fn present<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Reads a hand-written visitor's object form into a derived `*Fields`
/// struct (`deny_unknown_fields`), leaving the visitor only the rules that
/// span fields.
///
/// Why a derived struct, never a loop over `next_key::<String>()`: serde's
/// derive reads each key through the deserializer's own `next_key_seed`,
/// which is where noyalib locates an unknown key — at its entry, with the
/// key in the error's path (#415). A loop that reads the key as a `String`
/// and rejects it afterwards gets the location of the mapping's first line
/// instead, pointing the user at a line that is fine.
fn object_fields<'de, A, F>(map: A) -> std::result::Result<F, A::Error>
where
    A: serde::de::MapAccess<'de>,
    F: Deserialize<'de>,
{
    F::deserialize(serde::de::value::MapAccessDeserializer::new(map))
}

impl<'de> Deserialize<'de> for DeviceMapping {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct DeviceMappingVisitor;

        impl<'de> serde::de::Visitor<'de> for DeviceMappingVisitor {
            type Value = DeviceMapping;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(
                    "a device mount string ('local_path:container_path[:options]') or an \
                     object with 'local'/'container'/'options' fields",
                )
            }

            fn visit_str<E>(self, v: &str) -> std::result::Result<DeviceMapping, E>
            where
                E: serde::de::Error,
            {
                DeviceMapping::parse_string(v).map_err(serde::de::Error::custom)
            }

            fn visit_map<A>(self, map: A) -> std::result::Result<DeviceMapping, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct DeviceMappingFields {
                    local: String,
                    container: String,
                    #[serde(default, deserialize_with = "present")]
                    options: Option<String>,
                }
                let DeviceMappingFields {
                    local,
                    container,
                    options,
                } = object_fields(map)?;
                Ok(DeviceMapping {
                    local,
                    container,
                    options,
                })
            }
        }

        deserializer.deserialize_any(DeviceMappingVisitor)
    }
}

/// Always the object form: the only one `ratect.toml`'s schema admits, and
/// the one `config convert` therefore writes.
impl Serialize for DeviceMapping {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("local", &self.local)?;
        map.serialize_entry("container", &self.container)?;
        if let Some(options) = &self.options {
            map.serialize_entry("options", options)?;
        }
        map.end()
    }
}

/// The resource a [`Ulimit`] entry limits — the name Docker's `--ulimit`
/// takes, without its `RLIMIT_` prefix — validated at config-parse time,
/// the same treatment (and for the same reason) as [`Capability`]: an
/// unknown name is rejected with a clear error rather than reaching
/// Docker's API to fail there. It *would* fail there, but late and
/// obscurely — the daemon's API validates none of this, so an unknown name
/// is accepted at container creation and only reported when the container
/// starts, as runc's `wrong rlimit value: RLIMIT_BOGUS`. Only `docker run
/// --ulimit` itself checks the name (`go-units`' `ParseUlimit`), and
/// Ratect talks to the API.
///
/// The list is the one Docker's own `docker container run` reference
/// documents, which is also `go-units`' `ulimitNameMapping`. `as` is
/// deliberately absent from both — Docker's documentation calls it
/// deprecated, and `go-units` keeps it commented out as unusable with the
/// way Docker initializes a container — so it isn't accepted here either.
/// `serde`'s `lowercase` rename matches every variant to its Docker name
/// unchanged; [`UlimitResource::as_str`] gives the same string back for
/// building Docker's own `HostConfig.Ulimits` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UlimitResource {
    Core,
    Cpu,
    Data,
    Fsize,
    Locks,
    Memlock,
    Msgqueue,
    Nice,
    Nofile,
    Nproc,
    Rss,
    Rtprio,
    Rttime,
    Sigpending,
    Stack,
}

impl UlimitResource {
    /// The exact Docker resource name (e.g. `"nofile"`) — what `docker.rs`
    /// sends as a `HostConfig.Ulimits` entry's `Name`.
    pub fn as_str(&self) -> &'static str {
        match self {
            UlimitResource::Core => "core",
            UlimitResource::Cpu => "cpu",
            UlimitResource::Data => "data",
            UlimitResource::Fsize => "fsize",
            UlimitResource::Locks => "locks",
            UlimitResource::Memlock => "memlock",
            UlimitResource::Msgqueue => "msgqueue",
            UlimitResource::Nice => "nice",
            UlimitResource::Nofile => "nofile",
            UlimitResource::Nproc => "nproc",
            UlimitResource::Rss => "rss",
            UlimitResource::Rtprio => "rtprio",
            UlimitResource::Rttime => "rttime",
            UlimitResource::Sigpending => "sigpending",
            UlimitResource::Stack => "stack",
        }
    }

    /// Every accepted name, in the order they're listed above — for the
    /// error the string form raises, and the native schema's own `enum`.
    /// The string form can't lean on `serde`'s "unknown variant, expected
    /// one of …" message, since it parses the name out of `name=soft:hard`
    /// itself.
    pub const ALL: [UlimitResource; 15] = [
        UlimitResource::Core,
        UlimitResource::Cpu,
        UlimitResource::Data,
        UlimitResource::Fsize,
        UlimitResource::Locks,
        UlimitResource::Memlock,
        UlimitResource::Msgqueue,
        UlimitResource::Nice,
        UlimitResource::Nofile,
        UlimitResource::Nproc,
        UlimitResource::Rss,
        UlimitResource::Rtprio,
        UlimitResource::Rttime,
        UlimitResource::Sigpending,
        UlimitResource::Stack,
    ];
}

/// One entry in a container's `ulimits` list — a per-resource limit applied
/// to that container alone (Docker's `--ulimit`, which becomes
/// `HostConfig.Ulimits`). `-1` is Docker's own "unlimited".
///
/// The object form (`{name, soft, hard}`) only — unlike [`DeviceMapping`],
/// which also accepts Docker's compact string because a `batect.yml` may
/// legitimately write one. This field has no such file: it is native-only,
/// and a native field may only be written in a TOML file (ratect#214), where
/// the object form is canonical. An object with no `hard` sets both limits
/// to `soft`, matching `docker run --ulimit name=limit`.
///
/// `ratect`-native only, like [`Container::stop_signal`] — a YAML-declared
/// container may not use it, whichever project includes it (ratect#214; see
/// `reject_native_fields`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ulimit {
    pub name: UlimitResource,
    pub soft: i64,
    pub hard: i64,
}

impl Ulimit {
    /// The soft-below-hard rule, applied wherever a `Ulimit` is built. The
    /// rule is the one `docker run
    /// --ulimit` enforces (`go-units`' `ParseUlimit`), including its `-1`
    /// handling: an unlimited *hard* limit permits any soft limit, but an
    /// unlimited soft limit under a finite hard one is a contradiction.
    /// Docker's own `--ulimit` documentation states neither, and the
    /// daemon's API checks neither — a container created that way starts
    /// far enough to fail in runc, as `error setting rlimit type 7:
    /// invalid argument` (the kernel's `EINVAL`), which names a number
    /// rather than the field you wrote.
    fn new(name: UlimitResource, soft: i64, hard: i64) -> Result<Self> {
        if hard != -1 {
            let resource = name.as_str();
            anyhow::ensure!(
                soft != -1,
                "The ulimit '{resource}' has an unlimited (-1) soft limit under a hard \
                 limit of {hard}."
            );
            anyhow::ensure!(
                soft <= hard,
                "The ulimit '{resource}' has a soft limit ({soft}) above its hard limit \
                 ({hard})."
            );
        }
        Ok(Self { name, soft, hard })
    }
}

impl<'de> Deserialize<'de> for Ulimit {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct UlimitVisitor;

        impl<'de> serde::de::Visitor<'de> for UlimitVisitor {
            type Value = Ulimit;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an object with 'name'/'soft'/'hard' fields")
            }

            fn visit_map<A>(self, map: A) -> std::result::Result<Ulimit, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct UlimitFields {
                    name: UlimitResource,
                    soft: i64,
                    #[serde(default, deserialize_with = "present")]
                    hard: Option<i64>,
                }
                let UlimitFields { name, soft, hard } = object_fields(map)?;
                // Omitted `hard` means "both limits", same as the string
                // form's single value.
                let hard = hard.unwrap_or(soft);
                Ulimit::new(name, soft, hard).map_err(serde::de::Error::custom)
            }
        }

        deserializer.deserialize_map(UlimitVisitor)
    }
}

/// One `volumes` entry. Either a `local` bind mount (a host path, resolved
/// against the container's own base path — see
/// [`LoadedProject::evaluate`]), a `cache` mount (a named volume
/// that persists between separate `ratect` invocations, or a host directory
/// under `--cache-type=directory` — see [`crate::cache::resolve_cache_mount`]),
/// or a `tmpfs` mount (an in-memory filesystem, lost when the container
/// exits).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VolumeMount {
    Local(LocalVolumeMount),
    Cache(CacheVolumeMount),
    Tmpfs(TmpfsVolumeMount),
}

/// A host path bind-mounted into the container. `local` is resolved against
/// the declaring container's own base path — see [`LoadedProject::evaluate`]
/// — and supports [expressions](#expressions), except where
/// [`local_is_expression`](Self::local_is_expression) says it doesn't.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalVolumeMount {
    pub local: String,
    pub container: String,
    pub options: Option<String>,
    /// Whether this entry was written in the compact
    /// `"local:container[:options]"` string form rather than as an object.
    /// Kept because Batect gives the two forms different meanings — see
    /// [`local_is_expression`](Self::local_is_expression). Serializing
    /// writes the object form either way, so a compact entry from a
    /// Batect-format file means what it did only once its `local` is
    /// escaped, as `config convert` does.
    pub compact: bool,
}

impl LocalVolumeMount {
    /// Whether `local` is an expression, given whether the file that
    /// declared it is Batect-format (see `ConfigFormat::batect_shaped_containers`).
    /// Batect reads the compact string form's host path as a plain string
    /// and only the object form's `local` as an expression (#379), so a `$`
    /// or `<` in a compact entry of a Batect-format file is just part of the
    /// path. `ratect.toml` evaluates both forms.
    pub fn local_is_expression(&self, batect_shaped: bool) -> bool {
        !(self.compact && batect_shaped)
    }
}

/// A named cache volume — Batect's `cache` mount type. `name` (not `local`,
/// unlike [`LocalVolumeMount`]) identifies the cache, combined with a
/// per-project key into a Docker volume name (`CacheType::Volume`) or a
/// directory under `.batect/caches/` (`CacheType::Directory`) — see
/// [`crate::cache`]. Plain `String`s, not [expressions](#expressions),
/// matching Batect's own `CacheMount` typing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheVolumeMount {
    pub name: String,
    pub container: String,
    pub options: Option<String>,
    /// Whether this cache belongs to one project or is shared across every
    /// project on the machine — see [`CacheScope`]. `ratect`-native only; a
    /// YAML-declared container may not use it, whichever project includes it
    /// (ratect#214; see `reject_native_fields`).
    ///
    /// `None` means the field was absent, which is not the same as
    /// `Some(Project)`: a mount is written back with `scope` only where it
    /// was written, so `config convert` carries across what the file said.
    /// Use [`CacheVolumeMount::scope`] for the effective value.
    pub scope: Option<CacheScope>,
}

impl CacheVolumeMount {
    /// This cache's effective scope — [`CacheScope::Project`] when the field
    /// was omitted, which is Batect's only behaviour.
    pub fn scope(&self) -> CacheScope {
        self.scope.unwrap_or_default()
    }
}

/// How widely a [`CacheVolumeMount`] is shared.
///
/// Batect has only the project-scoped kind, which is why a bundle wanting a
/// cache that outlives one project has to spell it as a host path — the
/// thing [`allow_host_paths`](IncludeEntry) exists to permit and
/// [decisions/0004](https://github.com/or1can/ratect/blob/main/decisions/0004-git-include-host-path-trust.md)
/// would rather solve properly.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheScope {
    /// Private to this project — the Docker volume name carries the
    /// project's own cache key, so two projects declaring the same cache
    /// name get different storage. The default, and Batect's only
    /// behaviour.
    #[default]
    Project,
    /// Shared by every project on the machine that names it. The storage
    /// carries no project key, which is the whole point: one Cargo registry
    /// or npm cache, populated once.
    ///
    /// Deliberately never removed by a bare `ratect caches clean`, which
    /// sweeps this project's caches — discarding storage other projects are
    /// still using should take naming it.
    Shared,
}

/// An in-memory filesystem mount — Batect's `tmpfs` mount type. Lost when
/// the container exits; no `local` host path or cache `name`, unlike
/// [`LocalVolumeMount`]/[`CacheVolumeMount`]. `options` is an opaque string
/// (e.g. `"size=100m,mode=1770"`) forwarded verbatim to Docker's own
/// `HostConfig.Tmpfs` map — matching Batect, neither side parses or
/// validates its contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmpfsVolumeMount {
    pub container: String,
    pub options: Option<String>,
}

impl VolumeMount {
    /// Where this mount lands inside the container, as written.
    pub fn container_path(&self) -> &str {
        match self {
            Self::Local(mount) => &mount.container,
            Self::Cache(mount) => &mount.container,
            Self::Tmpfs(mount) => &mount.container,
        }
    }

    /// Parses Batect's `"local_path:container_path[:options]"` string form —
    /// always a `Local` mount; there's no compact string form for `cache`/
    /// `tmpfs` (matching Batect, whose string form only ever produces a
    /// `LocalMount`). Mirrors [`DeviceMapping::parse_string`] exactly.
    fn parse_string(value: &str) -> Result<Self> {
        let invalid = || {
            anyhow::anyhow!(
                "Volume mount definition '{}' is invalid. It must be in the form \
                 'local_path:container_path' or 'local_path:container_path:options'.",
                printable(value)
            )
        };
        if value.is_empty() {
            anyhow::bail!("Volume mount definition cannot be empty.");
        }
        let mut parts = value.splitn(4, ':');
        let local = parts.next().ok_or_else(invalid)?;
        let container = parts.next().ok_or_else(invalid)?;
        let options = parts.next();
        if parts.next().is_some() {
            return Err(invalid());
        }
        // An empty segment anywhere — including a present-but-empty
        // options segment (`thing:thing:`), which Batect's `[^:]+` rejects too.
        if local.is_empty() || container.is_empty() || options == Some("") {
            return Err(invalid());
        }

        Ok(Self::Local(LocalVolumeMount {
            local: local.to_string(),
            container: container.to_string(),
            options: options.map(|s| s.to_string()),
            compact: true,
        }))
    }
}

impl<'de> Deserialize<'de> for VolumeMount {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct VolumeMountVisitor;

        impl<'de> serde::de::Visitor<'de> for VolumeMountVisitor {
            type Value = VolumeMount;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(
                    "a volume mount string ('local_path:container_path[:options]') or an object \
                     with 'local'/'container'/'options'/'name'/'type' fields",
                )
            }

            fn visit_str<E>(self, v: &str) -> std::result::Result<VolumeMount, E>
            where
                E: serde::de::Error,
            {
                let mount = VolumeMount::parse_string(v).map_err(serde::de::Error::custom)?;
                if let VolumeMount::Local(local) = &mount {
                    if local.local_is_expression(reading_batect_format()) {
                        checked_expression(local.local.clone())?;
                    }
                }
                Ok(mount)
            }

            fn visit_map<A>(self, map: A) -> std::result::Result<VolumeMount, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct VolumeMountFields {
                    #[serde(default, deserialize_with = "present")]
                    local: Option<String>,
                    container: String,
                    #[serde(default, deserialize_with = "present")]
                    options: Option<String>,
                    #[serde(default, deserialize_with = "present")]
                    name: Option<String>,
                    #[serde(rename = "type", default, deserialize_with = "present")]
                    mount_type: Option<String>,
                    #[serde(default, deserialize_with = "present")]
                    scope: Option<CacheScope>,
                }
                let VolumeMountFields {
                    local,
                    container,
                    options,
                    name,
                    mount_type,
                    scope,
                } = object_fields(map)?;

                match mount_type.as_deref().unwrap_or("local") {
                    "local" => {
                        if scope.is_some() {
                            return Err(serde::de::Error::custom(
                                "Field 'scope' is only permitted for cache mounts.",
                            ));
                        }
                        if name.is_some() {
                            return Err(serde::de::Error::custom(
                                "Field 'name' is not permitted for local path mounts.",
                            ));
                        }
                        let local =
                            local.ok_or_else(|| serde::de::Error::missing_field("local"))?;
                        let mut mount = LocalVolumeMount {
                            local,
                            container,
                            options,
                            compact: false,
                        };
                        if mount.local_is_expression(reading_batect_format()) {
                            mount.local = checked_expression(mount.local)?;
                        }
                        Ok(VolumeMount::Local(mount))
                    }
                    "cache" => {
                        if local.is_some() {
                            return Err(serde::de::Error::custom(
                                "Field 'local' is not permitted for cache mounts.",
                            ));
                        }
                        let name = name.ok_or_else(|| serde::de::Error::missing_field("name"))?;
                        Ok(VolumeMount::Cache(CacheVolumeMount {
                            name,
                            container,
                            options,
                            scope,
                        }))
                    }
                    "tmpfs" => {
                        if scope.is_some() {
                            return Err(serde::de::Error::custom(
                                "Field 'scope' is only permitted for cache mounts.",
                            ));
                        }
                        if local.is_some() {
                            return Err(serde::de::Error::custom(
                                "Field 'local' is not permitted for tmpfs mounts.",
                            ));
                        }
                        if name.is_some() {
                            return Err(serde::de::Error::custom(
                                "Field 'name' is not permitted for tmpfs mounts.",
                            ));
                        }
                        Ok(VolumeMount::Tmpfs(TmpfsVolumeMount { container, options }))
                    }
                    other => Err(serde::de::Error::custom(format!(
                        "Unknown volume mount type '{}'. It must be 'local', 'cache', or \
                         'tmpfs'.",
                        printable(other)
                    ))),
                }
            }
        }

        deserializer.deserialize_any(VolumeMountVisitor)
    }
}

impl Serialize for VolumeMount {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            // Always the object form, the only one `ratect.toml`'s schema
            // admits — even for a compact entry, whose `local` a native file
            // reads as an expression where a Batect-format one doesn't
            // (#379); see `LocalVolumeMount::compact`.
            VolumeMount::Local(mount) => {
                use serde::ser::SerializeMap;
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("local", &mount.local)?;
                map.serialize_entry("container", &mount.container)?;
                if let Some(options) = &mount.options {
                    map.serialize_entry("options", options)?;
                }
                map.end()
            }
            // No compact string form exists for `cache` — always the
            // expanded object.
            VolumeMount::Cache(mount) => {
                use serde::ser::SerializeMap;
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("type", "cache")?;
                map.serialize_entry("name", &mount.name)?;
                map.serialize_entry("container", &mount.container)?;
                if let Some(options) = &mount.options {
                    map.serialize_entry("options", options)?;
                }
                // Emitted only when it was set: `config convert` writes a
                // `ratect.toml` from a `batect.yml`, where it never can be,
                // and a round trip must not invent it.
                if let Some(scope) = &mount.scope {
                    map.serialize_entry("scope", scope)?;
                }
                map.end()
            }
            // No compact string form exists for `tmpfs` either — always the
            // expanded object.
            VolumeMount::Tmpfs(mount) => {
                use serde::ser::SerializeMap;
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("type", "tmpfs")?;
                map.serialize_entry("container", &mount.container)?;
                if let Some(options) = &mount.options {
                    map.serialize_entry("options", options)?;
                }
                map.end()
            }
        }
    }
}

/// Parses a size string: a non-negative count of ASCII digits, optionally
/// followed by a unit (`k`/`m`/`g`, 1024-based, any case) and/or a literal
/// `b` (bytes when there's no unit, e.g. `"128b"`) — `"128"`, `"128b"`,
/// `"128k"`, `"128m"`, and `"128g"` are all valid. Whitespace is allowed
/// around the whole string and between the count and its unit.
///
/// That is Batect's own `BinarySize` format, `^(\d+)\s*([mkg]?)b?$`, plus
/// the trimming, which Batect doesn't do — it refuses leading whitespace and
/// whitespace after a unit or `b`. The trim is a divergence kept under ADR
/// 0013 rule 2, recorded in `docs/differences-from-batect.md`.
pub(crate) fn parse_byte_size(value: &str) -> std::result::Result<i64, String> {
    let invalid = || invalid_size(value);

    let lower = value.trim().to_ascii_lowercase();
    let without_b = lower.strip_suffix('b').unwrap_or(&lower);
    let (digits, multiplier) = if let Some(rest) = without_b.strip_suffix('k') {
        (rest, 1024_i64)
    } else if let Some(rest) = without_b.strip_suffix('m') {
        (rest, 1024_i64 * 1024)
    } else if let Some(rest) = without_b.strip_suffix('g') {
        (rest, 1024_i64 * 1024 * 1024)
    } else {
        (without_b, 1)
    };
    let digits = digits.trim_end();

    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    let count: i64 = digits.parse().map_err(|_| invalid())?;
    count.checked_mul(multiplier).ok_or_else(invalid)
}

/// The error for a `shm_size` that isn't a size. `value` is a string as
/// written, or an integer as read — so `-0x10` is reported as `'-16'`.
fn invalid_size(value: impl std::fmt::Display) -> String {
    format!(
        "Invalid size '{}'. It must be in the format '123', '123b', '123k', '123m' or '123g'.",
        printable(&value.to_string())
    )
}

/// `serde` `deserialize_with` for [`Container::shm_size`] — accepts either
/// a Batect-style size string (`parse_byte_size`) or a non-negative integer
/// (bytes). Only invoked when the field is actually present; `#[serde(default)]`
/// handles the absent case.
fn deserialize_shm_size<'de, D>(deserializer: D) -> std::result::Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct ShmSizeVisitor;

    impl<'de> serde::de::Visitor<'de> for ShmSizeVisitor {
        type Value = Option<i64>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a size like '128', '128b', '128k', '128m', or '128g'")
        }

        fn visit_str<E>(self, v: &str) -> std::result::Result<Option<i64>, E>
        where
            E: serde::de::Error,
        {
            parse_byte_size(v).map(Some).map_err(E::custom)
        }

        fn visit_u64<E>(self, v: u64) -> std::result::Result<Option<i64>, E>
        where
            E: serde::de::Error,
        {
            i64::try_from(v)
                .map(Some)
                .map_err(|_| E::custom(invalid_size(v)))
        }

        fn visit_i64<E>(self, v: i64) -> std::result::Result<Option<i64>, E>
        where
            E: serde::de::Error,
        {
            if v < 0 {
                return Err(E::custom(invalid_size(v)));
            }
            Ok(Some(v))
        }
    }

    deserializer.deserialize_any(ShmSizeVisitor)
}

/// `serde` `deserialize_with` for the `environment` maps — accepts a scalar of
/// any type as a value, so `MY_VAR: 1` or `DEBUG: true` loads rather than being
/// rejected with a type-mismatch error. In a YAML file the value is the
/// scalar's text as written, as in Batect — `12.6000` stays `"12.6000"` and
/// `0x10` stays `"0x10"` — because it is read as a string and [`crate::yaml`]
/// keeps a plain scalar's text for a string. A null is still refused there. In
/// a TOML file, whose parser hands the string read a typed value, the `visit_*`
/// methods below re-render it (`1.50` is `"1.5"`). Only the *values* are read
/// this way (keys are already strings), and only when the field is present;
/// `#[serde(default)]` handles the absent case. Each value is an expression,
/// checked as it is read — see [`checked_expression`].
fn deserialize_scalar_string_map<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<HashMap<String, String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    /// A single scalar read as a string, whatever its type.
    struct ScalarString(String);

    impl<'de> serde::Deserialize<'de> for ScalarString {
        fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            struct ScalarStringVisitor;

            impl<'de> serde::de::Visitor<'de> for ScalarStringVisitor {
                type Value = ScalarString;

                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a string, number, or boolean")
                }

                fn visit_str<E>(self, v: &str) -> std::result::Result<ScalarString, E>
                where
                    E: serde::de::Error,
                {
                    Ok(ScalarString(v.to_owned()))
                }

                fn visit_i64<E>(self, v: i64) -> std::result::Result<ScalarString, E>
                where
                    E: serde::de::Error,
                {
                    Ok(ScalarString(v.to_string()))
                }

                fn visit_u64<E>(self, v: u64) -> std::result::Result<ScalarString, E>
                where
                    E: serde::de::Error,
                {
                    Ok(ScalarString(v.to_string()))
                }

                fn visit_f64<E>(self, v: f64) -> std::result::Result<ScalarString, E>
                where
                    E: serde::de::Error,
                {
                    Ok(ScalarString(v.to_string()))
                }

                fn visit_bool<E>(self, v: bool) -> std::result::Result<ScalarString, E>
                where
                    E: serde::de::Error,
                {
                    Ok(ScalarString(v.to_string()))
                }
            }

            let ScalarString(value) = deserializer.deserialize_str(ScalarStringVisitor)?;
            checked_expression(value).map(ScalarString)
        }
    }

    let map: Option<HashMap<String, ScalarString>> = Option::deserialize(deserializer)?;
    Ok(map.map(|entries| {
        entries
            .into_iter()
            .map(|(key, value)| (key, value.0))
            .collect()
    }))
}

/// Refuses a malformed expression while its field is read (#385), so the
/// deserializer — `noyalib` or `toml` — locates the mistake in its file, as
/// Batect's `Expression.deserialize` does with its YAML node. Called by
/// every expression field's reader, and by no other: which fields those are
/// in a given file is [`reading_batect_format`]'s and the fields' own
/// `*_is_expression` rules'.
fn checked_expression<E: serde::de::Error>(value: String) -> std::result::Result<String, E> {
    match crate::expressions::check_syntax(&value) {
        Ok(()) => Ok(value),
        Err(error) => Err(E::custom(format!(
            "invalid expression '{}': {error}",
            printable(&value)
        ))),
    }
}

/// Whether the file being read is Batect-format, while it is read — the
/// same answer [`ConfigFormat::batect_shaped_containers`] gives, after
/// load, for every container that file declares: a file is Batect-format
/// exactly when [`crate::yaml`] reads it, which is every file of a `Compat`
/// project and each `.yml` of a `Native` one. A field whose being an
/// expression depends on the format asks this while it is read, and that
/// function after load, and both feed the field's own rule.
fn reading_batect_format() -> bool {
    crate::yaml::reading_batect_format()
}

/// One expression field's value, checked as it is read — for a map's values
/// or a list's entries, where `deserialize_with` can't reach each one.
struct Checked(String);

impl<'de> Deserialize<'de> for Checked {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        checked_expression(String::deserialize(deserializer)?).map(Checked)
    }
}

/// `serde` `deserialize_with` for an optional expression field.
fn deserialize_optional_expression<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    Ok(Option::<Checked>::deserialize(deserializer)?.map(|Checked(value)| value))
}

/// `serde` `deserialize_with` for [`Container::image`], an expression
/// except where [`Container::image_is_expression`] says it isn't.
fn deserialize_image<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    if Container::image_is_expression(reading_batect_format()) {
        deserialize_optional_expression(deserializer)
    } else {
        Option::deserialize(deserializer)
    }
}

/// `serde` `deserialize_with` for a map whose values are expressions.
fn deserialize_expression_map<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<HashMap<String, String>>, D::Error> {
    let map: Option<HashMap<String, Checked>> = Option::deserialize(deserializer)?;
    Ok(map.map(|entries| {
        entries
            .into_iter()
            .map(|(key, Checked(value))| (key, value))
            .collect()
    }))
}

/// `serde` `deserialize_with` for a list whose entries are expressions.
fn deserialize_expression_list<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<String>, D::Error> {
    let entries: Vec<Checked> = Vec::deserialize(deserializer)?;
    Ok(entries.into_iter().map(|Checked(value)| value).collect())
}

/// Controls whether `TaskEngine::resolve_image` pulls an `image` container's
/// image fresh or reuses whatever's already present locally — matching
/// Batect's own `ImagePullPolicy` exactly, including its wire values
/// (`serde`'s default enum serialization already matches Rust's own PascalCase
/// variant names, so no `rename_all` is needed here, unlike [`Capability`]).
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ImagePullPolicy {
    /// Pull only if the image doesn't already exist locally — Batect's own
    /// default.
    #[default]
    IfNotPresent,
    /// Always pull, even if the image already exists locally — Ratect's
    /// entire pre-0.13.0 behavior for every `image` container.
    Always,
}

/// A Linux capability name, validated at config-parse time — an unknown name
/// is rejected with a clear error rather than silently reaching Docker's API
/// to fail there (or, worse, being silently ignored). `serde`'s
/// `SCREAMING_SNAKE_CASE` rename matches every variant to its Docker
/// capability name unchanged (e.g. `DacOverride` -> `"DAC_OVERRIDE"`);
/// [`Capability::as_str`] provides the same string back out for building
/// Docker's own `--cap-add`/`--cap-drop` values.
///
/// Based on Batect's own `batect.config.Capability` (in turn based on
/// `capabilities(7)`), but **not** a strict 1:1 port: Batect's last release
/// predates `BPF`/`CHECKPOINT_RESTORE`/`PERFMON` (added to Docker in 20.10,
/// briefly reverted, permanently supported since — see
/// [moby#41563](https://github.com/moby/moby/pull/41563)), so this list adds
/// all three rather than inheriting that gap. A superset, not a divergence —
/// every config Batect accepts here still parses identically.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Capability {
    AuditControl,
    AuditRead,
    AuditWrite,
    BlockSuspend,
    Bpf,
    CheckpointRestore,
    Chown,
    DacOverride,
    DacReadSearch,
    Fowner,
    Fsetid,
    IpcLock,
    IpcOwner,
    Kill,
    Lease,
    LinuxImmutable,
    MacAdmin,
    MacOverride,
    Mknod,
    NetAdmin,
    NetBindService,
    NetBroadcast,
    NetRaw,
    Perfmon,
    Setgid,
    Setfcap,
    Setpcap,
    Setuid,
    SysAdmin,
    SysBoot,
    SysChroot,
    SysModule,
    SysNice,
    SysPacct,
    SysPtrace,
    SysRawio,
    SysResource,
    SysTime,
    SysTtyConfig,
    Syslog,
    WakeAlarm,
    All,
}

impl Capability {
    /// The exact Docker/Batect capability name (e.g. `"DAC_OVERRIDE"`) —
    /// what `docker.rs` sends as a `--cap-add`/`--cap-drop` entry.
    pub fn as_str(&self) -> &'static str {
        match self {
            Capability::AuditControl => "AUDIT_CONTROL",
            Capability::AuditRead => "AUDIT_READ",
            Capability::AuditWrite => "AUDIT_WRITE",
            Capability::BlockSuspend => "BLOCK_SUSPEND",
            Capability::Bpf => "BPF",
            Capability::CheckpointRestore => "CHECKPOINT_RESTORE",
            Capability::Chown => "CHOWN",
            Capability::DacOverride => "DAC_OVERRIDE",
            Capability::DacReadSearch => "DAC_READ_SEARCH",
            Capability::Fowner => "FOWNER",
            Capability::Fsetid => "FSETID",
            Capability::IpcLock => "IPC_LOCK",
            Capability::IpcOwner => "IPC_OWNER",
            Capability::Kill => "KILL",
            Capability::Lease => "LEASE",
            Capability::LinuxImmutable => "LINUX_IMMUTABLE",
            Capability::MacAdmin => "MAC_ADMIN",
            Capability::MacOverride => "MAC_OVERRIDE",
            Capability::Mknod => "MKNOD",
            Capability::NetAdmin => "NET_ADMIN",
            Capability::NetBindService => "NET_BIND_SERVICE",
            Capability::NetBroadcast => "NET_BROADCAST",
            Capability::NetRaw => "NET_RAW",
            Capability::Perfmon => "PERFMON",
            Capability::Setgid => "SETGID",
            Capability::Setfcap => "SETFCAP",
            Capability::Setpcap => "SETPCAP",
            Capability::Setuid => "SETUID",
            Capability::SysAdmin => "SYS_ADMIN",
            Capability::SysBoot => "SYS_BOOT",
            Capability::SysChroot => "SYS_CHROOT",
            Capability::SysModule => "SYS_MODULE",
            Capability::SysNice => "SYS_NICE",
            Capability::SysPacct => "SYS_PACCT",
            Capability::SysPtrace => "SYS_PTRACE",
            Capability::SysRawio => "SYS_RAWIO",
            Capability::SysResource => "SYS_RESOURCE",
            Capability::SysTime => "SYS_TIME",
            Capability::SysTtyConfig => "SYS_TTY_CONFIG",
            Capability::Syslog => "SYSLOG",
            Capability::WakeAlarm => "WAKE_ALARM",
            Capability::All => "ALL",
        }
    }
}

/// One entry in a container's `build_secrets` map — either an `environment`
/// variable (read from the *host* process's own environment at build time)
/// or a `path` to a file on the host, mirroring Batect's own
/// `EnvironmentSecret`/`FileSecret` split. Exactly one of the two is
/// required; a hand-written [`Deserialize`] impl (mirroring
/// [`PortMapping`]'s) enforces this with the same error wording Batect
/// itself uses for the equivalent mistake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildSecret {
    /// The literal name of a host environment variable to read the
    /// secret's value from. Not an [expression](#expressions) — matching
    /// Batect's own `String` (not `Expression`) typing for this field.
    Environment(String),
    /// A path to a file on the host containing the secret's value.
    /// Supports [expressions](#expressions) and is resolved the same way
    /// as `build_directory` — see [`LoadedProject::evaluate`].
    Path(String),
}

impl<'de> Deserialize<'de> for BuildSecret {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct BuildSecretVisitor;

        impl<'de> serde::de::Visitor<'de> for BuildSecretVisitor {
            type Value = BuildSecret;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an object with either an 'environment' or a 'path' field")
            }

            fn visit_map<A>(self, map: A) -> std::result::Result<BuildSecret, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct BuildSecretFields {
                    #[serde(default, deserialize_with = "present")]
                    environment: Option<String>,
                    #[serde(default, deserialize_with = "present")]
                    path: Option<String>,
                }
                let BuildSecretFields { environment, path } = object_fields(map)?;

                match (environment, path) {
                    (Some(_), Some(_)) => Err(serde::de::Error::custom(
                        "A secret can have either 'environment' or 'path', but both have been \
                         provided.",
                    )),
                    (Some(environment), None) => Ok(BuildSecret::Environment(environment)),
                    (None, Some(path)) => Ok(BuildSecret::Path(checked_expression(path)?)),
                    (None, None) => Err(serde::de::Error::custom(
                        "A secret must have either 'environment' or 'path', but neither has \
                         been provided.",
                    )),
                }
            }
        }

        deserializer.deserialize_map(BuildSecretVisitor)
    }
}

impl Serialize for BuildSecret {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(1))?;
        match self {
            BuildSecret::Environment(value) => map.serialize_entry("environment", value)?,
            BuildSecret::Path(value) => map.serialize_entry("path", value)?,
        }
        map.end()
    }
}

/// One agent in a container's `build_ssh` list — see
/// [`Container::build_ssh`]. Ids must be unique across the list, which is
/// checked when the file loads rather than here, so the error can name the
/// offending container.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshAgent {
    /// The agent id a Dockerfile's `RUN --mount=type=ssh,id=<id>` refers
    /// to. Required, matching Batect — use `default` for the id a bare `RUN
    /// --mount=type=ssh` uses, which is BuildKit's own implicit one.
    ///
    /// Deliberately not defaulted, even though BuildKit itself would: a
    /// `batect.yml` omitting it is invalid, so accepting it here would let
    /// a config work under `ratect-compat` and fail under `batect` — the
    /// one direction a drop-in replacement must not diverge in. Required
    /// in the native format too rather than only in `ratect-compat`, since
    /// making a field's *requiredness* format-dependent would be a new kind
    /// of difference between the two, for one line of saved typing.
    pub id: String,
    /// Private key files to serve instead of forwarding a running agent —
    /// the case that works in CI, where there is usually no agent at all.
    /// Values support [expressions](#expressions) and are resolved the same
    /// way as `build_directory`. Leave empty to forward the host's own
    /// running agent via `SSH_AUTH_SOCK`.
    #[serde(default, deserialize_with = "deserialize_expression_list")]
    pub paths: Vec<String>,
}

/// Overrides the [health check configuration](https://docs.docker.com/engine/reference/builder/#healthcheck)
/// specified in the container's image. Every field is optional — an omitted
/// field inherits the image's own value, matching Batect (and Docker's `0` =
/// inherit convention). Durations use Batect's Go-style string format:
/// `"2s"`, `"1m30s"`, `"500ms"`, `"0"`.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealthCheckConfig {
    /// Run via the system's default shell inside the container (Docker's
    /// `CMD-SHELL` form, same as a Dockerfile `HEALTHCHECK CMD` string) —
    /// exit code 0 means healthy. Not a Batect expression (no
    /// interpolation), matching Batect's own `String` typing.
    pub command: Option<String>,
    /// The interval between runs of the health check.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema::duration_schema")
    )]
    #[serde(default, with = "duration_string")]
    pub interval: Option<std::time::Duration>,
    /// The number of times to perform the health check before considering
    /// the container unhealthy.
    pub retries: Option<u32>,
    /// The time to wait before failing health checks count against the
    /// retry count.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema::duration_schema")
    )]
    #[serde(default, with = "duration_string")]
    pub start_period: Option<std::time::Duration>,
    /// The time to wait before timing out a single health check invocation.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema::duration_schema")
    )]
    #[serde(default, with = "duration_string")]
    pub timeout: Option<std::time::Duration>,
}

/// The image the generated external-health-check companion container runs
/// (see [`ExternalHealthCheck`]). Deliberately Ratect's own choice rather
/// than a config field: the check tool belongs in *this* image, not in
/// Ratect's binary (no HTTP client is linked into `ratect-core` for it) and
/// not in the checked container, whose whole problem is having no tooling.
///
/// `curlimages/curl` is curl's own published image and is Alpine-based, so
/// one image covers both check kinds: `curl` for the HTTP form, BusyBox's
/// `nc` for the TCP form, and `/bin/sh` for the retry loop around either.
///
/// **By digest, not by tag** (`8.11.1`, whose manifest list this is). A tag
/// is mutable, so pinning to one would mean the same configuration could
/// start checking with a different image later — precisely what `ratect
/// doctor` warns users about, and a standard Ratect has to meet in the one
/// image it chooses *on the user's behalf*: they did not write this
/// reference and cannot review what it resolves to. The digest is the
/// multi-arch manifest list (`linux/386`, `amd64`, `arm64`, `ppc64le`), not
/// one platform's own manifest, so it resolves on every host Ratect ships a
/// binary for.
///
/// This pins *what* is pulled, not that it is trustworthy: Ratect verifies no
/// image signature, for this one or for any a user declares.
pub const EXTERNAL_HEALTH_CHECK_IMAGE: &str =
    "curlimages/curl@sha256:c1fe1679c34d9784c1b0d1e5f62ac0a79fca01fb6377cdd33e90473c6f9f9a69";

/// The prefix every generated external-health-check companion's name
/// carries — see [`external_health_check_container_name`].
const EXTERNAL_HEALTH_CHECK_PREFIX: &str = "ratect-health-check-";

/// The reserved name of the companion container generated for a container's
/// [`ExternalHealthCheck`]. Deterministic, so the same config always
/// produces the same graph, and rejected as a collision by
/// `expand_external_health_checks` if the project declares a container of
/// its own under it.
pub fn external_health_check_container_name(container: &str) -> String {
    format!("{EXTERNAL_HEALTH_CHECK_PREFIX}{container}")
}

/// Checks a container's readiness *from outside it*, for an image with no
/// shell and no check tooling of its own — a distroless or `scratch` build,
/// where the only way to satisfy [`HealthCheckConfig`] is to bloat the image
/// with a `curl` that exists solely to be health-checked with.
///
/// **A separate field from [`HealthCheckConfig`] because it is a separate
/// concept, not a second spelling of one.** `health_check` *is* Docker's own
/// `HEALTHCHECK`: Ratect hands it to the daemon, which owns the schedule, the
/// `starting`/`healthy`/`unhealthy` state machine and the re-running for the
/// container's whole lifetime. This is closer to a Kubernetes **readiness**
/// check — an external observer asking "can this be used yet?" once, from
/// outside, with no opinion about the container's own health afterwards.
/// (Ratect has no equivalent of a *liveness* check at all, in either form.)
///
/// That is also why folding this into `health_check` under a `type` tag was
/// rejected: the three field names the two share — `interval`, `retries`,
/// `timeout` — do not quite share meanings. Docker's `retries` counts
/// *consecutive failures before flipping to unhealthy*, cushioned by a
/// `start_period` that has no meaning here; this one counts *attempts*. An
/// omitted value there inherits the image's own; here there is no image to
/// inherit from, so [`ExternalHealthCheck::DEFAULT_INTERVAL`] and its
/// siblings apply. One field would have had to document each of those three
/// names twice over.
///
/// Config-level sugar over `run_to_completion` ([`Container::run_to_completion`],
/// ratect#97), not a second readiness mechanism: a container declaring this
/// gets a generated companion container ([`external_health_check_container_name`])
/// that loops the check and exits 0 or non-zero, and every dependent of the
/// checked container gains that companion as a dependency too. The engine
/// learns only two things from it: to skip the checked container's own
/// health wait (ratect#269), and to narrate the companion's verdict as the
/// checked container's (`reports_readiness_for`). See
/// `expand_external_health_checks` for the rest.
///
/// The check runs over the project's own Docker network, reaching the
/// checked container by its container-config name (its network alias), so
/// nothing has to be published to the host and two isolated instances of one
/// project — concurrent CI jobs on a single host — never contend for a port.
///
/// `ratect`-native only: a YAML-declared container may not use it, whichever
/// project includes it (ratect#214; see
/// `reject_native_fields`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    try_from = "ExternalHealthCheckFields",
    into = "ExternalHealthCheckFields"
)]
pub struct ExternalHealthCheck {
    /// What is actually checked — an HTTP request or a bare TCP connection.
    pub kind: ExternalHealthCheckKind,
    /// How long to wait between attempts. Unlike [`HealthCheckConfig`]'s own
    /// `interval`, there is no image to inherit an omitted value from, so
    /// Ratect supplies its own default
    /// ([`ExternalHealthCheck::DEFAULT_INTERVAL`]).
    #[serde(default, with = "duration_string")]
    pub interval: Option<std::time::Duration>,
    /// How many attempts to make before giving up and failing the task —
    /// the same meaning [`HealthCheckConfig::retries`] has, counted the same
    /// way. Defaults to [`ExternalHealthCheck::DEFAULT_RETRIES`].
    pub retries: Option<u32>,
    /// How long one attempt may take before it counts as a failure.
    /// Defaults to [`ExternalHealthCheck::DEFAULT_TIMEOUT`].
    #[serde(default, with = "duration_string")]
    pub timeout: Option<std::time::Duration>,
}

/// The two kinds of [`ExternalHealthCheck`], selected by its `type` field —
/// the same tagged-object idiom [`VolumeMount`] uses, for the same reason:
/// one shape per entry, with the accepted types named in the error when the
/// tag is something else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalHealthCheckKind {
    /// `type = "http"`: request `path` on `port` and compare the response's
    /// status code against `expected_status`.
    Http {
        port: u16,
        path: String,
        expected_status: u16,
    },
    /// `type = "tcp"`: open a connection to `port` and close it again.
    /// Everything a check can assert without knowing the protocol.
    Tcp { port: u16 },
}

impl ExternalHealthCheck {
    /// Applied when `interval` is omitted. Deliberately not Docker's own 30s
    /// `HEALTHCHECK` default: nothing *inherits* here (there is no image to
    /// take a value from), so this is a value Ratect chooses outright, and a
    /// service that is ready in two seconds should not be waited on for
    /// thirty.
    pub const DEFAULT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
    /// Applied when `retries` is omitted. With [`Self::DEFAULT_INTERVAL`]
    /// that is about thirty seconds of *waiting* before a check is declared
    /// failed — plus however long the attempts themselves take, which for a
    /// service that never answers at all is [`Self::DEFAULT_TIMEOUT`] each.
    pub const DEFAULT_RETRIES: u32 = 30;
    /// Applied when `timeout` is omitted.
    pub const DEFAULT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

    /// The `sh -c` script the companion container runs, as a `command`
    /// string for [`Container::command`] — already tokenizer-quoted, since
    /// that field is split by `docker.rs`'s `tokenize_command_line` rather
    /// than by a shell.
    ///
    /// The whole script is wrapped in **single** quotes, which that
    /// tokenizer takes completely literally, so the script itself uses
    /// double quotes throughout and contains no `'` of its own. That is what
    /// makes `path` interpolation safe, and why
    /// [`validate_external_health_check_path`] rejects a path that could
    /// introduce one.
    ///
    /// The first attempt is made immediately rather than after `interval`
    /// elapses — Docker's in-container checks wait first, but there is no
    /// third `starting` state to occupy here, and a container that is
    /// already up should not be waited on for nothing.
    fn command(&self, container: &str) -> String {
        let retries = self.retries.unwrap_or(Self::DEFAULT_RETRIES);
        let interval = self.interval.unwrap_or(Self::DEFAULT_INTERVAL);
        let timeout = self.timeout.unwrap_or(Self::DEFAULT_TIMEOUT);
        let interval = format_seconds(interval);
        let (attempt, failure) = match &self.kind {
            ExternalHealthCheckKind::Http {
                port,
                path,
                expected_status,
            } => (
                format!(
                    "code=$(curl -s -o /dev/null -w %{{http_code}} -m {} \"http://{container}:{port}{path}\"); \
                     if [ \"$code\" = \"{expected_status}\" ]; then exit 0; fi",
                    format_seconds(timeout)
                ),
                format!(
                    "echo \"last status $code from http://{container}:{port}{path} after \
                     {retries} attempt(s), wanted {expected_status}\" >&2"
                ),
            ),
            // `nc -w` is whole seconds only, and reads 0 as "no timeout" —
            // so a sub-second `timeout` rounds *up* to 1 rather than
            // truncating into a check that can never time out.
            ExternalHealthCheckKind::Tcp { port } => (
                format!(
                    "if nc -z -w {} {container} {port}; then exit 0; fi",
                    timeout.as_secs().max(1)
                ),
                format!(
                    "echo \"no TCP connection to {container}:{port} after {retries} \
                     attempt(s)\" >&2"
                ),
            ),
        };
        format!(
            "-c 'i=0; while [ \"$i\" -lt {retries} ]; do \
             if [ \"$i\" -gt 0 ]; then sleep {interval}; fi; {attempt}; i=$((i+1)); done; \
             {failure}; exit 1'"
        )
    }
}

/// A duration as a plain number of seconds for BusyBox `sleep`/curl `-m`,
/// both of which accept a fraction. Trimmed to whole seconds where it is
/// one, so the generated script reads as `sleep 1` rather than `sleep 1.000`.
///
/// A non-zero duration never formats as `0`, whatever the rounding would
/// otherwise do with it: `curl -m 0` is not an immediate timeout but *no*
/// timeout, so a `timeout = "1ns"` that rounded down would produce a check
/// that can hang forever — the opposite of what was asked for. (A zero
/// duration can't reach here: `expand_external_health_checks` rejects one.)
fn format_seconds(duration: std::time::Duration) -> String {
    const SMALLEST: &str = "0.001";
    if duration.subsec_nanos() == 0 {
        duration.as_secs().to_string()
    } else if duration < std::time::Duration::from_millis(1) {
        SMALLEST.to_string()
    } else {
        format!("{:.3}", duration.as_secs_f64())
    }
}

/// The flat, tagged form [`ExternalHealthCheck`] is written in and parsed
/// from — one struct rather than a hand-written `Visitor`, so
/// `deny_unknown_fields` and the per-field duration parsing are still
/// derived; the `type`-dependent rules (which fields belong to which form,
/// and what they default to) are the `TryFrom` below.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExternalHealthCheckFields {
    r#type: String,
    port: u16,
    path: Option<String>,
    expected_status: Option<u16>,
    #[serde(default, with = "duration_string")]
    interval: Option<std::time::Duration>,
    retries: Option<u32>,
    #[serde(default, with = "duration_string")]
    timeout: Option<std::time::Duration>,
}

impl TryFrom<ExternalHealthCheckFields> for ExternalHealthCheck {
    type Error = String;

    fn try_from(fields: ExternalHealthCheckFields) -> std::result::Result<Self, Self::Error> {
        let kind = match fields.r#type.as_str() {
            "http" => ExternalHealthCheckKind::Http {
                port: fields.port,
                path: fields.path.unwrap_or_else(|| "/".to_string()),
                expected_status: fields.expected_status.unwrap_or(200),
            },
            "tcp" => {
                // Accepting these on a `tcp` check would read as though the
                // path were being requested, and silently check nothing of
                // the sort.
                if fields.path.is_some() {
                    return Err(
                        "Field 'path' is only permitted for an 'http' external health check."
                            .to_string(),
                    );
                }
                if fields.expected_status.is_some() {
                    return Err("Field 'expected_status' is only permitted for an 'http' \
                     external health check."
                        .to_string());
                }
                ExternalHealthCheckKind::Tcp { port: fields.port }
            }
            other => {
                return Err(format!(
                    "Unknown external health check type '{}'. It must be 'http' or 'tcp'.",
                    printable(other)
                ))
            }
        };
        Ok(ExternalHealthCheck {
            kind,
            interval: fields.interval,
            retries: fields.retries,
            timeout: fields.timeout,
        })
    }
}

impl From<ExternalHealthCheck> for ExternalHealthCheckFields {
    fn from(check: ExternalHealthCheck) -> Self {
        let (r#type, port, path, expected_status) = match check.kind {
            ExternalHealthCheckKind::Http {
                port,
                path,
                expected_status,
            } => ("http", port, Some(path), Some(expected_status)),
            ExternalHealthCheckKind::Tcp { port } => ("tcp", port, None, None),
        };
        ExternalHealthCheckFields {
            r#type: r#type.to_string(),
            port,
            path,
            expected_status,
            interval: check.interval,
            retries: check.retries,
            timeout: check.timeout,
        }
    }
}

/// One entry in a container's `setup_commands` list: a command run inside
/// the started container after it becomes healthy but before its dependents
/// start. Runs with the container's own environment and user/group.
/// Tokenized into literal argv the same way `command`/`entrypoint` are (see
/// `tokenize_command_line` in `docker.rs`), and checked when the file loads
/// the same way — no shell involved, matching Batect's own
/// `SetupCommand.command` (typed `Command`, the same
/// type as `Container.command`/`entrypoint`, and passed to Docker's exec API
/// as already-parsed argv — confirmed by reading
/// `RunContainerSetupCommandsStepRunner.runSetupCommand`, not assumed from
/// Batect's docs). A command relying on shell operators (`&&`, `$VAR`
/// expansion, etc.) needs an explicit `sh -c '...'` wrapper, same as
/// `command`/`entrypoint`.
///
/// The first paragraph above is what the generated JSON schemas describe,
/// *both* of them — so it stays true of a `batect.yml`, where [`Self::run_in`]
/// (the one way a setup command runs somewhere other than the container
/// declaring it) is rejected outright. That divergence is documented on the
/// field itself, which the compat schema skips.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupCommand {
    /// The command to run, tokenized into arguments rather than run through
    /// a shell — wrap it in `sh -c '...'` to use shell operators.
    pub command: String,
    /// Falls back to the container's effective `working_directory` when
    /// omitted — its own ([`Container::working_directory`]), as overridden
    /// by the task's `run.working_directory` for the task's own container
    /// or by a `customise` entry for a dependency — and then to the image's
    /// own default when none is set. Matching what Batect does (ratect#271;
    /// Batect's own docs say the task-level override is ignored, but its
    /// code applies it).
    ///
    /// The first paragraph is what the *compat* schema describes, where it
    /// is the whole truth. Under [`Self::run_in`] the fallback is the
    /// **target** container's `working_directory`, not the declaring
    /// container's — and comes from Docker rather than from here (see that
    /// field). `schema::make_native` corrects the native schema's
    /// description to say so, the same way it corrects `Include`'s `path`.
    pub working_directory: Option<String>,
    /// Runs this command inside another container instead of the one that
    /// declares it — for a setup step whose tooling lives in a different
    /// image, such as seeding a database from a client container the
    /// database's own image has no room for. Must name one of the declaring
    /// container's own `dependencies`, or the declaring container itself
    /// (which is what omitting it means). `ratect`-native only — a
    /// YAML-declared container may not use it, whichever project includes it
    /// (ratect#214; see `reject_native_fields`).
    ///
    /// The dependency restriction is what makes the ordering safe, and it is
    /// load-bearing rather than merely tidy: a dependency has already been
    /// through its own full readiness gate by the time the declaring
    /// container's setup commands run, so the target is guaranteed to exist
    /// and be running. A sibling has no ordering edge to this container at
    /// all, and a *dependent* structurally cannot have started yet — either
    /// would be a race. Validated in `validate_setup_command_targets`,
    /// after `resolve_extends`, so an inherited `dependencies` list counts.
    ///
    /// Deliberately the *container's* own `dependencies` and not a task's:
    /// a task-level `dependencies` entry does order the target ahead of that
    /// task's own container, but only for that one task, and a container is
    /// not owned by one task — the same one used as an ordinary dependency
    /// elsewhere would have no such ordering. Accepting it would make
    /// whether a config is sound depend on which task you run. Declaring the
    /// dependency on the container is how you make it hold everywhere.
    ///
    /// A command with this set runs with the **target** container's own
    /// environment, user and working directory, all three inherited from
    /// that container by Docker's own `exec` rather than passed explicitly
    /// (the declaring container's resolved values would be the wrong ones to
    /// send somewhere else). `working_directory` above still overrides.
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub run_in: Option<String>,
}

/// Parses Batect's duration string format (itself Go-style): one or more
/// `<number><unit>` components (`ns`, `us`/`µs`/`μs`, `ms`, `s`, `m`, `h`),
/// numbers optionally fractional, or a bare `0` — e.g. `"2s"`, `"1m30s"`,
/// `"1.5h"`, `"500ms"`, `"0"`. Ported from Batect's `DurationSerializer`,
/// except that a non-zero negative duration, which Batect loads, is
/// rejected here — Docker's API can't take one anyway, and rejecting it at
/// config-load time gives a far clearer error. A negative zero (`"-0s"`)
/// is still zero, and loads as Batect's does.
pub fn parse_duration(text: &str) -> Result<std::time::Duration> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let total_nanos = parse_unsigned_duration_nanos(text, unsigned)?;
    // Checked before rounding, so a negative that rounds to zero
    // nanoseconds is still refused rather than loading as zero.
    if negative && total_nanos > 0.0 {
        anyhow::bail!(
            "The duration '{}' is negative. Durations must be positive.",
            printable(text)
        )
    }
    Ok(std::time::Duration::from_nanos(total_nanos.round() as u64))
}

/// [`parse_duration`]'s grammar, past any sign: `unsigned`'s total in
/// nanoseconds, with errors naming `text`, the value as written.
fn parse_unsigned_duration_nanos(text: &str, unsigned: &str) -> Result<f64> {
    let invalid = || anyhow::anyhow!("The value '{}' is not a valid duration.", printable(text));

    if unsigned == "0" {
        return Ok(0.0);
    }

    let mut remaining = unsigned;
    let mut total_nanos = 0.0f64;

    if remaining.is_empty() {
        return Err(invalid());
    }

    while !remaining.is_empty() {
        let number_len = remaining
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(remaining.len());
        let number_str = &remaining[..number_len];
        // Batect's grammar: digits with at most one dot and at least one
        // digit somewhere (`2`, `2.`, `2.5`, `.5` — but never `.` alone).
        if !number_str.chars().any(|c| c.is_ascii_digit()) || number_str.matches('.').count() > 1 {
            return Err(invalid());
        }
        // Batect's message is the bare `invalid` one; this says why, since
        // an unquoted `interval: 5` in a YAML file is an easy one to write.
        if number_len == remaining.len() {
            anyhow::bail!(
                "The value '{}' is not a valid duration: '{}' has no unit, such as 's' or 'ms'.",
                printable(text),
                printable(number_str)
            );
        }
        let number: f64 = number_str.parse().map_err(|_| invalid())?;

        // Two-character units listed before their one-character prefixes,
        // so `ms` isn't misread as `m`.
        const UNITS: &[(&str, f64)] = &[
            ("ns", 1.0),
            ("us", 1e3),
            ("µs", 1e3),
            ("μs", 1e3),
            ("ms", 1e6),
            ("s", 1e9),
            ("m", 60e9),
            ("h", 3600e9),
        ];
        let unit_str = &remaining[number_len..];
        let (unit, multiplier) = UNITS
            .iter()
            .find(|(unit, _)| unit_str.starts_with(unit))
            .ok_or_else(invalid)?;

        total_nanos += number * multiplier;
        remaining = &unit_str[unit.len()..];
    }

    Ok(total_nanos)
}

/// Serde adapter for `Option<Duration>` fields holding Batect duration
/// strings — see [`parse_duration`]. Serializes back as whole nanoseconds
/// (`"...ns"`), which the same format round-trips exactly.
mod duration_string {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        value: &Option<std::time::Duration>,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match value {
            Some(duration) => serializer.serialize_str(&format!("{}ns", duration.as_nanos())),
            None => serializer.serialize_none(),
        }
    }

    /// In a YAML file an unquoted `interval: 0` reaches `parse_duration` as
    /// the text `"0"` — `crate::yaml` reads a plain scalar as written when a
    /// string is asked for.
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Option<std::time::Duration>, D::Error> {
        match Option::<String>::deserialize(deserializer)? {
            Some(text) => super::parse_duration(&text)
                .map(Some)
                .map_err(serde::de::Error::custom),
            None => Ok(None),
        }
    }
}

/// Runs this container as the host's own user/group instead of whatever the
/// image defaults to (see the load-time validation of `home_directory` and
/// `TaskEngine::resolve_user_mapping`). `home_directory` is required
/// when `enabled` is `true` (and rejected otherwise) — Ratect never guesses
/// one, matching Batect.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunAsCurrentUser {
    /// Whether to run as the host's own user. Defaults to false, as in
    /// Batect.
    #[serde(default)]
    pub enabled: bool,
    /// The home directory to create inside the container for that user.
    /// Must be an absolute path; it's a path inside the container, so it's
    /// never resolved against anything on the host. Used as written, never an
    /// expression, as in Batect.
    pub home_directory: Option<String>,
}

/// `serde` `deserialize_with` for [`Container::run_as_current_user`]. A TOML
/// file may not set the field whatever it wrote there, and this is where it
/// finds out: anything is taken as present, and
/// `ConfigFormat::reject_run_as_current_user_in_toml` refuses it once the
/// container's name is known, so a mistyped key can't turn that refusal into
/// a complaint about a field that no longer exists.
fn deserialize_run_as_current_user<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<RunAsCurrentUser>, D::Error> {
    if reading_batect_format() {
        return Option::<RunAsCurrentUser>::deserialize(deserializer);
    }
    serde::de::IgnoredAny::deserialize(deserializer)?;
    Ok(Some(RunAsCurrentUser {
        enabled: false,
        home_directory: None,
    }))
}

/// A single port or a range of consecutive ports (`from..=to`; `from == to`
/// for a single port). Ported from Batect's own `PortRange`: `from` must be
/// positive, and `from <= to`. Batect matches the raw text against
/// `(\d+)(-(\d+))?`; this accepts more, each as the port it denotes — a
/// leading `+` (`parse`'s `u16` parsing takes one), and an unquoted YAML hex
/// or octal integer (`0x50`), which the YAML layer resolves before
/// `visit_u64`/`visit_i64` see it. A divergence recorded in
/// `docs/differences-from-batect.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortRange {
    pub from: u16,
    pub to: u16,
}

impl PortRange {
    /// Parses `"port"` or `"from-to"`. Ported from Batect's
    /// `PortRange.parse`, with its messages, but not its accept-set: a
    /// leading `+` on either half parses here (see the type's own doc).
    pub fn parse(value: &str) -> Result<Self> {
        let invalid = || {
            anyhow::anyhow!(
                "Port range '{}' is invalid. It must be in the form 'port' or 'from-to' \
                 and each port must be a positive integer.",
                printable(value)
            )
        };
        let (from_str, to_str) = value.split_once('-').unwrap_or((value, value));
        let from: u16 = from_str.parse().map_err(|_| invalid())?;
        let to: u16 = to_str.parse().map_err(|_| invalid())?;
        if from == 0 {
            anyhow::bail!(
                "Port range '{}' is invalid. Ports must be positive integers.",
                printable(value)
            );
        }
        if from > to {
            anyhow::bail!(
                "Port range '{}' is invalid. Port range limits must be given in ascending \
                 order.",
                printable(value)
            );
        }
        Ok(Self { from, to })
    }

    /// How many ports this range covers — `1` for a single port.
    pub fn size(&self) -> u32 {
        (self.to as u32 - self.from as u32) + 1
    }
}

impl std::fmt::Display for PortRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.from == self.to {
            write!(f, "{}", self.from)
        } else {
            write!(f, "{}-{}", self.from, self.to)
        }
    }
}

impl<'de> Deserialize<'de> for PortRange {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct PortRangeVisitor;

        impl serde::de::Visitor<'_> for PortRangeVisitor {
            type Value = PortRange;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a port number or a port range in the form 'from-to'")
            }

            fn visit_str<E>(self, v: &str) -> std::result::Result<PortRange, E>
            where
                E: serde::de::Error,
            {
                PortRange::parse(v).map_err(serde::de::Error::custom)
            }

            fn visit_u64<E>(self, v: u64) -> std::result::Result<PortRange, E>
            where
                E: serde::de::Error,
            {
                PortRange::parse(&v.to_string()).map_err(serde::de::Error::custom)
            }

            fn visit_i64<E>(self, v: i64) -> std::result::Result<PortRange, E>
            where
                E: serde::de::Error,
            {
                PortRange::parse(&v.to_string()).map_err(serde::de::Error::custom)
            }
        }

        deserializer.deserialize_any(PortRangeVisitor)
    }
}

/// A single port as an integer, a range as its `"from-to"` string — the two
/// spellings [`Deserialize`] reads back.
impl Serialize for PortRange {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        if self.from == self.to {
            serializer.serialize_u16(self.from)
        } else {
            serializer.collect_str(self)
        }
    }
}

/// A `ports` entry: publishes `local` (a container's `container` port, or
/// range) to the host. Accepts either Batect form — a
/// `"local:container[/protocol]"` string (`parse_string`) or an expanded
/// object (`{local, container, protocol}`, via [`Deserialize`]) — and
/// validates `local`/`container` cover the same number of ports at
/// construction time either way, matching Batect's own
/// `PortMappingConfigSerializer.validateDeserializedObject`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortMapping {
    pub local: PortRange,
    pub container: PortRange,
    pub protocol: String,
}

impl PortMapping {
    fn new(local: PortRange, container: PortRange, protocol: String) -> Result<Self> {
        if local.size() != container.size() {
            let ports = |range: PortRange| match range.size() {
                1 => "1 port".to_string(),
                size => format!("{size} ports"),
            };
            anyhow::bail!(
                "Port mapping definition is invalid. The local port range has {} and the \
                 container port range has {}, but the ranges must be the same size.",
                ports(local),
                ports(container)
            );
        }
        Ok(Self {
            local,
            container,
            protocol,
        })
    }

    /// Parses `"local:container"`, `"local:container/protocol"`,
    /// `"from-to:from-to"`, or `"from-to:from-to/protocol"` (protocol
    /// defaults to `tcp`). Parses as Batect's
    /// `PortMappingConfigSerializer.deserializeFromString` does, but a side
    /// [`PortRange::parse`] refuses reports that range's own error, where
    /// Batect rewraps it in this function's mapping-level message — a
    /// wording divergence recorded under "Load errors" in
    /// `docs/differences-from-batect.md`.
    fn parse_string(value: &str) -> Result<Self> {
        let invalid = || {
            anyhow::anyhow!(
                "Port mapping definition '{}' is invalid. It must be in the form \
                 'local:container', 'local:container/protocol', 'from-to:from-to' or \
                 'from-to:from-to/protocol' and each port must be a positive integer.",
                printable(value)
            )
        };
        if value.is_empty() {
            anyhow::bail!("Port mapping definition cannot be empty.");
        }
        let (local, rest) = value.split_once(':').ok_or_else(invalid)?;
        let (container, protocol) = match rest.split_once('/') {
            Some((container, protocol)) => (container, protocol),
            None => (rest, "tcp"),
        };
        if local.is_empty() || container.is_empty() || protocol.is_empty() {
            return Err(invalid());
        }

        let local = PortRange::parse(local)?;
        let container = PortRange::parse(container)?;
        Self::new(local, container, protocol.to_string())
    }

    /// Expands this mapping into concrete `(local_port, container_port,
    /// protocol)` triples — more than one when `local`/`container` are
    /// ranges, zipped by position (e.g. `8000-8002:9000-9002` becomes
    /// `8000->9000`, `8001->9001`, `8002->9002`). `local.size() ==
    /// container.size()` is already guaranteed by construction (`new`),
    /// never checked again here.
    pub fn expand(&self) -> Vec<(u16, u16, String)> {
        (0..self.local.size())
            .map(|i| {
                (
                    self.local.from + i as u16,
                    self.container.from + i as u16,
                    self.protocol.clone(),
                )
            })
            .collect()
    }
}

impl<'de> Deserialize<'de> for PortMapping {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct PortMappingVisitor;

        impl<'de> serde::de::Visitor<'de> for PortMappingVisitor {
            type Value = PortMapping;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(
                    "a port mapping string ('local:container[/protocol]') or an object with \
                     'local'/'container'/'protocol' fields",
                )
            }

            fn visit_str<E>(self, v: &str) -> std::result::Result<PortMapping, E>
            where
                E: serde::de::Error,
            {
                PortMapping::parse_string(v).map_err(serde::de::Error::custom)
            }

            fn visit_map<A>(self, map: A) -> std::result::Result<PortMapping, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct PortMappingFields {
                    local: PortRange,
                    container: PortRange,
                    #[serde(default, deserialize_with = "present")]
                    protocol: Option<String>,
                }
                let PortMappingFields {
                    local,
                    container,
                    protocol,
                } = object_fields(map)?;
                let protocol = protocol.unwrap_or_else(|| "tcp".to_string());
                PortMapping::new(local, container, protocol).map_err(serde::de::Error::custom)
            }
        }

        deserializer.deserialize_any(PortMappingVisitor)
    }
}

/// Always the object form: the only one `ratect.toml`'s schema admits, and
/// the one `config convert` therefore writes. `protocol` is written even
/// when it's the default `tcp`, since the model doesn't record whether it
/// was given.
impl Serialize for PortMapping {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("local", &self.local)?;
        map.serialize_entry("container", &self.container)?;
        map.serialize_entry("protocol", &self.protocol)?;
        map.end()
    }
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// Absent for a task that only exists to chain `prerequisites` together
    /// — validated when the file loads to require at least one of
    /// `run`/`prerequisites`, matching Batect. A
    /// `run`-less task's prerequisites still execute; there's just no
    /// container of the task's own to run afterwards — see
    /// `TaskEngine::run_task_internal`.
    pub run: Option<TaskRun>,
    /// Other tasks to run to completion, in order, before this one. At
    /// least one of `run` or `prerequisites` is required.
    pub prerequisites: Option<Vec<String>>,
    /// Sidecar containers scoped to this task specifically — distinct from
    /// [`Container::dependencies`], which every task using that container
    /// picks up. Unioned with the task's own container's `dependencies` when
    /// resolving what to start alongside it — see
    /// `TaskEngine::run_task_internal`. Requires `run` (validated when the
    /// file loads, matching Batect) and can't name `run.container` itself.
    pub dependencies: Option<Vec<String>>,
    /// Free-text shown next to the task's name in `--list-tasks` output —
    /// see [`format_task_list`].
    pub description: Option<String>,
    /// Groups this task under a heading in `--list-tasks` output, together
    /// with every other task sharing the same `group` — see
    /// [`format_task_list`]. An empty `group` is the same as none. Purely a
    /// display grouping; has no effect on execution order or prerequisites.
    pub group: Option<String>,
    /// Per-task overrides for a *non-main* container used somewhere in this
    /// task's own container graph (a task-level or container-level
    /// dependency, at any depth) — keyed by container name. Can't target
    /// `run.container` itself (set the equivalent property on `run`
    /// instead) or a container outside this task's graph; both are rejected
    /// when the file loads. Batect rejects the first at load too, but the
    /// second only when that task runs.
    ///
    /// Only the paragraph above becomes the generated schemas' description,
    /// which is why the two rejections' own homes are named here rather than
    /// there: the main-container one in `check_values`, the
    /// outside-the-graph one in
    /// `reject_customisations_outside_the_task_graph`, which runs after
    /// `extends` because membership depends on `dependencies` a container
    /// can inherit. Applied in `TaskEngine::ensure_container_created`.
    pub customise: Option<IndexMap<String, TaskContainerCustomisation>>,
}

/// One entry in a task's `customise` map — see [`Task::customise`].
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskContainerCustomisation {
    /// Merged with the container's own `environment` (see
    /// [`Container::environment`]): the container's values apply first, and
    /// this overrides them on a key collision — same precedence as
    /// [`TaskRun::environment`] over the main container's.
    #[serde(default, deserialize_with = "deserialize_scalar_string_map")]
    pub environment: Option<HashMap<String, String>>,
    /// *Added* to the container's own `ports`, not an override — same
    /// union semantics as [`TaskRun::ports`].
    pub ports: Option<Vec<PortMapping>>,
    /// Overrides the container's own `working_directory` — same semantics
    /// as [`TaskRun::working_directory`].
    pub working_directory: Option<String>,
}

/// One entry in `services`: a **service group**, a named set of the
/// project's containers brought up together by `ratect services up` and
/// taken down together. Composition only: each member is a
/// container declared under `containers`, started as a task's dependency is,
/// so its own `dependencies`, health check and setup commands apply.
/// Native-only: a Batect-format (YAML) file can't declare one.
///
/// What a group is once brought up — a service instance, owned by no
/// process — is decisions/0026.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceGroup {
    /// The group's members, by container name. At least one, each at most
    /// once. The containers they depend on are started with them and taken
    /// down with them, but only a member's exit counts towards
    /// `exit_condition` and `exit_code_from`.
    pub containers: Vec<String>,
    /// When `services up` takes the group down on its own: once any member
    /// has stopped, or once every member has. Defaults to `all_stopped`.
    #[serde(default)]
    pub exit_condition: ExitCondition,
    /// Whose exit code `services up` exits with once the exit condition is
    /// met. Defaults to `first_non_zero`.
    #[serde(default)]
    pub exit_code_from: ExitCodeRule,
}

/// When `services up` takes a service group down on its own.
///
/// [`ServiceGroup::exit_condition`]'s type.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitCondition {
    /// The first member to stop ends the group; the rest are stopped.
    AnyStopped,
    /// The group ends once every member has stopped, as `docker compose up`
    /// does.
    #[default]
    AllStopped,
}

/// Whose exit code `services up` exits with: `"first_non_zero"`,
/// `"first_to_exit"`, or `{ container = "<member>" }`.
///
/// [`ServiceGroup::exit_code_from`]'s type.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitCodeRule {
    /// The first non-zero exit code a member exits with of its own accord,
    /// or 0 if none did. A member `services up` stopped itself, once the
    /// exit condition was met, isn't counted.
    #[default]
    FirstNonZero,
    /// The exit code of the member that stopped first.
    FirstToExit,
    /// This member's exit code, whenever it stopped — even when `services up`
    /// stopped it.
    Container(String),
}

/// Returns `root` plus every container name transitively reachable from it
/// via `dependencies` — the full set of containers that will share one
/// task's network. Used both as the `no_proxy` "these are local, don't
/// proxy traffic to them" exemption list passed to
/// `proxy::proxy_environment_variables`, and to validate a `customise`
/// entry actually names a container that's part of the task (see
/// `reject_customisations_outside_the_task_graph`, which has to run after
/// `extends` for exactly the reason this function walks `dependencies`).
///
/// `task_dependencies` (a task's own task-level `dependencies` — sidecars
/// scoped to this one task, distinct from `root`'s own container-level
/// `dependencies`) are unioned in at the root only, matching Batect's
/// `taskDependencies = task.dependsOnContainers + taskContainer.dependencies`
/// — each one's *own* container-level `dependencies` still resolve
/// transitively from there, same as any other dependency.
///
/// Visited-set-guarded so a config cycle can't hang this pure walk — real
/// cycle detection (which actually rejects a cycle as a user-facing error)
/// still happens separately, in `engine.rs`'s `build_dependency_graph`.
pub fn container_names_in_task<'a>(
    container: impl Fn(&str) -> Option<&'a Container>,
    root: &str,
    task_dependencies: Option<&[String]>,
) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    let mut stack = vec![root.to_string()];
    stack.extend(task_dependencies.into_iter().flatten().cloned());
    while let Some(name) = stack.pop() {
        if !names.insert(name.clone()) {
            continue;
        }
        if let Some(dependencies) = container(&name).and_then(|c| c.dependencies.as_ref()) {
            stack.extend(dependencies.iter().cloned());
        }
    }
    names
}

/// Formats `--list-tasks` output for `--output quiet`: one task per line,
/// sorted by name, as `name` alone or `name<TAB>description` (the tab only
/// present when the task has a non-blank description) — no header, no
/// grouping, nothing else, so the output is machine-parsable. Every line,
/// the last included, ends in a newline, so a project with no tasks is the
/// empty string: the whole output, written as is. An exact port of Batect's
/// own `ListTasksCommand.printMachineReadableFormat`.
pub fn format_task_list_quiet(tasks: &IndexMap<String, Task>) -> Text {
    let mut names: Vec<_> = tasks.keys().collect();
    names.sort();
    Text::join(
        names
            .into_iter()
            .map(|name| match non_blank(tasks[name].description.as_deref()) {
                Some(description) => crate::text!("{}\t{}\n", name, description),
                None => crate::text!("{}\n", name),
            }),
        "",
    )
}

/// Formats `--list-tasks` output: every task's name (and `description`,
/// unless blank) under a `Tasks in {project_name}:` header, every line
/// ending in a newline — the whole output, written as is. Groups tasks under a
/// `{group}:` heading — with a task that declares no `group`, or an empty
/// one, falling into a trailing `Ungrouped tasks:` bucket — but only once
/// *some* task in the project actually declares a non-empty one; a project
/// with no `group` usage at all (the common case, and Ratect's pre-0.14.0
/// behavior) stays a single flat list with no extra headings. Matches
/// Batect's own `ListTasksCommand` human-readable format in its grouping
/// and order — groups sorted alphabetically with the ungrouped bucket last,
/// tasks sorted alphabetically within a group — but not its header: Batect
/// opens a flat list with `Available tasks:` and a grouped one with its
/// first group heading, a divergence recorded in
/// `docs/differences-from-batect.md`.
pub fn format_task_list(project_name: &str, tasks: &IndexMap<String, Task>) -> Text {
    let mut lines = vec![crate::text!("Tasks in {}:", project_name)];

    if tasks.values().all(|task| listed_group(task).is_none()) {
        let mut names: Vec<_> = tasks.keys().collect();
        names.sort();
        for name in names {
            lines.push(format_task_line(name, tasks[name].description.as_deref()));
        }
        lines.push(Text::default());
        return Text::join(lines, "\n");
    }

    let mut groups: HashMap<Option<&str>, Vec<&String>> = HashMap::new();
    for (name, task) in tasks {
        groups.entry(listed_group(task)).or_default().push(name);
    }
    for names in groups.values_mut() {
        names.sort();
    }

    let mut group_keys: Vec<_> = groups.keys().copied().collect();
    group_keys.sort_by(|a, b| match (a, b) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(a), Some(b)) => a.cmp(b),
    });

    lines.push(Text::default());
    for (i, key) in group_keys.iter().enumerate() {
        lines.push(match key {
            Some(name) => crate::text!("{}:", name),
            None => Text::raw("Ungrouped tasks:"),
        });
        for name in &groups[key] {
            lines.push(format_task_line(name, tasks[*name].description.as_deref()));
        }
        if i + 1 < group_keys.len() {
            lines.push(Text::default());
        }
    }

    lines.push(Text::default());
    Text::join(lines, "\n")
}

/// The heading `task` is listed under, `None` being the ungrouped bucket. An
/// empty `group` is ungrouped too: Batect's `Task.group` defaults to `""`, so
/// it reads `group: ""` and an omitted `group` as the same value. Only the
/// exact empty string — Batect compares with `== ""`, not `isBlank`.
fn listed_group(task: &Task) -> Option<&str> {
    task.group.as_deref().filter(|group| !group.is_empty())
}

fn format_task_line(name: &str, description: Option<&str>) -> Text {
    match non_blank(description) {
        Some(description) => crate::text!("- {}: {}", name, description),
        None => crate::text!("- {}", name),
    }
}

/// A task's `description` only if it has something to show — Batect's
/// `isNotBlank` check, which both listing formats apply before printing one.
/// `str::trim` and Kotlin disagree only on a few control characters
/// (U+001C–U+001F, U+0085), a difference not worth matching.
fn non_blank(description: Option<&str>) -> Option<&str> {
    description.filter(|description| !description.trim().is_empty())
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRun {
    /// The container to run the task in, by name.
    pub container: String,
    /// Overrides the container's own `command` for this task's run
    /// specifically — see [`Container::command`]. If neither this nor the
    /// container's own `command` is set, the image's own default `CMD`
    /// runs instead — unless `-- ADDITIONAL_ARGS` are given, which replace
    /// it.
    pub command: Option<String>,
    /// Environment variables for this task's run specifically, merged over
    /// the container's own `environment` — see `Container::environment`.
    #[serde(default, deserialize_with = "deserialize_scalar_string_map")]
    pub environment: Option<HashMap<String, String>>,
    /// Additional port mappings for this task's run specifically —
    /// *added* to the container's own `ports` (a union, not an override:
    /// there's no concept of one replacing an entry from the other by
    /// container port, and a mapping identical to one already given is
    /// published once, matching Batect, which combines these as a `Set`).
    /// See [`Container::ports`].
    pub ports: Option<Vec<PortMapping>>,
    /// Overrides the container's own `working_directory` for this task's
    /// run specifically — see [`Container::working_directory`].
    pub working_directory: Option<String>,
    /// Overrides the container's own `entrypoint` for this task's run
    /// specifically — see [`Container::entrypoint`].
    pub entrypoint: Option<String>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigVariable {
    /// The value to use when `--config-var` doesn't supply one. Without a
    /// default, a task referring to this variable fails unless it's set.
    pub default: Option<String>,
    /// Recognized but inert — Batect surfaces this in its own generated
    /// docs/help output; Ratect has no such output to show one in, so it's
    /// accepted purely so a real Batect config using it doesn't fail to
    /// load under `deny_unknown_fields`.
    pub description: Option<String>,
}

/// One entry in a config file's top-level `include` list — either a local
/// file (a bare string path, or the expanded `{type: file, path: ...}`
/// object form, mirroring [`PortMapping`]'s string-or-object handling
/// above), or a Git bundle (`{type: git, repo, ref, path}`). A Git entry's
/// `path` is optional: when omitted, the bundle file is discovered by
/// [`ConfigFormat::bundle_candidates`] (format-dependent), so the default isn't baked in
/// here — the load doesn't yet know whether it's running in native or compat
/// mode.
#[derive(Debug, Clone)]
pub(crate) enum IncludeEntry {
    File {
        path: String,
    },
    Git {
        repo: crate::git_include::Remote,
        git_ref: String,
        path: Option<String>,
        /// Vouches for this bundle, letting its containers resolve host paths
        /// outside the usual containment — see [`crate::include_trust::Trust::host_paths`] and
        /// [decisions/0004](../../decisions/0004-git-include-host-path-trust.md).
        /// Honoured only when the file declaring this entry is one the project
        /// owner controls.
        allow_host_paths: bool,
        /// Lets this bundle declare `type: git` includes of its own, which is
        /// otherwise refused in the native format — see [`crate::include_trust::Trust::nested_git`].
        /// Honoured only when the file declaring this entry is one the project
        /// owner controls.
        ///
        /// `Option` because presence, not value, is what
        /// [`include_trust::check_dialect`] rejects in a Batect-format file:
        /// writing `false` there would otherwise look accepted while
        /// describing a gate that format doesn't have.
        allow_nested_git_includes: Option<bool>,
        /// The Ratect version this entry's author has reviewed the bundle
        /// against — its reviewed-for version, see
        /// [`crate::written_for::check_bundle`] and
        /// [decisions/0020](../../decisions/0020-bundle-records-its-written-for-version.md).
        /// Not a grant, so it counts in any TOML file declaring the entry.
        /// Kept as written; the check parses it. Native-only, like
        /// `allow_nested_git_includes`, so refused in a `.yml`.
        reviewed_ratect_version: Option<String>,
    },
}

/// Writes an entry the way the native format documents it — the object form,
/// with only what the entry sets: a local file's `path`; a Git include's
/// `type`, `repo` and `ref`, then `path`, `allow_host_paths`,
/// `allow_nested_git_includes` and `reviewed_ratect_version` only when set. The inverse of the
/// `Deserialize` below for everything that model keeps (a `type: file`
/// written out comes back as a bare `path`), which is what lets
/// [`crate::convert`] prove a converted file round-trips.
impl Serialize for IncludeEntry {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        match self {
            IncludeEntry::File { path } => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("path", path)?;
                map.end()
            }
            IncludeEntry::Git {
                repo,
                git_ref,
                path,
                allow_host_paths,
                allow_nested_git_includes,
                reviewed_ratect_version,
            } => {
                let mut map = serializer.serialize_map(None)?;
                map.serialize_entry("type", "git")?;
                map.serialize_entry("repo", repo)?;
                map.serialize_entry("ref", git_ref)?;
                if let Some(path) = path {
                    map.serialize_entry("path", path)?;
                }
                if *allow_host_paths {
                    map.serialize_entry("allow_host_paths", &true)?;
                }
                if let Some(nested) = allow_nested_git_includes {
                    map.serialize_entry("allow_nested_git_includes", nested)?;
                }
                if let Some(reviewed) = reviewed_ratect_version {
                    map.serialize_entry(crate::written_for::REVIEWED_FIELD, reviewed)?;
                }
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for IncludeEntry {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct IncludeEntryVisitor;

        impl<'de> serde::de::Visitor<'de> for IncludeEntryVisitor {
            type Value = IncludeEntry;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(
                    "an include path, or an object with 'path'/'type' fields (plus 'repo'/'ref' \
                     for a Git include)",
                )
            }

            fn visit_str<E>(self, v: &str) -> std::result::Result<IncludeEntry, E>
            where
                E: serde::de::Error,
            {
                Ok(IncludeEntry::File {
                    path: v.to_string(),
                })
            }

            fn visit_map<A>(self, map: A) -> std::result::Result<IncludeEntry, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct IncludeEntryFields {
                    #[serde(default, deserialize_with = "present")]
                    path: Option<String>,
                    #[serde(rename = "type", default, deserialize_with = "present")]
                    include_type: Option<String>,
                    #[serde(default, deserialize_with = "present")]
                    repo: Option<crate::git_include::Remote>,
                    #[serde(rename = "ref", default, deserialize_with = "present")]
                    git_ref: Option<String>,
                    #[serde(default, deserialize_with = "present")]
                    allow_host_paths: Option<bool>,
                    #[serde(default, deserialize_with = "present")]
                    allow_nested_git_includes: Option<bool>,
                    #[serde(default, deserialize_with = "present")]
                    reviewed_ratect_version: Option<String>,
                }
                let IncludeEntryFields {
                    path,
                    include_type,
                    repo,
                    git_ref,
                    allow_host_paths,
                    allow_nested_git_includes,
                    reviewed_ratect_version,
                } = object_fields(map)?;

                match include_type.as_deref() {
                    Some("git") => {
                        let repo = repo.ok_or_else(|| serde::de::Error::missing_field("repo"))?;
                        let git_ref =
                            git_ref.ok_or_else(|| serde::de::Error::missing_field("ref"))?;
                        // Left as `None` when omitted: the default bundle name
                        // depends on the load's format, unknown here.
                        Ok(IncludeEntry::Git {
                            repo,
                            git_ref,
                            path,
                            allow_host_paths: allow_host_paths.unwrap_or(false),
                            allow_nested_git_includes,
                            reviewed_ratect_version,
                        })
                    }
                    Some(other) if other != "file" => Err(serde::de::Error::custom(format!(
                        "Include type '{}' is not supported yet — only 'file' and 'git' \
                         includes are implemented.",
                        printable(other)
                    ))),
                    _ => {
                        if repo.is_some() || git_ref.is_some() {
                            return Err(serde::de::Error::custom(
                                "'repo' and 'ref' are only valid on a Git include",
                            ));
                        }
                        // A local file is always the project owner's own, so
                        // there's no containment to relax and nothing to vouch
                        // for — accepting the flag here would only suggest
                        // otherwise.
                        if allow_host_paths.is_some() {
                            return Err(serde::de::Error::custom(
                                "'allow_host_paths' is only valid on a Git include",
                            ));
                        }
                        // Same reasoning: a local file can't be the thing that
                        // redirects the load to a further remote, so there is
                        // nothing here to permit.
                        if allow_nested_git_includes.is_some() {
                            return Err(serde::de::Error::custom(
                                "'allow_nested_git_includes' is only valid on a Git include",
                            ));
                        }
                        // A local file is the project owner's own, covered by
                        // the root's version, so there is no bundle to review.
                        if reviewed_ratect_version.is_some() {
                            return Err(serde::de::Error::custom(
                                "'reviewed_ratect_version' is only valid on a Git include",
                            ));
                        }
                        let path = path.ok_or_else(|| serde::de::Error::missing_field("path"))?;
                        Ok(IncludeEntry::File { path })
                    }
                }
            }
        }

        deserializer.deserialize_any(IncludeEntryVisitor)
    }
}

/// A map key with rules of its own, checked as the key is read — as
/// Batect's `NamedObjectMap.readSingle` does — so the parser locates a
/// refused name in its file (#392): at the key in a TOML file, at the
/// entry's value in a YAML one, where Batect gives the key. The same rules
/// in both formats: a task name reaches the command line and prerequisite
/// wildcards, and a config variable's name has to be referable from an
/// expression.
trait CheckedName: Sized {
    /// `Ok` if `name` is allowed, else Batect's own message refusing it.
    fn check(name: &str) -> std::result::Result<(), String>;
}

/// A task's name: Batect's `TaskMap` rule and message. Ruling out `*` is
/// also what keeps a prerequisite's wildcard from ever meaning a task's
/// literal name.
struct TaskName;

impl CheckedName for TaskName {
    fn check(name: &str) -> std::result::Result<(), String> {
        let edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
        if edge(name.chars().next())
            && edge(name.chars().last())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
        {
            return Ok(());
        }
        Err(format!(
            "Invalid task name '{}'. Task names must contain only letters, digits, colons, \
             dashes, periods and underscores, and must start and end with a letter or digit.",
            printable(name)
        ))
    }
}

/// A config variable's name: Batect's `ConfigVariableMap` rule and message.
/// The `batect` prefix is reserved, ignoring case, which is what refuses
/// declaring the built-in `batect.project_directory`.
struct ConfigVariableName;

impl CheckedName for ConfigVariableName {
    fn check(name: &str) -> std::result::Result<(), String> {
        let reserved = name
            .as_bytes()
            .get(..6)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"batect"));
        if !reserved
            && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            return Ok(());
        }
        Err(format!(
            "Invalid config variable name '{}'. Config variable names must start with a \
             letter, contain only letters, digits, dashes, periods and underscores, and must \
             not start with 'batect'.",
            printable(name)
        ))
    }
}

/// A container's name: Batect's `ContainerMap` rule and message. Every
/// container's, not only one with a `build_directory`, since a container can
/// gain one later without anyone revisiting its name (decisions/0018).
struct ContainerName;

impl CheckedName for ContainerName {
    fn check(name: &str) -> std::result::Result<(), String> {
        if crate::image_reference::is_name_component(name) {
            return Ok(());
        }
        Err(format!(
            "Invalid container name '{}'. Container names must be valid Docker \
             references: they {IMAGE_NAME_RULE}",
            printable(name)
        ))
    }
}

/// A service group's name. It is part of the Docker names of the instance's
/// containers and network ([`crate::resource_names::ServiceNames`]), so it
/// has the rule a container's and a project's name have, and Docker takes it
/// there as it is.
struct ServiceGroupName;

impl CheckedName for ServiceGroupName {
    fn check(name: &str) -> std::result::Result<(), String> {
        if crate::image_reference::is_name_component(name) {
            return Ok(());
        }
        Err(format!(
            "Invalid service group name '{}'. Service group names {IMAGE_NAME_RULE}",
            printable(name)
        ))
    }
}

/// `serde` `deserialize_with` for `project_name`: Batect's
/// `ProjectNameSerializer` rule and message, checked as the value is read so
/// the parser locates it, as a [`CheckedName`] is.
fn deserialize_project_name<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    // A null still means left out, as for any `Option` field.
    let Some(name) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    if !crate::image_reference::is_name_component(&name) {
        return Err(serde::de::Error::custom(format!(
            "Invalid project name '{}'. The project name must be a valid Docker \
             reference: it {IMAGE_NAME_RULE}",
            printable(&name)
        )));
    }
    Ok(Some(name))
}

/// How Batect's messages refusing a project or container name state the
/// image-name-component rule.
const IMAGE_NAME_RULE: &str = "must contain only lowercase letters, digits, dashes (-), \
     single consecutive periods (.) or one or two consecutive underscores (_), and must not \
     start or end with dashes, periods or underscores.";

/// One key of a map whose keys `N` checks, refused as it is read.
struct NamedKey<N>(String, std::marker::PhantomData<N>);

impl<N> PartialEq for NamedKey<N> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<N> Eq for NamedKey<N> {}

impl<N> std::hash::Hash for NamedKey<N> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl<'de, N: CheckedName> Deserialize<'de> for NamedKey<N> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        N::check(&name).map_err(serde::de::Error::custom)?;
        Ok(NamedKey(name, std::marker::PhantomData))
    }
}

/// `serde` `deserialize_with` for a map whose keys `N` checks.
fn deserialize_named<'de, N: CheckedName, V: Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<IndexMap<String, V>, D::Error> {
    Ok(unwrap_names(IndexMap::<NamedKey<N>, V>::deserialize(
        deserializer,
    )?))
}

/// A map read with checked keys, with plain ones.
fn unwrap_names<N, V>(map: IndexMap<NamedKey<N>, V>) -> IndexMap<String, V> {
    map.into_iter().map(|(key, value)| (key.0, value)).collect()
}

/// [`deserialize_named`] for an optional map.
fn deserialize_optional_named<
    'de,
    N: CheckedName,
    V: Deserialize<'de>,
    D: serde::Deserializer<'de>,
>(
    deserializer: D,
) -> std::result::Result<Option<IndexMap<String, V>>, D::Error> {
    Ok(Option::<IndexMap<NamedKey<N>, V>>::deserialize(deserializer)?.map(unwrap_names))
}

/// The repository an include entry names, or `None` for a local file include.
fn include_repo(include: &IncludeEntry) -> Option<&crate::git_include::Remote> {
    match include {
        IncludeEntry::Git { repo, .. } => Some(repo),
        IncludeEntry::File { .. } => None,
    }
}

/// One parsed YAML document, before include resolution/merging —
/// [`Config::load_from_file`]'s traversal over `include` produces one of
/// these per file (the root file and every included file, however deeply
/// nested) and merges them into a single [`Config`]. Kept as a distinct type
/// rather than making `Config`'s own fields `Option`/defaulted so `Config`
/// itself — consumed throughout `engine.rs` and this module's own tests via
/// plain struct literals — never has to change shape for this feature.
///
/// `pub(crate)` purely so [`crate::schema`] can generate the JSON schema
/// from it: this — not [`Config`] — is the shape an editor has open, since
/// `include` only exists per-file and every other field is pre-merge.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfigFile {
    /// The project's name, used to name the images this project builds and
    /// its `eu.orican.ratect.project` label. Only the root config file may
    /// set it; an included file that does is rejected. In a `batect.yml`
    /// project loaded by `ratect-compat`, it defaults to the lowercased name
    /// of the root file's directory; `ratect` requires it.
    #[serde(default, deserialize_with = "deserialize_project_name")]
    // The image-name-component rule, stated for an editor.
    #[cfg_attr(
        feature = "schema",
        schemars(extend("pattern" = crate::image_reference::NAME_COMPONENT_PATTERN))
    )]
    pub(crate) project_name: Option<String>,
    /// The containers tasks can run in, keyed by name.
    #[serde(default, deserialize_with = "deserialize_named::<ContainerName, _, _>")]
    // `ContainerName`'s rule, stated for an editor.
    #[cfg_attr(
        feature = "schema",
        schemars(extend("propertyNames" = {
            "pattern": crate::image_reference::NAME_COMPONENT_PATTERN,
        }))
    )]
    pub(crate) containers: IndexMap<String, Container>,
    /// The tasks this project defines, keyed by the name used to run them.
    #[serde(default, deserialize_with = "deserialize_named::<TaskName, _, _>")]
    // `TaskName`'s rule, stated for an editor.
    #[cfg_attr(
        feature = "schema",
        schemars(extend("propertyNames" = {
            "pattern": "^[a-zA-Z0-9]([a-zA-Z0-9._:-]*[a-zA-Z0-9])*$",
        }))
    )]
    pub(crate) tasks: IndexMap<String, Task>,
    /// Variables tasks and containers can refer to as `<name` or
    /// `<{name}`, overridable per-invocation with `--config-var`.
    #[serde(
        default,
        deserialize_with = "deserialize_optional_named::<ConfigVariableName, _, _>"
    )]
    // `ConfigVariableName`'s rule, stated for an editor.
    #[cfg_attr(
        feature = "schema",
        schemars(extend("propertyNames" = {
            "pattern": "^[a-zA-Z][a-zA-Z0-9._-]*$",
            "not": { "pattern": "^[bB][aA][tT][eE][cC][tT]" },
        }))
    )]
    pub(crate) config_variables: Option<IndexMap<String, ConfigVariable>>,
    /// Other configuration files to merge into this one — local files
    /// (relative to this file's own directory) or Git bundles.
    #[serde(default)]
    pub(crate) include: Vec<IncludeEntry>,
    /// Recognized but has no effect: Ratect collects no telemetry, so
    /// there's nothing to forbid. Accepted so a config written for Batect
    /// still loads.
    #[serde(default)]
    pub(crate) forbid_telemetry: Option<bool>,
    /// The Ratect version a native project was written for. Read — and
    /// checked — by [`crate::written_for`] before this struct is ever
    /// parsed; here only so the full parse accepts it, and so a file that
    /// may not declare it can be refused ([`reject_misplaced_ratect_version`]).
    /// Skipped from the compat schema, added to the native one.
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub(crate) ratect_version: Option<String>,
    /// Service groups, keyed by the name `ratect services up` takes — see
    /// [`ServiceGroup`]. Refused in a YAML file
    /// ([`reject_services_in_yaml`]). Skipped from the compat schema, added
    /// to the native one.
    #[serde(
        default,
        deserialize_with = "deserialize_named::<ServiceGroupName, _, _>"
    )]
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub(crate) services: IndexMap<String, ServiceGroup>,
}

/// Which binary's rules govern a project — see `CONTEXT.md`'s **Dialect**.
/// A property of the *project*, fixed by which loader read it
/// ([`load_project`] or [`load_project_native`]); never of one file, so a
/// `.yml` included by a native project is still native here.
///
/// Where `ConfigFormat` is the loader's own parsing policy, this is the
/// one fact about it the rest of the pipeline may read: the engine takes it
/// through [`crate::engine::TaskEngineSettings`] and derives what differs
/// from it once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dialect {
    /// `ratect-compat`'s: Batect's own semantics.
    #[default]
    BatectCompatible,
    /// `ratect`'s.
    Native,
}

/// Which config file format(s) a load accepts, and how a file's extension
/// maps to a parser. Selected by the *binary*, not the file: `ratect-compat`
/// is a byte-compatible Batect replacement, so it only ever reads YAML;
/// `ratect` reads its native TOML and accepts YAML includes, choosing the
/// parser per file by extension. Not `pub` — a binary picks a policy by
/// calling the matching entry point ([`load_project`] vs.
/// [`load_project_native`]), never by naming this. See
/// [decisions/0003](../../decisions/0003-ratect-native-config-format.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfigFormat {
    /// YAML only, whatever the extension — exactly Batect's behavior, so a
    /// `.toml` passed to `ratect-compat` fails as invalid YAML just as it
    /// would under Batect, rather than being newly accepted.
    Compat,
    /// TOML native (`.toml`) with YAML includes (`.yml`/`.yaml`) accepted;
    /// any other extension is rejected rather than guessed at.
    Native,
}

impl ConfigFormat {
    /// The bundle file names a pathless `type: git` include looks for, in
    /// order. `Compat` is Batect's single default; `Native` prefers its own
    /// TOML bundle but falls back to the Batect one — so an unmigrated
    /// bundle still works from a native project, and a bundle author can
    /// ship both files and support both tools at once (native takes the
    /// TOML, Batect/`ratect-compat` the YAML). See
    /// [decisions/0003](../../decisions/0003-ratect-native-config-format.md).
    fn bundle_candidates(&self) -> &'static [&'static str] {
        match self {
            ConfigFormat::Compat => &["batect-bundle.yml"],
            ConfigFormat::Native => &["ratect-bundle.toml", "batect-bundle.yml"],
        }
    }

    /// The project's name: the one the root file at `root_path` declares, or
    /// where it declares none, Batect's — inferred from the directory holding
    /// it ([`infer_project_name`]) — in a Batect-format project, and an error
    /// in a native one, which requires the field. An empty root file never
    /// gets this far: [`parse_yaml_config_file`] refuses it first.
    fn project_name(&self, root_path: &Path, declared: Option<&str>) -> Result<String> {
        if let Some(name) = declared {
            return Ok(name.to_owned());
        }
        match self {
            ConfigFormat::Compat => infer_project_name(root_path),
            ConfigFormat::Native => {
                anyhow::bail!(
                    "Configuration file {:?} is missing the required 'project_name' field",
                    root_path
                )
            }
        }
    }

    /// Parses one config file (the root, or an included one) only — no
    /// include resolution, path resolution, or expression interpolation.
    /// `Compat` is always YAML; `Native` picks TOML or YAML by extension.
    /// Both feed the same [`ConfigFile`], so nothing downstream depends on
    /// which format a file was written in. `boundary` is the bundle the file
    /// was reached through, if any, so an error names it within that bundle
    /// (see [`describe_origin`]). `native_fields` is what a YAML file's
    /// `ratect`-native fields meet.
    fn parse(
        &self,
        path: &Path,
        boundary: Option<&Boundary>,
        native_fields: NativeFields<'_>,
    ) -> Result<ConfigFile> {
        let name = describe_origin(path, boundary);
        let refusal = match native_fields {
            NativeFields::Refused { root } => Some(NativeFieldRefusal {
                // Absolute, as the loader records the file a container was
                // declared in, however `-f` spelled the root.
                origin: describe_origin(&absolute_path(path)?, boundary),
                // Converting is no way out under `ratect-compat`: only
                // `ratect` reads TOML (decisions/0021).
                way_out: matches!(self, ConfigFormat::Native)
                    .then(|| self.batect_file(boundary, root)),
            }),
            NativeFields::Read => None,
        };
        match self {
            ConfigFormat::Compat => parse_yaml_config_file(path, &name, refusal.as_ref()),
            ConfigFormat::Native => match named_config_file_format(path, &name)? {
                FileFormat::Toml => parse_toml_config_file(path, &name),
                FileFormat::Yaml => parse_yaml_config_file(path, &name, refusal.as_ref()),
            },
        }
    }

    /// Whether this policy reads `path` as a Batect-format (YAML) file —
    /// the answer to "which rules does this file load under", whatever the
    /// file declares: a container ([`batect_shaped_containers`](Self::batect_shaped_containers))
    /// or an include entry ([`include_trust::check_dialect`]). Which
    /// container fields it may set is decided by [`parse`](Self::parse)
    /// itself, whose YAML branch is the one this answers true for: a YAML
    /// file is read by [`parse_yaml_config_file`], which refuses them where
    /// its caller asks it to ([`NativeFields`]): every load but
    /// `config convert`'s.
    /// `Compat` reads every file as YAML, whatever it is named.
    fn reads_as_batect(&self, path: &Path) -> bool {
        match self {
            ConfigFormat::Compat => true,
            ConfigFormat::Native => matches!(config_file_format(path), Ok(FileFormat::Yaml)),
        }
    }

    /// Which kind of Batect-format file one reached through `boundary` is, in
    /// a project whose root file is `root` — what decides the way out of a
    /// field it may not set.
    fn batect_file(&self, boundary: Option<&Boundary>, root: &Path) -> include_trust::BatectFile {
        include_trust::BatectFile::of(boundary.is_some(), self.reads_as_batect(root))
    }

    /// The project dialect this loading policy is.
    fn dialect(&self) -> Dialect {
        match self {
            ConfigFormat::Compat => Dialect::BatectCompatible,
            ConfigFormat::Native => Dialect::Native,
        }
    }

    /// Whether `extends` (`ratect`-native inheritance) is available at all —
    /// see [`resolve_extends`], called after expression resolution per
    /// decisions/0003, so this stays a predicate rather than folding
    /// `resolve_extends` itself in here.
    fn allows_extends(&self) -> bool {
        matches!(self, ConfigFormat::Native)
    }

    /// Whether a container declared in `origin` follows Batect's rules.
    fn is_batect_shaped(&self, origin: Option<&Path>) -> bool {
        // A container with no recorded file is Batect-shaped only where
        // every file is.
        origin.map_or(matches!(self, ConfigFormat::Compat), |origin| {
            self.reads_as_batect(origin)
        })
    }

    /// Which of a project's containers must be judged by Batect's own
    /// rules: the ones declared in a **YAML file**, whichever project
    /// included it (ratect#214). A `.yml` is Batect's format, so a
    /// container written in one may use no `ratect`-native field (refused
    /// while the file is parsed, by [`reject_native_fields`]) and gets
    /// Batect's own semantics — even when a `ratect.toml` project is what
    /// pulled the file in. To use a native field, convert that container to
    /// TOML; incremental migration exists so a project needn't be
    /// refactored in one go, not so a YAML file can grow native features.
    /// Load-time rules only: what a container does at *run time* — a task's
    /// own container's readiness gate — follows the project's dialect, not
    /// the file (decisions/0012), so a `.yml` task container under `ratect`
    /// has none.
    /// See [decisions/0003](../../decisions/0003-ratect-native-config-format.md),
    /// whose "`extends` flows one way — never the reverse" is this same
    /// rule stated of one field.
    ///
    /// Derived **once**, here, rather than re-decided at each check that
    /// takes it — the same reasoning as `include_trust::restricting`:
    /// a rule that depends on which format you are in needs one derived
    /// value, or the next check added is unguarded by default.
    ///
    /// `Compat` is every container, whatever a file is named: that format
    /// parses each file as YAML regardless of extension, so every container
    /// in such a project is Batect-shaped by construction. In the order the
    /// files declare them, so of several offenders the first declared is
    /// reported (decisions/0014) — which is why no check below orders for
    /// itself.
    fn batect_shaped_containers<'a>(
        &self,
        config: &'a Config,
        origins: &'a HashMap<String, PathBuf>,
        boundaries: &HashMap<String, Boundary>,
    ) -> Vec<BatectShaped<'a>> {
        config
            .containers
            .iter()
            .filter_map(|(name, container)| {
                let origin = origins.get(name).map(PathBuf::as_path);
                self.is_batect_shaped(origin).then_some(BatectShaped {
                    name: name.as_str(),
                    container,
                    origin: origin.map(|origin| describe_origin(origin, boundaries.get(name))),
                })
            })
            .collect()
    }

    /// The two places a Batect-format file's *semantics* differ from a
    /// native one's, judged over the merged `Config` — the fields such a
    /// file may not use at all are refused earlier, while it is parsed
    /// ([`reject_native_fields`]). Called unconditionally from
    /// [`load_project_impl`], before expression resolution — load-bearing
    /// for [`reject_image_expressions_in_compat`], which inspects an
    /// `image`'s literal text and must judge what was written rather than
    /// what an expression resolved to.
    ///
    /// Both checks take the same [`batect_shaped_containers`](Self::batect_shaped_containers)
    /// slice, so a `Native` project runs them too — against its YAML-declared
    /// containers only, and against nothing at all when it has none.
    fn reject_incompatible_fields(
        &self,
        config: &Config,
        origins: &HashMap<String, PathBuf>,
        boundaries: &HashMap<String, Boundary>,
    ) -> Result<()> {
        let shaped = self.batect_shaped_containers(config, origins, boundaries);
        validate_image_sources_in_compat(&shaped)?;
        reject_image_expressions_in_compat(&shaped)?;
        self.reject_run_as_current_user_in_toml(config, origins, boundaries)
    }

    /// The other side of [`batect_shaped_containers`](Self::batect_shaped_containers):
    /// `run_as_current_user` is Batect's, so a container that doesn't follow
    /// Batect's rules may not set it, enabled or not. Keyed on the declaring
    /// file, since `ConfigFormat::Native` is the project's format, and a YAML
    /// file it includes keeps the field. [`reject_inherited_run_as_current_user`]
    /// covers one reaching such a container through `extends`.
    fn reject_run_as_current_user_in_toml(
        &self,
        config: &Config,
        origins: &HashMap<String, PathBuf>,
        boundaries: &HashMap<String, Boundary>,
    ) -> Result<()> {
        for (name, container) in &config.containers {
            let origin = origins.get(name).map(PathBuf::as_path);
            if container.run_as_current_user.is_none() || self.is_batect_shaped(origin) {
                continue;
            }
            let declared_in = origin.map_or(String::new(), |origin| {
                format!(
                    " It is declared in {}.",
                    describe_origin(origin, boundaries.get(name))
                )
            });
            anyhow::bail!(
                "The container '{name}' uses 'run_as_current_user', which only a Batect-format \
                 (YAML) file can set.{declared_in} Use 'identity' instead: see \
                 {RUN_AS_CURRENT_USER_TO_IDENTITY}."
            );
        }
        Ok(())
    }
}

/// Where the reference explains what `run_as_current_user` became, for an
/// error or a `config convert` check to point at.
pub(crate) const RUN_AS_CURRENT_USER_TO_IDENTITY: &str =
    "https://github.com/or1can/ratect/blob/main/docs/ratect-config-reference.md#coming-from-run_as_current_user";

/// One container that must be judged by Batect's own rules, with the file
/// that declared it — see [`ConfigFormat::batect_shaped_containers`].
struct BatectShaped<'a> {
    name: &'a str,
    container: &'a Container,
    /// How to name the file this container was declared in — see
    /// [`describe_origin`]. `None` only for a `Config` assembled without
    /// going through the loader (tests, and `expand_external_health_checks`'
    /// generated companions, which are added after these checks have run).
    origin: Option<String>,
}

/// How to name a loaded file, for a message the reader has to act on. A
/// local file is its own path, debug-quoted. A **bundle file** — reached
/// through a Git include, `boundary` its bundle — is named by
/// [`Boundary::describe`], since the path Ratect actually read is inside the
/// `~/.ratect/incl` clone cache. See [`describe_file`] for the
/// single-quoted sibling.
fn describe_origin(origin: &Path, boundary: Option<&Boundary>) -> String {
    match boundary {
        Some(boundary) => boundary.describe(origin),
        None => format!("{origin:?}"),
    }
}

/// [`describe_origin`] for the messages that have always single-quoted a
/// local file's path rather than debug-quoting it — kept as they were, so
/// only a bundle file's naming changes.
fn describe_file(path: &Path, boundary: Option<&Boundary>) -> String {
    match boundary {
        Some(boundary) => boundary.describe(path),
        None => format!("'{}'", printable(&path.display().to_string())),
    }
}

/// The rejection a native-only field raises: [`batect_rule_rejection`]'s
/// message for the file `refusal` names, plus the way out that file has
/// (decisions/0021).
fn native_field_rejection(refusal: &NativeFieldRefusal, message: String) -> anyhow::Error {
    let rejection = declared_under_batect_rules(message, Some(&refusal.origin));
    match refusal.way_out {
        Some(file) => anyhow::anyhow!("{rejection} To use it, {}.", file.remedy("that container")),
        None => rejection,
    }
}

/// A rejection under Batect's rules, with the declaring file appended. Two
/// things only the file can tell you: *which* of several included files to go
/// and edit, and why a native project is talking about Batect compatibility
/// at all (ratect#214).
fn batect_rule_rejection(entry: &BatectShaped<'_>, message: String) -> anyhow::Error {
    declared_under_batect_rules(message, entry.origin.as_deref())
}

/// [`batect_rule_rejection`]'s message, for the file `origin` names if any.
fn declared_under_batect_rules(message: String, origin: Option<&str>) -> anyhow::Error {
    match origin {
        Some(origin) => anyhow::anyhow!(
            "{message} It is declared in {origin}, and a container declared in a \
             Batect-format (YAML) file follows Batect's rules wherever it is included."
        ),
        None => anyhow::anyhow!("{message}"),
    }
}

/// A Git include entry naming a YAML bundle entry file, kept until the load
/// knows whether the bundle reaches a TOML file — what
/// [`crate::written_for::check_bundle`] judges it by.
struct YamlBundleEntry {
    entry: PathBuf,
    boundary: Boundary,
    entry_file: String,
    declared_in: String,
    declared_in_batect: Option<include_trust::BatectFile>,
    reviewed: Option<crate::written_for::Version>,
}

impl YamlBundleEntry {
    fn check(
        &self,
        local_includes: &HashMap<PathBuf, Vec<PathBuf>>,
        running: crate::written_for::Version,
    ) -> Result<()> {
        let first_toml = first_toml_reached(&self.entry, local_includes)
            .map(|toml| self.boundary.describe(&toml));
        crate::written_for::check_bundle(
            &crate::written_for::BundleEntry {
                entry_file: &self.entry_file,
                declared_in: &self.declared_in,
                declared_in_batect: self.declared_in_batect,
                written_for: crate::written_for::WrittenFor::YamlRoot,
                first_toml: first_toml.as_deref(),
                reviewed: self.reviewed,
                bundle: &self.boundary.bundle.id,
                entry_path: &self.entry,
            },
            running,
            crate::written_for::BREAKING_CHANGES,
        )
    }
}

/// Judges one Git include entry reaching the bundle entry file `resolved`
/// against `running` ([`crate::written_for::check_bundle`]): a TOML entry
/// file now, before it is parsed, and a YAML one returned to be judged once
/// the load knows what it reaches. `declared_in` names the file declaring
/// the entry, and `declared_in_batect` where it sits if it is Batect-format;
/// `reviewed` is the entry's `reviewed_ratect_version`.
fn check_bundle_entry(
    resolved: &Path,
    boundary: &Boundary,
    declared_in: String,
    declared_in_batect: Option<include_trust::BatectFile>,
    reviewed: Option<&str>,
    running: crate::written_for::Version,
) -> Result<Option<YamlBundleEntry>> {
    let reviewed = reviewed
        .map(str::parse::<crate::written_for::Version>)
        .transpose()
        .with_context(|| {
            format!(
                "Invalid '{}' on the Git include of {} in {declared_in}",
                crate::written_for::REVIEWED_FIELD,
                boundary.bundle.id
            )
        })?;
    let entry_file = boundary.describe(resolved);
    match crate::written_for::read(resolved)? {
        Some(crate::written_for::WrittenFor::YamlRoot) => Ok(Some(YamlBundleEntry {
            entry: resolved.to_path_buf(),
            boundary: boundary.clone(),
            entry_file,
            declared_in,
            declared_in_batect,
            reviewed,
        })),
        Some(written_for) => {
            crate::written_for::check_bundle(
                &crate::written_for::BundleEntry {
                    entry_file: &entry_file,
                    declared_in: &declared_in,
                    declared_in_batect,
                    written_for,
                    first_toml: None,
                    reviewed,
                    bundle: &boundary.bundle.id,
                    entry_path: resolved,
                },
                running,
                crate::written_for::BREAKING_CHANGES,
            )?;
            Ok(None)
        }
        // Unreadable, or not TOML: the parse says so.
        None => Ok(None),
    }
}

/// The first TOML file `entry` reaches through local includes alone, in the
/// order they are declared — what makes a YAML bundle entry file subject to
/// the written-for check. A nested bundle is judged through its own entry,
/// so a Git include ends the search.
fn first_toml_reached(
    entry: &Path,
    local_includes: &HashMap<PathBuf, Vec<PathBuf>>,
) -> Option<PathBuf> {
    let mut seen = HashSet::from([entry.to_path_buf()]);
    let mut queue = VecDeque::from([entry.to_path_buf()]);
    while let Some(file) = queue.pop_front() {
        for target in local_includes.get(&file).into_iter().flatten() {
            if matches!(config_file_format(target), Ok(FileFormat::Toml)) {
                return Some(target.clone());
            }
            if seen.insert(target.clone()) {
                queue.push_back(target.clone());
            }
        }
    }
    None
}

/// Refuses `ratect_version` anywhere but a native project's root TOML file
/// (decisions/0015) or a TOML bundle entry file — the file a Git include
/// names (decisions/0020): a YAML file keeps Batect's own shape whichever
/// project includes it, and a declaration partway down an include tree
/// would leave what it covers ambiguous.
fn reject_misplaced_ratect_version(
    path: &Path,
    boundary: Option<&Boundary>,
    file: &ConfigFile,
    format: ConfigFormat,
    may_declare: bool,
) -> Result<()> {
    if file.ratect_version.is_none() {
        return Ok(());
    }
    let yaml = match format {
        ConfigFormat::Compat => true,
        ConfigFormat::Native => matches!(config_file_format(path), Ok(FileFormat::Yaml)),
    };
    if yaml {
        anyhow::bail!(
            "{} declares 'ratect_version', which only a native ratect.toml can do: a \
             Batect-format (YAML) file keeps Batect's own fields.",
            describe_file(path, boundary)
        );
    }
    if !may_declare {
        anyhow::bail!(
            "Included file {} declares 'ratect_version', but only the root configuration \
             file, or the file a Git include names, can do so.",
            describe_file(path, boundary)
        );
    }
    Ok(())
}

/// Refuses `services` in a YAML file, root or included, under either
/// loader: a Batect-format file keeps Batect's own fields
/// (decisions/0021), and Batect has no service groups.
fn reject_services_in_yaml(
    path: &Path,
    boundary: Option<&Boundary>,
    file: &ConfigFile,
    format: ConfigFormat,
) -> Result<()> {
    if file.services.is_empty() {
        return Ok(());
    }
    let yaml = match format {
        ConfigFormat::Compat => true,
        ConfigFormat::Native => matches!(config_file_format(path), Ok(FileFormat::Yaml)),
    };
    if yaml {
        anyhow::bail!(
            "{} declares 'services', which only a native ratect.toml can do: a \
             Batect-format (YAML) file keeps Batect's own fields.",
            describe_file(path, boundary)
        );
    }
    Ok(())
}

/// The parser a file's extension selects under `ConfigFormat::Native`.
enum FileFormat {
    Toml,
    Yaml,
}

/// Classifies a file by extension for `ConfigFormat::Native`. Deliberately
/// strict — an unrecognized extension errors rather than being content-sniffed,
/// since TOML and YAML are too easy to confuse for a simple document.
fn config_file_format(path: &Path) -> Result<FileFormat> {
    named_config_file_format(path, &describe_origin(path, None))
}

/// [`config_file_format`], with the file named as `name` in its error.
fn named_config_file_format(path: &Path, name: &str) -> Result<FileFormat> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("toml") => Ok(FileFormat::Toml),
        Some(ext) if ext.eq_ignore_ascii_case("yml") || ext.eq_ignore_ascii_case("yaml") => {
            Ok(FileFormat::Yaml)
        }
        _ => anyhow::bail!(
            "Unrecognized config file extension for {name}; expected .toml, .yml, or .yaml"
        ),
    }
}

/// A top-level key prefix marking a Batect *extension*: an entry that exists
/// only to hold a YAML anchor for the rest of the file to alias, and is
/// otherwise ignored. Batect enables this via kaml's
/// `extensionDefinitionPrefix = "."` (its `ConfigurationLoader`), so a config
/// like
///
/// ```yaml
/// .common-environment: &common-environment
///   TZ: UTC
///
/// containers:
///   app:
///     environment:
///       <<: *common-environment
/// ```
///
/// is valid Batect configuration. `ConfigFile` is `deny_unknown_fields`, so
/// without stripping these first they'd be rejected as unknown fields.
const EXTENSION_KEY_PREFIX: char = '.';

/// Parses a YAML config file, dropping Batect's top-level *extension* entries
/// (see [`EXTENSION_KEY_PREFIX`]) as it deserializes.
///
/// Deserialized straight from the text, through [`ExtensibleConfigFile`],
/// rather than text to [`noyalib::Value`] and `Value` to [`ConfigFile`] with
/// the extension keys removed in between: only the direct path gives every
/// error the deserializer raises its line, column and YAML path, since the
/// spans belong to the text and a `Value` has none (#415). The parser
/// resolves anchors, aliases and merge keys before the deserializer sees a
/// single entry, so by the time an extension entry is skipped its content
/// has already been inlined everywhere it was aliased — which is exactly
/// what makes skipping it safe. Only *top-level* keys are considered,
/// matching kaml, so a `.`-prefixed key nested anywhere else still reaches
/// the schema (and is still rejected if it isn't a real field).
///
/// A file holding no YAML document, or only null ones (`---`, `~`) — empty,
/// whitespace or comments — is refused, as Batect refuses it, root or
/// include and whichever project reads it (ratect#394). `noyalib` reads
/// either as an empty mapping, which every field defaults from, so the
/// deserialized `ConfigFile` can't tell; the text has to be asked. A
/// document that sets nothing, such as `{}`, still loads.
///
/// Where `refusal` is given, a container declared in it may use no
/// `ratect`-native field ([`reject_native_fields`]), refused before the typed
/// read so that a malformed value is refused for the field rather than for
/// the value.
///
/// `name` is how its errors name the file — see [`describe_origin`].
pub(crate) fn parse_yaml_config_file(
    path: &Path,
    name: &str,
    refusal: Option<&NativeFieldRefusal>,
) -> Result<ConfigFile> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to open config file {name}"))?;
    // An error here is the typed read's to report, with its location.
    let documents = crate::yaml::load_all(&text);
    if let Ok(documents) = &documents {
        if documents.iter().all(noyalib::Value::is_null) {
            anyhow::bail!("Configuration file {name} contains no configuration.");
        }
        if let Some(refusal) = refusal {
            // The first document only: the typed read refuses a second.
            reject_native_fields(documents.first(), refusal)?;
        }
    }
    let ExtensibleConfigFile(file) = crate::yaml::from_str(&text)
        .with_context(|| format!("Failed to parse config file {name}"))?;
    // Refused, not loaded unscanned, if only the untyped read failed:
    // nothing after this refuses a native field.
    if refusal.is_some() {
        documents.with_context(|| format!("Failed to parse config file {name}"))?;
    }
    Ok(file)
}

/// What a load does with a `ratect`-native field in a YAML file.
#[derive(Clone, Copy)]
enum NativeFields<'a> {
    /// Refuses it ([`reject_native_fields`]), with the way out a project
    /// whose root file is `root` has.
    Refused { root: &'a Path },
    /// Reads it like any other field: `config convert`, which carries a
    /// container's into a TOML file, where it is legal, and shell
    /// completion, which mirrors which files the loader reads but not
    /// whether it fails (see [`task_names_for_completion`]).
    Read,
}

/// How [`reject_native_fields`] refuses a field: naming the file `origin`
/// ([`describe_origin`]), with the way out `way_out` gives — `None` under
/// `ratect-compat`, where converting isn't one.
pub(crate) struct NativeFieldRefusal {
    origin: String,
    way_out: Option<include_trust::BatectFile>,
}

/// The `ratect`-native fields a container may set directly, each refused in
/// a YAML file by [`reject_native_fields`] — the native schema's container
/// properties beyond the compat schema's, which `schema`'s tests hold it to.
/// With the issue or record that added each, where one is known: `extends`
/// (decisions/0003), `run_to_completion`, `external_health_check` (#98), `stop_signal` and
/// `stop_grace_period` (#112), `ulimits` (#95), `dns`/`dns_search`/
/// `dns_options` (#105), `network_mode` (#106), `user`/`group`/`groups`
/// (#234) and `identity` (#235).
pub(crate) const NATIVE_CONTAINER_FIELDS: &[&str] = &[
    "extends",
    "run_to_completion",
    "external_health_check",
    "stop_signal",
    "stop_grace_period",
    "ulimits",
    "dns",
    "dns_search",
    "dns_options",
    "network_mode",
    "user",
    "group",
    "groups",
    "identity",
];

/// Refuses a container in a YAML file's `document` that uses a
/// `ratect`-native field, by the field's **presence**: Batect refuses a key
/// it doesn't know whatever it is set to, so `run_to_completion: false` or
/// `scope: project` is as unloadable there as any other value, and refusing
/// one rather than silently ignoring it is what keeps every `.yml` Ratect
/// accepts a valid Batect file (decisions/0021). Ignoring would be worse than
/// unfaithful for some: a dropped `external_health_check` leaves its
/// dependents starting against nothing, and a dropped `run_in` runs a setup
/// command in the declaring container, which looks like it worked.
///
/// Read from the untyped documents, before the typed read, so a malformed
/// value is refused for the field rather than for the value (ratect#216).
/// Merge keys are already applied, so a field a `<<:` supplies is caught
/// too. Path-aware: only a container's own fields
/// ([`NATIVE_CONTAINER_FIELDS`]), a cache mount's `scope` and a setup
/// command's `run_in` count — never a key in `labels`, `environment` or
/// `build_args`, which are the user's own names. Anything not shaped as
/// expected is left for the typed read to report. Of several offenders the
/// first in document order is reported (decisions/0014).
///
/// `refusal` says how — see [`native_field_rejection`].
fn reject_native_fields(
    document: Option<&noyalib::Value>,
    refusal: &NativeFieldRefusal,
) -> Result<()> {
    let containers = document.and_then(|document| {
        document
            .untag_ref()
            .get("containers")?
            .untag_ref()
            .as_mapping()
    });
    for (container, fields) in containers.into_iter().flatten() {
        let Some(fields) = fields.untag_ref().as_mapping() else {
            continue;
        };
        for (field, value) in fields {
            if let Some(message) = native_field_use(container, field, value) {
                return Err(native_field_rejection(refusal, message));
            }
        }
    }
    Ok(())
}

/// What a container's `field`, set to `value`, uses that is `ratect`-native,
/// as the sentence [`reject_native_fields`] refuses it with — `None` if
/// nothing.
fn native_field_use(container: &str, field: &str, value: &noyalib::Value) -> Option<String> {
    const NOT_SUPPORTED: &str =
        "which is a ratect-native field not supported in Batect-compatible configuration.";
    let entries = || {
        value
            .untag_ref()
            .as_sequence()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.untag_ref().as_mapping())
    };
    match field {
        _ if NATIVE_CONTAINER_FIELDS.contains(&field) => Some(format!(
            "The container '{container}' uses '{field}', {NOT_SUPPORTED}"
        )),
        "setup_commands" => entries()
            .any(|entry| entry.contains_key("run_in"))
            .then(|| {
                format!(
                    "The container '{container}' has a setup command using 'run_in', \
                     {NOT_SUPPORTED}"
                )
            }),
        // A cache's default scope, `project`, is Batect's only behaviour, so
        // refusing the field loses nothing. A `scope` on any other mount is
        // the typed read's to refuse, as one only a cache may have; so is a
        // cache with no name.
        "volumes" => entries().find_map(|entry| {
            let is_cache =
                entry.get("type").and_then(|kind| kind.untag_ref().as_str()) == Some("cache");
            let cache = scalar_text(entry.get("name")?)?;
            (is_cache && entry.contains_key("scope")).then(|| {
                format!(
                    "The container '{container}' declares the cache '{}' with a 'scope', \
                     {NOT_SUPPORTED}",
                    printable(&cache)
                )
            })
        }),
        _ => None,
    }
}

/// A scalar's text, for naming it in a message; `None` for anything else.
fn scalar_text(value: &noyalib::Value) -> Option<String> {
    match value.untag_ref() {
        noyalib::Value::String(text) => Some(text.clone()),
        noyalib::Value::Number(number) => Some(number.to_string()),
        noyalib::Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// A [`ConfigFile`] read from a mapping whose top-level extension entries
/// (see [`EXTENSION_KEY_PREFIX`]) are skipped, key and value both. Every
/// other entry reaches `ConfigFile`'s own derived deserializer
/// unchanged, so `deny_unknown_fields` and every field's rule still apply
/// as if the extensions weren't there.
///
/// The skipping happens *inside* the deserializer's own `next_key_seed`
/// ([`ExtensionSkippingKey`]), not after reading the key out: an unknown
/// top-level key is then rejected where noyalib reads that key, which is
/// what locates the error at the entry and names the key in its path.
struct ExtensibleConfigFile(ConfigFile);

impl<'de> Deserialize<'de> for ExtensibleConfigFile {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ConfigFileVisitor;

        impl<'de> serde::de::Visitor<'de> for ConfigFileVisitor {
            type Value = ExtensibleConfigFile;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a config file mapping")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                ConfigFile::deserialize(serde::de::value::MapAccessDeserializer::new(
                    SkippingExtensions(map),
                ))
                .map(ExtensibleConfigFile)
            }
        }

        deserializer.deserialize_map(ConfigFileVisitor)
    }
}

/// The top-level mapping with its extension entries skipped: a key that is
/// one is consumed with its value and the next entry read instead.
struct SkippingExtensions<A>(A);

impl<'de, A: serde::de::MapAccess<'de>> serde::de::MapAccess<'de> for SkippingExtensions<A> {
    type Error = A::Error;

    fn next_key_seed<K: serde::de::DeserializeSeed<'de>>(
        &mut self,
        mut seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        loop {
            match self.0.next_key_seed(ExtensionSkippingKey(seed))? {
                None => return Ok(None),
                Some(TopLevelKey::Field(key)) => return Ok(Some(key)),
                Some(TopLevelKey::Extension(unused_seed)) => {
                    self.0.next_value::<serde::de::IgnoredAny>()?;
                    seed = unused_seed;
                }
            }
        }
    }

    fn next_value_seed<V: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, A::Error> {
        self.0.next_value_seed(seed)
    }
}

/// Reads a top-level key as text first; an extension key is reported as
/// one, handing the field seed back unused, and any other key is given to
/// that seed — `ConfigFile`'s own field identifier — as if it had been read
/// directly.
struct ExtensionSkippingKey<K>(K);

enum TopLevelKey<Seed, Field> {
    Extension(Seed),
    Field(Field),
}

impl<'de, K: serde::de::DeserializeSeed<'de>> serde::de::DeserializeSeed<'de>
    for ExtensionSkippingKey<K>
{
    type Value = TopLevelKey<K, K::Value>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        use serde::de::IntoDeserializer;
        let key = String::deserialize(deserializer)?;
        if key.starts_with(EXTENSION_KEY_PREFIX) {
            return Ok(TopLevelKey::Extension(self.0));
        }
        self.0
            .deserialize(key.into_deserializer())
            .map(TopLevelKey::Field)
    }
}

fn parse_toml_config_file(path: &Path, name: &str) -> Result<ConfigFile> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to open config file {name}"))?;
    toml_from_str(&text).with_context(|| format!("Failed to parse config file {name}"))
}

/// Resolves `path` to an absolute, lexically-cleaned path, anchored at the
/// current directory if `path` is itself relative — same normalization
/// [`anchor_path`] applies to a resolved value, reused here for include
/// paths (to de-duplicate an already-loaded file regardless of how many
/// differently-spelled relative paths reach it, and for clear error
/// messages) and to compute the directory a loaded file's own relative
/// paths (`volumes`, `build_directory`) are resolved against.
pub(crate) fn absolute_path(path: &Path) -> Result<PathBuf> {
    Ok(std::env::current_dir()?.join(path).clean())
}

/// Batect's name for a project whose root file declares none: the lowercased
/// name of the directory holding `root_path`, which must be absolute and
/// cleaned ([`absolute_path`]) so a `.` or `..` never names itself. Refused,
/// with Batect's messages, where that isn't an image-name component or the
/// file is in the filesystem root, which has no name.
pub(crate) fn infer_project_name(root_path: &Path) -> Result<String> {
    let Some(directory) = root_path.parent().and_then(Path::file_name) else {
        anyhow::bail!(
            "No project name has been given explicitly, but the configuration file {:?} is in \
             the root directory and so a project name cannot be inferred. Set 'project_name' \
             to name the project.",
            root_path
        );
    };
    let name = directory.to_string_lossy().to_lowercase();
    if !crate::image_reference::is_name_component(&name) {
        anyhow::bail!(
            "The inferred project name '{}', from the directory holding {:?}, is invalid. \
             The project name must be a valid Docker reference: it {IMAGE_NAME_RULE} Set \
             'project_name' to name the project explicitly.",
            printable(&name),
            root_path
        );
    }
    Ok(name)
}

/// Resolves a Git include to its file within the clone at `base_dir`. A
/// single candidate — an explicit `path` — keeps the precise
/// exists/not-a-file messages of [`include_file_at`]. Multiple candidates —
/// a pathless bundle probing [`ConfigFormat::bundle_candidates`] — are tried in
/// order, and the first that exists wins, since a bundle may ship only one of
/// them. Each candidate's *lexical* containment within a Git boundary is
/// checked before it's touched; the caller re-checks the chosen one
/// canonically.
///
/// A candidate is taken as written, `~` included: Batect's Git include `path`
/// is a plain string its `PathResolver` never sees. A local include goes
/// through [`resolve_file_include`] instead.
fn resolve_include_target(
    base_dir: &Path,
    candidates: &[String],
    boundary: Option<&Boundary>,
) -> Result<PathBuf> {
    if let [only] = candidates {
        return include_file_at(&base_dir.join(only), only, boundary);
    }

    for candidate in candidates {
        let resolved = absolute_path(&base_dir.join(candidate))?;
        if let Some(boundary) = boundary {
            boundary.check_contains(&resolved)?;
        }
        if resolved.is_file() {
            return Ok(resolved);
        }
    }
    anyhow::bail!(
        "No bundle file found in the Git include (looked for {}).",
        candidates.join(", ")
    );
}

/// Resolves a local (`type: file`) include's `path` to its file: against
/// `base_dir`, the declaring file's directory, unless its first component is
/// `~`, which means the home directory ([`expand_home_directory`]) — Batect
/// resolves this path through the same `PathResolver` as a volume's (#386).
/// Inside a Git bundle the expanded path lies outside the clone, so
/// `boundary` refuses it.
fn resolve_file_include(
    base_dir: &Path,
    path: &str,
    boundary: Option<&Boundary>,
) -> Result<PathBuf> {
    include_file_at(&local_include_target(base_dir, path)?, path, boundary)
}

/// Where a local include's `path` points, before anything checks it — the
/// one rule [`resolve_file_include`], the completion walk and
/// `crate::convert` share, so neither of the others can look for a file
/// somewhere the loader didn't.
pub(crate) fn local_include_target(base_dir: &Path, path: &str) -> Result<PathBuf> {
    Ok(expand_home_directory(path)?.unwrap_or_else(|| base_dir.join(path)))
}

/// Checks that `target`, an include written as `as_written`, is a file the
/// include may read, and returns it absolute and cleaned. A path holding a
/// NUL is refused first, as Batect does — otherwise it reads as a file that
/// doesn't exist (#365).
fn include_file_at(
    target: &Path,
    as_written: &str,
    boundary: Option<&Boundary>,
) -> Result<PathBuf> {
    if as_written.contains('\0') {
        anyhow::bail!(
            "Include path '{}' is not a valid path.",
            printable(as_written)
        );
    }
    let resolved = absolute_path(target)?;
    if let Some(boundary) = boundary {
        boundary.check_contains(&resolved)?;
    }
    if !resolved.is_file() {
        // A bundle file is named as written, and where that landed
        // within the bundle — never by its clone-cache path.
        let named = match boundary {
            Some(boundary) => format!(
                "'{}' ({})",
                printable(as_written),
                boundary.describe(&resolved)
            ),
            None => format!("'{}'", printable(&resolved.display().to_string())),
        };
        if resolved.exists() {
            anyhow::bail!("Included file {named} is not a file.");
        }
        anyhow::bail!("Included file {named} does not exist.");
    }
    Ok(resolved)
}

/// The result of [`Config::load_from_file`]: the merged, unevaluated
/// [`Config`], plus enough information for [`load_project`] to check it and
/// for [`LoadedProject::evaluate`] later to resolve each container's
/// relative paths (`volumes` host paths, `build_directory`) against *its
/// own* origin file's directory rather than always the root config's
/// directory — see [Where relative paths
/// resolve](../../docs/includes.md#where-relative-paths-resolve).
#[derive(Debug)]
pub struct LoadedConfig {
    pub config: Config,
    container_base_paths: HashMap<String, PathBuf>,
    /// The Git boundary a container's host paths (each
    /// `include_trust::HostPathField`) must stay within, for every container whose origin file was reached
    /// (directly or via a nested local include) through a `type: git`
    /// include — see `Boundary::check_path_allowed`. A container absent
    /// from this map was declared entirely within the caller's own local
    /// project tree and has no such restriction, matching the trust model
    /// local includes already had.
    container_boundaries: HashMap<String, Boundary>,
    /// The file each container was declared in. Retained — rather than
    /// dropped once the merge's own duplicate-definition check is done —
    /// because a container's *file* is what decides which semantics apply to
    /// it (ratect#214; the fields it may use are refused while that file is
    /// parsed, by [`reject_native_fields`]): a container declared in a YAML
    /// file follows Batect's rules wherever it is included, so
    /// [`ConfigFormat::batect_shaped_containers`] needs to know where each
    /// one came from. Also what lets a rejection name the offending file,
    /// which a project with several includes otherwise leaves you hunting
    /// for.
    container_origins: HashMap<String, PathBuf>,
    /// Which loader read it — with `container_origins`, what decides which
    /// containers are Batect-shaped ([`ConfigFormat::batect_shaped_containers`]),
    /// and so which follow Batect's rules during resolution too.
    format: ConfigFormat,
    /// Every file the load read, root first, then in the order `include`
    /// traversal reached them — each as parsed, before the merge above.
    /// Kept for [`crate::convert`], which writes one native file per source
    /// file and so needs each file's own contents and `include` list, not
    /// the merged result.
    pub(crate) files: Vec<LoadedFile>,
    /// Where each `type: git` include's `(repo, ref)` was cloned — for
    /// [`crate::convert`], which looks in the clone for the bundle file a
    /// native load would pick.
    pub(crate) git_clones: HashMap<(crate::git_include::Remote, String), PathBuf>,
}

/// One file as the load parsed it, before merging.
#[derive(Debug)]
pub(crate) struct LoadedFile {
    /// Absolute and cleaned.
    pub path: PathBuf,
    pub file: ConfigFile,
    /// The bundle this file belongs to, or `None` for a file the project
    /// owner controls — the root, or a local include reached without
    /// crossing a `type: git` include.
    pub boundary: Option<Boundary>,
}

impl LoadedConfig {
    /// The file `container` was declared in, for [`crate::convert`] to put
    /// an item about it in that file's header.
    pub(crate) fn container_origin(&self, container: &str) -> Option<&Path> {
        self.container_origins.get(container).map(PathBuf::as_path)
    }

    /// The bundle `container` was declared in, or `None` for one declared in
    /// a file the project owner controls — for [`crate::convert`], whose
    /// items about a bundle's container go under the owned file that
    /// included the bundle.
    pub(crate) fn container_bundle(&self, container: &str) -> Option<&BundleId> {
        self.container_boundaries
            .get(container)
            .map(|boundary| &boundary.bundle.id)
    }

    /// Where each container was declared, as [`check_values`] and later
    /// [`LoadedProject::evaluate`] need it — before `extends`, so every
    /// container is its own supplier here.
    fn provenance(&self) -> Provenance {
        let batect_shaped = self
            .config
            .containers
            .keys()
            .filter(|name| {
                self.format
                    .is_batect_shaped(self.container_origins.get(*name).map(PathBuf::as_path))
            })
            .cloned()
            .collect();
        Provenance {
            base_paths: self.container_base_paths.clone(),
            boundaries: self.container_boundaries.clone(),
            batect_shaped,
            suppliers: HashMap::new(),
        }
    }
}

impl Config {
    /// The containers this project actually declares — the ones Ratect
    /// generated for it excluded.
    ///
    /// Today that means an [`ExternalHealthCheck`]'s companion, and it is
    /// what any count or listing shown *back to the user* should be built
    /// from: they didn't write those containers, and telling them their
    /// five-container project has eight is a question with no answer in
    /// their own file. Anything reasoning about what will actually run
    /// wants `containers` itself, companions and all.
    ///
    /// Derived rather than flagged, and unambiguously so:
    /// `expand_external_health_checks` refuses to load a project that
    /// declares or refers to a companion's name itself, so a container
    /// matching one can only ever be the generated one.
    pub fn declared_containers(&self) -> impl Iterator<Item = (&String, &Container)> {
        self.containers.iter().filter(|(name, _)| {
            !name
                .strip_prefix(EXTERNAL_HEALTH_CHECK_PREFIX)
                .and_then(|checked| self.containers.get(checked))
                .is_some_and(|checked| checked.external_health_check.is_some())
        })
    }

    /// Like [`load_from_file_with_git_cache`](Self::load_from_file_with_git_cache),
    /// using the production Git include cache (`~/.ratect/incl`, the real
    /// `git` binary) — see that method for the full behavior. Split out so
    /// tests can inject a fake cache instead.
    ///
    /// Loads in Batect-compatible mode (YAML only) — `ratect-compat`'s policy.
    /// The `ratect` binary uses [`load_from_file_native`](Self::load_from_file_native).
    pub async fn load_from_file(path: &Path) -> Result<LoadedConfig> {
        let git_cache = crate::git_include::GitIncludeCache::new();
        Self::load_from_file_with_git_cache(path, &git_cache).await
    }

    /// Like [`load_from_file`](Self::load_from_file), but in `ratect`'s native
    /// mode: a TOML root file, with TOML/YAML includes chosen by extension —
    /// see `ConfigFormat::Native`.
    pub async fn load_from_file_native(path: &Path) -> Result<LoadedConfig> {
        let git_cache = crate::git_include::GitIncludeCache::new();
        Self::load_from_file_native_with_git_cache(path, &git_cache).await
    }

    /// Parses the config file and resolves `include`s — but no path
    /// resolution or expression interpolation: that is
    /// [`LoadedProject::evaluate`]'s, once the caller knows which containers
    /// it needs and with which `--config-var`/`--config-vars-file` overrides.
    /// [`load_project`] is what follows this up with the load-time checks;
    /// the one this does itself is refusing a `ratect`-native field in a
    /// YAML file, while the file is parsed (`reject_native_fields`).
    ///
    /// A local file `include` entry is resolved relative to the directory of
    /// the file that declares it (not necessarily the root file's
    /// directory). A `type: git` entry is resolved relative to the root of
    /// its cloned repository instead — `git_cache` clones it (or reuses an
    /// existing clone) at most once per distinct `(repo, ref)` per call,
    /// memoized locally even across multiple include entries naming the same
    /// repo/ref. Both kinds are traversed breadth-first; an already-loaded
    /// file (by cleaned absolute path) is skipped rather than reloaded,
    /// which also makes an include cycle harmless rather than infinite. Only
    /// the root file may declare `project_name` or set `forbid_telemetry` to
    /// `true`, and no YAML file, root or included, may hold no configuration
    /// (`parse_yaml_config_file`); `containers`/`tasks`/
    /// `config_variables` are merged across every loaded file, and a name
    /// defined in more than one file is a hard error naming both files —
    /// matching Batect's own `include` semantics.
    ///
    /// **Containment**: once an include is reached *through* a Git include —
    /// the entry itself, or any local file include declared (transitively)
    /// by the file it named — its resolved path must stay within that Git
    /// repository's own clone directory. `repo`/`ref`/`path` are supplied by
    /// a config file that may itself have come from a third-party Git
    /// repository the caller doesn't fully control, and `path.join` treats
    /// an absolute `path` as replacing its base entirely (not erroring), so
    /// without this check a Git-included bundle could declare an absolute
    /// path, or a `../..` traversal, and pull in an arbitrary file from the
    /// host running `ratect` (e.g. another project's config, or a file with
    /// secrets in its `environment` values) rather than something from its
    /// own repository. The check is purely lexical for paths that don't
    /// exist yet (so it still rejects before ever touching the filesystem),
    /// and additionally re-checked against the *canonicalized* (symlink-
    /// resolved) paths once the target is confirmed to exist, since a
    /// malicious repository could otherwise plant a symlink inside its own
    /// clone that itself points back outside it. Local includes declared
    /// entirely within the caller's own project tree (never having crossed
    /// a Git include) are unrestricted, as before — matching the trust model
    /// local file includes already had prior to Git includes existing.
    pub async fn load_from_file_with_git_cache<G: crate::git_include::GitClient>(
        path: &Path,
        git_cache: &crate::git_include::GitIncludeCache<G>,
    ) -> Result<LoadedConfig> {
        Self::load_from_file_impl(path, git_cache, ConfigFormat::Compat, None, true).await
    }

    /// [`load_from_file_with_git_cache`](Self::load_from_file_with_git_cache)
    /// for `ratect config convert`, which reads a `ratect`-native container
    /// field in a YAML file rather than refusing it (an include entry's are
    /// refused as before, by `include_trust::check_dialect`): converting the project is that
    /// refusal's own way out under `ratect` (decisions/0021), and the field
    /// is legal in the TOML file it is carried into.
    pub async fn load_from_file_for_conversion<G: crate::git_include::GitClient>(
        path: &Path,
        git_cache: &crate::git_include::GitIncludeCache<G>,
    ) -> Result<LoadedConfig> {
        Self::load_from_file_impl(path, git_cache, ConfigFormat::Compat, None, false).await
    }

    /// Native-mode counterpart of
    /// [`load_from_file_with_git_cache`](Self::load_from_file_with_git_cache).
    /// Checks no bundle's written-for version, as it checks no root's —
    /// [`load_project_native`] is the load that does.
    pub async fn load_from_file_native_with_git_cache<G: crate::git_include::GitClient>(
        path: &Path,
        git_cache: &crate::git_include::GitIncludeCache<G>,
    ) -> Result<LoadedConfig> {
        Self::load_from_file_impl(path, git_cache, ConfigFormat::Native, None, true).await
    }

    /// [`load_from_file_native_with_git_cache`](Self::load_from_file_native_with_git_cache),
    /// also refusing a bundle whose written-for version `running` — the
    /// `ratect` binary's own version — can't honour
    /// ([`crate::written_for::check_bundle`], decisions/0020). Each Git
    /// include entry is checked as it is reached, even one reaching a bundle
    /// already loaded; a TOML entry file before it is parsed, and a YAML one
    /// once the load knows whether the bundle reaches a TOML file.
    pub(crate) async fn load_from_file_native_written_for<G: crate::git_include::GitClient>(
        path: &Path,
        git_cache: &crate::git_include::GitIncludeCache<G>,
        running: crate::written_for::Version,
    ) -> Result<LoadedConfig> {
        Self::load_from_file_impl(path, git_cache, ConfigFormat::Native, Some(running), true).await
    }

    async fn load_from_file_impl<G: crate::git_include::GitClient>(
        path: &Path,
        git_cache: &crate::git_include::GitIncludeCache<G>,
        format: ConfigFormat,
        running: Option<crate::written_for::Version>,
        refuse_native_fields: bool,
    ) -> Result<LoadedConfig> {
        let root_path = absolute_path(path)?;
        // Kept to tell whether the root is YAML ([`include_trust::BatectFile`]).
        let root = root_path.clone();
        let native_fields = if refuse_native_fields {
            NativeFields::Refused { root: &root }
        } else {
            NativeFields::Read
        };
        let root_file = format.parse(path, None, native_fields)?;
        reject_misplaced_ratect_version(path, None, &root_file, format, true)?;
        reject_services_in_yaml(path, None, &root_file, format)?;

        let mut seen: HashSet<PathBuf> = HashSet::new();
        seen.insert(root_path.clone());

        let mut effective_grants = EffectiveGrants::default();

        let mut git_repo_paths: HashMap<(crate::git_include::Remote, String), PathBuf> =
            HashMap::new();

        // Each entry with the file declaring it, which a written-for
        // refusal names.
        let mut queue: VecDeque<(PathBuf, Option<Boundary>, IncludeEntry)> = root_file
            .include
            .iter()
            .cloned()
            .map(|include| (root_path.clone(), None, include))
            .collect();

        // Every local include a bundle file declares, by the file declaring
        // it — loaded or already seen — so a YAML bundle entry file can be
        // judged by every file it reaches, not only those loaded through it.
        let mut bundle_local_includes: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        // Git include entries naming a YAML entry file, judged once the load
        // knows what each reaches.
        let mut yaml_bundle_entries: Vec<YamlBundleEntry> = Vec::new();

        let mut loaded: Vec<LoadedFile> = vec![LoadedFile {
            path: root_path,
            file: root_file,
            boundary: None,
        }];

        while let Some((declaring_file, boundary, include)) = queue.pop_front() {
            let containing_dir = declaring_file.parent().unwrap_or(Path::new(""));
            // Before `boundary` becomes a Git include's own, below.
            let declared_in = describe_origin(&declaring_file, boundary.as_ref());
            let declared_in_batect = format
                .reads_as_batect(&declaring_file)
                .then(|| format.batect_file(boundary.as_ref(), &root));
            let (resolved, boundary) = match &include {
                IncludeEntry::File { path } => {
                    let resolved = resolve_file_include(containing_dir, path, boundary.as_ref())?;
                    if boundary.is_some() {
                        bundle_local_includes
                            .entry(declaring_file.clone())
                            .or_default()
                            .push(resolved.clone());
                    }
                    (resolved, boundary)
                }
                IncludeEntry::Git {
                    repo,
                    git_ref,
                    path,
                    allow_host_paths,
                    allow_nested_git_includes,
                    reviewed_ratect_version,
                } => {
                    let asked = Grants {
                        host_paths: *allow_host_paths,
                        nested_git: *allow_nested_git_includes,
                    };
                    let declaring = boundary.as_ref().map(|boundary| &boundary.bundle);
                    include_trust::check_dialect(
                        asked,
                        reviewed_ratect_version.is_some(),
                        declaring,
                        &declared_in,
                        declared_in_batect,
                        repo,
                        format,
                    )?;
                    // The single value every native-only behaviour below keys
                    // off, derived once so the nested-Git permission and the
                    // clone-detail redaction can never disagree about which
                    // includes are a bundle's own.
                    let restricted = include_trust::restricting(declaring, format);
                    // Before anything about this include's target is
                    // resolved — in particular, before any clone — so a
                    // refused bundle's remote is never even reached.
                    include_trust::check_may_declare_git(restricted, repo)?;
                    // An explicit `path` is the single candidate; a pathless
                    // bundle probes the format's default names in order.
                    // Known before the clone, so a failed one can name them.
                    let candidates = match path {
                        Some(path) => vec![path.clone()],
                        None => format
                            .bundle_candidates()
                            .iter()
                            .map(|name| name.to_string())
                            .collect(),
                    };
                    let key = (repo.clone(), git_ref.clone());
                    let repo_dir =
                        match git_repo_paths.get(&key) {
                            Some(dir) => dir.clone(),
                            None => {
                                let dir = git_cache.ensure_cached(repo, git_ref).await.map_err(
                                    |error| {
                                        include_trust::hide_clone_detail(
                                            error,
                                            repo,
                                            git_ref,
                                            &candidates,
                                            restricted,
                                        )
                                    },
                                )?;
                                git_repo_paths.insert(key, dir.clone());
                                dir
                            }
                        };
                    let boundary = Boundary {
                        repo_dir: repo_dir.clone(),
                        bundle: Bundle::granted(
                            declaring,
                            BundleId {
                                remote: repo.clone(),
                                git_ref: git_ref.clone(),
                            },
                            asked,
                        ),
                    };
                    (
                        resolve_include_target(&repo_dir, &candidates, Some(&boundary))?,
                        Some(boundary),
                    )
                }
            };

            // The nested-Git question was already answered above (for a
            // `type: git` include) or does not apply at all (a local one) —
            // only containment remains to check here.
            include_trust::boundary_contains(boundary.as_ref(), &resolved)?;
            // Before the `seen` check below, since every entry reaching a
            // bundle is judged, and before the parse, so a bundle written for
            // a newer Ratect is refused for that.
            if let (
                Some(running),
                IncludeEntry::Git {
                    reviewed_ratect_version,
                    ..
                },
                Some(entry_boundary),
            ) = (running, &include, boundary.as_ref())
            {
                yaml_bundle_entries.extend(check_bundle_entry(
                    &resolved,
                    entry_boundary,
                    declared_in,
                    declared_in_batect,
                    reviewed_ratect_version.as_deref(),
                    running,
                )?);
            }
            // `None` where there is no boundary — an owned file, contained
            // by nothing. Kept distinct from a boundary granting nothing all
            // the way into `EffectiveGrants`, since the two are opposites.
            let effective = boundary.as_ref().map(|boundary| boundary.bundle.trust);
            if !seen.insert(resolved.clone()) {
                // Already loaded by another route, so whatever trust this
                // entry arrived carrying cannot apply. Which repository the
                // refusal names depends on where that trust came from: a
                // `type: git` entry carries its own grant, while a local
                // include carries the boundary of the bundle it sits in — and
                // that bundle's include entry is where the owner wrote the
                // flag, so naming it points at the line to edit.
                //
                // Both are `None` together, for an owned file's own local
                // include: no boundary, so no trust arrived and no repository
                // is involved to name.
                let repo = include_repo(&include)
                    .or_else(|| boundary.as_ref().map(|boundary| &boundary.bundle.id.remote));
                if let (Some(repo), Some(wanted)) = (repo, effective) {
                    effective_grants.check(&resolved, wanted, repo)?;
                }
                continue;
            }
            effective_grants.record(resolved.clone(), effective);

            let file = format.parse(&resolved, boundary.as_ref(), native_fields)?;
            reject_misplaced_ratect_version(
                &resolved,
                boundary.as_ref(),
                &file,
                format,
                matches!(include, IncludeEntry::Git { .. }),
            )?;
            reject_services_in_yaml(&resolved, boundary.as_ref(), &file, format)?;
            if file.project_name.is_some() {
                anyhow::bail!(
                    "Included file {} declares 'project_name', but only the root \
                     configuration file can do so.",
                    describe_file(&resolved, boundary.as_ref())
                );
            }
            if file.forbid_telemetry == Some(true) {
                anyhow::bail!(
                    "Included file {} sets 'forbid_telemetry' to true, but only the root \
                     configuration file can forbid telemetry.",
                    describe_file(&resolved, boundary.as_ref())
                );
            }

            queue.extend(
                file.include
                    .iter()
                    .cloned()
                    .map(|include| (resolved.clone(), boundary.clone(), include)),
            );
            loaded.push(LoadedFile {
                path: resolved,
                file,
                boundary,
            });
        }

        if let Some(running) = running {
            for entry in &yaml_bundle_entries {
                entry.check(&bundle_local_includes, running)?;
            }
        }

        let project_name =
            format.project_name(&loaded[0].path, loaded[0].file.project_name.as_deref())?;
        let forbid_telemetry = loaded[0].file.forbid_telemetry;

        let mut containers = IndexMap::new();
        let mut container_base_paths = HashMap::new();
        let mut container_boundaries: HashMap<String, Boundary> = HashMap::new();
        let mut container_origins: HashMap<String, PathBuf> = HashMap::new();
        let mut tasks = IndexMap::new();
        let mut config_variables = IndexMap::new();
        // Every file each name is defined in, in load order — judged once
        // every file has loaded, so a duplicate's error can name them all.
        let mut container_files: IndexMap<&str, Vec<(&Path, Option<&Boundary>)>> = IndexMap::new();
        let mut task_files: IndexMap<&str, Vec<(&Path, Option<&Boundary>)>> = IndexMap::new();
        let mut config_variable_files: IndexMap<&str, Vec<(&Path, Option<&Boundary>)>> =
            IndexMap::new();
        let mut services = IndexMap::new();
        let mut service_files: IndexMap<&str, Vec<(&Path, Option<&Boundary>)>> = IndexMap::new();

        // Borrowed, not consumed: each file is kept whole in `files` for
        // `crate::convert`, which needs it as parsed rather than merged.
        for LoadedFile {
            path: file_path,
            file,
            boundary,
        } in &loaded
        {
            let file_dir = file_path.parent().unwrap_or(Path::new("")).to_path_buf();
            for (name, container) in &file.containers {
                let files = container_files.entry(name).or_default();
                files.push((file_path, boundary.as_ref()));
                if files.len() == 1 {
                    container_origins.insert(name.clone(), file_path.clone());
                    container_base_paths.insert(name.clone(), file_dir.clone());
                    if let Some(boundary) = boundary {
                        container_boundaries.insert(name.clone(), boundary.clone());
                    }
                    containers.insert(name.clone(), container.clone());
                }
            }
            for (name, task) in &file.tasks {
                let files = task_files.entry(name).or_default();
                files.push((file_path, boundary.as_ref()));
                if files.len() == 1 {
                    tasks.insert(name.clone(), task.clone());
                }
            }
            for (name, var) in file.config_variables.iter().flatten() {
                let files = config_variable_files.entry(name).or_default();
                files.push((file_path, boundary.as_ref()));
                if files.len() == 1 {
                    config_variables.insert(name.clone(), var.clone());
                }
            }
            for (name, group) in &file.services {
                let files = service_files.entry(name).or_default();
                files.push((file_path, boundary.as_ref()));
                if files.len() == 1 {
                    services.insert(name.clone(), group.clone());
                }
            }
        }
        // Tasks, then containers, then config variables, as Batect checks
        // them; within each, the first duplicated name as declared.
        for (kind, defined_in) in [
            ("task", &task_files),
            ("container", &container_files),
            ("config variable", &config_variable_files),
            ("service group", &service_files),
        ] {
            if let Some((name, files)) = defined_in.iter().find(|(_, files)| files.len() > 1) {
                let files: Vec<String> = files
                    .iter()
                    .map(|(file, boundary)| describe_file(file, *boundary))
                    .collect();
                anyhow::bail!(
                    "The {kind} '{name}' is defined in multiple files: {}",
                    crate::engine::human_readable_list(&files, "and")
                );
            }
        }

        Ok(LoadedConfig {
            config: Config {
                project_name,
                containers,
                tasks,
                config_variables: if config_variables.is_empty() {
                    None
                } else {
                    Some(config_variables)
                },
                forbid_telemetry,
                services,
            },
            container_base_paths,
            container_boundaries,
            container_origins,
            format,
            files: loaded,
            git_clones: git_repo_paths,
        })
    }

    /// Loads a `--config-vars-file`: a flat YAML map of config variable names
    /// to values, in the same format/parser as `batect.yml` itself.
    ///
    /// Every value is a string, as in Batect (which decodes the file with
    /// `String.serializer()`): an unquoted number or boolean is read as the
    /// text written, so `3.10` stays `"3.10"` rather than being resolved to a
    /// float and reformatted as `"3.1"` (#324). A null is still refused, as
    /// Batect's non-null decode refuses it. Both are the `yaml` module's,
    /// shared with `batect.yml`.
    pub fn load_config_vars_file(path: &Path) -> Result<HashMap<String, String>> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to open config vars file {:?}", path))?;
        crate::yaml::from_str(&text)
            .with_context(|| format!("Failed to parse config vars file {:?}", path))
    }

    /// Like [`load_config_vars_file`](Self::load_config_vars_file), but for
    /// `ratect`'s native mode: the file's format follows its extension, so
    /// `ratect.local.toml` is parsed as TOML while an explicitly-named
    /// `batect.local.yml` (or any `.yml`/`.yaml`) is still YAML. Either way a
    /// flat `name = "value"` / `name: value` map of config-variable values.
    pub fn load_config_vars_file_native(path: &Path) -> Result<HashMap<String, String>> {
        match config_file_format(path)? {
            FileFormat::Yaml => Self::load_config_vars_file(path),
            FileFormat::Toml => {
                let text = std::fs::read_to_string(path)
                    .with_context(|| format!("Failed to open config vars file {:?}", path))?;
                toml_from_str(&text)
                    .with_context(|| format!("Failed to parse config vars file {:?}", path))
            }
        }
    }
}

/// Rejects a value of the file's own that is wrong whatever machine reads it
/// — the load-time half of [decisions/0014](../../decisions/0014-config-checked-at-load-evaluated-per-task.md),
/// run for every command that loads the project. Evaluates nothing: a field
/// that may hold an expression is judged here only when it is a literal,
/// and left for [`LoadedProject::evaluate`] otherwise. That covers a
/// `run_as_current_user.home_directory`'s shape (always literal, #462) and a
/// Git-included container's host paths staying inside its [`Boundary`].
///
/// An expression's syntax, which no machine could read either, is judged
/// earlier still, while the file is read ([`checked_expression`], #385), so
/// the error is located in the file.
///
/// Runs **before** [`resolve_extends`], on each container as declared, and
/// may therefore only judge one field's own internal shape — that a
/// `home_directory` is absolute, that `build_ssh` ids are unique. That is
/// safe for exactly those rules: `inherit_container_fields` replaces a field
/// whole rather than merging into it, so an inherited value is identical to
/// one this pass already judged on the parent, against the parent's own
/// file and boundary.
///
/// A rule spanning **two** fields is not safe here and belongs after
/// `resolve_extends` — with [`reject_conflicting_cache_scopes`],
/// [`reject_run_to_completion_conflicts`] and the rest — because `extends`
/// can supply one side of it and not the other, so this pass sees a
/// combination the container does not actually end up with. Nor may a rule
/// here read a *container's* fields while judging a task —
/// `container_names_in_task` walks `dependencies`, which is inherited like
/// anything else.
///
/// None of that is hypothetical. Three rules lived here and were wrong to:
/// `run_to_completion`'s conflict with `health_check`/`setup_commands` and
/// the `cache`-mount path rule both accepted every inherited case, and the
/// `customise` membership rule *rejected* valid ones. Each moved out only
/// after the one before it had been found, which is the reason this
/// paragraph exists rather than another comment asserting the pass is fine.
///
/// Containers and tasks are each judged in the order the files declare
/// them, so of several offenders the first declared is reported
/// (decisions/0014).
fn check_values(config: &Config, provenance: &Provenance, project_directory: &Path) -> Result<()> {
    for (container_name, container) in &config.containers {
        let anchor = provenance.anchor(container_name, project_directory);
        // One attribution point for the whole block, as in
        // `evaluate_container`: nothing below knows which container asked.
        (|| -> Result<()> {
            for volume in container.volumes.iter().flatten() {
                match volume {
                    // A cache `name` becomes a host directory under
                    // `--cache-type directory`, so it is checked before
                    // anything can join it onto one. It is a plain string,
                    // not an expression, matching Batect's own `CacheMount`
                    // typing; its Docker volume name or host directory is
                    // resolved once `--cache-type` and the project's cache
                    // key are known — see `crate::cache::resolve_cache_mount`.
                    VolumeMount::Cache(cache) => validate_cache_name(&cache.name)?,
                    // A compact entry in a Batect-format file is a literal
                    // even when it holds a `$` or `<` (#379), so it is
                    // judged now — `check_literal_path` would defer it.
                    VolumeMount::Local(local)
                        if !local.local_is_expression(anchor.batect_shaped) =>
                    {
                        if anchor.boundary.is_some() {
                            anchor_path(&local.local, &anchor, HostPathField::Volumes)?;
                        }
                    }
                    VolumeMount::Local(local) => {
                        check_literal_path(&local.local, &anchor, HostPathField::Volumes)?
                    }
                    // `container`/`options` are plain strings too, matching
                    // Batect's own `TmpfsMount` typing.
                    VolumeMount::Tmpfs(_) => {}
                }
            }
            if let Some(build_directory) = &container.build_directory {
                check_literal_path(build_directory, &anchor, HostPathField::BuildDirectory)?;
            }
            for secret in container.build_secrets.iter().flat_map(HashMap::values) {
                // `Environment` is a literal host env var *name*, not itself
                // an expression — matches Batect's own `String` (not
                // `Expression`) typing for that variant.
                if let BuildSecret::Path(path) = secret {
                    check_literal_path(path, &anchor, HostPathField::BuildSecrets)?;
                }
            }
            // Batect parses every command line while decoding the file
            // (#377), so a bad one fails every command that loads it, not
            // only the task that reaches it after its dependencies started.
            for (field, command) in [
                ("command", &container.command),
                ("entrypoint", &container.entrypoint),
            ] {
                if let Some(command) = command {
                    crate::docker::tokenize_command_line(command)
                        .with_context(|| format!("has an invalid '{field}'"))?;
                }
            }
            for setup_command in container.setup_commands.iter().flatten() {
                crate::docker::tokenize_command_line(&setup_command.command)
                    .context("has an invalid setup command")?;
            }
            let mut ids_seen = HashSet::new();
            for agent in container.build_ssh.iter().flatten() {
                if !ids_seen.insert(agent.id.as_str()) {
                    // A Dockerfile selects an agent by id, so two entries
                    // claiming one id have no defined meaning — rejected here
                    // rather than silently letting one win, matching Batect's
                    // own `checkForDuplicateSSHAgents`.
                    anyhow::bail!(
                        "has more than one 'build_ssh' entry with the id \
                         '{}', but each SSH agent must have a unique id",
                        printable(&agent.id)
                    );
                }
                for path in &agent.paths {
                    check_literal_path(path, &anchor, HostPathField::BuildSsh)?;
                }
            }
            if let Some(run_as_current_user) = &container.run_as_current_user {
                if run_as_current_user.enabled {
                    let home_directory =
                        run_as_current_user.home_directory.as_ref().ok_or_else(|| {
                            anyhow::anyhow!(
                                "has 'run_as_current_user.enabled' set to true, \
                                 but no 'home_directory' was provided",
                            )
                        })?;
                    // Not an expression at all: Batect reads it as a plain
                    // string (#462).
                    check_home_directory("run_as_current_user.home_directory", home_directory)?;
                } else if run_as_current_user.home_directory.is_some() {
                    anyhow::bail!(
                        "has 'run_as_current_user.home_directory' set, but \
                         'run_as_current_user.enabled' is not true",
                    );
                }
            }
            if let Some(identity) = &container.identity {
                if !crate::expressions::contains_expression(&identity.home) {
                    check_identity_home(&identity.home)?;
                }
            }
            Ok(())
        })()
        .with_context(|| format!("Container '{container_name}'"))?;
    }

    for (task_name, task) in &config.tasks {
        if task.run.is_none() && task.prerequisites.as_ref().is_none_or(|p| p.is_empty()) {
            anyhow::bail!(
                "Task '{}' must have at least one of 'run' or 'prerequisites'",
                task_name
            );
        }
        match (&task.run, &task.dependencies) {
            (None, Some(dependencies)) if !dependencies.is_empty() => {
                anyhow::bail!(
                    "Task '{}' has 'dependencies' but no 'run' — 'run' is required if \
                     'dependencies' is provided",
                    task_name
                );
            }
            (Some(run), Some(dependencies)) if dependencies.contains(&run.container) => {
                anyhow::bail!(
                    "Task '{}' cannot have container '{}' as both the main task \
                     container (via 'run') and a task-level dependency",
                    task_name,
                    printable(&run.container)
                );
            }
            _ => {}
        }
        if let Some(run) = &task.run {
            for (field, command) in [("command", &run.command), ("entrypoint", &run.entrypoint)] {
                if let Some(command) = command {
                    crate::docker::tokenize_command_line(command).with_context(|| {
                        format!("Task '{task_name}' has an invalid 'run.{field}'")
                    })?;
                }
            }
        }
        if let (Some(run), Some(customise)) = (&task.run, &task.customise) {
            if let Some(customisation_name) = customise.keys().find(|n| *n == &run.container) {
                anyhow::bail!(
                    "Cannot apply customisations to main task container '{}' in task \
                     '{}'. Set the corresponding properties on 'run' instead",
                    printable(customisation_name),
                    task_name
                );
            }
            // Whether a customised container is *in* the task's graph
            // depends on container `dependencies`, which `extends` can
            // supply — so that half lives in
            // `reject_customisations_outside_the_task_graph`, after
            // inheritance. See this function's own doc comment.
        }
    }

    Ok(())
}

/// Judges a host path at load when it is a literal and its container came
/// from a Git include: whether it stays inside that bundle's [`Boundary`]
/// needs nothing from the machine but the home directory a leading `~`
/// expands to. A path holding an expression is judged when evaluated.
fn check_literal_path(path: &str, anchor: &Anchor<'_>, contained: HostPathField) -> Result<()> {
    if anchor.boundary.is_some() && !crate::expressions::contains_expression(path) {
        anchor_path(path, anchor, contained)?;
    }
    Ok(())
}

/// The shape a container's home must have, whichever `field` names it
/// (`run_as_current_user.home_directory` or `identity.home`) — judged at load
/// on a literal ([`check_values`]) and on an evaluated expression
/// ([`evaluate_container`]). Not `anchor_path`: this is a path *inside the
/// container*, never resolved against a base path.
fn check_home_directory(field: &str, home_directory: &str) -> Result<()> {
    if !home_directory.starts_with('/') {
        anyhow::bail!(
            "has an invalid '{field}': '{}' is not an absolute path",
            printable(home_directory)
        );
    }
    // A home is interpolated raw into a colon-delimited `/etc/passwd` line
    // (`user::generate_passwd_file`, `user::edit_passwd_home`) — a `:` shifts
    // that line's fields, and a
    // newline/other control character injects an entirely new
    // (attacker-chosen) entry.
    if home_directory.contains(':') || home_directory.chars().any(char::is_control) {
        anyhow::bail!(
            "has an invalid '{field}': '{}' contains a ':' or a control character, which \
             would corrupt the /etc/passwd entry it is written into",
            printable(home_directory)
        );
    }
    // The home is *created*, by uploading its leaf into its parent
    // (`docker.rs`'s `build_owned_directory_tar`), so it needs a leaf as
    // `Path::file_name` sees it on the path as written — the same call that
    // function makes, so the two agree. `/` and anything ending in `..` have
    // none, and used to fail there, after the container existed. Not
    // cleaned first: `/srv/x/..` cleans to `/srv`, but the raw path is what
    // reaches Docker.
    if Path::new(home_directory).file_name().is_none() {
        anyhow::bail!(
            "has an invalid '{field}': '{}' has no directory name to create",
            printable(home_directory)
        );
    }
    Ok(())
}

/// [`check_home_directory`], and no `..`. Docker's stat follows a symbolic link
/// before a `..`, as the kernel does, but its upload cleans the path first, so the
/// two can mean different directories, and a home could be created somewhere
/// other than where `$HOME` points. `run_as_current_user.home_directory` is
/// Batect's, so it keeps its own rules.
fn check_identity_home(home: &str) -> Result<()> {
    check_home_directory("identity.home", home)?;
    if identity_home_has_a_parent_component(home) {
        anyhow::bail!(
            "has an invalid 'identity.home': '{}' contains a '..'",
            printable(home)
        );
    }
    Ok(())
}

/// The `..` [`check_identity_home`] refuses, which a Batect-format
/// `home_directory` may hold: `config convert` has to say so.
pub(crate) fn identity_home_has_a_parent_component(home: &str) -> bool {
    Path::new(home)
        .components()
        .any(|component| component == std::path::Component::ParentDir)
}

/// Every declared config variable's value — an override from
/// `--config-var`/`--config-vars-file` (or `ratect.local.toml`), else its
/// `default`, else `None` — plus the built-in `batect.project_directory`.
/// An override for a variable the file doesn't declare is refused here,
/// where overrides are first read.
fn config_variable_values(
    config: &Config,
    config_var_overrides: &HashMap<String, String>,
    project_directory: &Path,
) -> Result<HashMap<String, Option<String>>> {
    let mut override_names: Vec<&String> = config_var_overrides.keys().collect();
    override_names.sort_unstable();
    for key in override_names {
        let declared = config
            .config_variables
            .as_ref()
            .is_some_and(|vars| vars.contains_key(key));
        if !declared {
            anyhow::bail!(
                "Config variable '{}' was given a value via --config-var/--config-vars-file, \
                 but isn't declared in 'config_variables'",
                printable(key)
            );
        }
    }

    let mut config_vars: HashMap<String, Option<String>> = HashMap::new();
    for (name, var) in config.config_variables.iter().flatten() {
        let value = config_var_overrides
            .get(name)
            .cloned()
            .or_else(|| var.default.clone());
        config_vars.insert(name.clone(), value);
    }
    // Batect's one built-in config variable: the absolute path of the
    // directory containing the config file. Not user-declarable
    // (its `batect` prefix is reserved) or overridable via --config-var — the
    // guard above already stops that, since only *declared* names can be
    // overridden.
    config_vars.insert(
        PROJECT_DIRECTORY_VAR.to_string(),
        Some(project_directory.display().to_string()),
    );
    Ok(config_vars)
}

/// Interpolates one expression-bearing value, naming the field and the
/// expression when it can't be — the variable alone, which is all
/// `expressions` knows, doesn't say where to look (#297). `field` is how
/// the message names it, quoting included: `'environment.TOKEN'`, or
/// `'build_ssh' entry 'default'` for a list entry named by its id.
fn evaluate_value(
    field: &str,
    value: &str,
    host_env: &impl Fn(&str) -> Option<String>,
    config_vars: &HashMap<String, Option<String>>,
) -> Result<String> {
    crate::expressions::interpolate(value, host_env, config_vars)
        .with_context(|| format!("cannot evaluate {field} ('{}')", printable(value)))
}

/// Evaluates every expression-bearing value of one container — `image`
/// (except in a Batect-format file, which refuses an expression there at
/// load and uses anything else as written), `environment`, local `volumes`
/// host paths, `build_directory`, `build_args`, `build_secrets` paths,
/// `build_ssh` paths and `identity.home` — then resolves each host path
/// against the file that declared it and judges what [`check_values`] could
/// only judge on a literal. Each of these fields' readers checks its syntax
/// as the file is read ([`checked_expression`]), so a field added here needs
/// one too — and a place in `written_for::expressions`, or the written-for
/// detectors reading expressions don't look in it, which
/// `tests/written_for_fields.rs` fails on once a format twin sets the field.
///
/// Each path-bearing field is anchored on its **supplier**: the container in
/// the `extends` chain whose value it is ([`Provenance::suppliers`]), so an
/// inherited relative path resolves against its parent's own file and stays
/// inside its parent's boundary.
///
/// Returns every value that failed, in field order, each naming its field
/// and expression — not only the first, for `ratect config validate` and
/// `ratect doctor`, which report them all. A value that fails is left as
/// written.
fn evaluate_container(
    name: &str,
    container: &mut Container,
    provenance: &Provenance,
    project_directory: &Path,
    host_env: &impl Fn(&str) -> Option<String>,
    config_vars: &HashMap<String, Option<String>>,
) -> Vec<anyhow::Error> {
    let mut failures = Vec::new();
    let suppliers = provenance.suppliers_of(name);
    let anchor = |supplier: &str| provenance.anchor(supplier, project_directory);
    let resolve = |field: &str, contained: HostPathField, path: &str, anchor: &Anchor<'_>| {
        let evaluated = evaluate_value(field, path, host_env, config_vars)?;
        let resolved = anchor_path(&evaluated, anchor, contained)
            .with_context(|| deferred_check_context(field, path))?;
        Ok(resolved.display().to_string())
    };

    // A Batect-format file's `image` is a literal, never unescaped: Batect
    // reads no expression there, and one that looks like it was refused at
    // load (#382).
    if let Some(image) = &mut container.image {
        if Container::image_is_expression(anchor(&suppliers.image).batect_shaped) {
            store_or_record(
                image,
                evaluate_value("'image'", image, host_env, config_vars),
                &mut failures,
            );
        }
    }
    for (key, value) in container.environment.iter_mut().flatten() {
        let evaluated = evaluate_value(
            &format!("'environment.{}'", printable(key)),
            value,
            host_env,
            config_vars,
        );
        store_or_record(value, evaluated, &mut failures);
    }
    let volumes_anchor = anchor(&suppliers.volumes);
    for volume in container.volumes.iter_mut().flatten() {
        // `Cache` and `Tmpfs` mounts hold no expression — see `check_values`.
        if let VolumeMount::Local(local) = volume {
            let resolved = if local.local_is_expression(volumes_anchor.batect_shaped) {
                resolve(
                    "'volumes'",
                    HostPathField::Volumes,
                    &local.local,
                    &volumes_anchor,
                )
            } else {
                anchor_path(&local.local, &volumes_anchor, HostPathField::Volumes)
                    .map(|resolved| resolved.display().to_string())
                    .with_context(|| {
                        format!(
                            "has an invalid 'volumes' entry '{}'",
                            printable(&local.local)
                        )
                    })
            };
            store_or_record(&mut local.local, resolved, &mut failures);
        }
    }
    if let Some(build_directory) = &mut container.build_directory {
        let build_directory_anchor = anchor(&suppliers.build_directory);
        let resolved = resolve(
            "'build_directory'",
            HostPathField::BuildDirectory,
            build_directory,
            &build_directory_anchor,
        );
        if let (Ok(resolved), Some((boundary, _))) = (&resolved, build_directory_anchor.boundary) {
            container.build_directory_in_bundle =
                boundary.describe_in_checkout(Path::new(resolved));
        }
        store_or_record(build_directory, resolved, &mut failures);
    }
    for (key, value) in container.build_args.iter_mut().flatten() {
        let evaluated = evaluate_value(
            &format!("'build_args.{}'", printable(key)),
            value,
            host_env,
            config_vars,
        );
        store_or_record(value, evaluated, &mut failures);
    }
    let build_secrets_anchor = anchor(&suppliers.build_secrets);
    for (key, secret) in container.build_secrets.iter_mut().flatten() {
        if let BuildSecret::Path(path) = secret {
            let resolved = resolve(
                &format!("'build_secrets.{}'", printable(key)),
                HostPathField::BuildSecrets,
                path,
                &build_secrets_anchor,
            );
            store_or_record(path, resolved, &mut failures);
        }
    }
    let build_ssh_anchor = anchor(&suppliers.build_ssh);
    for agent in container.build_ssh.iter_mut().flatten() {
        let field = format!("'build_ssh' entry '{}'", printable(&agent.id));
        for path in &mut agent.paths {
            let resolved = resolve(&field, HostPathField::BuildSsh, path, &build_ssh_anchor);
            store_or_record(path, resolved, &mut failures);
        }
    }
    if let Some(identity) = &mut container.identity {
        let field = "'identity.home'";
        let checked =
            evaluate_value(field, &identity.home, host_env, config_vars).and_then(|value| {
                check_identity_home(&value)
                    .with_context(|| deferred_check_context(field, &identity.home))?;
                Ok(value)
            });
        store_or_record(&mut identity.home, checked, &mut failures);
    }
    failures
}

/// Evaluates a task's own expression-bearing values: its `run.environment`
/// and each `customise.<container>.environment` (#373), whose syntax is
/// checked as the file is read ([`checked_expression`]) — and which
/// `written_for::expressions` lists, as it does `evaluate_container`'s.
/// Returns every value that failed, as [`evaluate_container`] does.
fn evaluate_task(
    task: &mut Task,
    host_env: &impl Fn(&str) -> Option<String>,
    config_vars: &HashMap<String, Option<String>>,
) -> Vec<anyhow::Error> {
    let mut failures = Vec::new();
    let environment = task
        .run
        .iter_mut()
        .flat_map(|run| run.environment.iter_mut().flatten());
    for (key, value) in environment {
        let evaluated = evaluate_value(
            &format!("'run.environment.{}'", printable(key)),
            value,
            host_env,
            config_vars,
        );
        store_or_record(value, evaluated, &mut failures);
    }
    // In the order the task declares them, so of two bad values the first
    // declared is reported (decisions/0014).
    for (container, customisation) in task.customise.iter_mut().flatten() {
        for (key, value) in customisation.environment.iter_mut().flatten() {
            let evaluated = evaluate_value(
                &format!("'customise.{container}.environment.{}'", printable(key)),
                value,
                host_env,
                config_vars,
            );
            store_or_record(value, evaluated, &mut failures);
        }
    }
    failures
}

/// Stores one evaluated value, or records why it couldn't be, leaving the
/// value as written.
fn store_or_record(
    target: &mut String,
    evaluated: Result<String>,
    failures: &mut Vec<anyhow::Error>,
) {
    match evaluated {
        Ok(value) => *target = value,
        Err(error) => failures.push(error),
    }
}

/// The context for a check deferred from load ([`check_values`]) failing on
/// an evaluated value: the check's own message names the value, which
/// doesn't say which field or expression it came from.
fn deferred_check_context(field: &str, expression: &str) -> String {
    format!(
        "{field} ('{}') evaluates to a value that can't be used",
        printable(expression)
    )
}

/// Where each container came from, as far as evaluating it needs to know —
/// kept by [`LoadedProject`] for [`LoadedProject::evaluate`].
#[derive(Debug, Default)]
struct Provenance {
    /// The directory of the file each container was declared in — what its
    /// relative host paths resolve against. A container absent here (one
    /// Ratect generated, or a `Config` built without the loader) resolves
    /// against the project directory.
    base_paths: HashMap<String, PathBuf>,
    /// The Git boundary a container's host paths must stay within, for every
    /// container whose origin file was reached (directly or via a nested
    /// local include) through a `type: git` include — see
    /// `Boundary::check_path_allowed`. A container absent from this map was
    /// declared entirely within the caller's own local project tree and has
    /// no such restriction, matching the trust model local includes already
    /// had.
    boundaries: HashMap<String, Boundary>,
    /// The containers declared in a Batect-format file — see
    /// [`ConfigFormat::batect_shaped_containers`] — whose `image` and compact
    /// `volumes` host paths are used as written rather than evaluated, as
    /// Batect does (#382, #379).
    batect_shaped: HashSet<String>,
    /// Which container in an `extends` chain supplied each path-bearing
    /// field, recorded by [`resolve_extends`]. A container absent here
    /// supplied all of its own.
    suppliers: HashMap<String, Suppliers>,
}

/// For one container, which container's declaration each field that is
/// anchored on its declaring file came from — itself, or an `extends`
/// ancestor. `extends` takes a field whole from one container in the chain,
/// so one name per field is enough. Two aren't here for a path: `image` is for
/// [`Provenance::batect_shaped`], since a YAML-declared parent's stays literal
/// in a native child that inherits it, and `run_as_current_user` is for naming
/// the parent in [`reject_inherited_run_as_current_user`]'s refusal.
#[derive(Debug, Clone)]
struct Suppliers {
    image: String,
    volumes: String,
    build_directory: String,
    build_secrets: String,
    build_ssh: String,
    run_as_current_user: String,
}

impl Suppliers {
    /// A container that supplied every field itself.
    fn own(name: &str) -> Self {
        Suppliers {
            image: name.to_string(),
            volumes: name.to_string(),
            build_directory: name.to_string(),
            build_secrets: name.to_string(),
            build_ssh: name.to_string(),
            run_as_current_user: name.to_string(),
        }
    }
}

/// What a supplier's path-bearing value is resolved against — see
/// [`Provenance::anchor`].
struct Anchor<'a> {
    base_path: &'a Path,
    /// The supplier's Git boundary, with the project directory that is its
    /// second allowed root — see `Boundary::check_path_allowed`.
    boundary: Option<(&'a Boundary, &'a Path)>,
    batect_shaped: bool,
}

impl Provenance {
    fn anchor<'a>(&'a self, supplier: &str, project_directory: &'a Path) -> Anchor<'a> {
        Anchor {
            base_path: self
                .base_paths
                .get(supplier)
                .map(PathBuf::as_path)
                .unwrap_or(project_directory),
            boundary: self
                .boundaries
                .get(supplier)
                .map(|boundary| (boundary, project_directory)),
            batect_shaped: self.batect_shaped.contains(supplier),
        }
    }

    fn suppliers_of(&self, container: &str) -> Suppliers {
        self.suppliers
            .get(container)
            .cloned()
            .unwrap_or_else(|| Suppliers::own(container))
    }
}

/// Expands a leading `~` to the host user's home directory, matching Batect's
/// own `PathResolver.resolveHomeDir` — so a volume like `~/.cache/trivy`
/// mounts the real cache directory rather than a literal `~` directory under
/// the project.
///
/// Only when the *first path component* is exactly `~`, which is Batect's rule
/// (its check is `path.startsWith(Path("~"))`, a component comparison, not a
/// string prefix). So `~` and `~/x` expand, while `~user/x` doesn't — bash's
/// "another user's home" form is not supported there and isn't here either,
/// and a path with `~` anywhere but the front is untouched. `None` means
/// there was nothing to expand, leaving the caller's own handling alone.
fn expand_home_directory(path: impl AsRef<Path>) -> Result<Option<PathBuf>> {
    let path = path.as_ref();
    let mut components = path.components();
    let leads_with_tilde = matches!(
        components.next(),
        Some(std::path::Component::Normal(first)) if first == "~"
    );
    if !leads_with_tilde {
        return Ok(None);
    }
    let home = crate::user::home_directory(&format!(
        "'~' in path '{}'",
        printable(&path.display().to_string())
    ))?;
    // For a bare `~` the remainder is empty, and joining that yields the home
    // directory itself.
    Ok(Some(home.join(components.as_path())))
}

/// A path a command-line option was given — or a variable that defaults
/// one, such as `DOCKER_CONFIG` — as Batect's `PathResolver` resolves one: a leading `~` expanded (see `expand_home_directory`),
/// then `.` and `..` removed lexically, without asking the filesystem — so
/// `link/../batect.yml` is `batect.yml` even when `link` is a symlink,
/// where the operating system would follow the link first. A leading `..`
/// stays, as Java's `normalize()` keeps it. Left relative, unlike Batect's,
/// which only an error message could tell apart.
pub fn resolve_option_path(path: &Path) -> Result<PathBuf> {
    Ok(expand_home_directory(path)?
        .unwrap_or_else(|| path.to_path_buf())
        .clean())
}

/// Expands a leading `~` in an already-evaluated host path (see
/// [`expand_home_directory`]), resolves the result to an absolute path
/// (relative to the anchor's base path) if it's relative, and checks it
/// against the anchor's Git boundary, if any. Evaluation comes first because
/// an expression can itself resolve to an absolute path (e.g. a
/// `<project_root` config variable), which mustn't be prefixed with the base
/// path as if it were still a literal relative fragment. Shared by every
/// host path: `volumes`, `build_directory`, `build_secrets`, `build_ssh`.
///
/// The base path itself may be relative (e.g. derived from a `-f
/// ./batect.yml` config path), so this always joins onto the current
/// directory too, then lexically `.clean()`s the result — otherwise a `.`
/// component anywhere along the way would survive verbatim into the returned
/// path, e.g. `/project/./docker` instead of `/project/docker`. Purely
/// cosmetic (the path still resolves correctly on disk either way), but
/// worth avoiding since it's user-visible in errors.
///
/// `contained` is the field the path came from, for the boundary's refusal
/// to name.
///
/// A path holding a NUL is refused first, as Batect's `PathResolver` refuses
/// it: no filesystem accepts one, so letting it through only fails later —
/// at `create_dir_all`, or at the daemon once the container already exists
/// (#365).
fn anchor_path(path: &str, anchor: &Anchor<'_>, contained: HostPathField) -> Result<PathBuf> {
    if path.contains('\0') {
        anyhow::bail!("'{}' is not a valid path", printable(path));
    }
    let resolved = if let Some(home_relative) = expand_home_directory(path)? {
        // Already absolute (it's rooted at the home directory), so it never
        // joins onto the base path — same as any other absolute path below.
        home_relative.clean()
    } else if Path::new(path).is_relative() {
        let absolute_path = anchor.base_path.join(path);
        std::env::current_dir()?.join(absolute_path).clean()
    } else {
        // Cleaned like the two branches above, not left as written: an
        // absolute path is the one form a Git-included bundle can build
        // without knowing anything about the machine — `<{batect
        // .project_directory}/../../../etc` — and the containment check it
        // then faces compares path components without interpreting `..`.
        //
        // Cleaning *every* absolute path rather than only a bundle's is what
        // Batect does, so this is parity rather than a widening: its
        // `PathResolver.resolve` runs one expression for all paths,
        // `context.relativeTo.resolve(originalPath).normalize()
        //  .toAbsolutePath()`, and `Path.resolve` returns an absolute
        // argument unchanged — leaving `normalize()` to run on it. A `..`
        // whose parent is a symlink therefore resolves the same way under
        // both tools, which is the point. Flagged twice in review as a
        // behaviour change; recorded here so it isn't a third time.
        PathBuf::from(path).clean()
    };

    if let Some((boundary, project_dir)) = anchor.boundary {
        boundary.check_path_allowed(&resolved, project_dir, contained)?;
    }

    Ok(resolved)
}

/// The project's own root directory — the absolute, lexically-cleaned
/// directory containing the root config file (`base_path`). This is both
/// the value the built-in `batect.project_directory` config variable
/// resolves to, and the directory Ratect's `.batect/caches/` (cache
/// volumes — see [`crate::cache`]) is scoped under, so it's exposed here
/// rather than kept private to `config_variable_values`.
///
/// `base_path` itself may be relative (e.g. derived from a `-f
/// ./batect.yml` config path), so this always joins onto the current
/// directory too, then lexically `.clean()`s the result — otherwise a `.`
/// component would survive verbatim (e.g. `/project/.` instead of
/// `/project`).
pub fn project_directory_path(base_path: &Path) -> Result<PathBuf> {
    Ok(std::env::current_dir()?.join(base_path).clean())
}

/// The directory a config file's own relative paths (`volumes`,
/// `build_directory`) resolve against — its containing directory.
///
/// [`Path::parent`] returns `Some("")` for a bare filename with no directory
/// prefix (the common `-f batect.yml` case) rather than `None`, so that
/// isn't a "no parent" case in the `unwrap_or` sense and resolves to `""`,
/// not `"."`. Both are handled identically downstream
/// (`anchor_path` joins onto the current directory and
/// lexically cleans the result), but it's worth being explicit, since it's
/// easy to assume `parent()` returning `None` is the only case needing a
/// fallback.
pub fn base_path_for(config_file: &Path) -> &Path {
    config_file.parent().unwrap_or(Path::new("."))
}

/// A configuration file loaded, merged and checked — what a binary needs
/// before it can list tasks or, once [evaluated](Self::evaluate), build a
/// [`TaskEngine`](crate::engine::TaskEngine).
///
/// `config` holds the values **as written**: loading evaluates no `$VAR` or
/// `<var` expression and resolves no host path, so a value only some
/// machines have can't stop a command that doesn't use it
/// ([decisions/0014](../../decisions/0014-config-checked-at-load-evaluated-per-task.md)).
/// Anything that only needs names — a task listing, shell completion — reads
/// `config` directly; anything that needs values asks
/// [`evaluate`](Self::evaluate) for the containers and tasks it uses.
#[derive(Debug)]
pub struct LoadedProject {
    pub config: Config,
    /// The project's own root directory — see [`project_directory_path`].
    /// Needed separately from `config` for cache resolution
    /// ([`crate::engine::TaskEngine::with_settings`]).
    pub project_directory: PathBuf,
    /// Which loader read the project — for
    /// [`crate::engine::TaskEngineSettings::dialect`].
    pub dialect: Dialect,
    /// Where each container came from, which evaluating it needs and its
    /// fields don't carry.
    provenance: Provenance,
    /// See [`LoadedProject::toml_files`].
    toml_files: Vec<String>,
    /// Where each of `toml_files` is, and the bundle it belongs to (`None`
    /// for an owned file) — what [`LoadedProject::toml_documents`] reads.
    toml_sources: Vec<(PathBuf, Option<crate::include_trust::BundleId>)>,
    /// The bundle of each file the load read that isn't TOML (`None` for an
    /// owned one) — a file a detector can't read, so finding nothing in
    /// its scope proves nothing.
    other_sources: Vec<Option<crate::include_trust::BundleId>>,
}

/// Containers and tasks as [`LoadedProject::evaluate`] returns them: every
/// expression evaluated, every host path absolute, every deferred check
/// passed.
#[derive(Debug)]
pub struct Evaluated {
    pub containers: HashMap<String, Container>,
    pub tasks: HashMap<String, Task>,
}

/// The whole project as [`LoadedProject::evaluate_whole_project`] returns it:
/// what evaluated, and why the rest didn't.
#[derive(Debug)]
pub struct WholeProjectEvaluation {
    /// Every container and task all of whose values evaluated. One with any
    /// failure is left out rather than offered half-evaluated.
    pub evaluated: Evaluated,
    /// Every value that couldn't be evaluated, or failed a check deferred
    /// from load — containers in declaration order, then tasks, each in
    /// field order — each naming its container or task, field and expression.
    pub failures: Vec<anyhow::Error>,
}

impl LoadedProject {
    /// Every file the load read as TOML — root, local include or Git bundle
    /// — in the order it read them, each as an error names it: a path, or a
    /// file within a bundle along with the bundle's remote and ref. What
    /// [`crate::written_for::check_yaml_root`] judges a YAML root by.
    pub fn toml_files(&self) -> &[String] {
        &self.toml_files
    }

    /// Each of [`toml_files`](Self::toml_files) that `scope` covers, read
    /// again as a plain TOML document — what a written-for refusal's
    /// detectors read ([`crate::written_for::Check::Detected`]), and never
    /// the parsed model, which later releases change — and whether those are
    /// every file in scope: `false` when it also covers a YAML file, which a
    /// detector can't read.
    pub(crate) fn toml_documents(
        &self,
        scope: &crate::written_for::Scope,
    ) -> Result<(Vec<crate::written_for::TomlFile>, bool)> {
        let every = !self
            .other_sources
            .iter()
            .any(|bundle| scope.covers(bundle.as_ref()));
        let documents = self
            .toml_files
            .iter()
            .zip(&self.toml_sources)
            .filter(|(_, (_, bundle))| scope.covers(bundle.as_ref()))
            .map(|(name, (path, _))| {
                let text = std::fs::read_to_string(path)
                    .with_context(|| format!("Failed to read {name}"))?;
                Ok(crate::written_for::TomlFile {
                    name: name.clone(),
                    document: toml_from_str(&text)
                        .with_context(|| format!("Failed to parse {name}"))?,
                })
            })
            .collect::<Result<_>>()?;
        Ok((documents, every))
    }

    /// Evaluates the named containers and tasks against this machine — with
    /// [`evaluate_whole_project`](Self::evaluate_whole_project), the one way
    /// an expression is evaluated, and the second half of
    /// [decisions/0014](../../decisions/0014-config-checked-at-load-evaluated-per-task.md)'s
    /// split. `$VAR`s are looked up through `host_env`; `<var`s take their
    /// value from `config_var_overrides` (a `--config-vars-file` merged with
    /// any `--config-var`s, which win), else the variable's `default`. Host
    /// paths resolve against the file that declared them — for an inherited
    /// field, the ancestor that supplied it — and a Git-included container's
    /// must stay inside its bundle's boundary. An expression-valued
    /// `home_directory` gets the shape check a literal one had at load.
    ///
    /// Containers are evaluated in the order the files declare them, then
    /// tasks, and the first failure is returned, naming the container or
    /// task, the field and the expression. A name the project doesn't
    /// declare is an error.
    pub fn evaluate<'n>(
        &self,
        containers: impl IntoIterator<Item = &'n str>,
        tasks: impl IntoIterator<Item = &'n str>,
        config_var_overrides: &HashMap<String, String>,
        host_env: impl Fn(&str) -> Option<String>,
    ) -> Result<Evaluated> {
        let whole = self.evaluate_each(containers, tasks, config_var_overrides, host_env)?;
        match whole.failures.into_iter().next() {
            Some(first) => Err(first),
            None => Ok(whole.evaluated),
        }
    }

    /// Every container and task [evaluated](Self::evaluate) as far as each
    /// one can be, collecting every failure rather than stopping at the
    /// first — for `ratect config validate` and `ratect doctor`, which report
    /// each value this machine can't evaluate as a warning (decisions/0014).
    /// Fails outright only on a config-variable override the project doesn't
    /// declare, which is a mistake in how it was run rather than a value.
    pub fn evaluate_whole_project(
        &self,
        config_var_overrides: &HashMap<String, String>,
        host_env: impl Fn(&str) -> Option<String>,
    ) -> Result<WholeProjectEvaluation> {
        self.evaluate_each(
            self.config.containers.keys().map(String::as_str),
            self.config.tasks.keys().map(String::as_str),
            config_var_overrides,
            host_env,
        )
    }

    /// The loop [`evaluate`](Self::evaluate) and
    /// [`evaluate_whole_project`](Self::evaluate_whole_project) share.
    fn evaluate_each<'n>(
        &self,
        containers: impl IntoIterator<Item = &'n str>,
        tasks: impl IntoIterator<Item = &'n str>,
        config_var_overrides: &HashMap<String, String>,
        host_env: impl Fn(&str) -> Option<String>,
    ) -> Result<WholeProjectEvaluation> {
        let config_vars =
            config_variable_values(&self.config, config_var_overrides, &self.project_directory)?;
        let mut failures = Vec::new();

        // Declaration order; names the project doesn't declare sort first,
        // by name, and the first is reported below.
        let mut container_names: Vec<&str> = containers.into_iter().collect();
        container_names.sort_by_key(|name| (self.config.containers.get_index_of(*name), *name));
        container_names.dedup();
        let mut evaluated_containers = HashMap::new();
        for name in container_names {
            let mut container = self
                .config
                .containers
                .get(name)
                .ok_or_else(|| anyhow::anyhow!("No container named '{name}' is declared"))?
                .clone();
            let container_failures = evaluate_container(
                name,
                &mut container,
                &self.provenance,
                &self.project_directory,
                &host_env,
                &config_vars,
            );
            if container_failures.is_empty() {
                evaluated_containers.insert(name.to_string(), container);
            }
            failures.extend(
                container_failures
                    .into_iter()
                    .map(|error| error.context(format!("Container '{name}'"))),
            );
        }

        let mut task_names: Vec<&str> = tasks.into_iter().collect();
        task_names.sort_by_key(|name| (self.config.tasks.get_index_of(*name), *name));
        task_names.dedup();
        let mut evaluated_tasks = HashMap::new();
        for name in task_names {
            let mut task = self
                .config
                .tasks
                .get(name)
                .ok_or_else(|| anyhow::anyhow!("No task named '{name}' is declared"))?
                .clone();
            let task_failures = evaluate_task(&mut task, &host_env, &config_vars);
            if task_failures.is_empty() {
                evaluated_tasks.insert(name.to_string(), task);
            }
            failures.extend(
                task_failures
                    .into_iter()
                    .map(|error| error.context(format!("Task '{name}'"))),
            );
        }

        Ok(WholeProjectEvaluation {
            evaluated: Evaluated {
                containers: evaluated_containers,
                tasks: evaluated_tasks,
            },
            failures,
        })
    }

    /// A project built in memory rather than read from a file — every
    /// container declared in the project directory itself, with no
    /// boundary or `extends` chain.
    #[cfg(test)]
    pub(crate) fn in_memory(config: Config, project_directory: PathBuf) -> Self {
        Self {
            config,
            project_directory,
            dialect: Dialect::default(),
            provenance: Provenance::default(),
            toml_files: Vec::new(),
            toml_sources: Vec::new(),
            other_sources: Vec::new(),
        }
    }
}

/// `text` parsed as TOML, as `toml::from_str` parses it, but failing with
/// what `toml`'s error quotes escaped ([`printable`], #770): its message can
/// quote a key or value as written (``unknown field `x` ``), and so can the
/// ``in `a.b` `` line naming the keys of an error with no snippet. The
/// layout is kept: the snippet `toml` prints above the message (one line of
/// the file, as the file spells it, and a caret line), and the line breaks
/// between the parts.
fn toml_from_str<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    toml::from_str(text).map_err(|error| escaped_toml_error(&error))
}

/// [`toml_from_str`]'s error: `error` as `toml` renders it, escaped as that
/// function describes.
fn escaped_toml_error(error: &toml::de::Error) -> anyhow::Error {
    let rendered = error.to_string();
    let message = error.message();
    let snippet_end = rendered
        .starts_with("TOML parse error at line")
        .then(|| rendered.match_indices('\n').nth(3))
        .flatten()
        .map_or(0, |(at, _)| at + 1);
    let (snippet, rest) = rendered.split_at(snippet_end);
    let rest = match rest.strip_prefix(message) {
        Some(after) => format!("{}{}", printable(message), escape_each_line(after)),
        None => escape_each_line(rest),
    };
    anyhow::anyhow!("{snippet}{rest}")
}

/// `text` with each of its lines [`printable`], and the line breaks between
/// them kept.
fn escape_each_line(text: &str) -> String {
    text.split('\n')
        .map(printable)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `project_name` `config_file` declares, read from that one file and
/// nothing else — for `ratect resources`, which scopes itself by the name
/// alone (ratect#563). `project_name` is root-only, so the root file is
/// enough; and since a leftover belongs to whatever created it, not to what
/// the configuration says now, nothing else in the file — its written-for
/// version, a field this binary doesn't know, an expression this machine
/// can't evaluate, an include — may stop it being read. TOML or YAML by
/// extension, as the native loader chooses. A `config_file` that isn't
/// there, or isn't a file, fails [`check_config_file`] first.
pub fn project_name_of(config_file: &Path) -> Result<String> {
    /// Just the one field, with no `deny_unknown_fields`.
    #[derive(Deserialize)]
    struct ProjectName {
        project_name: Option<String>,
    }
    check_config_file(config_file)?;
    let text = std::fs::read_to_string(config_file)
        .with_context(|| format!("Failed to open config file {:?}", config_file))?;
    let parsed: ProjectName = match config_file_format(config_file)? {
        FileFormat::Toml => toml_from_str(&text)
            .with_context(|| format!("Failed to parse config file {:?}", config_file))?,
        FileFormat::Yaml => crate::yaml::from_str(&text)
            .with_context(|| format!("Failed to parse config file {:?}", config_file))?,
    };
    parsed.project_name.ok_or_else(|| {
        anyhow::anyhow!(
            "Configuration file {:?} is missing the required 'project_name' field",
            config_file
        )
    })
}

/// The task names `config_file` defines, following its `include`s — for shell
/// completion, which must be instant and side-effect-free, so this is
/// deliberately *not* a real load. It parses each file (TOML or YAML by
/// extension) and collects task names, but resolves no expressions, reaches no
/// Docker, and — the load-bearing part — **never touches the network**: local
/// includes are followed, and a `type: git` include only if its repository is
/// *already* cached (see `crate::git_include::cached_working_copy`), never
/// cloning. Any unreadable or half-written file contributes nothing rather than
/// producing an error, which is the only sane behaviour on `<TAB>`.
///
/// It therefore mirrors the loader's decisions about **which files are read**,
/// and deliberately not its decisions about **whether to fail**. That is why
/// both the nested-Git gate and a bundle's `Boundary` containment are
/// honoured here — each stops a file being read at all, so ignoring either
/// would offer tasks the loader never sees, and in containment's case would
/// read a file outside the clone that the loader refuses outright — while
/// `include_trust::EffectiveGrants`'s lost-grant refusal is not: it fires
/// only on an include whose target was *already* loaded by an earlier route,
/// so it changes nothing about the set of files, only whether the load
/// aborts. Honouring it would mean completing to nothing for a config whose
/// task names are all perfectly well known — the wrong trade at a `<TAB>`,
/// where the user is most likely reaching for the very task that will print
/// the refusal and tell them how to fix it.
pub fn task_names_for_completion(config_file: &Path) -> Vec<String> {
    task_names_for_completion_in(config_file, None)
}

/// [`task_names_for_completion`], against a named Git-include cache directory
/// — `None` being the real `~/.ratect/incl`. The seam exists so this walk can
/// be tested at all: reaching its `type: git` arm needs a populated cache, and
/// pointing at the developer's own would make the test depend on what they
/// happen to have cloned.
fn task_names_for_completion_in(config_file: &Path, cache_root: Option<&Path>) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    let mut visited = HashSet::new();
    collect_completion_task_names(config_file, &mut names, &mut visited, None, cache_root);
    names.into_iter().collect()
}

/// Recursive worker for [`task_names_for_completion`]. `visited` (cleaned
/// absolute paths) dedups shared includes and stops a cycle; every fallible
/// step is a silent early return, never an error.
fn collect_completion_task_names(
    config_file: &Path,
    names: &mut std::collections::BTreeSet<String>,
    visited: &mut HashSet<PathBuf>,
    declaring: Option<Boundary>,
    cache_root: Option<&Path>,
) {
    let Ok(absolute) = absolute_path(config_file) else {
        return;
    };
    if !visited.insert(absolute.clone()) {
        return;
    }
    // A native field in a `.yml` fails the load, but stops no file being
    // read — see `task_names_for_completion` for why that is not refused here.
    let Ok(file) = ConfigFormat::Native.parse(&absolute, None, NativeFields::Read) else {
        return;
    };
    names.extend(file.tasks.into_keys());

    let base_dir = absolute.parent().unwrap_or(Path::new(""));
    for include in file.include {
        let bundle = declaring.as_ref().map(|boundary| &boundary.bundle);
        let (next_file, declaring) = match include {
            // A local include carries the declaring file's boundary unchanged —
            // exactly as the loader propagates one through `type: file` — so a
            // `~/...` one in a bundle is declined by containment below.
            IncludeEntry::File { path } => match local_include_target(base_dir, &path) {
                Ok(target) => (target, declaring.clone()),
                Err(_) => continue,
            },
            IncludeEntry::Git {
                repo,
                git_ref,
                path,
                // `allow_host_paths` matters to the loader but not here:
                // completion only ever *reads* task names, so there are no
                // container paths to contain. It is still carried through
                // [`Bundle::granted`] rather than dropped, so the one rule
                // stays one rule.
                allow_host_paths,
                allow_nested_git_includes,
                // Like the root's own `ratect_version`, its value is not
                // judged here: completion has no binary version to judge it
                // against. Only whether a `.yml` wrote it at all.
                reviewed_ratect_version,
            } => {
                // The loader refuses this include, so offering its tasks would
                // complete a `ratect run` that then fails. Completion is
                // native-only, which is the format that has the gate at all.
                let asked = Grants {
                    host_paths: allow_host_paths,
                    nested_git: allow_nested_git_includes,
                };
                // Only whether it refuses counts here, so the file's name and
                // place in the error are never read.
                if include_trust::refuse_read(include_trust::check_dialect(
                    asked,
                    reviewed_ratect_version.is_some(),
                    bundle,
                    "",
                    ConfigFormat::Native
                        .reads_as_batect(&absolute)
                        .then_some(include_trust::BatectFile::Owned),
                    &repo,
                    ConfigFormat::Native,
                )) {
                    continue;
                }
                let restricted = include_trust::restricting(bundle, ConfigFormat::Native);
                if include_trust::refuse_read(include_trust::check_may_declare_git(
                    restricted, &repo,
                )) {
                    continue;
                }
                // Completion never clones — only an already-cached repo counts.
                let Some(repo_dir) =
                    crate::git_include::cached_working_copy(&repo, &git_ref, cache_root)
                else {
                    continue;
                };
                let candidates: Vec<String> = match path {
                    Some(path) => vec![path],
                    None => ConfigFormat::Native
                        .bundle_candidates()
                        .iter()
                        .map(|name| name.to_string())
                        .collect(),
                };
                let boundary = Boundary {
                    repo_dir: repo_dir.clone(),
                    bundle: Bundle::granted(
                        bundle,
                        BundleId {
                            remote: repo,
                            git_ref,
                        },
                        asked,
                    ),
                };
                // Containment before `is_file`, as in the loader, so a `path`
                // engineered to escape is dropped without the filesystem being
                // touched where it points.
                match candidates
                    .iter()
                    .filter_map(|candidate| absolute_path(&repo_dir.join(candidate)).ok())
                    .find(|candidate| {
                        boundary.check_contains(candidate).is_ok() && candidate.is_file()
                    }) {
                    Some(bundle_file) => (bundle_file, Some(boundary)),
                    None => continue,
                }
            }
        };
        // Absolute and normalized before anything looks at it — what the
        // loader's `include_file_at` does, and what makes `visited`
        // dedup two spellings of one file.
        let Ok(next_file) = absolute_path(&next_file) else {
            continue;
        };
        // The same containment check the loader applies — declines rather
        // than errors, like every other fallible step on this walk. The
        // nested-Git question was already answered above, or does not apply
        // to a local include at all.
        if include_trust::refuse_read(include_trust::boundary_contains(
            declaring.as_ref(),
            &next_file,
        )) {
            continue;
        }
        collect_completion_task_names(&next_file, names, visited, declaring, cache_root);
    }
}

/// Loads `config_file`, resolves its `include`s, and checks the result —
/// the whole config-to-[`LoadedProject`] sequence both binaries need, in one
/// call, so neither has to know the order the steps go in. Evaluates no
/// expression: see [`LoadedProject::evaluate`] for that, and
/// `check_values` for what is judged here instead.
///
/// A missing file is an error here rather than an empty config: every
/// caller so far wants to fail fast, and doing it in one place means the
/// message is identical whichever binary is running.
///
/// `output` is where the load prints what it has to say before the binary's
/// event sink exists — a wait on a Git include's entry lock, say.
pub async fn load_project(config_file: &Path, output: &LoadOutput) -> Result<LoadedProject> {
    check_config_file(config_file)?;
    let git_cache = crate::git_include::GitIncludeCache::new().with_output(output.clone());
    let loaded = Config::load_from_file_with_git_cache(config_file, &git_cache).await?;
    load_project_impl(config_file, ConfigFormat::Compat, loaded)
}

/// Native-mode counterpart of [`load_project`] — `ratect`'s entry point. A
/// TOML root file, TOML/YAML includes by extension (see
/// `ConfigFormat::Native`). `running` is the `ratect` binary's own version,
/// which every Git bundle's written-for version is checked against
/// (`written_for::check_bundle`). The root's own checks are the caller's,
/// either side of this: [`crate::written_for::check`] before it, and
/// [`crate::written_for::check_yaml_root`] after it for a YAML root.
/// `output` as for [`load_project`].
pub async fn load_project_native(
    config_file: &Path,
    running: crate::written_for::Version,
    output: &LoadOutput,
) -> Result<LoadedProject> {
    check_config_file(config_file)?;
    let git_cache = crate::git_include::GitIncludeCache::new().with_output(output.clone());
    let loaded =
        Config::load_from_file_native_written_for(config_file, &git_cache, running).await?;
    load_project_impl(config_file, ConfigFormat::Native, loaded)
}

/// [`load_project_native`] with every written-for check set aside — a
/// written-for refusal's **trial load**, which
/// [`crate::written_for::Refusal::assess`] judges its rows by
/// ([decisions/0022](../../decisions/0022-written-for-refusal-says-what-applies.md)).
/// It runs nothing, but fetches whatever a normal load would, Git bundles
/// included.
pub async fn load_project_native_for_trial(
    config_file: &Path,
    output: &LoadOutput,
) -> Result<LoadedProject> {
    check_config_file(config_file)?;
    let git_cache = crate::git_include::GitIncludeCache::new().with_output(output.clone());
    let loaded = Config::load_from_file_native_with_git_cache(config_file, &git_cache).await?;
    load_project_impl(config_file, ConfigFormat::Native, loaded)
}

/// `--config-vars-file`'s own check: the file it names exists and is a
/// regular file — not a directory, and not something else such as
/// `/dev/null`, as Batect's option parser requires — or an
/// [`InvalidOptionValue`](crate::exit_code::InvalidOptionValue). A file that
/// exists but doesn't parse is the command's own failure, left to its
/// loader.
pub fn check_config_vars_file(path: &Path) -> Result<()> {
    if path.is_file() {
        return Ok(());
    }
    Err(crate::exit_code::InvalidOptionValue::new(format!(
        "--config-vars-file {path:?} does not exist or is not a file."
    ))
    .into())
}

/// `-f`'s own check: the config file it names, given or defaulted, exists
/// and is a file. Either failure is an
/// [`InvalidOptionValue`](crate::exit_code::InvalidOptionValue) rather than
/// a plain error, so a verb that isn't a run exits `2` for it
/// (decisions/0016); a file that exists but doesn't load is the command's
/// own failure, and is left to the loader.
pub fn check_config_file(config_file: &Path) -> Result<()> {
    let invalid = |problem: &str| {
        Err(crate::exit_code::InvalidOptionValue::new(format!(
            "Configuration file {config_file:?} {problem}."
        ))
        .into())
    };
    if !config_file.exists() {
        return invalid("not found");
    }
    if !config_file.is_file() {
        return invalid("is not a file");
    }
    Ok(())
}

/// What [`load_project`] and [`load_project_native`] do once `format`'s
/// loader has read `loaded` from `config_file`.
fn load_project_impl(
    config_file: &Path,
    format: ConfigFormat,
    loaded: LoadedConfig,
) -> Result<LoadedProject> {
    // Before `check_values` below — see
    // `ConfigFormat::reject_incompatible_fields`'s own doc comment for why.
    format.reject_incompatible_fields(
        &loaded.config,
        &loaded.container_origins,
        &loaded.container_boundaries,
    )?;
    // After the native-only rejection, so a Batect-format file's `dns` is
    // refused as a field it may not use at all rather than for its syntax.
    validate_dns_servers(&loaded.config)?;
    let project_directory = project_directory_path(base_path_for(config_file))?;
    let mut provenance = loaded.provenance();
    // Before `extends`, on each container as declared — see its own doc
    // comment for which rules that allows.
    check_values(&loaded.config, &provenance, &project_directory)?;
    // Only the native loader reads a file as TOML — `Compat` parses every
    // file as YAML, whatever its name.
    let (toml, other): (Vec<&LoadedFile>, Vec<&LoadedFile>) = match format {
        ConfigFormat::Compat => (Vec::new(), Vec::new()),
        ConfigFormat::Native => loaded
            .files
            .iter()
            .partition(|file| matches!(config_file_format(&file.path), Ok(FileFormat::Toml))),
    };
    let other_sources = other
        .iter()
        .map(|file| file.boundary.as_ref().map(|b| b.bundle.id.clone()))
        .collect();
    let toml_files = toml
        .iter()
        .map(|file| describe_origin(&file.path, file.boundary.as_ref()))
        .collect();
    let toml_sources = toml
        .iter()
        .map(|file| {
            let bundle = file.boundary.as_ref().map(|b| b.bundle.id.clone());
            (file.path.clone(), bundle)
        })
        .collect();
    let mut config = loaded.config;
    // Records which ancestor supplied each path-bearing field, so evaluation
    // anchors an inherited relative path on its parent's own file — see
    // [`Container::extends`] and decisions/0003.
    if format.allows_extends() {
        provenance.suppliers = resolve_extends(&mut config.containers)?;
    }
    // After `extends`, so an inherited `dependencies` list is checked too;
    // before every rule below that follows a reference, so each of those can
    // take its target's existence as given.
    reject_references_to_undeclared_containers(&config)?;
    // Before `expand_external_health_checks`, so a member is one of the
    // containers the user wrote.
    validate_service_groups(&config)?;
    // After `extends`, so an inherited cache mount is judged on the scope
    // the container effectively has.
    reject_conflicting_cache_scopes(&config)?;
    // Same reasoning, same placement: what a container *effectively* has is
    // not known until inheritance has supplied it.
    reject_run_to_completion_conflicts(&config)?;
    // And again, for the same reason: this one spans `volumes` and
    // `run_as_current_user`, either of which `extends` can supply alone.
    reject_relative_cache_mounts_under_user_mapping(&config)?;
    // Third of the same kind, and the one that rejected valid configs
    // rather than accepting invalid ones. Before `expand_external_health_checks`,
    // whose own reserved-name check relies on `customise` keys having been
    // judged against a graph with no generated companions in it yet.
    reject_customisations_outside_the_task_graph(&config)?;
    // Same reasoning again: a `run_in` target has to be checked against the
    // declaring container's *effective* `dependencies`, which `extends` may
    // have supplied.
    validate_setup_command_targets(&config)?;
    // Same reasoning: a `container:` target is judged against effective
    // `dependencies`, and a conflicting field may be inherited. Before
    // `expand_external_health_checks`, which would otherwise consume the
    // `external_health_check` this refuses.
    validate_network_modes(&config)?;
    // Same reasoning: `identity` is judged against the effective `user`,
    // `group`, `run_as_current_user` and `volumes`.
    validate_identity(&config)?;
    // Same reasoning: `group` is judged against the effective `user`.
    validate_passthrough_identity(&config)?;
    // After both of those, which say what else the container has set: this
    // covers one with no other identity source.
    reject_inherited_run_as_current_user(&config, &provenance)?;
    // Last, and native-only: it *writes* to the config (the generated
    // companion containers and the dependency edges onto them), so
    // everything above judges what the user actually wrote. After `extends`
    // for the usual reason — a check reached only by inheritance still needs
    // its companion.
    if format.allows_extends() {
        expand_external_health_checks(&mut config)?;
    }
    Ok(LoadedProject {
        config,
        project_directory,
        dialect: format.dialect(),
        provenance,
        toml_files,
        toml_sources,
        other_sources,
    })
}

/// Rejects a container whose image source is ambiguous or absent, and the
/// `build_*` fields that only mean something for a build.
///
/// Ported from Batect's own `resolveImageSource`, which rejects all seven
/// combinations below. Ratect previously accepted every one of them and let
/// `resolve_image`'s precedence decide silently: `image` wins over
/// `build_directory`, so a container with both quietly never built, and
/// `build_args`/`build_ssh`/`build_secrets` alongside `image` were read by
/// nothing at all. Configuring a build secret and having it ignored without
/// a word is the failure this exists to prevent.
///
/// **Batect-format files only, and this one really is a format difference
/// rather than a convenience.** The native format has `extends`, which gives
/// every combination here a defined meaning it lacks in Batect's: a base
/// container legitimately has *neither* field (ADR-0003's "no `abstract`
/// marker needed" — pinned by `ratect`'s own
/// `a_base_only_container_needs_no_image_and_validates`), and because
/// inheritance is `child.or(parent)` with no way to unset, `image` on a
/// child is the *only* way to override a parent's `build_directory`, which
/// necessarily leaves both set. Applying these checks to a native container
/// would forbid the format's headline reuse pattern to gain a diagnostic, so
/// a TOML-declared container keeps the lazy behaviour: the requirement is
/// enforced when a task actually runs it.
///
/// Since ratect#214 the *file* decides, so this runs over a native project's
/// YAML-declared containers too.
///
/// Errors name the container and its file, where Batect gives the YAML
/// path, line and column instead — it keeps positions on its parsed nodes
/// and Ratect doesn't, and the container name is what the rest of Ratect's
/// config errors identify. Of several build-only fields alongside `image`,
/// the first in `resolveImageSource`'s order is the one reported.
fn validate_image_sources_in_compat(containers: &[BatectShaped<'_>]) -> Result<()> {
    // Already in declaration order, so of several offending containers the
    // first declared is reported — see `ConfigFormat::batect_shaped_containers`.
    for entry in containers {
        let name = entry.name;
        let container = entry.container;
        match (&container.image, &container.build_directory) {
            (Some(_), Some(_)) => {
                return Err(batect_rule_rejection(
                    entry,
                    format!(
                        "Container '{name}' has both 'image' and 'build_directory', but only \
                         one of the two can be given."
                    ),
                ))
            }
            // The leading sentence is deliberately `engine.rs`'s own lazy
            // check word for word — it still fires for the native format (and
            // for a `Config` built without going through `load_project`), and
            // one condition should read the same however it was reached. The
            // full stop is this one's own: a loaded file's container gets a
            // sentence naming that file appended.
            (None, None) => {
                return Err(batect_rule_rejection(
                    entry,
                    format!("Container '{name}' has neither 'image' nor 'build_directory' set."),
                ));
            }
            _ => {}
        }

        if container.image.is_none() {
            continue;
        }
        let build_only = [
            ("build_args", container.build_args.is_some()),
            ("build_target", container.build_target.is_some()),
            ("dockerfile", container.dockerfile.is_some()),
            ("build_ssh", container.build_ssh.is_some()),
            ("build_secrets", container.build_secrets.is_some()),
        ];
        if let Some((field, _)) = build_only.iter().find(|(_, present)| *present) {
            return Err(batect_rule_rejection(
                entry,
                format!(
                    "Container '{name}' has '{field}', which cannot be used with 'image' — it \
                     only applies to a container built from a 'build_directory'."
                ),
            ));
        }
    }
    Ok(())
}

/// The container whose network namespace `target` ends up in, following
/// `container:` targets that share another container's in turn — the one a
/// field refused under `container:` has to be set on instead. Paired with
/// that container's own mode when it is `host` or `none`, since a field
/// that needs the task's network can then only be removed.
///
/// Refused here, naming `name` (the container whose `network_mode` started
/// the walk): a chain that reaches a name that isn't a container in this
/// project, and one that leads back round on itself, in which no container
/// has a network of its own to share — reported by the loop's own members,
/// since `name` may only lead into it. A loop is a dependency cycle too,
/// since each target must be a dependency, but that is only caught once a
/// task runs — and this walk has to end regardless.
fn network_namespace_owner<'a>(
    config: &'a Config,
    name: &str,
    target: &'a str,
) -> Result<(&'a str, Option<String>)> {
    let mut path: Vec<&str> = Vec::new();
    let mut owner = target;
    loop {
        let Some(owner_config) = config.containers.get(owner) else {
            let reached = if owner == target {
                String::new()
            } else {
                format!(", which leads to '{}'", printable(owner))
            };
            anyhow::bail!(
                "The container '{name}' has 'network_mode' set to share the network of \
                 '{}'{reached}, but '{}' is not a container in this project.",
                printable(target),
                printable(owner)
            );
        };
        if let Some(start) = path.iter().position(|visited| *visited == owner) {
            let members = path[start..]
                .iter()
                .chain(std::iter::once(&owner))
                .map(|member| format!("'{member}'"))
                .collect::<Vec<_>>()
                .join(" → ");
            anyhow::bail!(
                "The container '{name}' has 'network_mode' set to share the network of \
                 '{target}', but that leads into a loop ({members}) in which no container \
                 has a network of its own to share."
            );
        }
        path.push(owner);
        match &owner_config.network_mode {
            Some(NetworkMode::Container(next)) => owner = next,
            Some(mode @ (NetworkMode::Host | NetworkMode::None)) => {
                return Ok((owner, Some(String::from(mode.clone()))))
            }
            None => return Ok((owner, None)),
        }
    }
}

/// "it shares the network of 'db'", naming the `container:` target it
/// reached `db` through when that isn't `db` itself.
fn shared_network_description(owner: &str, target: &str) -> String {
    if owner == target {
        format!("it shares the network of '{owner}'")
    } else {
        format!("it shares the network of '{owner}' (through '{target}')")
    }
}

/// What a container's [`Container::user`], [`group`](Container::group) and
/// [`groups`](Container::groups) may say, none of it about whether a name
/// exists: that is the runtime's to report, against the image's own files.
///
/// **After `resolve_extends`**, since `group` and `run_as_current_user` are
/// judged against the `user` the container effectively has. Every container
/// is judged, one only used as an `extends` base included, so these rules
/// apply at load whichever containers a task runs. A `user` beside an enabled
/// `run_as_current_user`, which only a YAML parent can supply, is refused: it
/// would be two identity sources and a silent precedence, which
/// [decisions/0011](../../decisions/0011-container-identity.md) rules out.
///
/// An empty value or one holding a `:` is refused too. No name holds a `:`,
/// the field separator of the passwd and group files, and Docker would read
/// `""` as the image's own user, so handing either over would bring back the
/// packed `user[:group]` these fields replace, along with its unwritable
/// `":20"`.
fn validate_passthrough_identity(config: &Config) -> Result<()> {
    for (name, container) in &config.containers {
        anyhow::ensure!(
            container.group.is_none() || container.user.is_some(),
            "The container '{name}' has 'group' but no 'user', whether set on it or \
             inherited through 'extends'. 'group' is the primary group 'user' runs with, so \
             it needs one."
        );
        let runs_as_current_user = container
            .run_as_current_user
            .as_ref()
            .is_some_and(|run_as_current_user| run_as_current_user.enabled);
        anyhow::ensure!(
            container.user.is_none() || !runs_as_current_user,
            "The container '{name}' has both 'user' and an enabled 'run_as_current_user', \
             inherited through 'extends', and each says who it runs as. It can only have one, \
             and a TOML file can't override or remove that inherited field."
        );
        let values = [("user", &container.user), ("group", &container.group)]
            .into_iter()
            .filter_map(|(field, value)| Some((field, value.as_ref()?)))
            .chain(
                container
                    .groups
                    .iter()
                    .flatten()
                    .map(|value| ("groups", value)),
            );
        for (field, value) in values {
            let value = value.as_str();
            anyhow::ensure!(
                !value.is_empty() && !value.contains(':'),
                "The container '{name}' has a '{field}' value, '{}', that is not a name or \
                 an id: it must not be empty or contain a ':'.",
                printable(value)
            );
        }
    }
    Ok(())
}

/// A TOML container inheriting an enabled `run_as_current_user` from a
/// YAML-declared parent, the only way one can reach it now that
/// [`ConfigFormat::reject_run_as_current_user_in_toml`] refuses it written
/// there: it would run Batect's replace path inside a native container, and
/// the child can neither override nor remove the field.
///
/// **After `resolve_extends`**, which is what supplies the field. A
/// Batect-format container can't use `extends`, so one with the field of its
/// own is its own supplier, and is left alone.
fn reject_inherited_run_as_current_user(config: &Config, provenance: &Provenance) -> Result<()> {
    for (name, container) in &config.containers {
        let enabled = container
            .run_as_current_user
            .as_ref()
            .is_some_and(|run_as_current_user| run_as_current_user.enabled);
        let supplier = provenance.suppliers_of(name).run_as_current_user;
        anyhow::ensure!(
            !enabled || supplier == *name,
            "The container '{name}' inherits an enabled 'run_as_current_user' from '{supplier}' \
             through 'extends', and a TOML file can't override or remove it. Use 'identity' \
             instead, on a parent that doesn't have the field: see \
             {RUN_AS_CURRENT_USER_TO_IDENTITY}."
        );
    }
    Ok(())
}

/// What a container with an [`identity`](Container::identity) can't also have,
/// [`Identity::home`]'s own shape being [`check_values`]'s, and whether its
/// additional users are well formed.
///
/// **After `resolve_extends`**, since `extends` can supply either side, and
/// before [`validate_passthrough_identity`], so a `group` beside `identity` is
/// told about `identity` rather than to add a `user` it would then be refused.
/// `user`, `group` and an enabled `run_as_current_user` (which only a YAML
/// parent can supply) each say who the container runs as, the silent precedence
/// [decisions/0011](../../decisions/0011-container-identity.md) rules out. A
/// relative `cache` destination is refused on every daemon class, even though
/// only rootful Linux would upload to one, so that whether a project loads never
/// depends on the daemon that later runs it.
fn validate_identity(config: &Config) -> Result<()> {
    for (name, container) in &config.containers {
        let Some(identity) = &container.identity else {
            continue;
        };
        validate_additional_users(name, &identity.additional_users)?;
        let runs_as_current_user = container
            .run_as_current_user
            .as_ref()
            .is_some_and(|run_as_current_user| run_as_current_user.enabled);
        let other = if container.user.is_some() {
            Some("'user'")
        } else if container.group.is_some() {
            Some("'group'")
        } else {
            None
        };
        if let Some(other) = other {
            anyhow::bail!(
                "The container '{name}' has both 'identity' and {other}, set on it or \
                 inherited through 'extends', and each says who it runs as. It can only \
                 have one, and an inherited field can't be removed, only overridden."
            );
        }
        anyhow::ensure!(
            !runs_as_current_user,
            "The container '{name}' has both 'identity' and an enabled 'run_as_current_user', \
             inherited through 'extends', and each says who it runs as. It can only have one, \
             and a TOML file can't override or remove that inherited field."
        );
        for volume in container.volumes.iter().flatten() {
            if let VolumeMount::Cache(cache) = volume {
                anyhow::ensure!(
                    cache.container.starts_with('/'),
                    "The container '{name}' has 'identity' and a 'cache' volume mount at \
                     '{}', which is relative: beside 'identity', it must be absolute.",
                    printable(&cache.container)
                );
            }
        }
    }
    Ok(())
}

/// Whether `name` is made of the characters a user name is: what
/// `make_native`'s `pattern` for one says too.
pub(crate) fn is_user_name(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|rest| rest.is_ascii_alphanumeric() || "_.-".contains(rest))
}

/// What can be judged about a container's additional users from the file alone
/// (#107). Each name goes into a line of `/etc/passwd` and `/etc/group`, so it is
/// held to the characters a user name is made of, which also rules out all-digit
/// text, always a uid to the runtime. Id 0 is root's. Entries sharing a name or a
/// uid would make which one a lookup finds depend on their order, and one sharing
/// a gid would get no group entry of its own.
fn validate_additional_users(container: &str, users: &[AdditionalUser]) -> Result<()> {
    for (index, user) in users.iter().enumerate() {
        let name = &user.name;
        anyhow::ensure!(
            is_user_name(name),
            "The container '{container}' has an additional user named '{}', which is not a \
             user name: it must start with a letter or '_', and hold only letters, digits, \
             '_', '.' and '-'.",
            printable(name)
        );
        anyhow::ensure!(
            user.uid != 0 && user.gid != 0,
            "In the container '{container}', additional user '{name}' has {} 0, which is \
             root's.",
            if user.uid == 0 { "uid" } else { "gid" }
        );
        for earlier in &users[..index] {
            anyhow::ensure!(
                earlier.name != *name,
                "The container '{container}' has more than one additional user named '{name}'."
            );
            for (field, earlier_id, id) in [
                ("uid", earlier.uid, user.uid),
                ("gid", earlier.gid, user.gid),
            ] {
                anyhow::ensure!(
                    earlier_id != id,
                    "In the container '{container}', additional users '{}' and '{name}' both \
                     have {field} {id}. Each needs its own.",
                    earlier.name
                );
            }
        }
    }
    Ok(())
}

/// Every `dns` entry must be an IP address (IPv4 or IPv6) — see
/// [`Container::dns`]. The error names the container, the field and the
/// entry, none of which Docker's own rejection would.
fn validate_dns_servers(config: &Config) -> Result<()> {
    for (name, container) in &config.containers {
        for server in container.dns.iter().flatten() {
            if server.parse::<std::net::IpAddr>().is_err() {
                anyhow::bail!(
                    "The container '{name}' has a 'dns' entry, '{}', that is not an IP \
                     address.",
                    printable(server)
                );
            }
        }
    }
    Ok(())
}

/// Rejects a `setup_commands` entry whose `run_in` names anything other than
/// the declaring container itself or one of its own `dependencies`.
///
/// That set is exactly the set of containers Ratect can guarantee are
/// already running when the declaring container's setup-command gate runs,
/// *whichever task is running it*: `engine.rs`'s `ensure_container_ready`
/// resolves every dependency to *ready* before it starts the container that
/// declares them, so a dependency is running and past its own gate by then.
/// A sibling has no ordering edge to this container at all, and a dependent
/// structurally cannot have started yet — naming either would be a race with
/// no fix, so it is refused here rather than half-supported.
///
/// A task-level `dependencies` entry is refused too, and that one is a
/// judgement rather than a necessity: it *does* order the target ahead of
/// that task's own container (`run_task_internal` unions it into the graph's
/// root adjacency, which is why `engine.rs` could resolve it), but only for
/// that task. Validation here is per-container and has no task in hand — and
/// a container is not owned by one task, so the same container used as an
/// ordinary dependency by another would silently lose the ordering. Refusing
/// it keeps "is this configuration sound?" a question about the
/// configuration rather than about which task you happen to run.
///
/// A `run_to_completion` dependency (ratect#97) is refused for the opposite
/// reason: it has *already exited* by the time it counts as ready, so there
/// is no live process for `docker exec` to target. The target has to be a
/// dependency, and [`reject_references_to_undeclared_containers`] has
/// already refused one naming nothing — so it exists, unless it is a name
/// reserved for a generated `external_health_check` companion, which
/// `expand_external_health_checks` refuses later and this lookup tolerates.
///
/// Runs *after* [`resolve_extends`], for the same reason
/// [`reject_run_to_completion_conflicts`] does: a container's
/// effective `dependencies` (and its target's effective
/// `run_to_completion`) aren't known until inheritance has resolved them.
fn validate_setup_command_targets(config: &Config) -> Result<()> {
    for (name, container) in &config.containers {
        for setup_command in container.setup_commands.iter().flatten() {
            let Some(target) = setup_command.run_in.as_deref() else {
                continue;
            };
            if target == name {
                continue;
            }
            let is_dependency = container
                .dependencies
                .iter()
                .flatten()
                .any(|dependency| dependency == target);
            if !is_dependency {
                let target = printable(target);
                anyhow::bail!(
                    "The setup command '{}' on container '{name}' has 'run_in' set to \
                     '{target}', which is not one of that container's own dependencies. A \
                     setup command can only run in the container that declares it or in one \
                     of that container's dependencies — add '{target}' to the 'dependencies' \
                     of '{name}' to order it ahead of this command. Ordering it from a \
                     task's own 'dependencies' is not enough: that holds for one task, and \
                     this container may be used by others.",
                    setup_command.command
                );
            }
            if config
                .containers
                .get(target)
                .is_some_and(|target_config| target_config.run_to_completion.unwrap_or(false))
            {
                anyhow::bail!(
                    "The setup command '{}' on container '{name}' has 'run_in' set to \
                     '{target}', which is a run-to-completion dependency. It has already \
                     exited by the time it is considered ready, so there is nothing left to \
                     run a command in.",
                    setup_command.command
                );
            }
        }
    }
    Ok(())
}

/// Checks every [`Container::network_mode`]: a `container:<name>` target
/// must be one of the declaring container's own `dependencies` and must not
/// run to completion (the same two rules, for the same reasons, as
/// `validate_setup_command_targets`' `run_in`), and no field may be set that
/// needs the network the container has left. `ports` (including a task's
/// `run` or `customise` ones), `additional_hostnames` and
/// `external_health_check` all belong to the task's network, which no mode
/// joins; `additional_hosts` and the `dns` family are refused only with
/// `container:`, where Docker refuses each because the namespace owner's
/// `/etc/hosts` and `resolv.conf` are the ones in use. Each refusal says
/// what to do instead: under `container:`, set the field on the container
/// whose network — and so whose ports, names and resolver — it shares
/// (`network_namespace_owner`, following a chain of `container:` targets),
/// unless that one is on `host`/`none` and the field needs the task's
/// network; under `host`/`none`, and in that case, remove it.
fn validate_network_modes(config: &Config) -> Result<()> {
    for (name, container) in &config.containers {
        let Some(mode) = &container.network_mode else {
            continue;
        };
        let task_network_fields = [
            ("ports", container.ports.is_some()),
            (
                "additional_hostnames",
                container.additional_hostnames.is_some(),
            ),
            (
                "external_health_check",
                container.external_health_check.is_some(),
            ),
        ];
        let shared_namespace_fields = [
            ("additional_hosts", container.additional_hosts.is_some()),
            ("dns", container.dns.is_some()),
            ("dns_search", container.dns_search.is_some()),
            ("dns_options", container.dns_options.is_some()),
        ];
        let NetworkMode::Container(target) = mode else {
            if let Some((field, _)) = task_network_fields.iter().find(|(_, set)| *set) {
                let mode = String::from(mode.clone());
                anyhow::bail!(
                    "The container '{name}' sets both 'network_mode' and '{field}', but with \
                     'network_mode' set to '{mode}' it is not on the task's own network, which \
                     '{field}' needs — remove '{field}'."
                );
            }
            continue;
        };
        // The target's own validity first — reported before any advice about
        // moving a field onto it, so fixing one error never uncovers another.
        let (owner, owner_off_task_network) = network_namespace_owner(config, name, target)?;
        let is_dependency = container
            .dependencies
            .iter()
            .flatten()
            .any(|dependency| dependency == target);
        if !is_dependency {
            anyhow::bail!(
                "The container '{name}' has 'network_mode' set to share the network of \
                 '{target}', which is not one of that container's own dependencies. Add \
                 '{target}' to the 'dependencies' of '{name}', so it is running before \
                 '{name}' starts."
            );
        }
        if config
            .containers
            .get(target)
            .is_some_and(|target_config| target_config.run_to_completion.unwrap_or(false))
        {
            anyhow::bail!(
                "The container '{name}' has 'network_mode' set to share the network of \
                 '{target}', which is a run-to-completion dependency. It has already exited \
                 by the time it is considered ready, so there is no network left to share."
            );
        }
        let shares = shared_network_description(owner, target);
        if let Some((field, _)) = task_network_fields.iter().find(|(_, set)| *set) {
            if let Some(owner_mode) = owner_off_task_network {
                anyhow::bail!(
                    "The container '{name}' sets both 'network_mode' and '{field}', but {shares}, \
                     which has 'network_mode' set to '{owner_mode}' and so is not on the task's \
                     own network, which '{field}' needs — remove '{field}'."
                );
            }
        }
        if let Some((field, _)) = task_network_fields
            .iter()
            .chain(&shared_namespace_fields)
            .find(|(_, set)| *set)
        {
            anyhow::bail!(
                "The container '{name}' sets both 'network_mode' and '{field}', but {shares}, \
                 whose own settings apply to every container sharing it — set '{field}' on \
                 '{owner}' instead."
            );
        }
    }
    // A task's `run` block and its `customise` overlays can add `ports` too.
    for (task_name, task) in &config.tasks {
        let run = task
            .run
            .iter()
            .map(|run| (&run.container, run.ports.is_some()));
        let customised = task
            .customise
            .iter()
            .flatten()
            .map(|(name, customisation)| (name, customisation.ports.is_some()));
        for (name, _) in run.chain(customised).filter(|(_, has_ports)| *has_ports) {
            match config
                .containers
                .get(name)
                .and_then(|container| container.network_mode.as_ref())
            {
                None => {}
                Some(NetworkMode::Container(target)) => {
                    let (owner, owner_off_task_network) =
                        network_namespace_owner(config, name, target)?;
                    let shares = shared_network_description(owner, target);
                    if let Some(owner_mode) = owner_off_task_network {
                        anyhow::bail!(
                            "The task '{task_name}' sets 'ports' for the container '{name}', \
                             but {shares}, which has 'network_mode' set to '{owner_mode}' and so \
                             is not on the task's own network, which 'ports' needs — remove \
                             'ports'."
                        );
                    }
                    anyhow::bail!(
                        "The task '{task_name}' sets 'ports' for the container '{name}', but \
                         {shares} — set 'ports' for '{owner}' instead, where they reach every \
                         container sharing its network."
                    );
                }
                Some(mode) => {
                    let mode = String::from(mode.clone());
                    anyhow::bail!(
                        "The task '{task_name}' sets 'ports' for the container '{name}', but \
                         with 'network_mode' set to '{mode}' that container is not on the \
                         task's own network, which 'ports' needs — remove 'ports'."
                    );
                }
            }
        }
    }
    Ok(())
}

/// Rejects a cache `name` that isn't a safe single path segment.
///
/// A cache name is joined onto a directory to produce a host path
/// (`.batect/caches/<name>`, or `~/.ratect/caches/<name>` when shared), and
/// `Path::join` neither rejects `..` nor refuses an absolute path — it
/// *replaces* the base with one. So without this, `name = "/etc"` or
/// `name = "../../.ssh"` gets an arbitrary host directory created and
/// bind-mounted read-write into the container, under `--cache-type
/// directory`.
///
/// That matters most for a **Git-included bundle**, which is configuration
/// the project owner may not have written: containment
/// ([decisions/0004](https://github.com/or1can/ratect/blob/main/decisions/0004-git-include-host-path-trust.md))
/// deliberately checks `local` mounts and include paths, and just as
/// deliberately skips `cache` mounts — because a cache name was never
/// supposed to be a path.
///
/// The permitted shape is Docker's own volume-name character set. Under
/// `--cache-type volume` Docker already enforces it, so this only tightens
/// the directory form to match, and no name that works today stops working.
/// Batect performs no equivalent check; diverging in the safer direction is
/// the same call [decisions/0004](https://github.com/or1can/ratect/blob/main/decisions/0004-git-include-host-path-trust.md)
/// made for include containment.
fn validate_cache_name(name: &str) -> Result<()> {
    let valid = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if !valid {
        anyhow::bail!(
            "has a 'cache' volume mount named '{}', which \
             is not a valid cache name. A cache name must start with a letter or digit and \
             contain only letters, digits, underscores, dots and dashes — it names storage, \
             not a path.",
            printable(name)
        );
    }
    Ok(())
}

/// Rejects an expression in a container's `image` in a `batect.yml`.
///
/// The objection is **one-way lock-in**: a `batect.yml` using it stops working
/// under real `batect`, and "you can go back" is the whole proposition of the
/// compat binary. A parameterised image tag would be used on every pipeline,
/// so that lock-in would be routine rather than incidental — which is what
/// separates this from the `Capability` superset. A `ratect.toml` cannot run
/// under Batect anyway, so it creates none of it.
///
/// **This is a breaking change, and the tempting justification for it is
/// wrong.** "`$`/`{`/`}` are invalid in a Docker reference, so such a config
/// already fails everywhere" holds only for a container that actually runs.
/// Checked over the whole file *before task selection*, this also rejects
/// three configurations that worked before and work under `batect` today.
/// In rising order of how often they occur: a container whose image
/// `--override-image` replaces; a container nothing references at all; and
/// — the common one — a container used only by some *other* task, which now
/// fails every task in the file rather than only the one that would have
/// broken. All three are rejected deliberately — the latent portability bug is worth surfacing at
/// load rather than on the day someone adds a task that uses the container —
/// but the cost is real and is recorded in CHANGELOG.md rather than papered
/// over here. Whole-file is also what [`validate_image_sources_in_compat`]
/// does, for the same reason.
fn reject_image_expressions_in_compat(containers: &[BatectShaped<'_>]) -> Result<()> {
    // Already in declaration order — see `ConfigFormat::batect_shaped_containers`.
    let offender = containers.iter().find_map(|entry| {
        let image = entry.container.image.as_deref()?;
        crate::expressions::contains_expression(image).then_some((entry, image))
    });
    if let Some((entry, image)) = offender {
        let container_name = entry.name;
        return Err(batect_rule_rejection(
            entry,
            format!(
                // Names what to do, not a flag that would fix this file: the
                // check runs at load, so '--override-image' does not get past it
                // — the expression has to go first.
                "Container '{container_name}' uses an expression in its 'image' ('{}'), which \
                 is a ratect-native feature not supported in Batect-compatible \
                 configuration. Batect resolves no expression there, so a file using one \
                 would stop working under 'batect' itself. Write a fixed image here; \
                 '--override-image {container_name}=...' is how this binary chooses one \
                 per run.",
                printable(image)
            ),
        ));
    }
    Ok(())
}

/// Rejects a project that gives one cache name two different scopes.
///
/// The name maps to storage — a project-scoped `cargo` and a shared `cargo`
/// are two different volumes — so one name meaning both is incoherent, and
/// `ratect caches clean cargo` could not say which was meant. Checked across
/// the whole project rather than per container, because two *containers*
/// naming the same cache is the ordinary way to share one between them.
///
/// Unconditional — a cross-dialect invariant, not a per-dialect rule that
/// happens to sit outside [`ConfigFormat::reject_incompatible_fields`]'s
/// `Compat` arm. It is also provably inert for `Compat` today, since
/// [`reject_native_fields`] already rejects the only field
/// (`scope`) that could ever produce a conflict there.
fn reject_conflicting_cache_scopes(config: &Config) -> Result<()> {
    let mut seen: std::collections::BTreeMap<&str, CacheScope> = std::collections::BTreeMap::new();
    // In the order the files declare them, so of several conflicts the
    // first declared is reported (decisions/0014).
    for container in config.containers.values() {
        for volume in container.volumes.iter().flatten() {
            let VolumeMount::Cache(cache) = volume else {
                continue;
            };
            // The *effective* scope: an omitted `scope` is `project`, so
            // one entry writing it out and another leaving it off is not a
            // conflict.
            match seen.get(cache.name.as_str()) {
                Some(scope) if *scope != cache.scope() => anyhow::bail!(
                    "The cache '{}' is declared with both 'project' and 'shared' scope. \
                     A cache name refers to one piece of storage, so it can only have one.",
                    printable(&cache.name)
                ),
                _ => {
                    seen.insert(cache.name.as_str(), cache.scope());
                }
            }
        }
    }
    Ok(())
}

/// Rejects a container's or a task's `dependencies` entry, or a task's
/// `run.container`, that names no declared container — in Batect's own words
/// (`ContainerDependencyGraph.kt`), naming both the missing name and what
/// referred to it.
///
/// **Earlier than Batect**, which only finds these while building the graph
/// for a task it is about to run, and so never for a container no task
/// reaches. Checking here means a file that loads has no such reference, so
/// `ratect config validate` reports it and no run can reach it — and the
/// engine, which cannot say what referred to a name, never has to.
///
/// **After `resolve_extends`**, so an inherited `dependencies` list is
/// checked, and reported against the inheriting container. **Before** the
/// rules that follow a reference — `run_in`, `network_mode = "container:…"`
/// and `customise` keys must each name a dependency or a member of the
/// task's graph, so once this passes every one of them names a container
/// that exists.
///
/// A name reserved for a generated `external_health_check` companion counts
/// as declared here, though the companion does not exist yet: a reference to
/// one is refused by `expand_external_health_checks` instead, with a message
/// that says the name is reserved rather than that nothing has it.
fn reject_references_to_undeclared_containers(config: &Config) -> Result<()> {
    let companions: std::collections::HashSet<String> = config
        .containers
        .iter()
        .filter(|(_, container)| container.external_health_check.is_some())
        .map(|(name, _)| external_health_check_container_name(name))
        .collect();
    let check = |reference: &String, referrer: String| -> Result<()> {
        if config.containers.contains_key(reference) || companions.contains(reference) {
            return Ok(());
        }
        anyhow::bail!(
            "The container '{}' referenced by {referrer} does not exist.",
            printable(reference)
        )
    };
    for (name, container) in &config.containers {
        for dependency in container.dependencies.iter().flatten() {
            check(dependency, format!("container '{name}'"))?;
        }
    }
    for (task_name, task) in &config.tasks {
        let references = task
            .run
            .iter()
            .map(|run| &run.container)
            .chain(task.dependencies.iter().flatten());
        for reference in references {
            check(reference, format!("task '{task_name}'"))?;
        }
    }
    Ok(())
}

/// Rejects a service group with no members, a member named twice or not
/// declared under `containers`, or an `exit_code_from` naming a container
/// that isn't one of its members. Nothing here depends on `extends`: a group
/// names containers, and inheritance adds none.
fn validate_service_groups(config: &Config) -> Result<()> {
    for (group_name, group) in &config.services {
        if group.containers.is_empty() {
            anyhow::bail!("The service group '{group_name}' has no containers.");
        }
        let mut seen = HashSet::new();
        for member in &group.containers {
            if !config.containers.contains_key(member) {
                anyhow::bail!(
                    "The container '{}' referenced by service group '{group_name}' does not \
                     exist.",
                    printable(member)
                );
            }
            if !seen.insert(member.as_str()) {
                anyhow::bail!(
                    "The service group '{group_name}' lists the container '{member}' more \
                     than once."
                );
            }
        }
        if let ExitCodeRule::Container(nominated) = &group.exit_code_from {
            if !seen.contains(nominated.as_str()) {
                anyhow::bail!(
                    "The service group '{group_name}' takes its exit code from the container \
                     '{}', which is not one of its containers.",
                    printable(nominated)
                );
            }
        }
    }
    Ok(())
}

/// Rejects a task customising a container that its own graph never starts.
///
/// **After `resolve_extends`**: membership is computed by
/// `container_names_in_task`, which walks container `dependencies` — and a
/// container can inherit that list. While this lived in the pass before
/// `extends` — what is now [`check_values`] — a base declaring
/// `dependencies` and a child adding `extends` made every customisation of
/// one of those dependencies fail to load, even though the task does start
/// it. Unlike the two sibling rules that moved for the same reason, this one
/// rejected valid configuration rather than accepting invalid.
fn reject_customisations_outside_the_task_graph(config: &Config) -> Result<()> {
    for (task_name, task) in &config.tasks {
        let (Some(run), Some(customise)) = (&task.run, &task.customise) else {
            continue;
        };
        let names_in_task = container_names_in_task(
            |name| config.containers.get(name),
            &run.container,
            task.dependencies.as_deref(),
        );
        if let Some(name) = customise.keys().find(|name| !names_in_task.contains(*name)) {
            let name = printable(name);
            anyhow::bail!(
                "Task '{task_name}' has customisations for container '{name}', but the \
                 container '{name}' will not be started as part of the task"
            );
        }
    }
    Ok(())
}

/// Rejects a relative `cache` mount destination on a container with
/// `run_as_current_user` enabled.
///
/// Those destinations have to be absolute for the same reason and in the
/// same place: `run_as_current_user` takes ownership of them, which means
/// uploading an archive to that path. A non-absolute one would otherwise
/// surface from the Docker layer, whose only identifier is a container id —
/// reading as though the configuration had named that.
///
/// Scoped to `cache` mounts under an *enabled* `run_as_current_user`,
/// matching Batect exactly. Wider would be tempting and wrong: Batect never
/// checks `local`/`tmpfs` destinations, so a Windows-container config
/// mounting `C:\code` would stop loading here while still working there.
///
/// **After `resolve_extends`**, because it spans two fields and `extends`
/// can supply one alone — a YAML parent carrying `run_as_current_user` and a
/// TOML child adding the `volumes`. That loaded cleanly while this lived in
/// the pass before `extends`, now [`check_values`]; see that function's doc
/// comment for the general rule.
fn reject_relative_cache_mounts_under_user_mapping(config: &Config) -> Result<()> {
    for (name, container) in &config.containers {
        if !container
            .run_as_current_user
            .as_ref()
            .is_some_and(|user| user.enabled)
        {
            continue;
        }
        for volume in container.volumes.iter().flatten() {
            if let VolumeMount::Cache(cache) = volume {
                if !cache.container.starts_with('/') {
                    anyhow::bail!(
                        "Container '{name}' has an invalid 'cache' volume mount: \
                         '{}' is not an absolute path",
                        printable(&cache.container)
                    );
                }
            }
        }
    }
    Ok(())
}

/// Rejects a `run_to_completion` container that also declares a
/// `health_check` or `setup_commands` — neither concept applies once a
/// dependency's readiness is "it exited 0", and the engine acts on that: it
/// returns at the run-to-completion branch without ever running a setup
/// command.
///
/// **After `resolve_extends`**, because it spans two fields: a base
/// declaring `setup_commands` and a child adding `extends` plus
/// `run_to_completion` passed while this ran earlier, since the child's own
/// `setup_commands` was still unset at that point — and the commands were
/// then dropped in silence at run time. See
/// [`check_values`]'s own doc comment for the rule this is one of three
/// instances of.
///
/// An explicitly empty `setup_commands` is not a declaration of any: it is
/// how an `extends` child clears a list it would otherwise inherit (see
/// `inherit_container_fields`, where the child's own value wins outright),
/// so it is the way to make an inheriting container legal here rather than
/// something to reject.
fn reject_run_to_completion_conflicts(config: &Config) -> Result<()> {
    for (name, container) in &config.containers {
        if !container.run_to_completion.unwrap_or(false) {
            continue;
        }
        if container.health_check.is_some() {
            anyhow::bail!(
                "Container '{name}' has 'run_to_completion' set, but also has \
                 'health_check' — a run-to-completion dependency has no health check of \
                 its own"
            );
        }
        if container
            .setup_commands
            .as_ref()
            .is_some_and(|commands| !commands.is_empty())
        {
            anyhow::bail!(
                "Container '{name}' has 'run_to_completion' set, but also has \
                 'setup_commands' — a run-to-completion dependency has no setup commands \
                 of its own"
            );
        }
    }
    Ok(())
}

/// Resolves every container's `extends` — `ratect`'s native inheritance,
/// replacing YAML anchors. Shallow, per field (`child.or(parent)`, exactly
/// Cargo's profile `inherits`): a field the child sets wins, an unset one is
/// taken from the (already-resolved) parent, with no recursion into nested
/// maps. Single-parent, transitive, and cycle-checked. Runs on unevaluated
/// containers, so returns which container supplied each field whose value
/// is anchored on its declaring file ([`Suppliers`]), for evaluation to
/// resolve an inherited relative path where it pointed on the parent. See
/// decisions/0003.
fn resolve_extends(
    containers: &mut IndexMap<String, Container>,
) -> Result<HashMap<String, Suppliers>> {
    let mut resolved: HashMap<String, Container> = HashMap::new();
    let mut suppliers: HashMap<String, Suppliers> = HashMap::new();
    let names: Vec<String> = containers.keys().cloned().collect();
    for name in &names {
        resolve_container_extends(
            name,
            containers,
            &mut resolved,
            &mut suppliers,
            &mut Vec::new(),
        )?;
    }
    // Rebuilt in declaration order, not the order resolution reached them.
    *containers = names
        .into_iter()
        .map(|name| {
            let container = resolved.remove(&name).expect("every name was resolved");
            (name, container)
        })
        .collect();
    Ok(suppliers)
}

/// Resolves one container's inheritance chain into `resolved`, memoized so a
/// shared ancestor is merged once, and records its [`Suppliers`]. `ancestors`
/// is the current resolution path, for detecting cycles (including a
/// container extending itself).
fn resolve_container_extends(
    name: &str,
    source: &IndexMap<String, Container>,
    resolved: &mut HashMap<String, Container>,
    suppliers: &mut HashMap<String, Suppliers>,
    ancestors: &mut Vec<String>,
) -> Result<()> {
    if resolved.contains_key(name) {
        return Ok(());
    }
    if ancestors.iter().any(|ancestor| ancestor == name) {
        ancestors.push(name.to_string());
        anyhow::bail!(
            "The container '{}' has a cyclic 'extends': {}",
            name,
            ancestors.join(" -> ")
        );
    }

    let mut merged = source
        .get(name)
        .expect("resolve_container_extends called with a known container name")
        .clone();
    let mut supplied = Suppliers::own(name);

    if let Some(parent) = merged.extends.clone() {
        if !source.contains_key(&parent) {
            anyhow::bail!(
                "The container '{name}' extends '{}', which is not defined.",
                printable(&parent)
            );
        }
        ancestors.push(name.to_string());
        resolve_container_extends(&parent, source, resolved, suppliers, ancestors)?;
        ancestors.pop();
        // Before inheriting, while an unset field still means "the parent's".
        let inherited = &suppliers[&parent];
        if merged.image.is_none() {
            supplied.image = inherited.image.clone();
        }
        if merged.volumes.is_none() {
            supplied.volumes = inherited.volumes.clone();
        }
        if merged.build_directory.is_none() {
            supplied.build_directory = inherited.build_directory.clone();
        }
        if merged.build_secrets.is_none() {
            supplied.build_secrets = inherited.build_secrets.clone();
        }
        if merged.build_ssh.is_none() {
            supplied.build_ssh = inherited.build_ssh.clone();
        }
        if merged.run_as_current_user.is_none() {
            supplied.run_as_current_user = inherited.run_as_current_user.clone();
        }
        let parent = resolved
            .get(&parent)
            .expect("parent resolved by the recursive call above")
            .clone();
        inherit_container_fields(&mut merged, parent);
    }

    // Consumed: the resolved container carries no `extends` of its own.
    merged.extends = None;
    resolved.insert(name.to_string(), merged);
    suppliers.insert(name.to_string(), supplied);
    Ok(())
}

/// Rejects a path that could escape the `sh -c` script
/// [`ExternalHealthCheck::command`] interpolates it into.
///
/// The script is single-quoted for `docker.rs`'s `tokenize_command_line` and
/// double-quoted for the shell inside the companion, so a `'`, a `"` or a
/// space in the path would end an argument or a string early — and `$`, a
/// backtick or a backslash would be expanded by that shell rather than
/// requested from the checked container. Rejecting the characters outright
/// is both the safe answer and the honest one: none of them can appear
/// unescaped in a URL path anyway, so a path containing one was already
/// wrong before it was dangerous.
fn validate_external_health_check_path(container: &str, path: &str) -> Result<()> {
    let quoted = printable(path);
    if !path.starts_with('/') {
        anyhow::bail!(
            "Container '{container}' has an invalid 'external_health_check.path': \
             '{quoted}' must start with '/'"
        );
    }
    if let Some(bad) = path
        .chars()
        .find(|c| c.is_whitespace() || c.is_control() || "\'\"\\`$".contains(*c))
    {
        anyhow::bail!(
            "Container '{container}' has an invalid 'external_health_check.path': \
             '{quoted}' contains {bad:?}, which a URL path cannot hold unescaped"
        );
    }
    Ok(())
}

/// Turns every container's [`ExternalHealthCheck`] into a generated
/// `run_to_completion` companion container plus the dependency edges that
/// make anything waiting on the checked container wait on the check too.
///
/// This is almost the entire feature. By the time the config leaves here it
/// is an ordinary dependency graph with one more node in it, and that
/// node's readiness is `run_to_completion`'s (ratect#97), already built —
/// deliberately so, rather than a second place where "ready" is decided.
/// `docker.rs` knows nothing of it; `engine.rs` knows only to skip the
/// checked container's own health wait (ratect#269), which the check
/// replaces, and to narrate the companion as that container.
///
/// The companion depends on the checked container and is depended on by
/// whatever depended on the checked container — every *other* container's
/// `dependencies`, and every task's. Not the checked container's own, which
/// would be a cycle. A task whose own `run.container` is the checked
/// container gains nothing, because nothing waits on a task's own container
/// in the first place (see [`Container::external_health_check`]).
fn expand_external_health_checks(config: &mut Config) -> Result<()> {
    // Every check below can fail, so containers are judged in the order the
    // file declares them, and of several offenders the first declared is
    // reported (decisions/0014).
    let mut checked: Vec<(String, ExternalHealthCheck)> = Vec::new();
    for (name, container) in &config.containers {
        let Some(check) = &container.external_health_check else {
            continue;
        };
        if container.health_check.is_some() {
            anyhow::bail!(
                "Container '{name}' has 'external_health_check' set, but also has \
                 'health_check' — a container is checked from inside or from outside, \
                 not both"
            );
        }
        if container.run_to_completion.unwrap_or(false) {
            anyhow::bail!(
                "Container '{name}' has 'external_health_check' set, but also has \
                 'run_to_completion' — a run-to-completion dependency has already exited \
                 by the time anything could connect to it"
            );
        }
        // The companion is a *sibling* of the checked container, not a gate
        // on it, so there is no ordering that could put a setup command
        // after the check: `setup_commands` run once the checked container
        // is ready, and a container with an external check is ready the
        // instant it starts — not even its image's own `HEALTHCHECK` is
        // waited on (ratect#269). A setup command here would therefore run
        // against exactly the not-yet-ready service the check exists to wait
        // for — quietly, and only sometimes. Rejected rather than
        // documented, since "sometimes" is the worst kind of contract.
        // Empty means none, not "none, explicitly" — see the same check
        // under `run_to_completion`.
        if container
            .setup_commands
            .as_ref()
            .is_some_and(|commands| !commands.is_empty())
        {
            anyhow::bail!(
                "Container '{name}' has 'external_health_check' set, but also has \
                 'setup_commands' — they would run before the external check has passed, \
                 against a container that isn't ready yet"
            );
        }
        // The name is interpolated into the companion's `sh -c` script and
        // is the host the check reaches. An image-name component holds
        // nothing a shell reads specially and starts with a letter or
        // digit: no `'` or `$(…)` to escape the script's quoting, and no
        // leading `-` that `nc` would read as an option or `.` that
        // resolves nowhere. Parsing already refused any other name
        // (`ContainerName`); checked again here, where it matters, for a
        // `Config` that was never parsed.
        ContainerName::check(name).map_err(anyhow::Error::msg)?;
        if let ExternalHealthCheckKind::Http { path, .. } = &check.kind {
            validate_external_health_check_path(name, path)?;
        }
        // Nothing listens on port 0 — it is the kernel's "pick one for me"
        // sentinel, so a check aimed at it can never pass. The committed
        // schema says `minimum: 1`; this is the loader agreeing with it.
        let port = match check.kind {
            ExternalHealthCheckKind::Http { port, .. } | ExternalHealthCheckKind::Tcp { port } => {
                port
            }
        };
        if port == 0 {
            anyhow::bail!(
                "Container '{name}' has an 'external_health_check.port' of zero, which \
                 nothing can listen on"
            );
        }
        // Same "can never pass" class as the port above: curl's
        // `%{http_code}` is always three digits, so anything below 100 —
        // `0` most plausibly, and `000` is what curl reports for a
        // connection that failed outright — can never equal it.
        if let ExternalHealthCheckKind::Http {
            expected_status, ..
        } = check.kind
        {
            if !(100..=999).contains(&expected_status) {
                anyhow::bail!(
                    "Container '{name}' has an 'external_health_check.expected_status' of \
                     {expected_status}, which no HTTP response can carry — a status code is \
                     three digits"
                );
            }
        }
        // `curl -m 0` and `nc -w 0` both mean "no timeout at all" — the
        // exact opposite of what writing `timeout = "0"` looks like it
        // asks for, and a check that can then hang forever. `retries = 0`
        // is the mirror image: a check that never runs, and a dependency
        // that is therefore never ready.
        if check.timeout == Some(std::time::Duration::ZERO) {
            anyhow::bail!(
                "Container '{name}' has an 'external_health_check.timeout' of zero, which \
                 would disable the timeout rather than make it immediate — omit it for the \
                 default, or set a positive duration"
            );
        }
        if check.retries == Some(0) {
            anyhow::bail!(
                "Container '{name}' has an 'external_health_check.retries' of zero, which \
                 would never run the check at all — omit it for the default, or set a \
                 positive count"
            );
        }
        checked.push((name.clone(), check.clone()));
    }

    // Every reference the *user* could have written to a name this is about
    // to generate, checked before a single one exists. Declaring a container
    // under the name is the obvious case; naming it as a task's own
    // `run.container` is the one that bites hardest, since after expansion
    // it resolves to a real container and runs the check script with the
    // task's command spliced into it. A `customise` entry needs nothing
    // here: its keys are validated against the task's own graph above, while
    // no companion exists, so one naming a companion is already rejected.
    for (name, _) in &checked {
        let companion = external_health_check_container_name(name);
        let reserved = |what: &str| {
            anyhow::anyhow!(
                "{what} '{companion}', which is reserved for the container Ratect \
                 generates for the 'external_health_check' on container '{name}' — \
                 rename it"
            )
        };
        if config.containers.contains_key(&companion) {
            return Err(reserved("The configuration declares a container named"));
        }
        for (other, container) in &config.containers {
            if container
                .dependencies
                .iter()
                .flatten()
                .any(|d| d == &companion)
            {
                return Err(reserved(&format!("Container '{other}' depends on")));
            }
        }
        for (task_name, task) in &config.tasks {
            if task
                .run
                .as_ref()
                .is_some_and(|run| run.container == companion)
            {
                return Err(reserved(&format!("Task '{task_name}' runs")));
            }
            if task.dependencies.iter().flatten().any(|d| d == &companion) {
                return Err(reserved(&format!("Task '{task_name}' depends on")));
            }
        }
    }

    for (name, check) in &checked {
        let companion = external_health_check_container_name(name);
        config.containers.insert(
            companion.clone(),
            Container {
                image: Some(EXTERNAL_HEALTH_CHECK_IMAGE.to_string()),
                // The image's own `ENTRYPOINT` is `curl`; the check is a
                // retry loop around it, so the shell is the entrypoint and
                // curl is something the loop calls.
                entrypoint: Some("sh".to_string()),
                command: Some(check.command(name)),
                dependencies: Some(vec![name.clone()]),
                run_to_completion: Some(true),
                reports_readiness_for: Some(name.clone()),
                // Its failure diagnosis is its own output, read back after
                // it exits, so it needs a driver Docker can read back —
                // not the daemon's default, which may be `none`
                // (ratect#694). Ratect's to choose: nobody configured this
                // container.
                log_driver: Some("json-file".to_string()),
                ..Container::default()
            },
        );
    }

    for (name, _) in &checked {
        let companion = external_health_check_container_name(name);
        for (other, container) in config.containers.iter_mut() {
            if other == name || other == &companion {
                continue;
            }
            add_dependency_after(&mut container.dependencies, name, &companion);
        }
        for task in config.tasks.values_mut() {
            add_dependency_after(&mut task.dependencies, name, &companion);
        }
    }
    Ok(())
}

/// Adds `companion` to a `dependencies` list that names `target`, leaving
/// every other list untouched. Idempotent, so a list already naming the
/// companion (impossible to write by hand — the name is reserved — but
/// cheap to be sure of) gains no duplicate.
fn add_dependency_after(dependencies: &mut Option<Vec<String>>, target: &str, companion: &str) {
    let Some(dependencies) = dependencies else {
        return;
    };
    if dependencies.iter().any(|d| d == target) && !dependencies.iter().any(|d| d == companion) {
        dependencies.push(companion.to_string());
    }
}

/// Fills every field the `child` left unset from `parent` — the shallow,
/// per-field half of [`resolve_extends`]. `parent` is owned (a resolved clone)
/// so each field moves in without a further clone; `extends` itself is never
/// inherited (it's structural, already consumed). Exhaustive by design: a new
/// `Container` field that isn't listed here silently wouldn't inherit, so the
/// missing-field compile error is the check that keeps this in step with the
/// struct.
fn inherit_container_fields(child: &mut Container, parent: Container) {
    let Container {
        extends: _,
        // Set only on a generated companion, which is created after
        // inheritance has run and can never be an `extends` parent.
        reports_readiness_for: _,
        // Set by evaluation, which runs after inheritance and names the
        // inherited `build_directory` by its supplier's own bundle.
        build_directory_in_bundle: _,
        image,
        image_pull_policy,
        build_directory,
        build_args,
        dockerfile,
        build_target,
        build_secrets,
        build_ssh,
        volumes,
        dependencies,
        environment,
        run_as_current_user,
        additional_hostnames,
        additional_hosts,
        ports,
        health_check,
        setup_commands,
        run_to_completion,
        external_health_check,
        working_directory,
        command,
        entrypoint,
        labels,
        capabilities_to_add,
        capabilities_to_drop,
        privileged,
        shm_size,
        devices,
        enable_init_process,
        log_driver,
        log_options,
        stop_signal,
        stop_grace_period,
        ulimits,
        dns,
        dns_search,
        dns_options,
        network_mode,
        user,
        group,
        groups,
        identity,
    } = parent;
    child.image = child.image.take().or(image);
    child.image_pull_policy = child.image_pull_policy.take().or(image_pull_policy);
    child.build_directory = child.build_directory.take().or(build_directory);
    child.build_args = child.build_args.take().or(build_args);
    child.dockerfile = child.dockerfile.take().or(dockerfile);
    child.build_target = child.build_target.take().or(build_target);
    child.build_secrets = child.build_secrets.take().or(build_secrets);
    child.build_ssh = child.build_ssh.take().or(build_ssh);
    child.volumes = child.volumes.take().or(volumes);
    child.dependencies = child.dependencies.take().or(dependencies);
    child.environment = child.environment.take().or(environment);
    child.run_as_current_user = child.run_as_current_user.take().or(run_as_current_user);
    child.additional_hostnames = child.additional_hostnames.take().or(additional_hostnames);
    child.additional_hosts = child.additional_hosts.take().or(additional_hosts);
    child.ports = child.ports.take().or(ports);
    child.health_check = child.health_check.take().or(health_check);
    child.setup_commands = child.setup_commands.take().or(setup_commands);
    child.run_to_completion = child.run_to_completion.take().or(run_to_completion);
    child.external_health_check = child.external_health_check.take().or(external_health_check);
    child.working_directory = child.working_directory.take().or(working_directory);
    child.command = child.command.take().or(command);
    child.entrypoint = child.entrypoint.take().or(entrypoint);
    child.labels = child.labels.take().or(labels);
    child.capabilities_to_add = child.capabilities_to_add.take().or(capabilities_to_add);
    child.capabilities_to_drop = child.capabilities_to_drop.take().or(capabilities_to_drop);
    child.privileged = child.privileged.take().or(privileged);
    child.shm_size = child.shm_size.take().or(shm_size);
    child.devices = child.devices.take().or(devices);
    child.enable_init_process = child.enable_init_process.take().or(enable_init_process);
    child.log_driver = child.log_driver.take().or(log_driver);
    child.log_options = child.log_options.take().or(log_options);
    child.stop_signal = child.stop_signal.take().or(stop_signal);
    child.stop_grace_period = child.stop_grace_period.take().or(stop_grace_period);
    child.ulimits = child.ulimits.take().or(ulimits);
    child.dns = child.dns.take().or(dns);
    child.dns_search = child.dns_search.take().or(dns_search);
    child.dns_options = child.dns_options.take().or(dns_options);
    child.network_mode = child.network_mode.take().or(network_mode);
    child.user = child.user.take().or(user);
    child.group = child.group.take().or(group);
    child.groups = child.groups.take().or(groups);
    child.identity = child.identity.take().or(identity);
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
