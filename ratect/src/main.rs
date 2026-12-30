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

//! The forward-looking Ratect CLI — subcommands (`ratect run <task>`,
//! `ratect tasks list`) rather than `ratect-compat`'s flat, Batect-shaped
//! surface, and free to diverge from Batect entirely.
//!
//! From 0.3.0 this binary reads its own native config format (`ratect.toml`
//! by default) via `ratect_core::config::load_project_native` — TOML, with
//! `extends` and TOML/YAML includes chosen by extension (see
//! `decisions/0003`). A `batect.yml` is still readable by naming it with
//! `-f`, for migration. Nothing here parses configuration or talks to Docker
//! itself; it maps arguments onto that loader, `TaskEngineSettings` and
//! `ui::create_event_sink`, the engine and UI unchanged from what
//! `ratect-compat` already proved.

// Print through a `Console`, not these macros, which panic on a closed
// stream; its doc comment has the rule and the two exceptions (ratect#669).
#![deny(clippy::print_stdout, clippy::print_stderr)]

use anyhow::{Context, Result};
use clap::{Args as ClapArgs, CommandFactory, Parser, Subcommand};
use ratect_core::config::{
    format_task_list, format_task_list_quiet, load_project_native, Config, Dialect,
};
use ratect_core::diagnostics::{
    config_findings, docker_environment_findings, leftover_finding, load_failure_findings,
    mount_owner_findings, remapped_daemon_findings, root_written_mount_findings,
    wrapper_script_findings, ConversionCheck, Finding,
};
use ratect_core::docker::{ContainerRuntime, DockerClient, DockerConnectionOptions};
use ratect_core::engine::{TaskEngine, TaskEngineSettings};
use ratect_core::exit_code::Word;
use ratect_core::resources::{RunState, TaskRun};
use ratect_core::run_lock::RunLocks;
use ratect_core::text;
use ratect_core::ui::{
    create_event_sink, printable, resolve_color_mode, resolve_no_color, select_output_style,
    ColorMode, Console, LoadOutput, OutputStyle, ProgressStream, TaskEvent, TerminalFacts, Text,
    ToText,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Cli {
    #[command(flatten)]
    global: GlobalArgs,

    #[command(subcommand)]
    command: Command,
}

/// Options every subcommand genuinely uses: which file identifies the
/// project (`caches` needs it for the project *directory* even though it
/// never reads its contents), and what Ratect's own output looks like.
///
/// Everything narrower is attached to the subcommands that actually use it
/// — [`DockerArgs`] to the ones that reach a daemon, [`ConfigVarArgs`] to
/// the ones that evaluate configuration. A flag accepted but ignored is
/// worse than one that isn't offered: it reads as a promise — which is why
/// one that has stopped meaning anything is deprecated, hidden and warned
/// about until it's removed (see [`TasksListArgs`]).
#[derive(ClapArgs, Debug)]
struct GlobalArgs {
    /// Path to the configuration file. Defaults to `ratect.toml`, this
    /// binary's own native format; point it at a `batect.yml` to keep reading
    /// the Batect-format config while migrating (see `ratect config convert`).
    #[arg(
        short = 'f',
        long,
        default_value = DEFAULT_CONFIG_FILE,
        global = true,
        value_hint = clap::ValueHint::FilePath,
        value_parser = path_option(),
    )]
    config_file: PathBuf,

    /// Force a particular style of Ratect's own output (a task command's
    /// output is never changed, only prefixed under all): fancy (a live
    /// per-container status display, the default when the console supports
    /// it), simple (plain lines), all (interleaved output from every
    /// container), or quiet (error messages only, and a machine-readable task
    /// list).
    #[arg(short = 'o', long = "output", value_enum, global = true)]
    output: Option<OutputStyleArg>,

    /// Disable colored output from Ratect. Never affects a task command's
    /// output. Also makes simple, not fancy, the default output style.
    #[arg(long = "no-color", global = true)]
    no_color: bool,
}

/// Values for the configuration's own `config_variables` — for the
/// subcommands that evaluate configuration.
#[derive(ClapArgs, Debug)]
struct ConfigVarArgs {
    /// Set a config variable's value, as NAME=VALUE (repeatable). Takes
    /// precedence over --config-vars-file and the variable's own default.
    #[arg(long = "config-var", value_parser = parse_key_value)]
    config_var: Vec<(String, String)>,

    /// Path to a file of config variable values (a flat NAME = VALUE map),
    /// parsed as TOML or YAML by its extension. Defaults to an auto-discovered
    /// `ratect.local.toml` beside the config file, when present.
    #[arg(long = "config-vars-file", value_parser = path_option())]
    config_vars_file: Option<PathBuf>,
}

// `Run` carries every `run` option and `Tasks` carries a bare sub-verb, so
// the variants are wildly different sizes — irrelevant for a type built
// exactly once per process, from `Cli::parse`, and immediately destructured.
// Boxing the payload isn't an option anyway: `clap`'s `Subcommand` derive
// needs the variant's own field to implement `Args`, which `Box<RunArgs>`
// doesn't.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand, Debug)]
// Variants are ordered as they appear in `--help` and the docs: the
// task-running verbs first (`services` brings a group of containers up the
// way `run` runs a task), then the resource-management nouns, then
// configuration and diagnostics, and finally the shell-integration utility
// (`completions`) — grouped by purpose rather than alphabetically, so the
// flagship `run` stays first. `clap` can't render group *headings* for
// subcommands (only for args), so the docs ([`docs/ratect-cli.md`]) carry the
// labels; here the order alone conveys it.
enum Command {
    /// Run a task.
    Run(RunArgs),

    /// Inspect the tasks this project defines.
    Tasks {
        #[command(subcommand)]
        command: TasksCommand,
    },

    /// Bring a service group's containers up together, take them down, and
    /// see what is up.
    Services {
        #[command(subcommand)]
        command: ServicesCommand,
    },

    /// Inspect and remove caches — this project's, and the machine's shared ones.
    Caches {
        #[command(subcommand)]
        command: CachesCommand,
    },

    /// Inspect and manage the cache of Git includes shared by every project
    /// on this machine.
    Includes {
        #[command(subcommand)]
        command: IncludesCommand,
    },

    /// Inspect and remove containers and networks left over from task runs
    /// that have ended.
    Resources {
        #[command(subcommand)]
        command: ResourcesCommand,
    },

    /// Work with this project's configuration file.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },

    /// Check this project and this machine for problems, without running
    /// anything.
    Doctor(DoctorArgs),

    /// Print a shell completion script to standard output. Reaches no daemon
    /// and reads no configuration.
    Completions(CompletionsArgs),
}

#[derive(Subcommand, Debug)]
enum ServicesCommand {
    /// Bring a service group up — or attach to it, if it already is — and show
    /// each of its containers' output until the group's exit condition is met, then take
    /// it down. A termination signal takes it down too, whichever `up`
    /// brought it up. Exits with the code the group's exit_code_from selects.
    Up(ServicesUpArgs),

    /// Take a service group down: stop and remove its containers and its
    /// network, whatever state they are in.
    Down(ServicesDownArgs),

    /// List this project's service groups that have containers or a network
    /// on the daemon, with each container's state and the directory each was
    /// brought up from.
    List(ServicesListArgs),
}

#[derive(ClapArgs, Debug)]
struct ServicesUpArgs {
    /// The service group to bring up.
    group: String,

    #[command(flatten)]
    config_vars: ConfigVarArgs,

    #[command(flatten)]
    docker: DockerArgs,

    /// Use BuildKit for image builds, regardless of the daemon's own
    /// advertised default or DOCKER_BUILDKIT (which this takes precedence
    /// over). Forcing the classic builder is DOCKER_BUILDKIT=0's job.
    #[arg(long = "enable-buildkit")]
    enable_buildkit: bool,

    /// Storage for `cache` volume mounts: volume (a Docker named volume) or
    /// directory (a host directory under `<project>/.batect/caches/<name>`).
    #[arg(long = "cache-type", value_enum, default_value = "volume")]
    cache_type: CacheTypeArg,
}

#[derive(ClapArgs, Debug)]
struct ServicesDownArgs {
    /// The service group to take down. Need not still be in the
    /// configuration: an instance is found by its labels.
    group: String,

    #[command(flatten)]
    docker: DockerArgs,
}

#[derive(ClapArgs, Debug)]
struct ServicesListArgs {
    #[command(flatten)]
    docker: DockerArgs,
}

#[derive(ClapArgs, Debug)]
struct CompletionsArgs {
    /// The shell to generate a completion script for.
    #[arg(value_enum)]
    shell: clap_complete::Shell,
}

#[derive(Subcommand, Debug)]
enum ConfigCommand {
    /// Check the configuration loads and is free of problems, without a
    /// daemon — `doctor`'s config-only half, for use as a CI step.
    Validate(ConfigValidateArgs),

    /// Convert a Batect-format `batect.yml` into this binary's native
    /// `ratect.toml`. Reads `batect.yml` unless `-f` names another file:
    /// `-f`'s `ratect.toml` default is the file this writes, not the one it
    /// reads.
    ///
    /// Each local `include`d file becomes a `.toml` beside it, with the
    /// entry rewritten to point there; a Git include stays a Git include.
    /// The output is a reviewable starting point, not a blind drop-in:
    /// comments are lost. It preserves each file's configuration, not
    /// formatting — every conversion is checked to round-trip losslessly
    /// before anything is written — and lists what to check where ratect
    /// runs that configuration differently.
    Convert(ConfigConvertArgs),
}

#[derive(ClapArgs, Debug)]
struct ConfigValidateArgs {
    #[command(flatten)]
    config_vars: ConfigVarArgs,
}

#[derive(ClapArgs, Debug)]
struct ConfigConvertArgs {
    /// Overwrite any converted file that already exists.
    #[arg(long = "force")]
    force: bool,

    /// Write the converted configuration to standard output instead of a
    /// file, so it can be reviewed or piped before being saved.
    #[arg(long = "stdout", conflicts_with = "force")]
    stdout: bool,
}

#[derive(Subcommand, Debug)]
enum IncludesCommand {
    /// List what's in the Git include cache.
    List,

    /// Remove cached Git includes.
    Clean(CleanIncludesArgs),

    /// Re-clone every cached Git include, picking up any `ref` that has
    /// moved since it was first fetched.
    Refresh,
}

#[derive(ClapArgs, Debug)]
struct CleanIncludesArgs {
    /// Remove every cached include, not just the ones nothing has used
    /// recently. Nothing is lost that a re-clone can't restore.
    #[arg(long = "all", conflicts_with = "older_than")]
    all: bool,

    /// Remove includes unused for longer than this ("30m", "2h", "7d").
    /// Defaults to the same 30 days the automatic sweep uses.
    #[arg(long = "older-than", value_parser = parse_age)]
    older_than: Option<std::time::Duration>,
}

#[derive(ClapArgs, Debug)]
struct DoctorArgs {
    #[command(flatten)]
    config_vars: ConfigVarArgs,

    #[command(flatten)]
    docker: DockerArgs,
}

#[derive(Subcommand, Debug)]
enum ResourcesCommand {
    /// List containers and networks left over from task runs that have
    /// ended.
    List(ResourcesArgs),

    /// Remove containers and networks left over from task runs that have
    /// ended.
    ///
    /// `resources list` with the same options is the dry run: it selects
    /// exactly what this removes.
    Clean(ResourcesArgs),
}

/// Which leftovers to act on.
///
/// Reads nothing from the configuration but the root file's `project_name`,
/// and nothing at all with `--all-projects` — a leftover belongs to whatever
/// created it, not to whatever the config says now, and the times you most
/// want this are when a run went wrong.
#[derive(ClapArgs, Debug)]
struct ResourcesArgs {
    /// Include every project's leftovers, not just this one's. The
    /// machine-wide sweep, for when a project directory isn't where you're
    /// looking from.
    #[arg(long = "all-projects")]
    all_projects: bool,

    /// Only task runs older than this, as a duration ("30m", "2h", "7d"):
    /// a task run's age is its oldest container's or network's.
    #[arg(long = "older-than", value_parser = parse_age)]
    older_than: Option<std::time::Duration>,

    /// Include task runs Ratect can't tell have ended, as well as those it
    /// can — such as one left by an older Ratect, or from before a reboot.
    /// Never a task run still going. Composes with --older-than, which is
    /// the guard for these.
    #[arg(long = "all")]
    all: bool,

    #[command(flatten)]
    docker: DockerArgs,
}

#[derive(Subcommand, Debug)]
enum TasksCommand {
    /// List the tasks this project defines.
    List(TasksListArgs),
}

#[derive(ClapArgs, Debug)]
struct TasksListArgs {
    /// Deprecated: no effect, since listing tasks evaluates no value.
    #[arg(long = "config-var", value_parser = parse_key_value, hide = true)]
    config_var: Vec<(String, String)>,

    /// Deprecated: no effect, since listing tasks evaluates no value.
    #[arg(long = "config-vars-file", hide = true)]
    config_vars_file: Option<PathBuf>,
}

impl TasksListArgs {
    /// Listing tasks evaluates nothing (see `LoadedProject::evaluate`), so
    /// these options went from meaning something to meaning nothing.
    /// Accepted with a warning rather than refused, so a script passing them
    /// keeps working until they're removed. (A task's `description` is a
    /// plain string, not an expression, matching Batect's own typing.)
    fn warn_about_deprecated_options(&self, stderr: &Console) {
        if !self.config_var.is_empty() || self.config_vars_file.is_some() {
            stderr.warning(
                "--config-var and --config-vars-file are deprecated for 'tasks list' and have \
                 no effect: listing tasks evaluates no value",
            );
        }
    }
}

#[derive(Subcommand, Debug)]
enum CachesCommand {
    /// List the caches this project can see: its own, and the machine's
    /// shared ones.
    List(CachesArgs),

    /// Remove this project's caches, or just the named ones — which may
    /// be shared, and so used by other projects.
    Clean(CleanCachesArgs),
}

/// Which caches to act on: the storage they live in, and how to reach the
/// daemon holding them. Never reads the configuration file — a cache
/// belongs to the *project directory*, so these work on a project whose
/// config doesn't parse, or isn't there at all, which is exactly when
/// clearing a cache is most likely to be what's needed.
#[derive(ClapArgs, Debug)]
struct CachesArgs {
    /// Storage to look in: volume (Docker named volumes) or directory (this
    /// project's under `<project>/.batect/caches/<name>`, shared ones under
    /// `~/.ratect/caches/<name>`).
    #[arg(long = "cache-type", value_enum, default_value = "volume")]
    cache_type: CacheTypeArg,

    /// Restrict to one scope. The readable listing shows both by default,
    /// `-o quiet` shows this project's only, and on `clean` this is how an
    /// ambiguous name is disambiguated.
    #[arg(long = "scope", value_enum)]
    scope: Option<CacheScopeArg>,

    #[command(flatten)]
    docker: DockerArgs,
}

/// `--scope`, this binary's own mirror of [`ratect_core::config::CacheScope`]
/// — the same duplication `CacheTypeArg`/`OutputStyleArg` exist for, keeping
/// `clap` out of `ratect-core` and the accepted spellings part of this
/// binary's interface rather than the library's.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
enum CacheScopeArg {
    /// This project's own caches.
    Project,
    /// Caches shared with every other project on this machine.
    Shared,
}

impl From<CacheScopeArg> for ratect_core::config::CacheScope {
    fn from(value: CacheScopeArg) -> Self {
        match value {
            CacheScopeArg::Project => Self::Project,
            CacheScopeArg::Shared => Self::Shared,
        }
    }
}

#[derive(ClapArgs, Debug)]
struct CleanCachesArgs {
    /// The caches to remove, by name. Removes every one of this project's
    /// caches when none are named.
    names: Vec<String>,

    #[command(flatten)]
    caches: CachesArgs,
}

#[derive(ClapArgs, Debug)]
struct RunArgs {
    /// The name of the task to run.
    #[arg(add = clap_complete::engine::ArgValueCompleter::new(complete_task_names))]
    task: String,

    #[command(flatten)]
    config_vars: ConfigVarArgs,

    #[command(flatten)]
    docker: DockerArgs,

    /// Use BuildKit for image builds, regardless of the daemon's own
    /// advertised default or DOCKER_BUILDKIT (which this takes precedence
    /// over). Forcing the classic builder is DOCKER_BUILDKIT=0's job.
    #[arg(long = "enable-buildkit")]
    enable_buildkit: bool,

    /// Existing Docker network to use, instead of creating (and removing)
    /// one for the task.
    #[arg(long = "use-network")]
    use_network: Option<String>,

    /// Don't bind any container ports on the host, regardless of what the
    /// configuration asks for.
    #[arg(long = "disable-ports")]
    disable_ports: bool,

    /// Don't propagate proxy-related environment variables (http_proxy,
    /// no_proxy and friends) into containers or image builds.
    #[arg(long = "no-proxy-vars")]
    no_proxy_vars: bool,

    /// Don't run the task's prerequisites.
    #[arg(long = "skip-prerequisites")]
    skip_prerequisites: bool,

    /// Override the image a container uses, as CONTAINER=IMAGE
    /// (repeatable). The container's own image/build_directory and
    /// image_pull_policy are ignored entirely.
    #[arg(long = "override-image", value_parser = parse_key_value)]
    override_image: Vec<(String, String)>,

    /// Tag the image a container builds, as CONTAINER=TAG (repeatable; name
    /// a container more than once for multiple tags). Only valid for a
    /// container that actually builds an image. A TAG Docker would refuse
    /// is rejected before anything runs.
    #[arg(long = "tag-image", value_parser = parse_tag_image)]
    tag_image: Vec<(String, String)>,

    /// Leave every container this task created running, whatever happens,
    /// so the state can be investigated. Equivalent to both
    /// --no-cleanup-after-success and --no-cleanup-after-failure.
    #[arg(long = "no-cleanup")]
    no_cleanup: bool,

    /// Leave containers running if the task's own container runs to
    /// completion, whatever its exit code.
    #[arg(long = "no-cleanup-after-success")]
    no_cleanup_after_success: bool,

    /// Leave containers running if something fails before the task's own
    /// container can start.
    #[arg(long = "no-cleanup-after-failure")]
    no_cleanup_after_failure: bool,

    /// Maximum number of image pulls/builds, container creates, dependency
    /// container starts and setup commands to run in parallel. Unset means
    /// unbounded.
    #[arg(long = "max-parallelism", value_parser = clap::value_parser!(u32).range(1..))]
    max_parallelism: Option<u32>,

    /// Storage for `cache` volume mounts: volume (a Docker named volume) or
    /// directory (a host directory under `<project>/.batect/caches/<name>`).
    #[arg(long = "cache-type", value_enum, default_value = "volume")]
    cache_type: CacheTypeArg,

    /// Arguments to pass to the task's own command, after `--`.
    #[arg(last = true)]
    args: Vec<String>,
}

/// How to reach the Docker daemon — connection only, deliberately nothing
/// about what to *do* once connected (`--enable-buildkit` is `run`'s own,
/// since it's about building images, not reaching a daemon). Its own struct,
/// flattened into every subcommand that connects, so each picks up the
/// identical surface rather than growing a second, subtly different copy.
#[derive(ClapArgs, Debug, Clone)]
struct DockerArgs {
    /// Docker host to use, e.g. 'unix:///var/run/docker.sock' or
    /// 'tcp://1.2.3.4:5678'. Defaults to DOCKER_HOST, then Docker's own
    /// local default. Cannot be combined with --docker-context.
    #[arg(long = "docker-host")]
    host: Option<String>,

    /// Docker CLI context to use. Defaults to DOCKER_CONTEXT, then the
    /// Docker CLI's own active context, unless a Docker host is set. Cannot
    /// be combined with --docker-host, --docker-tls, --docker-tls-verify,
    /// --docker-cert-path or --docker-tls-ca-cert/-cert/-key.
    #[arg(long = "docker-context")]
    context: Option<String>,

    /// Directory containing the Docker CLI's configuration (context store,
    /// config.json). Defaults to DOCKER_CONFIG, then ~/.docker.
    #[arg(long = "docker-config", value_parser = path_option())]
    config_directory: Option<PathBuf>,

    /// Use TLS when connecting to the Docker host. Identical to
    /// --docker-tls-verify: Ratect always verifies the daemon's
    /// certificate, and offers no way to skip that.
    #[arg(long = "docker-tls")]
    tls: bool,

    /// Use TLS when connecting to the Docker host, verifying its
    /// certificate. Defaults to DOCKER_TLS_VERIFY.
    #[arg(long = "docker-tls-verify")]
    tls_verify: bool,

    /// Directory containing any of ca.pem/cert.pem/key.pem, unless overridden
    /// individually below. Defaults to DOCKER_CERT_PATH, then
    /// --docker-config's directory if given (or DOCKER_CONFIG's), then
    /// ~/.docker.
    #[arg(long = "docker-cert-path", value_parser = path_option())]
    cert_path: Option<PathBuf>,

    /// TLS CA certificate verifying the Docker host's own certificate.
    /// Defaults to ca.pem in the certificate directory.
    #[arg(long = "docker-tls-ca-cert", value_parser = path_option())]
    tls_ca_cert: Option<PathBuf>,

    /// TLS certificate authenticating to the Docker host. Defaults to
    /// cert.pem in the certificate directory.
    #[arg(long = "docker-tls-cert", value_parser = path_option())]
    tls_cert: Option<PathBuf>,

    /// TLS key authenticating to the Docker host. Defaults to key.pem in
    /// the certificate directory.
    #[arg(long = "docker-tls-key", value_parser = path_option())]
    tls_key: Option<PathBuf>,
}

impl From<DockerArgs> for DockerConnectionOptions {
    fn from(args: DockerArgs) -> Self {
        Self {
            host: args.host,
            context: args.context,
            config_directory: args.config_directory,
            tls: args.tls,
            tls_verify: args.tls_verify,
            cert_path: args.cert_path,
            tls_ca_cert: args.tls_ca_cert,
            tls_cert: args.tls_cert,
            tls_key: args.tls_key,
        }
    }
}

/// Mirrors [`ratect_core::ui::OutputStyle`] rather than deriving `ValueEnum`
/// on it directly, keeping `clap` out of `ratect-core` — see AGENTS.md's
/// CLI-vs-core dependency split. `ratect-compat` has its own copy for the
/// same reason; they're independent on purpose, since each binary's value
/// names are part of its own interface. Not worth collapsing into a shared
/// string table either: `ValueEnum`'s derived `[possible values: ...]` help
/// text and its typo-suggestion error have no string-table equivalent of
/// the same complexity.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum OutputStyleArg {
    Fancy,
    Simple,
    Quiet,
    All,
}

impl From<OutputStyleArg> for OutputStyle {
    fn from(arg: OutputStyleArg) -> Self {
        match arg {
            OutputStyleArg::Fancy => OutputStyle::Fancy,
            OutputStyleArg::Simple => OutputStyle::Simple,
            OutputStyleArg::Quiet => OutputStyle::Quiet,
            OutputStyleArg::All => OutputStyle::All,
        }
    }
}

/// Mirrors [`ratect_core::cache::CacheType`], same reasoning as
/// [`OutputStyleArg`].
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum CacheTypeArg {
    Volume,
    Directory,
}

impl From<CacheTypeArg> for ratect_core::cache::CacheType {
    fn from(arg: CacheTypeArg) -> Self {
        match arg {
            CacheTypeArg::Volume => ratect_core::cache::CacheType::Volume,
            CacheTypeArg::Directory => ratect_core::cache::CacheType::Directory,
        }
    }
}

/// `--older-than`, as a plain `<number><unit>` (`90s`, `30m`, `2h`, `7d`).
///
/// Deliberately not [`ratect_core::config::parse_duration`], Batect's
/// Go-style format: that one exists to match Batect's `health_check`
/// durations exactly, and has no day unit — which is the one anybody
/// actually reaches for when clearing up after last week.
fn parse_age(value: &str) -> std::result::Result<std::time::Duration, String> {
    let invalid = || format!("expected a duration like 30m, 2h or 7d, got '{value}'");
    let split = value
        .find(|c: char| !c.is_ascii_digit())
        .ok_or_else(invalid)?;
    let (number, unit) = value.split_at(split);
    let number: u64 = number.parse().map_err(|_| invalid())?;
    let seconds = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 60 * 60,
        "d" => 24 * 60 * 60,
        _ => return Err(invalid()),
    };
    Ok(std::time::Duration::from_secs(number * seconds))
}

/// A path option's parser: the value as Batect's `PathResolver` would
/// resolve it (ratect#437) — see [`ratect_core::config::resolve_option_path`].
/// Whether it exists, and is the right kind of thing, is checked before any
/// command runs, by the command — as in `ratect-compat`, which has the same
/// function, each binary keeping its own `clap` code.
fn path_option() -> impl clap::builder::TypedValueParser<Value = PathBuf> {
    use clap::builder::TypedValueParser;
    clap::builder::PathBufValueParser::new()
        .try_map(|path| ratect_core::config::resolve_option_path(&path))
}

/// Parses a `NAME=VALUE` pair — `--config-var` and `--override-image` take
/// one, and `--tag-image` before checking its value.
fn parse_key_value(value: &str) -> std::result::Result<(String, String), String> {
    match value.split_once('=') {
        Some((name, value)) => Ok((name.to_string(), value.to_string())),
        None => Err(format!("expected NAME=VALUE, got '{value}'")),
    }
}

/// `--tag-image`'s `CONTAINER=TAG`, with TAG checked against Docker's
/// reference grammar while the arguments are parsed (decisions/0018).
/// `--override-image` stays unchecked.
fn parse_tag_image(value: &str) -> std::result::Result<(String, String), String> {
    let (container, tag) = parse_key_value(value)?;
    ratect_core::image_reference::check_tag(&tag)?;
    Ok((container, tag))
}

/// Diagnostics go to stderr, filtered by `RUST_LOG` (default `info`) — the
/// same arrangement `ratect-compat` has, minus its Batect-compatible
/// `--log-file`, which nothing has asked this binary for yet. Coloured iff
/// `color` — stderr's own decision (a terminal, and no `--no-color`/
/// `NO_COLOR`), the same one every other line on stderr follows
/// (decisions/0017; ratect#479). Through
/// `ratect_core::ui::raw_mode::stderr`, so a line logged during an
/// interactive session still starts at the first column (ratect#613).
fn init_tracing(color: bool) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(color)
        .with_writer(ratect_core::ui::raw_mode::stderr)
        .init();
}

/// Whether arguments that didn't parse were a run: whether the first
/// positional `clap` would read — the subcommand — is `run`, skipping every
/// global option's value and stopping at `--` (decisions/0016). `args`
/// excludes the program name.
fn is_a_run(args: &[String]) -> bool {
    let command = Cli::command();
    let words =
        ratect_core::exit_code::command_line_words(args, |word| takes_value(&command, word));
    let subcommand = words.iter().find_map(|word| match word {
        Word::Positional(name) => Some(*name),
        _ => None,
    });
    let Some(subcommand) = subcommand.and_then(|name| command.find_subcommand(name)) else {
        return false;
    };
    match subcommand.get_name() {
        "run" => true,
        // `services up` is a run too: it exits with a member's code.
        "services" => {
            let verb = ratect_core::exit_code::command_line_words(args, |word| {
                takes_value(&command, word) || takes_value(subcommand, word)
            })
            .into_iter()
            .filter_map(|word| match word {
                Word::Positional(name) => Some(name),
                _ => None,
            })
            .nth(1);
            verb.and_then(|name| subcommand.find_subcommand(name))
                .is_some_and(|verb| verb.get_name() == "up")
        }
        _ => false,
    }
}

/// Whether `word` is one of `command`'s own options and takes a value —
/// `false` for one it doesn't recognise, as `command_line_words` requires.
fn takes_value(command: &clap::Command, word: Word<'_>) -> bool {
    command
        .get_arguments()
        .find(|arg| match word {
            Word::Long(name) => arg.get_long() == Some(name),
            Word::Short(short) => arg.get_short() == Some(short),
            Word::Positional(_) => false,
        })
        .is_some_and(|arg| arg.get_action().takes_values())
}

/// `clap`'s parse of `arguments`, the program name first, less one tip:
/// on a run, an unknown option's "to pass '-x' as a value, use '-- -x'",
/// since what follows `run`'s `--` reaches the task instead (ratect#673).
/// Only the tip naming `-- <the option>` goes, not the list `clap` keeps it
/// in: a line `is_a_run` counts can have `'run --x' exists` there instead
/// (`ratect --max-parallelism run`). Off a run the tip stays, since
/// `caches clean -- -Z` does give `-Z` to the argument it names.
fn parse_cli_from<I, T>(arguments: I) -> std::result::Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    let arguments: Vec<std::ffi::OsString> = arguments.into_iter().map(Into::into).collect();
    Cli::try_parse_from(&arguments).map_err(|mut error| {
        let words: Vec<String> = arguments
            .iter()
            .skip(1)
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        if error.kind() != ErrorKind::UnknownArgument || !is_a_run(&words) {
            return error;
        }
        let (Some(ContextValue::String(option)), Some(ContextValue::StyledStrs(tips))) = (
            error.get(ContextKind::InvalidArg),
            error.get(ContextKind::Suggested),
        ) else {
            return error;
        };
        let after_double_dash = format!("'-- {option}'");
        let kept: Vec<_> = tips
            .iter()
            .filter(|tip| !tip.to_string().contains(&after_double_dash))
            .cloned()
            .collect();
        error.remove(ContextKind::Suggested);
        if !kept.is_empty() {
            error.insert(ContextKind::Suggested, ContextValue::StyledStrs(kept));
        }
        error
    })
}

/// Parses the command line, exiting as decisions/0016 says when `clap`
/// rejects it rather than with `clap`'s own `2` on either path: `125` on a
/// run, `2` otherwise. A `--help` or `--version` `clap` reached still prints
/// and exits `0`.
fn parse_cli() -> Cli {
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().collect();
    parse_cli_from(&arguments).unwrap_or_else(|error| {
        if !error.use_stderr() {
            error.exit();
        }
        let _ = error.print();
        let args: Vec<String> = arguments
            .iter()
            .skip(1)
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        std::process::exit(ratect_core::exit_code::for_invocation_error(is_a_run(&args)).into());
    })
}

fn main() {
    ratect_core::panic_hook::install(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
    // Not `#[tokio::main]`: a panic unwinding out of that would drop the
    // runtime and wait forever on a blocked stdin read (ratect#670).
    ratect_core::panic_hook::run_main(async_main());
}

async fn async_main() {
    // Dynamic shell completion (prototype, `unstable-dynamic`). At `<TAB>` the
    // shell — driven by the script `ratect completions <shell>` installs — sets
    // `COMPLETE=<shell>` and re-invokes `ratect`; this handles that request and
    // exits *before* any normal work, so completion never parses a real
    // command, reaches a daemon, or does anything with a side effect. On a
    // normal invocation it's a cheap no-op and returns.
    clap_complete::CompleteEnv::with_factory(Cli::command).complete();

    let mut cli = parse_cli();
    // Folded in once, here, rather than at each of `global.no_color`'s own
    // call sites below — see `resolve_no_color`'s own doc comment for what
    // NO_COLOR does and why it's not narrowed to "color only".
    cli.global.no_color = resolve_no_color(cli.global.no_color, |name| std::env::var(name).ok());
    // `CLICOLOR_FORCE`, on top of that — see `resolve_color_mode`'s own doc
    // comment for why this takes the already-resolved `no_color` rather
    // than re-deriving it, and why it's a separate value from `no_color`
    // rather than folded into it: `--output`'s own auto-selection below
    // must never see anything but `Off`/not, so it still gets
    // `global.no_color`, never this.
    let color_mode = resolve_color_mode(cli.global.no_color, |name| std::env::var(name).ok());
    // Resolved before `run`, because the subscriber and the fatal-error
    // line below both need stderr's colour decision and both sit outside it.
    let stderr = Console::stderr(color_mode);
    let stdout = Console::stdout(color_mode);
    init_tracing(stderr.color_enabled());

    let is_run = matches!(
        cli.command,
        Command::Run(_)
            | Command::Services {
                command: ServicesCommand::Up(_)
            }
    );
    let exit_code = match run(cli, color_mode, &stdout, &stderr).await {
        Ok(()) => ratect_core::exit_code::SUCCESS,
        Err(error) => {
            // Straight to stderr, never through `tracing::error!`, which
            // `RUST_LOG=off` (or any filter excluding this target) would
            // suppress entirely — leaving a non-zero exit with no visible
            // reason anywhere, in every output style including quiet. Same
            // reasoning, and the same `{:?}` full-context-chain formatting,
            // as `ratect-compat`'s own top-level handler. Except for a run's
            // failure that has already reached the user by another route —
            // the task's own non-zero exit, a signal or a closed stdout, a
            // failure to run the task or clean up after it, which the engine
            // reported as it happened — for which a second line
            // would be the same event reported twice (decisions/0017; the
            // list is `already_reported`'s).
            if !ratect_core::exit_code::already_reported(&error) {
                stderr.error(format!("{error:?}"));
            }
            ratect_core::exit_code::for_failure(&error, is_run)
        }
    };

    // `std::process::exit`, not returning `ExitCode`: dropping the runtime
    // normally would wait for any blocking task still running. See
    // `ratect-compat`'s own `async_main`
    // for the full explanation — everything needing to run on a clean exit
    // already has by the time `run` returns.
    std::process::exit(exit_code.into());
}

/// This binary's progress console is stderr (decisions/0017): its stdout is
/// the task container's output and nothing else, in every style, so a
/// pipe gets the result and a terminal still gets `fancy`. `ratect-compat`'s
/// is stdout, Batect's placement; that one line is the whole difference.
const PROGRESS: ProgressStream = ProgressStream::Stderr;

/// `color_mode` is `main`'s already-resolved `--no-color`/`NO_COLOR`/
/// `CLICOLOR_FORCE` verdict; `global.no_color` is already folded too.
/// `stdout` and `stderr` are `main`'s own consoles, so the colour decision is
/// made once and every line this binary prints itself goes through one writer
/// per stream — never `println!`, which panics where [`Console`] carries on.
async fn run(cli: Cli, color_mode: ColorMode, stdout: &Console, stderr: &Console) -> Result<()> {
    let Cli { global, command } = cli;

    // Gathered once and shared between the output-format decisions and
    // (inside `create_event_sink`) the logger itself, rather than each
    // querying stdout/TERM/console dimensions separately.
    let terminal = TerminalFacts::gather();
    let requested_style = global.output.map(OutputStyle::from);
    let style = select_output_style(requested_style, global.no_color, &terminal, PROGRESS);
    // What a load prints before `create_event_sink` has made the sink.
    let load_output = LoadOutput::new(style, color_mode, PROGRESS);

    // Arms follow the `Command` enum's own order (see there).
    match command {
        Command::Run(args) => {
            // Before the config is read, as in `ratect-compat` (ratect#436,
            // ratect#437, ratect#439).
            ratect_core::engine::check_tag_and_override(&args.tag_image, &args.override_image)?;
            DockerConnectionOptions::from(args.docker.clone()).check_options()?;
            let (project, config_var_overrides) =
                load_with_overrides(&global, &args.config_vars, &load_output).await?;
            run_task(
                project,
                config_var_overrides,
                args,
                color_mode,
                requested_style,
                terminal,
            )
            .await
        }
        Command::Tasks {
            command: TasksCommand::List(args),
        } => {
            args.warn_about_deprecated_options(stderr);
            let project = load(&global, &load_output).await?;
            let listing = match style {
                OutputStyle::Quiet => format_task_list_quiet(&project.config.tasks),
                _ => format_task_list(&project.config.project_name, &project.config.tasks),
            };
            stdout.print(listing);
            Ok(())
        }
        Command::Services { command } => match command {
            ServicesCommand::Up(args) => {
                services_up(args, &global, color_mode, terminal, &load_output).await
            }
            ServicesCommand::Down(args) => {
                services_down(args, &global, style, &load_output, stdout, stderr).await
            }
            ServicesCommand::List(args) => {
                services_list(args, &global, style, stdout, stderr).await
            }
        },
        // Deliberately no `load` call: see `CachesArgs`.
        Command::Caches { command } => manage_caches(command, &global, style, stdout, stderr).await,
        Command::Includes { command } => manage_includes(command, style, stdout, stderr).await,
        Command::Resources { command } => {
            manage_resources(command, &global, style, stdout, stderr).await
        }
        Command::Config { command } => match command {
            ConfigCommand::Validate(args) => {
                validate_config(args, &global, style, &load_output, stdout).await
            }
            ConfigCommand::Convert(args) => {
                convert_config(args, &global, style, &load_output, stdout, stderr).await
            }
        },
        Command::Doctor(args) => diagnose(args, &global, style, &load_output, stdout).await,
        Command::Completions(args) => generate_completions(args, stdout),
    }
}

/// `ratect completions <shell>` — writes a completion registration script for
/// `shell` to stdout, for the user to source into their shell (see
/// docs/ratect-cli.md for the per-shell install line).
///
/// This emits the **dynamic** registration script: at `<TAB>` the shell calls
/// back into `ratect` (handled by the `CompleteEnv` hook in `main`), which is
/// what lets it complete task names from the config, not just the static
/// command/flag surface. Generating the script itself reads nothing and reaches
/// nothing — it's a fixed bit of shell glue; the config is only read later, on
/// an actual completion request, and always side-effect-free.
fn generate_completions(args: CompletionsArgs, stdout: &Console) -> Result<()> {
    let shell = args.shell.to_string();
    let shells = clap_complete::env::Shells::builtins();
    let completer = shells
        .completer(&shell)
        .ok_or_else(|| anyhow::anyhow!("no completion support for shell '{shell}'"))?;
    // Rendered first and written through `stdout`, so a reader that has
    // gone is ignored like any other line of output, not an error.
    let mut script = Vec::new();
    completer
        .write_registration("COMPLETE", "ratect", "ratect", "ratect", &mut script)
        .context("writing the completion registration script")?;
    // A generated script, which carries the shell's own escapes.
    stdout.print(Text::raw(String::from_utf8_lossy(&script)));
    Ok(())
}

/// Completes a `run <task>` argument with the project's task names — the
/// dynamic completion invoked by the shell at `<TAB>` time via the engine wired
/// up in `main`. Reads the config through the side-effect-free
/// [`ratect_core::config::task_names_for_completion`] (which follows local and
/// already-cached includes but never clones, pulls, or reaches Docker), so a
/// `<TAB>` is instant and safe.
fn complete_task_names(current: &std::ffi::OsStr) -> Vec<clap_complete::CompletionCandidate> {
    let config_file = completion_config_file();
    let prefix = current.to_string_lossy();
    ratect_core::config::task_names_for_completion(&config_file)
        .into_iter()
        .filter(|name| name.starts_with(prefix.as_ref()))
        .map(clap_complete::CompletionCandidate::new)
        .collect()
}

/// The config file an in-progress completion should read: the value of an
/// explicit `-f`/`--config-file` on the line being completed, else the default
/// (`ratect.toml`, or `batect.yml` if that's what's present).
///
/// During a completion request the shell re-invokes us as `… ratect -- <the
/// words being completed>`, so those words are our own process args after `--`
/// — the only place a completer can see them, since clap hands its callback
/// just the word under the cursor, not the rest of the command line.
fn completion_config_file() -> PathBuf {
    let mut words = std::env::args_os()
        .skip_while(|arg| arg.to_string_lossy() != "--")
        .skip(1);
    while let Some(arg) = words.next() {
        let text = arg.to_string_lossy();
        if let Some(value) = text.strip_prefix("--config-file=") {
            return PathBuf::from(value);
        }
        if text == "-f" || text == "--config-file" {
            if let Some(value) = words.next() {
                return PathBuf::from(value);
            }
        }
    }
    let native = PathBuf::from(DEFAULT_CONFIG_FILE);
    if native.exists() {
        native
    } else {
        PathBuf::from(BATECT_CONFIG_FILE)
    }
}

/// Loads the configuration. Evaluates nothing (see
/// `LoadedProject::evaluate`), so it needs no config-variable values.
async fn load(
    global: &GlobalArgs,
    output: &LoadOutput,
) -> Result<ratect_core::config::LoadedProject> {
    Ok(load_around(global, output, || Ok(())).await?.0)
}

/// The one way this binary loads a project: the written-for check's two
/// halves either side of the load, so neither can be skipped. Before it, so
/// a project written for a newer Ratect is refused for that rather than for
/// whichever new field the parser trips on first; after it, for a YAML root,
/// which is judged by the TOML files it turned out to include. `between`
/// runs once the first half has passed, before the load. A refusal from
/// either half, or from a bundle's check during the load, is [`assessed`].
async fn load_around<T>(
    global: &GlobalArgs,
    output: &LoadOutput,
    between: impl FnOnce() -> Result<T>,
) -> Result<(ratect_core::config::LoadedProject, T)> {
    let config_file = &global.config_file;
    if let Err(error) = ratect_core::written_for::check(config_file, running_version()) {
        return Err(assessed(error, config_file, None, output).await);
    }
    let between = between()?;
    let project = match load_project_native(config_file, running_version(), output).await {
        Ok(project) => project,
        Err(error) => return Err(assessed(error, config_file, None, output).await),
    };
    if let Err(error) = ratect_core::written_for::check_yaml_root(
        config_file,
        project.toml_files(),
        running_version(),
    ) {
        return Err(assessed(error, config_file, Some(&project), output).await);
    }
    Ok((project, between))
}

/// A written-for refusal with an outcome for each of its rows, from the
/// trial load (decisions/0022); any other error as it was. `loaded` is the
/// project when the load already succeeded — a YAML root's refusal comes
/// after it — and otherwise the trial load runs here: the project loaded
/// once more with the written-for checks set aside, which runs nothing but
/// fetches what a normal load would.
async fn assessed(
    error: anyhow::Error,
    config_file: &Path,
    loaded: Option<&ratect_core::config::LoadedProject>,
    output: &LoadOutput,
) -> anyhow::Error {
    let Some(refusal) = error.downcast_ref::<ratect_core::written_for::Refusal>() else {
        return error;
    };
    match loaded {
        Some(project) => refusal.assess(Ok(project)),
        None => refusal.assess(
            ratect_core::config::load_project_native_for_trial(config_file, output)
                .await
                .as_ref(),
        ),
    }
    .into()
}

/// The config-variable values evaluation uses — `--config-vars-file` merged
/// with any `--config-var`s, which override it.
fn config_var_overrides(
    global: &GlobalArgs,
    config_vars: &ConfigVarArgs,
) -> Result<HashMap<String, String>> {
    // The config-vars file is either the one `--config-vars-file` names, or —
    // when it doesn't — an auto-discovered `ratect.local.toml` beside the
    // config file, loaded only if it exists (an absent one just means no file
    // overrides, not an error). This binary's native equivalent of
    // `ratect-compat`'s `batect.local.yml` default; see decisions/0003.
    // One named explicitly must be a file, as in `ratect-compat` (ratect#437);
    // the default is only read when it is one.
    if let Some(path) = &config_vars.config_vars_file {
        ratect_core::config::check_config_vars_file(path)?;
    }
    let vars_file = config_vars.config_vars_file.clone().or_else(|| {
        let default =
            ratect_core::config::base_path_for(&global.config_file).join(LOCAL_CONFIG_VARS_FILE);
        default.exists().then_some(default)
    });
    let mut overrides: HashMap<String, String> = match &vars_file {
        Some(path) => Config::load_config_vars_file_native(path)?,
        None => HashMap::new(),
    };
    overrides.extend(config_vars.config_var.iter().cloned());
    Ok(overrides)
}

/// Loads as [`load`] does, along with the config-variable overrides its
/// values are evaluated with — what `run` reads, whose engine evaluates
/// each task's values when it reaches the task.
async fn load_with_overrides(
    global: &GlobalArgs,
    config_vars: &ConfigVarArgs,
    output: &LoadOutput,
) -> Result<(ratect_core::config::LoadedProject, HashMap<String, String>)> {
    // The config-vars file between the written-for check and the load, so
    // a malformed one is reported before anything the config holds.
    load_around(global, output, || config_var_overrides(global, config_vars)).await
}

/// Loads as [`load_with_overrides`] does, then evaluates every container and
/// task as far as each can be — what `doctor` and `config validate` read,
/// reporting each value this machine can't evaluate as a warning
/// (decisions/0014).
async fn load_and_evaluate(
    global: &GlobalArgs,
    config_vars: &ConfigVarArgs,
    output: &LoadOutput,
) -> Result<(
    ratect_core::config::LoadedProject,
    ratect_core::config::WholeProjectEvaluation,
)> {
    let (project, overrides) = load_with_overrides(global, config_vars, output).await?;
    let evaluation = project.evaluate_whole_project(&overrides, |name| std::env::var(name).ok())?;
    Ok((project, evaluation))
}

/// This binary's own version, as the written-for check and `config convert`
/// compare and declare it — see `ratect_core::written_for`.
fn running_version() -> ratect_core::written_for::Version {
    env!("CARGO_PKG_VERSION")
        .parse()
        .expect("the crate's own version is a version")
}

/// The auto-discovered local config-variable overrides file — gitignored,
/// per-developer, config-variable values only. Native-named (`ratect-compat`
/// uses `batect.local.yml`); see decisions/0003.
const LOCAL_CONFIG_VARS_FILE: &str = "ratect.local.toml";

/// This binary's native config file, and `-f`'s default.
const DEFAULT_CONFIG_FILE: &str = "ratect.toml";

/// The Batect-format file `config convert` reads by default (its *source*),
/// since `-f`'s default is the `ratect.toml` it *writes*.
const BATECT_CONFIG_FILE: &str = "batect.yml";

async fn run_task(
    project: ratect_core::config::LoadedProject,
    config_var_overrides: HashMap<String, String>,
    args: RunArgs,
    color_mode: ColorMode,
    requested_style: Option<OutputStyle>,
    terminal: TerminalFacts,
) -> Result<()> {
    // One logger, shared by the Docker client (pull/build progress) and the
    // engine (lifecycle milestones), so it sees the whole event stream in
    // order.
    let event_sink = create_event_sink(requested_style, color_mode, &terminal, PROGRESS)?;

    // Built before the connection options are consumed below.
    let settings = args.engine_settings(
        project.project_directory.clone(),
        project.dialect,
        config_var_overrides,
    );
    // Constructed here rather than inside `ratect-core` — a library
    // shouldn't take over a process's signal handling on its own initiative
    // — and armed immediately, since (unlike `engine_settings`, kept
    // synchronous so the flag-mapping tests can call it directly) this
    // whole function already is async. From this point Ctrl+C, `SIGTERM` or
    // `SIGHUP` ends the run instead of killing the process where it stands:
    // while connecting, at once, since nothing exists yet to clean up; once
    // the engine runs, after cleaning up what it started.
    let interrupt = ratect_core::interrupt::Interrupt::new();
    interrupt.listen();
    let docker = match interrupt
        .unless_signalled(DockerClient::new(&args.docker.into(), |message| {
            event_sink.post(TaskEvent::Warning {
                message: message.to_text(),
            })
        }))
        .await
    {
        Ok(connected) => connected?,
        Err(interrupted) => {
            event_sink.post(TaskEvent::Notice {
                message: interrupted.signal.not_starting(&args.task).to_text(),
            });
            return Err(interrupted.into());
        }
    }
    .with_event_sink(Arc::clone(&event_sink))
    .with_enable_buildkit(args.enable_buildkit);

    let engine = TaskEngine::new(project, docker, event_sink, interrupt).with_settings(settings)?;
    engine
        .run_task(&args.task, &args.args)
        .await
        .map_err(with_unknown_task_hint)
}

/// Ends an unknown task's error with how to list the tasks, as Batect's
/// does, naming this binary's own commands: `ratect-core` can say the task
/// doesn't exist, but not how this CLI lists them.
fn with_unknown_task_hint(error: anyhow::Error) -> anyhow::Error {
    match error.downcast_ref::<ratect_core::engine::UnknownTask>() {
        Some(unknown) => anyhow::anyhow!(
            "{unknown} (Run 'ratect tasks list' for a list of all tasks in this project, or \
             'ratect run --help' for help.)"
        ),
        None => error,
    }
}

impl RunArgs {
    /// Maps `run`'s own flags onto the engine's settings.
    ///
    /// Split out from [`run_task`] so it can be tested without a Docker
    /// daemon. A *missing* field is a compile error — this literal is
    /// exhaustive, with no `..Default::default()` — so what the tests are
    /// actually for is the mistakes the compiler can't see: a field wired
    /// to the wrong flag, a dropped or inverted negation (`publish_ports:
    /// self.disable_ports` type checks perfectly and reverses the flag),
    /// and a flag that's declared but never read here at all. Keep the
    /// literal exhaustive for that reason: adding `..Default::default()`
    /// would trade the compiler's check for a silent default.
    /// `ratect-compat` has the same function for the same reasons.
    fn engine_settings(
        &self,
        project_directory: PathBuf,
        dialect: Dialect,
        config_var_overrides: HashMap<String, String>,
    ) -> TaskEngineSettings {
        let mut image_tags: HashMap<String, HashSet<String>> = HashMap::new();
        for (container, tag) in &self.tag_image {
            image_tags
                .entry(container.clone())
                .or_default()
                .insert(tag.clone());
        }
        TaskEngineSettings {
            existing_network: self.use_network.clone(),
            publish_ports: !self.disable_ports,
            propagate_proxy_environment_variables: !self.no_proxy_vars,
            run_prerequisites: !self.skip_prerequisites,
            image_overrides: self.override_image.iter().cloned().collect(),
            image_tags,
            cleanup_after_success: !(self.no_cleanup || self.no_cleanup_after_success),
            cleanup_after_failure: !(self.no_cleanup || self.no_cleanup_after_failure),
            max_parallelism: self.max_parallelism.map(|max| max as usize),
            cache: Some((self.cache_type.into(), project_directory)),
            // Stamped onto every resource this run creates, so it can be
            // identified later — see `ratect_core::labels`.
            ratect_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            // Each task run's lock, which `ratect resources` reads to tell a
            // leftover from a task run still going (decisions/0025).
            run_locks: ratect_core::run_lock::RunLocks::at_home(),
            dialect,
            config_var_overrides,
        }
    }
}

/// `ratect services up <group>` — the group's service instance brought up
/// or attached to, its containers' output streamed, and taken down by
/// [`TaskEngine::bring_up_service`] (decisions/0026). Always the `all`
/// style: a group is several containers' output at once, which only `all`
/// shows.
async fn services_up(
    args: ServicesUpArgs,
    global: &GlobalArgs,
    color_mode: ColorMode,
    terminal: TerminalFacts,
    load_output: &LoadOutput,
) -> Result<()> {
    if let Some(style) = global.output.filter(|style| *style != OutputStyleArg::All) {
        let name = clap::ValueEnum::to_possible_value(&style)
            .map(|value| value.get_name().to_string())
            .unwrap_or_default();
        return Err(ratect_core::exit_code::InvalidOptionValue::new(format!(
            "--output {name} can't show a service group's output: 'services up' shows every \
             container's, which only --output all does."
        ))
        .into());
    }
    DockerConnectionOptions::from(args.docker.clone()).check_options()?;
    let (project, config_var_overrides) =
        load_with_overrides(global, &args.config_vars, load_output).await?;
    let start_directory = ratect_core::config::project_directory_path(
        ratect_core::config::base_path_for(&global.config_file),
    )?;
    let event_sink = create_event_sink(Some(OutputStyle::All), color_mode, &terminal, PROGRESS)?;
    let settings = TaskEngineSettings {
        cache: Some((args.cache_type.into(), project.project_directory.clone())),
        ratect_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        dialect: project.dialect,
        config_var_overrides,
        ..TaskEngineSettings::default()
    };
    // As for `run`: armed before connecting, so a signal ends the command
    // rather than the process, and only once something exists to take down.
    let interrupt = ratect_core::interrupt::Interrupt::new();
    interrupt.listen();
    let docker = match interrupt
        .unless_signalled(DockerClient::new(&args.docker.into(), |message| {
            event_sink.post(TaskEvent::Warning {
                message: message.to_text(),
            })
        }))
        .await
    {
        Ok(connected) => connected?,
        Err(interrupted) => {
            event_sink.post(TaskEvent::Notice {
                message: format!(
                    "{}; not bringing up service group '{}'.",
                    interrupted.signal.ended_run(),
                    args.group
                )
                .to_text(),
            });
            return Err(interrupted.into());
        }
    }
    .with_event_sink(Arc::clone(&event_sink))
    .with_enable_buildkit(args.enable_buildkit);
    let engine = TaskEngine::new(project, docker, event_sink, interrupt).with_settings(settings)?;
    engine
        .bring_up_service(&args.group, &start_directory.display().to_string())
        .await
}

/// The project a `services down`/`list` acts on: its name alone, read from
/// the root file, as `resources` reads it — a service instance belongs to
/// whatever brought it up, not to what the configuration says now.
fn services_project(global: &GlobalArgs) -> Result<String> {
    ratect_core::config::project_name_of(&global.config_file)
        .context("Can't tell which project's service groups to act on")
}

/// `ratect services down <group>` — the group's instance found by its
/// labels and removed, whatever state it is in. Nothing up is no failure.
async fn services_down(
    args: ServicesDownArgs,
    global: &GlobalArgs,
    style: OutputStyle,
    load_output: &LoadOutput,
    stdout: &Console,
    stderr: &Console,
) -> Result<()> {
    let project = services_project(global)?;
    let quiet = style == OutputStyle::Quiet;
    let docker = DockerClient::new(&args.docker.into(), |message| stderr.warning(&message)).await?;
    let key = ratect_core::service_instances::InstanceKey::default_instance(&project, &args.group);
    let Some(instance) = ratect_core::service_instances::find_one(&docker, &key).await? else {
        if !quiet {
            stdout.println(text!("Service group '{}' is not up.", args.group));
        }
        return Ok(());
    };
    // In the order and with the stop options `up`'s take-down uses, when the
    // configuration still loads and declares the group; all at once with
    // Docker's defaults when it doesn't, since the labels are enough to find
    // what to remove.
    let plan = match load(global, load_output).await {
        Ok(project) => ratect_core::engine::service_stop_plan(&project.config, &args.group),
        Err(error) => {
            tracing::debug!("services down without the configuration's stop order: {error:#}");
            None
        }
    }
    .unwrap_or_default();
    let failures =
        ratect_core::service_instances::take_down_until_gone(&docker, &instance, &plan, |step| {
            if quiet {
                return;
            }
            use ratect_core::service_instances::TakeDownStep;
            match step {
                TakeDownStep::ContainerRemoved(name) => {
                    stdout.println(text!("Removed container {}.", name));
                }
                TakeDownStep::NetworkRemoved(name) => {
                    stdout.println(text!("Removed network {}.", name));
                }
                TakeDownStep::ContainerStopped(_) | TakeDownStep::RemovingNetwork(_) => {}
            }
        })
        .await;
    if !failures.is_empty() {
        let failures: Vec<String> = failures.iter().map(|error| format!("{error:#}")).collect();
        anyhow::bail!(
            "Failed to take down service group '{}': {}",
            args.group,
            failures.join("; ")
        );
    }
    if !quiet {
        stdout.println(text!("Service group '{}' is down.", args.group));
    }
    Ok(())
}

/// `ratect services list` — every service group of this project that is
/// up, as the daemon has it. `-o quiet` prints each group's name alone.
async fn services_list(
    args: ServicesListArgs,
    global: &GlobalArgs,
    style: OutputStyle,
    stdout: &Console,
    stderr: &Console,
) -> Result<()> {
    let project = services_project(global)?;
    let docker = DockerClient::new(&args.docker.into(), |message| stderr.warning(&message)).await?;
    let instances = ratect_core::service_instances::find(&docker, &project, None).await?;
    if style == OutputStyle::Quiet {
        for instance in &instances {
            stdout.println(text!("{}", instance.key.group));
        }
        return Ok(());
    }
    if instances.is_empty() {
        stdout.println("No service group is up.");
        return Ok(());
    }
    for instance in &instances {
        let directories: Vec<&str> = instance.start_directories().into_iter().collect();
        stdout.println(text!(
            "{} (brought up from {}):",
            stdout.bold(&instance.key.group),
            if directories.is_empty() {
                "an unknown directory".to_string()
            } else {
                directories.join(" and ")
            }
        ));
        if instance.containers.is_empty() {
            stdout.println("  - no containers, only its network");
        }
        for container in &instance.containers {
            stdout.println(text!(
                "  - {}: {}",
                ratect_core::service_instances::Instance::container_name(container),
                container.state.as_deref().unwrap_or("unknown")
            ));
        }
    }
    Ok(())
}

/// `ratect caches list` / `ratect caches clean [NAME...]` — this project's
/// own caches, in whichever storage `--cache-type` names.
///
/// Two deliberate differences from `ratect-compat`'s `--clean`/
/// `--clean-cache`, which this replaces:
///
/// - `list` exists at all. Neither Batect nor `ratect-compat` can tell you
///   what's there, which makes removing one *by name* a guessing game
///   against the config file.
/// - `clean` with names and `clean` with none are the same verb, separated
///   by whether anything was named — rather than `--clean` meaning
///   "everything" and `--clean-cache <name>` silently overriding it when
///   both are given, which is the shape Batect's flags forced.
async fn manage_caches(
    command: CachesCommand,
    global: &GlobalArgs,
    style: OutputStyle,
    stdout: &Console,
    stderr: &Console,
) -> Result<()> {
    let (args, names) = match command {
        CachesCommand::List(args) => (args, None),
        CachesCommand::Clean(clean) => (clean.caches, Some(clean.names)),
    };
    let base_path = ratect_core::config::base_path_for(&global.config_file);
    let project_directory = ratect_core::config::project_directory_path(base_path)?;
    let cache_type: ratect_core::cache::CacheType = args.cache_type.into();
    let quiet = style == OutputStyle::Quiet;

    let wanted: Option<ratect_core::config::CacheScope> = args.scope.map(Into::into);
    let connection: DockerConnectionOptions = args.docker.into();
    // Checked even for the directory store, which never connects: a Docker
    // directory or TLS file given to a verb that takes one must be one
    // (ratect#437), and `--docker-context` can't be given beside a flag that
    // picks a connection itself (ratect#439).
    connection.check_options()?;
    // One connection for the whole command: both the listing below and the
    // removal after it need the same daemon, and each `DockerClient::new`
    // opens its own.
    let docker = match cache_type {
        ratect_core::cache::CacheType::Volume => {
            Some(DockerClient::new(&connection, |message| stderr.warning(&message)).await?)
        }
        ratect_core::cache::CacheType::Directory => None,
    };
    let store = ratect_core::cache::CacheStore::new(
        cache_type,
        docker.as_ref(),
        project_directory,
        // Read only by the directory store, for shared caches.
        match (cache_type, wanted) {
            (
                ratect_core::cache::CacheType::Directory,
                None | Some(ratect_core::config::CacheScope::Shared),
            ) => ratect_core::cache::shared_cache_root()?,
            _ => None,
        },
    )?;
    let found = store.list(wanted).await?;

    let Some(names) = names else {
        if quiet {
            // Bare names, one per line — the documented contract, and by
            // construction exactly what a `clean` with these same flags
            // would act on, so it is always safe to pipe back.
            for name in found.actionable() {
                stdout.println(text!("{}", name));
            }
        } else if found.is_empty() {
            // Named after what was searched, not after the project: with
            // `--scope shared` this project's caches were never looked at.
            match args.scope {
                Some(CacheScopeArg::Shared) => stdout.println("There are no shared caches."),
                Some(CacheScopeArg::Project) => stdout.println("This project has no caches."),
                None => stdout.println("This project has no caches, and there are no shared ones."),
            }
        } else {
            if !found.owned.is_empty() {
                stdout.println("Caches for this project:");
                for name in &found.owned {
                    stdout.println(text!("- {}", name));
                }
            }
            // Never under "this project's": these are machine-wide, and most
            // will belong to other projects.
            if !found.shared.is_empty() {
                if !found.owned.is_empty() {
                    stdout.println("");
                }
                stdout.println("Shared caches on this machine:");
                for name in &found.shared {
                    stdout.println(text!("- {}", name));
                }
            }
        }
        return Ok(());
    };

    let only: HashSet<String> = names.into_iter().collect();
    remove_caches(&store, &found, &only, quiet, stdout, stderr).await
}

/// `ratect caches clean` once it has listed what `found` holds: removes the
/// caches `only` names, or every one of this project's if it's empty.
///
/// Each cache is reported as it's removed, not once all are, so a removal
/// that fails leaves every cache removed before it reported alongside the
/// error — project caches included, which are removed before shared ones
/// (ratect#700).
async fn remove_caches<D: ratect_core::cache::VolumeStore + Send + Sync>(
    store: &ratect_core::cache::CacheStore<'_, D>,
    found: &ratect_core::cache::CacheSelection,
    only: &HashSet<String>,
    quiet: bool,
    stdout: &Console,
    stderr: &Console,
) -> Result<()> {
    let removed = match store
        .remove(found, only, |event| match event {
            ratect_core::cache::CleanEvent::Removing(_) => {}
            // Reported by *cache* name whichever storage was used — a
            // volume's own Docker name carries a prefix, which is an
            // implementation detail of where it's kept, not what the user
            // called it.
            ratect_core::cache::CleanEvent::Removed(cache) if !quiet => {
                stdout.println(text!("Removed cache '{}'.", cache.name))
            }
            ratect_core::cache::CleanEvent::Removed(_) => {}
            ratect_core::cache::CleanEvent::Warning(message) => stderr.warning(&message),
        })
        .await?
    {
        // `--scope shared` with nothing named would silently do nothing,
        // since shared caches are only ever removed by name. Say so instead.
        Err(ratect_core::cache::CacheRefusal::SharedSweepNotNamed) => {
            anyhow::bail!(
                "Name the shared caches to remove. A shared cache holds storage other \
                 projects are still using, so it is never swept without being named — \
                 'ratect caches list --scope shared' shows what is there."
            );
        }
        // The refusal names the flag, so a shared cache stays removable by
        // name; it just cannot happen by accident.
        Err(ratect_core::cache::CacheRefusal::SharedNotNamed(name)) => {
            anyhow::bail!(
                "'{name}' is a shared cache, used by every project on this machine. \
                 Re-run with '--scope shared' to remove it."
            );
        }
        Ok(removed) => removed,
    };

    if !quiet {
        stdout.println(text!("Removed {} cache(s).", removed.len()));
    }

    // A name that matched nothing is worth saying out loud: the likeliest
    // cause is a typo, and silence there reads exactly like success.
    let removed_names: HashSet<&str> = removed.iter().map(|cache| cache.name.as_str()).collect();
    for name in only
        .iter()
        .filter(|name| !removed_names.contains(name.as_str()))
    {
        // Named after what was actually searched: under `--scope shared`
        // "for this project" points at the wrong storage entirely.
        match found.scope {
            Some(ratect_core::config::CacheScope::Shared) => {
                stderr.warning(format!("No shared cache named '{name}' exists."))
            }
            Some(ratect_core::config::CacheScope::Project) => {
                stderr.warning(format!("No cache named '{name}' exists for this project."))
            }
            None => stderr.warning(format!(
                "No cache named '{name}' exists for this project, or as a shared cache."
            )),
        }
    }

    Ok(())
}

/// `ratect resources list` / `ratect resources clean` — the containers and
/// networks previous task runs left behind, found by the labels Ratect stamps
/// on everything it creates (see [`ratect_core::labels`]).
///
/// Leftovers happen after a crash, a `kill -9`, a run that used
/// `--no-cleanup`, or a cleanup that itself failed. Before the labels
/// existed, answering "what should I remove?" meant reading `docker ps -a`
/// and guessing, because nothing Ratect created was identifiable
/// afterwards.
///
/// Labels can't tell a leftover from a task run still going; the task run
/// lock can ([`ratect_core::run_lock`], decisions/0025). So both verbs select
/// the task runs it proves have ended, `--all` adds those it can't tell
/// about, and nothing selects one still going. A notice on stderr counts what
/// was left out for its state.
///
/// There's deliberately no `--dry-run`: `list` and `clean` take the same
/// [`ResourcesArgs`] and select through this same function, so `list` with
/// the same options *is* the dry run. A flag would be a second spelling of
/// an existing command, and a second thing to keep in step with it.
async fn manage_resources(
    command: ResourcesCommand,
    global: &GlobalArgs,
    style: OutputStyle,
    stdout: &Console,
    stderr: &Console,
) -> Result<()> {
    let (args, removing) = match command {
        ResourcesCommand::List(args) => (args, false),
        ResourcesCommand::Clean(args) => (args, true),
    };
    let quiet = style == OutputStyle::Quiet;

    // Scoped to this project unless asked otherwise — by its name alone,
    // read from the root file without loading the rest (ratect#563), so
    // neither the written-for check nor an expression this machine can't
    // evaluate stands in the way. `--all-projects` covers the case where
    // even that can't be read.
    //
    // `--all-projects` still filters on *having* the project label, never
    // on nothing: an unfiltered listing is every container on the machine,
    // which for `clean` would mean stopping and removing other tools' work.
    // "Every project" means every project Ratect created.
    let project = if args.all_projects {
        None
    } else {
        Some(
            ratect_core::config::project_name_of(&global.config_file).context(
                "Can't tell which project's leftovers to act on; pass --all-projects for \
                 every project's",
            )?,
        )
    };
    let docker = DockerClient::new(&args.docker.into(), |message| stderr.warning(&message)).await?;

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or_default();
    let locks = RunLocks::at_home();
    let selection = ratect_core::resources::find(
        &docker,
        project.as_deref(),
        &locks,
        args.older_than,
        args.all,
        now,
    )
    .await?;

    if let Some(notice) = left_out_notice(&selection) {
        stderr.notice(notice);
    }
    if selection.selected.is_empty() {
        if !quiet {
            stdout.println(nothing_selected(
                args.older_than.is_some(),
                selection.unknown,
            ));
        }
        return Ok(());
    }

    if removing {
        remove_leftovers(&docker, &selection.selected, &locks, quiet, stdout).await?;
    } else {
        report_leftovers(&selection.selected, quiet, stdout);
    }
    Ok(())
}

/// What an empty selection says on stdout. With unknown task runs left out,
/// there may be leftovers, so it says only that none has ended; the notice
/// has already counted the rest. A task run still going is no leftover.
fn nothing_selected(older_than: bool, unknown: usize) -> &'static str {
    match (older_than, unknown > 0) {
        (false, false) => "Nothing left over.",
        (true, false) => "Nothing left over that old.",
        (false, true) => "Nothing left over that has ended.",
        (true, true) => "Nothing that old left over that has ended.",
    }
}

/// What a selection left out for its state, if anything: the alive and the
/// unknown counted apart, and `--all` named for the unknown, the only ones it
/// would include (decisions/0025's Decision 5).
fn left_out_notice(selection: &ratect_core::resources::Selection) -> Option<String> {
    let runs = |count: usize| format!("{count} task run{}", if count == 1 { "" } else { "s" });
    let still_going =
        (selection.alive > 0).then(|| format!("{} still going", runs(selection.alive)));
    let unknown = (selection.unknown > 0).then(|| {
        format!(
            "{} Ratect can't tell {} ended (pass --all to include {})",
            runs(selection.unknown),
            if selection.unknown == 1 {
                "has"
            } else {
                "have"
            },
            if selection.unknown == 1 { "it" } else { "them" }
        )
    });
    match (still_going, unknown) {
        (None, None) => None,
        (Some(one), None) | (None, Some(one)) => Some(format!("Left out {one}.")),
        (Some(still_going), Some(unknown)) => {
            Some(format!("Left out {still_going}, and {unknown}."))
        }
    }
}

/// Rounded to one unit — "3 days" is what makes a leftover recognizable as
/// old, and no decision here is improved by knowing it was 3 days and 4
/// hours.
fn format_age(seconds: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    let (count, unit) = match seconds {
        s if s >= DAY => (s / DAY, "day"),
        s if s >= HOUR => (s / HOUR, "hour"),
        s if s >= MINUTE => (s / MINUTE, "minute"),
        s => (s.max(0), "second"),
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

/// Grouped by task run, because that's the unit a leftover belongs to and
/// is selected by: one interrupted task leaves a network and every container
/// it started, and they're only meaningful together. A task run selected by
/// `--all` says it is one Ratect can't tell has ended.
fn report_leftovers(runs: &[TaskRun], quiet: bool, stdout: &Console) {
    if quiet {
        // Machine-readable, same contract as `tasks list`/`caches list`:
        // one id per line and nothing else, ready to pipe into `docker rm`.
        for run in runs {
            for leftover in &run.resources {
                stdout.println(text!("{}", leftover.resource.id));
            }
        }
        return;
    }

    let resources: usize = runs.iter().map(|run| run.resources.len()).sum();
    stdout.println(text!(
        "{} left over from {} previous run{}:",
        resources,
        runs.len(),
        if runs.len() == 1 { "" } else { "s" }
    ));
    for run in runs {
        let unknown = match run.state {
            RunState::Unknown => ", can't tell it has ended",
            RunState::Dead | RunState::Alive => "",
        };
        stdout.println(text!(
            "\n  {} ({} ago, run {}{}):",
            run.task,
            format_age(run.age_seconds),
            run.run,
            unknown
        ));
        for leftover in &run.resources {
            stdout.println(text!("    - {}", leftover.describe()));
        }
    }
    stdout.println("\nRemove them with: ratect resources clean");
}

/// Reports each removal as it happens rather than after the sweep, so a slow
/// daemon doesn't leave `resources clean` looking hung. The ordering rule,
/// the don't-abandon-the-rest behaviour and which lock files go belong to
/// [`ratect_core::resources::remove`]; what's here is only how the outcomes
/// read. A refused removal doesn't stop the sweep, but it does fail the verb
/// once the sweep is done — one `Error:` from `main` listing every refusal,
/// and exit `1`, so CI sees a clean that didn't clean (decisions/0017:
/// `Error:` is Ratect failing at what was asked).
async fn remove_leftovers<D, L>(
    docker: &D,
    runs: &[TaskRun],
    locks: &L,
    quiet: bool,
    stdout: &Console,
) -> Result<()>
where
    D: ratect_core::resources::ResourceInventory + Send + Sync,
    L: ratect_core::resources::RunStates + ?Sized,
{
    let mut failures = Vec::new();
    let removed =
        ratect_core::resources::remove(docker, runs, locks, |leftover, result| match result {
            Ok(()) => {
                if !quiet {
                    stdout.println(text!("Removed {}.", leftover.describe()));
                }
            }
            Err(error) => failures.push(format!("{} ({error:#})", leftover.describe())),
        })
        .await;

    if !quiet {
        let total: usize = runs.iter().map(|run| run.resources.len()).sum();
        stdout.println(text!("Removed {} of {}.", removed, total));
    }
    anyhow::ensure!(
        failures.is_empty(),
        "Failed to remove {}",
        failures.join("; ")
    );
    Ok(())
}

/// `ratect doctor` — what's wrong with this project, or this machine,
/// without running a task to find out.
///
/// Exits non-zero if anything is a [`Finding::Problem`], so it's usable as
/// a CI step; warnings never affect the exit code, since a warning is a
/// judgement about likely trouble rather than a fact about breakage.
///
/// Deliberately does the environment checks even when the configuration
/// itself won't load: "your config is broken *and* your Docker daemon
/// isn't running" is more useful than being told one and having to fix it
/// to discover the other.
async fn diagnose(
    args: DoctorArgs,
    global: &GlobalArgs,
    style: OutputStyle,
    load_output: &LoadOutput,
    stdout: &Console,
) -> Result<()> {
    let mut findings = Vec::new();

    // Docker first: nothing else about a task can work without it, so it's
    // the most likely single answer to "why did that fail?". The variables
    // a run reads as true or false come before the connection, which may
    // stop on one of them — said once, below, not twice.
    findings.extend(docker_environment_findings(
        std::env::var("DOCKER_TLS_VERIFY").ok().as_deref(),
        std::env::var("DOCKER_BUILDKIT").ok().as_deref(),
    ));
    // A warning connecting raises is one of doctor's own findings.
    let warnings = std::sync::Mutex::new(Vec::new());
    let docker = DockerClient::new(&args.docker.into(), |message| {
        warnings.lock().unwrap().push(Finding::Warning(message))
    })
    .await;
    findings.extend(warnings.into_inner().unwrap());
    let mut daemon_class = None;
    let docker = match docker {
        Ok(docker) => match docker.server_version().await {
            Ok(version) => {
                findings.push(Finding::Fine(format!(
                    "Docker daemon reachable ({version})"
                )));
                // A warning: the daemon answered, and a task can still run.
                findings.push(match docker.daemon_class().await {
                    Ok(class) => {
                        daemon_class = Some(class);
                        Finding::Fine(format!("Docker daemon class: {class}"))
                    }
                    Err(error) => {
                        Finding::Warning(format!("Docker daemon class unknown: {error:#}"))
                    }
                });
                Some(docker)
            }
            Err(error) => {
                findings.push(Finding::Problem(format!(
                    "Docker daemon not reachable: {error:#}"
                )));
                None
            }
        },
        Err(error) => {
            let already_found = Finding::Problem(format!("{error:#}"));
            if !findings.contains(&already_found) {
                findings.push(Finding::Problem(format!(
                    "Docker connection options are unusable: {error:#}"
                )));
            }
            None
        }
    };

    // Independent of whether the config loads — a project mid-migration may
    // have a broken batect.yml and a leftover wrapper at once, and the
    // wrapper lives beside the config file regardless.
    findings.extend(wrapper_script_findings(ratect_core::config::base_path_for(
        &global.config_file,
    )));

    match load_and_evaluate(global, &args.config_vars, load_output).await {
        Ok((project, evaluation)) => {
            findings.push(Finding::Fine(format!(
                "{} loads ({} container(s), {} task(s))",
                global.config_file.display(),
                project.config.declared_containers().count(),
                project.config.tasks.len()
            )));
            findings.extend(config_findings(&project.config, &evaluation));
            findings.extend(remapped_daemon_findings(&evaluation, daemon_class));
            let transport = docker.as_ref().map(DockerClient::transport);
            let host_user = ratect_core::user::current_owner();
            findings.extend(root_written_mount_findings(
                &evaluation,
                daemon_class,
                transport,
                host_user,
            ));
            findings.extend(mount_owner_findings(
                &evaluation,
                daemon_class,
                transport,
                host_user,
            ));

            // Now's the current time; leftover age isn't part of this
            // check, only whether any exist.
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_secs() as i64)
                .unwrap_or_default();
            findings.extend(
                leftover_finding(
                    docker.as_ref(),
                    &project.config.project_name,
                    &RunLocks::at_home(),
                    now,
                )
                .await,
            );
        }
        Err(error) => findings.extend(load_failure_findings(&global.config_file, &error)),
    }

    report_findings(&global.config_file, &findings, style, stdout)
}

/// Renders a set of [`Finding`]s and turns them into an exit status — shared
/// by `doctor` and `config validate`, so the two agree on formatting and on
/// "a problem fails, a warning doesn't". Quiet prints only what needs acting
/// on; otherwise a `Checking <file>...` header, every finding, and a summary.
fn report_findings(
    config_file: &Path,
    findings: &[Finding],
    style: OutputStyle,
    stdout: &Console,
) -> Result<()> {
    let problems = findings
        .iter()
        .filter(|finding| matches!(finding, Finding::Problem(_)))
        .count();
    let warnings = findings
        .iter()
        .filter(|finding| matches!(finding, Finding::Warning(_)))
        .count();

    if style == OutputStyle::Quiet {
        // Quiet is "only what needs acting on", the same contract it has
        // everywhere else.
        for finding in findings
            .iter()
            .filter(|finding| !matches!(finding, Finding::Fine(_)))
        {
            stdout.println(finding.render().trim_start().to_text());
        }
    } else {
        stdout.println(text!("Checking {}...", config_file.display()));
        for finding in findings {
            stdout.println(finding.render().to_text());
        }
        stdout.println("");
        stdout.println(text!(
            "{} check(s): {} problem(s), {} warning(s).",
            findings.len(),
            problems,
            warnings
        ));
    }

    if problems > 0 {
        anyhow::bail!("{problems} problem(s) found.");
    }
    Ok(())
}

/// `ratect config validate` — `doctor`'s configuration half, without touching
/// Docker: does the config load, and is it free of the same problems `doctor`
/// checks (missing `build_directory`/Dockerfile, floating tags, unguarded
/// dependencies)? Exits non-zero on a problem, so it drops into CI as the
/// config-only gate that doesn't need a daemon.
async fn validate_config(
    args: ConfigValidateArgs,
    global: &GlobalArgs,
    style: OutputStyle,
    load_output: &LoadOutput,
    stdout: &Console,
) -> Result<()> {
    let mut findings = Vec::new();
    match load_and_evaluate(global, &args.config_vars, load_output).await {
        Ok((project, evaluation)) => {
            findings.push(Finding::Fine(format!(
                "{} loads ({} container(s), {} task(s))",
                global.config_file.display(),
                project.config.declared_containers().count(),
                project.config.tasks.len()
            )));
            findings.extend(config_findings(&project.config, &evaluation));
        }
        Err(error) => findings.extend(load_failure_findings(&global.config_file, &error)),
    }
    report_findings(&global.config_file, &findings, style, stdout)
}

/// `ratect config convert` — translate a Batect-format `batect.yml` project
/// into native files. One-directional: `ratect-compat` stays YAML, and the
/// reverse is both pointless and lossy.
///
/// Loads the source through the compat (YAML) path, so its anchors/aliases/
/// merge keys are expanded by the parser — the "inline for correctness" half
/// — and hands the per-file result to [`ratect_core::convert`], which
/// writes one `.toml` per file the project owns (the root as `ratect.toml`,
/// each local include beside itself, its `include` entries rewritten) so
/// every relative path keeps the directory it resolves against (#574), and
/// keeps a Git include an include. Values are *unresolved*, so expressions
/// (`<var`, `$ENV`) survive verbatim rather than being baked in. Comments
/// are lost, so the output is a starting point to review, not a blind
/// drop-in — but each conversion is checked to round-trip losslessly first,
/// so the configuration each file encodes is guaranteed identical. How
/// `ratect` *runs* that configuration isn't — see
/// [`ratect_core::diagnostics::ConversionCheck`], listed per file after
/// converting and in each converted file's header.
///
/// The files are written all or nothing as far as can be known up front:
/// every target is worked out first, a target that already exists refuses
/// the whole conversion without `--force`, and a write that fails partway
/// names what was already written.
async fn convert_config(
    args: ConfigConvertArgs,
    global: &GlobalArgs,
    style: OutputStyle,
    load_output: &LoadOutput,
    stdout: &Console,
    stderr: &Console,
) -> Result<()> {
    // `config convert` reads a `batect.yml` and writes a `ratect.toml`. The
    // global `-f` defaults to `ratect.toml` — the *output* — which is the wrong
    // source here, so when `-f` wasn't given, default the source to
    // `batect.yml` (the thing being converted) instead.
    let source = if global.config_file == Path::new(DEFAULT_CONFIG_FILE) {
        Path::new(BATECT_CONFIG_FILE)
    } else {
        global.config_file.as_path()
    };
    ratect_core::config::check_config_file(source)?;
    let git_cache =
        ratect_core::git_include::GitIncludeCache::new().with_output(load_output.clone());
    let loaded = Config::load_from_file_for_conversion(source, &git_cache)
        .await
        .with_context(|| format!("Failed to load {} for conversion", source.display()))?;
    let converted = ratect_core::convert::convert_project(&loaded, running_version())
        .with_context(|| format!("Failed to convert {}", source.display()))?;

    // Each path as the user would name it: the root's directory spelled as
    // `-f` spelled it, then the file's place under it — never the absolute
    // path the loader works in, unless an include lies outside that
    // directory altogether.
    let root_dir = converted.files[0]
        .source
        .parent()
        .unwrap_or(Path::new(""))
        .to_path_buf();
    let shown = |path: &Path| -> PathBuf {
        match path.strip_prefix(&root_dir) {
            Ok(under_root) => ratect_core::config::base_path_for(source).join(under_root),
            Err(_) => path.to_path_buf(),
        }
    };
    let documents: Vec<ConvertedDocument> = converted
        .files
        .into_iter()
        .map(|file| {
            let source = shown(&file.source);
            // The header names the source as seen from the converted file,
            // which sits beside it: the bare name is true wherever the file
            // is read, where `-f`'s spelling is true only from this cwd.
            let text = format!(
                "{}\n{}",
                conversion_header(
                    Path::new(file.source.file_name().unwrap_or_default()),
                    &file.checks
                ),
                file.toml
            );
            ConvertedDocument {
                source,
                target: shown(&file.target),
                text,
                checks: file.checks,
            }
        })
        .collect();

    // The list comes after the output exists, not before: a write refused by
    // no-clobber has nothing to check yet. On stderr with `--stdout`, so the
    // document is exactly the converted file — printed directly, not through
    // `tracing`, for the same reason as the fatal error: it's what the user
    // has to act on, so `RUST_LOG` mustn't be able to hide it (#578).
    if args.stdout {
        for (index, document) in documents.iter().enumerate() {
            if documents.len() > 1 {
                // A banner names each document when there's more than one;
                // a single file is the file, unmarked.
                if index > 0 {
                    stdout.println("");
                }
                stdout.println(text!("# === {} ===", document.target.display()));
            }
            // The converted file itself, as it would be written to disk.
            stdout.print(Text::raw(document.text.as_str()));
        }
        for document in &documents {
            stderr.print(conversion_check_list(&document.target, &document.checks));
        }
        return Ok(());
    }

    if !args.force {
        let existing: Vec<String> = documents
            .iter()
            .filter(|document| document.target.exists())
            .map(|document| printable(&document.target.display().to_string()))
            .collect();
        if !existing.is_empty() {
            anyhow::bail!(
                "{} already exist{} — pass --force to overwrite {}, or --stdout to print instead.",
                join_names(&existing),
                if existing.len() == 1 { "s" } else { "" },
                if existing.len() == 1 { "it" } else { "them" }
            );
        }
    }
    let mut written: Vec<String> = Vec::new();
    for document in &documents {
        if let Err(error) = write_generated_config(&document.target, &document.text, args.force) {
            return Err(if written.is_empty() {
                error
            } else {
                error.context(format!("Already written: {}", join_names(&written)))
            });
        }
        written.push(printable(&document.target.display().to_string()));
    }

    if style != OutputStyle::Quiet {
        for document in &documents {
            stdout.println(text!(
                "Converted {} to {}.",
                document.source.display(),
                document.target.display()
            ));
        }
        let sources: Vec<String> = documents
            .iter()
            .map(|document| document.source.display().to_string())
            .collect();
        stdout.println(text!(
            "Review {}, then remove {}.",
            if sources.len() == 1 { "it" } else { "them" },
            join_names(&sources)
        ));
    }
    // Even in quiet: what's left to check is what needs acting on.
    for document in &documents {
        stdout.print(conversion_check_list(&document.target, &document.checks));
    }
    Ok(())
}

/// One converted file as this binary writes or prints it: the header and
/// the document together, with the paths as the user would name them.
struct ConvertedDocument {
    source: PathBuf,
    target: PathBuf,
    text: String,
    checks: Vec<ConversionCheck>,
}

/// `a`, `a and b`, `a, b and c`.
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// A converted file's header: what it was generated from (`source`, as
/// named from the converted file's own directory) and why to review it,
/// then — only when there is something to check — a `Check before use:`
/// block with one comment line per item.
fn conversion_header(source: &Path, checks: &[ConversionCheck]) -> String {
    let mut header = format!(
        "# Generated by `ratect config convert` from {}.\n\
         # Review before use: comments were not carried over.\n",
        source.display()
    );
    if !checks.is_empty() {
        header.push_str("#\n# Check before use:\n");
        for check in checks {
            header.push_str(&format!("# {}\n", comment_line(&check.message)));
        }
    }
    header
}

/// `text` as one TOML comment line. An item quotes values from the source,
/// which may hold a line break: unescaped, that would end the comment and
/// write the rest of the value into the file as TOML. TOML allows no other
/// control character but tab in a comment either.
fn comment_line(text: &str) -> String {
    ratect_core::ui::escape_controls(text, |c| c != '\t')
}

/// The terminal's list of what to check in `output`, rendered as `doctor`
/// renders a warning — or nothing, when there's nothing to check.
fn conversion_check_list(output: &Path, checks: &[ConversionCheck]) -> Text {
    if checks.is_empty() {
        return Text::default();
    }
    let lines = checks
        .iter()
        .map(|check| text!("{}\n", check.finding().render()));
    text!(
        "Check before using {}:\n{}",
        output.display(),
        Text::join(lines, "")
    )
}

/// Writes one converted file without ever truncating an existing file in
/// place — the output is exactly the file the user is told to hand-edit
/// afterwards, so a half-written or clobbered result would lose real work.
///
/// Without `--force`, the OS itself enforces no-clobber (`create_new`), which
/// also closes the check-then-write race the up-front `exists()` sweep in
/// `convert_config` (there to list every clash at once) would otherwise
/// leave open. With `--force`, the new content is written to a temp sibling
/// and atomically `rename`d over the target, so an interrupted write (full
/// disk, signal) leaves the previous file intact rather than truncated.
fn write_generated_config(output: &Path, document: &str, force: bool) -> Result<()> {
    use std::io::Write;

    let shown = printable(&output.display().to_string());
    if !force {
        return match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)
        {
            Ok(mut file) => file
                .write_all(document.as_bytes())
                .with_context(|| format!("Failed to write {shown}")),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => anyhow::bail!(
                "{shown} already exists — pass --force to overwrite it, or --stdout to print instead."
            ),
            Err(error) => Err(error).with_context(|| format!("Failed to write {shown}")),
        };
    }

    let directory = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = output
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(DEFAULT_CONFIG_FILE);
    // `process::id` keeps concurrent converts from sharing a temp path; the
    // rename is what actually makes the replacement atomic.
    let temp = directory.join(format!(".{file_name}.{}.tmp", std::process::id()));
    std::fs::write(&temp, document)
        .with_context(|| format!("Failed to write {}", printable(&temp.display().to_string())))?;
    std::fs::rename(&temp, output).with_context(|| format!("Failed to replace {shown}"))?;
    Ok(())
}

/// `ratect includes list`/`clean`/`refresh` — the Git include cache under
/// `~/.ratect/incl` (see [`ratect_core::git_include`]).
///
/// Unlike `caches` and `resources`, this cache is **global**: one directory
/// shared by every project on this machine, keyed by `(remote, ref)`. So
/// there's no project scoping to offer, and `clean` here necessarily
/// reaches other projects' includes. That's a wider blast radius than
/// anything else Ratect removes, and simultaneously a much smaller one:
/// everything in here is re-cloneable, so the worst case of removing too
/// much is a network fetch, which is why there's no confirmation.
///
/// `refresh` is the one that isn't merely convenience. A cached
/// `(remote, ref)` pair is otherwise frozen for good — `ensure_cached`
/// clones only when the working copy is missing, and the 30-day sweep never
/// catches an actively-used entry — so a `ref` that moves (a branch, or a
/// re-pushed tag) is invisible to a project forever.
async fn manage_includes(
    command: IncludesCommand,
    style: OutputStyle,
    stdout: &Console,
    stderr: &Console,
) -> Result<()> {
    let cache = ratect_core::git_include::GitIncludeCache::new();
    let quiet = style == OutputStyle::Quiet;

    match command {
        IncludesCommand::List => {
            list_includes(cache.list().await?, quiet, stdout);
            Ok(())
        }
        IncludesCommand::Clean(args) => {
            // `--all` is really "no minimum age"; the default matches the
            // automatic sweep, so a bare `clean` does on demand exactly
            // what Ratect would eventually have done on its own.
            let minimum_age = if args.all {
                None
            } else {
                Some(args.older_than.unwrap_or(DEFAULT_INCLUDE_STALE_AFTER))
            };
            let outcome = cache.clean(minimum_age).await?;
            report_include_outcome(&outcome, IncludesVerb::Clean, quiet, stdout, stderr)
        }
        IncludesCommand::Refresh => {
            let outcome = cache.refresh().await?;
            report_include_outcome(&outcome, IncludesVerb::Refresh, quiet, stdout, stderr)
        }
    }
}

/// What `includes list` prints for `entries`: one line each when `quiet`, a
/// summary and a short block each otherwise.
fn list_includes(
    entries: Vec<ratect_core::git_include::CachedInclude>,
    quiet: bool,
    stdout: &Console,
) {
    if entries.is_empty() {
        if !quiet {
            stdout.println("No Git includes are cached.");
        }
        return;
    }
    if quiet {
        for entry in entries {
            stdout.println(quiet_include_line(&entry));
        }
        return;
    }
    let total: u64 = entries.iter().map(|entry| entry.size_bytes).sum();
    stdout.println(text!(
        "{} cached Git include(s), {} on disk:",
        entries.len(),
        format_size(total)
    ));
    for entry in entries {
        stdout.println(text!("\n  {}", named_include(&entry)));
        stdout.println(text!(
            "    {}, last used {} ago",
            format_size(entry.size_bytes),
            format_age(age_of(entry.last_used))
        ));
    }
}

/// Which of `includes clean`/`refresh` an [`Outcome`](ratect_core::git_include::Outcome)
/// came from — the words its report uses.
#[derive(Clone, Copy)]
enum IncludesVerb {
    Clean,
    Refresh,
}

/// Prints what `includes clean`/`refresh` did — each entry, then each
/// leftover of an interrupted clone or removal, and the total on stdout,
/// unless `quiet` — then each entry it couldn't clean or refresh, and each
/// leftover `clean` couldn't remove, as an `Error:` line on stderr, in every
/// style, and fails if there was one (#755, #884). The total counts
/// leftovers only if `clean` removed some. Every failure is printed
/// here, so the error returned is
/// [`VerbFailuresReported`](ratect_core::exit_code::VerbFailuresReported): `main`
/// adds no line of its own and exits `1`.
fn report_include_outcome(
    outcome: &ratect_core::git_include::Outcome,
    verb: IncludesVerb,
    quiet: bool,
    stdout: &Console,
    stderr: &Console,
) -> Result<()> {
    let (done, failed) = match verb {
        // "clean", not "remove": the cause already says what it couldn't
        // remove.
        IncludesVerb::Clean => ("Removed", "clean"),
        IncludesVerb::Refresh => ("Re-cloned", "refresh"),
    };
    let leftovers = &outcome.leftovers;
    if !quiet {
        for entry in &outcome.succeeded {
            stdout.println(text!("{} {}.", done, named_include(entry)));
        }
        for leftover in &leftovers.removed {
            stdout.println(text!("{} {}.", done, named_leftover(leftover)));
        }
        let total = text!("{} {} cached Git include(s)", done, outcome.succeeded.len());
        if leftovers.removed.is_empty() {
            stdout.println(text!("{}.", total));
        } else {
            stdout.println(text!(
                "{} and {} leftover(s) of interrupted clones and removals.",
                total,
                leftovers.removed.len()
            ));
        }
    }
    for failure in &outcome.failed {
        stderr.error(text!(
            "Could not {} {}: {}",
            failed,
            named_include(&failure.entry),
            Text::from(format!("{:#}", failure.error))
        ));
    }
    for failure in &leftovers.failed {
        stderr.error(text!(
            "Could not {} {}: {}",
            failed,
            named_leftover(&failure.leftover),
            Text::from(format!("{:#}", failure.error))
        ));
    }
    if !outcome.failed.is_empty() || !leftovers.failed.is_empty() {
        return Err(ratect_core::exit_code::VerbFailuresReported.into());
    }
    Ok(())
}

/// The default `includes clean` threshold — the same 30 days the automatic
/// sweep uses, so a manual clean does on demand what would have happened
/// anyway.
const DEFAULT_INCLUDE_STALE_AFTER: std::time::Duration =
    std::time::Duration::from_secs(30 * 24 * 60 * 60);

/// Seconds between `last_used` (Unix seconds, from the entry's sidecar) and
/// now.
fn age_of(last_used: u64) -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0);
    now.saturating_sub(last_used) as i64
}

/// Bytes, rounded to the largest unit that leaves a number worth reading —
/// nobody sizing up a cache wants "5883494 bytes".
fn format_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    const GIB: u64 = 1024 * MIB;
    match bytes {
        b if b >= GIB => format!("{:.1} GiB", b as f64 / GIB as f64),
        b if b >= MIB => format!("{:.1} MiB", b as f64 / MIB as f64),
        b if b >= KIB => format!("{:.1} KiB", b as f64 / KIB as f64),
        b => format!("{b} B"),
    }
}

/// `includes list -o quiet`'s machine-readable line, tab-separated: the
/// remote, with any credentials shown as `***` (#751), the ref, then the
/// entry's whole cache key — its directory under `~/.ratect/incl` — which
/// tells apart two entries that differ only in what `Display` hid.
fn quiet_include_line(entry: &ratect_core::git_include::CachedInclude) -> Text {
    text!(
        "{}\t{}\t{}",
        entry.remote.to_string(),
        entry.git_ref,
        entry.key
    )
}

/// A cached Git include as `ratect includes` prints it for a person: its
/// remote, with any credentials shown as `***` (#751), and its ref. An entry
/// *is* its remote and ref, so two can print alike only when part of a remote
/// was hidden (credentials, or a path's `@` and what precedes it, #760) — so
/// only then is the start of its cache key added, enough
/// to tell them apart and to find its directory under `~/.ratect/incl`.
fn named_include(entry: &ratect_core::git_include::CachedInclude) -> Text {
    let named = text!("{} at {}", entry.remote.to_string(), entry.git_ref);
    if !entry.remote.hides_credentials() {
        return named;
    }
    let key = entry.key.get(..12).unwrap_or(&entry.key);
    text!("{} (key {})", named, key)
}

/// A leftover of an interrupted clone or removal as `ratect includes clean`
/// prints it: its path, which is all there is to know it by — no sidecar
/// says whose it was — and what left it.
fn named_leftover(leftover: &ratect_core::git_include::Leftover) -> Text {
    let left_by = match leftover.kind {
        ratect_core::git_include::LeftoverKind::Clone => "clone",
        ratect_core::git_include::LeftoverKind::Removal => "removal",
    };
    text!(
        "{}, left by an interrupted {}",
        leftover.path.display().to_string(),
        left_by
    )
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
