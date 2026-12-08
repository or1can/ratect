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

use super::*;
use crate::git_include::{FakeGitClient, GitIncludeCache, Remote, SystemGitClient};
use crate::include_trust::Trust;

fn parse(yaml: &str) -> Config {
    crate::yaml::from_str(yaml).expect("valid yaml")
}

/// A loader-free path through the two real halves, for a config with no
/// `extends`: [`check_values`], what loading judges, then every container
/// and task through [`LoadedProject::evaluate`], written back in place.
fn check_and_evaluate_in_place(
    config: &mut Config,
    base_path: &Path,
    provenance: Provenance,
    config_var_overrides: &HashMap<String, String>,
    host_env: impl Fn(&str) -> Option<String>,
) -> Result<()> {
    let project_directory = project_directory_path(base_path)?;
    check_values(config, &provenance, &project_directory)?;
    let project = LoadedProject {
        config: Config {
            project_name: config.project_name.clone(),
            containers: config.containers.clone(),
            tasks: config.tasks.clone(),
            config_variables: config.config_variables.clone(),
            forbid_telemetry: config.forbid_telemetry,
            services: config.services.clone(),
        },
        project_directory,
        // Unread by `evaluate`; Batect-shapedness comes from `provenance`.
        dialect: Dialect::BatectCompatible,
        provenance,
        toml_files: Vec::new(),
        toml_sources: Vec::new(),
        other_sources: Vec::new(),
    };
    let Evaluated { containers, tasks } = project.evaluate(
        project.config.containers.keys().map(String::as_str),
        project.config.tasks.keys().map(String::as_str),
        config_var_overrides,
        host_env,
    )?;
    // Written back in place, so `config` keeps its declaration order.
    for (name, container) in containers {
        config.containers[&name] = container;
    }
    for (name, task) in tasks {
        config.tasks[&name] = task;
    }
    Ok(())
}

impl Config {
    /// [`check_and_evaluate_in_place`] on a hand-built `Config`, each
    /// container's paths anchored on `container_base_paths` (or `base_path`
    /// where absent).
    fn check_and_evaluate_with(
        &mut self,
        base_path: &Path,
        container_base_paths: &HashMap<String, PathBuf>,
        config_var_overrides: &HashMap<String, String>,
        host_env: impl Fn(&str) -> Option<String>,
    ) -> Result<()> {
        let provenance = Provenance {
            base_paths: container_base_paths.clone(),
            ..Provenance::default()
        };
        check_and_evaluate_in_place(self, base_path, provenance, config_var_overrides, host_env)
    }

    /// [`check_values`] alone — what loading judges, so a test using this
    /// pins that a rule fires (or doesn't) at load, not only by evaluation.
    fn check_with(
        &self,
        base_path: &Path,
        container_base_paths: &HashMap<String, PathBuf>,
    ) -> Result<()> {
        let provenance = Provenance {
            base_paths: container_base_paths.clone(),
            ..Provenance::default()
        };
        check_values(self, &provenance, &project_directory_path(base_path)?)
    }
}

impl LoadedConfig {
    /// [`check_and_evaluate_in_place`] on a loaded but unextended config,
    /// with its real provenance and the real host environment.
    fn check_and_evaluate(
        &mut self,
        base_path: &Path,
        config_var_overrides: &HashMap<String, String>,
    ) -> Result<()> {
        let provenance = self.provenance();
        check_and_evaluate_in_place(
            &mut self.config,
            base_path,
            provenance,
            config_var_overrides,
            |name| std::env::var(name).ok(),
        )
    }
}

/// Moved here from `ratect-compat`'s own `main.rs` when `base_path_for`
/// became shared (`ratect` needs the identical rule) — the behavior is
/// the same, only its home changed.
#[test]
fn base_path_for_a_bare_config_file_name_is_empty_not_dot() {
    // The default `-f batect.yml` case: `Path::parent()` on a bare
    // filename returns `Some("")`, not `None`, so the `.` fallback in
    // `base_path_for` never actually applies here — worth locking in
    // explicitly since it's easy to assume otherwise.
    assert_eq!(base_path_for(Path::new("batect.yml")), Path::new(""));
}

#[test]
fn base_path_for_a_dot_relative_config_file_is_dot() {
    assert_eq!(base_path_for(Path::new("./batect.yml")), Path::new("."));
}

/// Unquoted `environment` values, each paired with the text Batect passes
/// to the container: the scalar exactly as written, since kaml's
/// `decodeString` returns a scalar's source text whatever type it looks
/// like (#378). Every number here is one that a parse-then-reformat
/// would change, which `8080` or `1.5` would not.
const UNQUOTED_ENVIRONMENT_VALUES: &[(&str, &str)] = &[
    ("FLOAT", "12.6000"),
    ("HEX", "0x10"),
    ("OCTAL", "010"),
    ("YAML_OCTAL", "0o17"),
    ("EXPONENT", "1e3"),
    ("PLUS", "+5"),
    ("ONE_POINT_OH", "1.0"),
    ("INFINITY", ".inf"),
    ("BIG", "99999999999999999999"),
    ("BOOLEAN", "true"),
    ("TITLE_BOOLEAN", "True"),
];

/// `UNQUOTED_ENVIRONMENT_VALUES` as the body of an `environment` mapping,
/// each line indented by `indent` spaces.
fn unquoted_environment_lines(indent: usize) -> String {
    UNQUOTED_ENVIRONMENT_VALUES
        .iter()
        .map(|(name, value)| format!("{:indent$}{name}: {value}\n", ""))
        .collect()
}

fn assert_unquoted_environment_kept_as_written(env: &HashMap<String, String>) {
    for (name, value) in UNQUOTED_ENVIRONMENT_VALUES {
        assert_eq!(env[*name], *value, "{name}");
    }
}

#[test]
fn a_containers_environment_keeps_an_unquoted_scalars_source_text() {
    let config = parse(&format!(
        "project_name: p\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   environment:\n\
         {}\
         \x20     NAME: already-a-string\n\
         tasks: {{}}\n",
        unquoted_environment_lines(6)
    ));
    let env = config.containers["app"].environment.as_ref().unwrap();
    assert_unquoted_environment_kept_as_written(env);
    assert_eq!(env["NAME"], "already-a-string");
}

/// The same with a tag in the file, which sends `noyalib` down its AST path
/// (re-formatting there until `noyalib` 0.0.59).
#[test]
fn a_containers_environment_keeps_an_unquoted_scalars_source_text_beside_a_tag() {
    let config = parse(&format!(
        "project_name: p\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   environment:\n\
         {}\
         \x20     TAGGED: !!str x\n\
         tasks: {{}}\n",
        unquoted_environment_lines(6)
    ));
    let env = config.containers["app"].environment.as_ref().unwrap();
    assert_unquoted_environment_kept_as_written(env);
}

#[test]
fn a_task_runs_environment_keeps_an_unquoted_scalars_source_text() {
    let config = parse(&format!(
        "project_name: p\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         tasks:\n\
         \x20 the-task:\n\
         \x20   run:\n\
         \x20     container: app\n\
         \x20     environment:\n\
         {}",
        unquoted_environment_lines(8)
    ));
    let run = config.tasks["the-task"].run.as_ref().unwrap();
    assert_unquoted_environment_kept_as_written(run.environment.as_ref().unwrap());
}

#[test]
fn a_customised_containers_environment_keeps_an_unquoted_scalars_source_text() {
    let config = parse(&format!(
        "project_name: p\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20 db:\n\
         \x20   image: alpine\n\
         tasks:\n\
         \x20 the-task:\n\
         \x20   run:\n\
         \x20     container: app\n\
         \x20   dependencies: [db]\n\
         \x20   customise:\n\
         \x20     db:\n\
         \x20       environment:\n\
         {}",
        unquoted_environment_lines(10)
    ));
    let customise = config.tasks["the-task"].customise.as_ref().unwrap();
    assert_unquoted_environment_kept_as_written(customise["db"].environment.as_ref().unwrap());
}

/// A null is no value at all, not the text `~` or `null`: each spelling is
/// still refused at the entry, as kaml's non-null `decodeString` refuses it.
#[test]
fn every_spelling_of_a_null_environment_value_is_refused_at_its_entry() {
    for null in ["", " ~", " null"] {
        let message = yaml_config_file_error(&format!(
            "project_name: demo\n\
             containers:\n\
             \x20 app:\n\
             \x20   image: alpine\n\
             \x20   environment:\n\
             \x20     THING:{null}\n\
             tasks: {{}}\n",
        ));
        assert!(
            message.contains("line 6, column ")
                && message.contains("containers.app.environment.THING: "),
            "{null:?}: {message}"
        );
    }
}

/// `batect.yml` with `{v}` written, unquoted, as every plain-string field's
/// value: each field Batect reads with kaml's `decodeString` (or as an
/// expression, which starts as one), then Ratect's own additions. Fields
/// with a dedicated scalar visitor are left out — `shm_size` (#375), ports
/// (#414), volumes, devices and includes — as are the `environment` maps,
/// which have their own tests above.
fn every_plain_string_field(v: &str) -> String {
    format!(
        "project_name: {v}\n\
         config_variables:\n\
         \x20 var:\n\
         \x20   description: {v}\n\
         \x20   default: {v}\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: {v}\n\
         \x20   build_directory: {v}\n\
         \x20   build_args: {{ARG: {v}}}\n\
         \x20   dockerfile: {v}\n\
         \x20   build_target: {v}\n\
         \x20   build_secrets:\n\
         \x20     from_env: {{environment: {v}}}\n\
         \x20     from_file: {{path: {v}}}\n\
         \x20   build_ssh:\n\
         \x20     - id: {v}\n\
         \x20       paths: [{v}]\n\
         \x20   dependencies: [{v}]\n\
         \x20   run_as_current_user: {{enabled: true, home_directory: {v}}}\n\
         \x20   additional_hostnames: [{v}]\n\
         \x20   additional_hosts: {{host: {v}}}\n\
         \x20   health_check: {{command: {v}}}\n\
         \x20   setup_commands:\n\
         \x20     - command: {v}\n\
         \x20       working_directory: {v}\n\
         \x20   working_directory: {v}\n\
         \x20   command: {v}\n\
         \x20   entrypoint: {v}\n\
         \x20   labels: {{label: {v}}}\n\
         \x20   log_driver: {v}\n\
         \x20   log_options: {{option: {v}}}\n\
         \x20   extends: {v}\n\
         \x20   stop_signal: {v}\n\
         \x20   dns: [{v}]\n\
         \x20   dns_search: [{v}]\n\
         \x20   dns_options: [{v}]\n\
         tasks:\n\
         \x20 task:\n\
         \x20   description: {v}\n\
         \x20   group: {v}\n\
         \x20   dependencies: [{v}]\n\
         \x20   prerequisites: [{v}]\n\
         \x20   run:\n\
         \x20     container: {v}\n\
         \x20     command: {v}\n\
         \x20     entrypoint: {v}\n\
         \x20     working_directory: {v}\n\
         \x20   customise:\n\
         \x20     app:\n\
         \x20       working_directory: {v}\n"
    )
}

/// An unquoted number or boolean in any plain-string field is its text as
/// written, as in Batect, whose `decodeString` returns a scalar's source
/// text (#376): `3.10` stays `3.10` rather than failing to load — or, worse,
/// loading as `3.1`. Each value is one a parse-then-reformat would change.
/// Each is checked again with a tag in the file, on an extra label so every
/// checked value stays plain, which sends `noyalib` down its AST path
/// (re-formatting there until `noyalib` 0.0.59).
#[test]
fn every_plain_string_field_keeps_an_unquoted_scalars_source_text() {
    for (tagged, v) in [false, true]
        .into_iter()
        .flat_map(|tagged| ["3.10", "12.6000", "0x10", "True"].map(|v| (tagged, v)))
    {
        let text = every_plain_string_field(v);
        let text = if tagged {
            text.replacen("labels: {label: ", "labels: {tagged: !!str x, label: ", 1)
        } else {
            text
        };
        let config = parse(&text);
        let variable = &config.config_variables.as_ref().unwrap()["var"];
        let app = &config.containers["app"];
        let secrets = app.build_secrets.as_ref().unwrap();
        let ssh = &app.build_ssh.as_ref().unwrap()[0];
        let setup = &app.setup_commands.as_ref().unwrap()[0];
        let task = &config.tasks["task"];
        let run = task.run.as_ref().unwrap();
        let customised = &task.customise.as_ref().unwrap()["app"];
        let fields: &[(&str, Option<&str>)] = &[
            ("project_name", Some(&config.project_name)),
            (
                "config_variables.description",
                variable.description.as_deref(),
            ),
            ("config_variables.default", variable.default.as_deref()),
            ("image", app.image.as_deref()),
            ("build_directory", app.build_directory.as_deref()),
            (
                "build_args",
                app.build_args.as_ref().map(|a| a["ARG"].as_str()),
            ),
            ("dockerfile", app.dockerfile.as_deref()),
            ("build_target", app.build_target.as_deref()),
            (
                "build_secrets environment",
                match &secrets["from_env"] {
                    BuildSecret::Environment(name) => Some(name),
                    BuildSecret::Path(_) => None,
                },
            ),
            (
                "build_secrets path",
                match &secrets["from_file"] {
                    BuildSecret::Path(path) => Some(path),
                    BuildSecret::Environment(_) => None,
                },
            ),
            ("build_ssh id", Some(&ssh.id)),
            ("build_ssh paths", Some(&ssh.paths[0])),
            (
                "dependencies",
                app.dependencies.as_ref().map(|d| d[0].as_str()),
            ),
            (
                "home_directory",
                app.run_as_current_user
                    .as_ref()
                    .unwrap()
                    .home_directory
                    .as_deref(),
            ),
            (
                "additional_hostnames",
                app.additional_hostnames.as_ref().map(|h| h[0].as_str()),
            ),
            (
                "additional_hosts",
                app.additional_hosts.as_ref().map(|h| h["host"].as_str()),
            ),
            (
                "health_check command",
                app.health_check.as_ref().unwrap().command.as_deref(),
            ),
            ("setup_commands command", Some(&setup.command)),
            (
                "setup_commands working_directory",
                setup.working_directory.as_deref(),
            ),
            ("working_directory", app.working_directory.as_deref()),
            ("command", app.command.as_deref()),
            ("entrypoint", app.entrypoint.as_deref()),
            ("labels", app.labels.as_ref().map(|l| l["label"].as_str())),
            ("log_driver", app.log_driver.as_deref()),
            (
                "log_options",
                app.log_options.as_ref().map(|o| o["option"].as_str()),
            ),
            ("extends", app.extends.as_deref()),
            ("stop_signal", app.stop_signal.as_deref()),
            ("dns", app.dns.as_ref().map(|d| d[0].as_str())),
            ("dns_search", app.dns_search.as_ref().map(|d| d[0].as_str())),
            (
                "dns_options",
                app.dns_options.as_ref().map(|d| d[0].as_str()),
            ),
            ("task description", task.description.as_deref()),
            ("task group", task.group.as_deref()),
            (
                "task dependencies",
                task.dependencies.as_ref().map(|d| d[0].as_str()),
            ),
            (
                "task prerequisites",
                task.prerequisites.as_ref().map(|p| p[0].as_str()),
            ),
            ("run container", Some(&run.container)),
            ("run command", run.command.as_deref()),
            ("run entrypoint", run.entrypoint.as_deref()),
            ("run working_directory", run.working_directory.as_deref()),
            (
                "customise working_directory",
                customised.working_directory.as_deref(),
            ),
        ];
        for (field, value) in fields {
            assert_eq!(*value, Some(v), "{field}, tagged: {tagged}");
        }
    }
}

/// A null stays refused wherever it was refused before unquoted scalars were
/// kept as text, and stays "left out" where it meant that: a `build_args`
/// value must be a string, but an `Option` field such as a task's
/// `description` reads a null as unset, as it always has.
#[test]
fn a_null_plain_string_value_is_refused_or_unset_as_before() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   build_directory: .\n\
         \x20   build_args:\n\
         \x20     ARG: ~\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("line 6, column ") && message.contains("containers.app.build_args.ARG: "),
        "{message}"
    );
    for (entry, path) in [
        ("labels: {team: ~}", "containers.app.labels.team: "),
        (
            "additional_hosts: {db: ~}",
            "containers.app.additional_hosts.db: ",
        ),
        ("dependencies: [~]", "containers.app.dependencies[0]: "),
        (
            "additional_hostnames: ['', ~]",
            "containers.app.additional_hostnames[1]: ",
        ),
    ] {
        let message = yaml_config_file_error(&format!(
            "project_name: demo\n\
             containers:\n\
             \x20 app:\n\
             \x20   image: alpine\n\
             \x20   {entry}\n\
             tasks: {{}}\n"
        ));
        assert!(message.contains(path), "{entry}: {message}");
    }

    let config = parse(
        "project_name: demo\n\
         containers: {}\n\
         tasks:\n\
         \x20 task:\n\
         \x20   description: ~\n\
         \x20   group:\n",
    );
    assert_eq!(config.tasks["task"].description, None);
    assert_eq!(config.tasks["task"].group, None);
    let config = parse(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   working_directory: null\n\
         \x20   health_check: {interval: ~}\n\
         tasks: {}\n",
    );
    let app = &config.containers["app"];
    assert_eq!(app.working_directory, None);
    assert_eq!(app.health_check.as_ref().unwrap().interval, None);
}

/// Batect reads a duration with `decodeString` too, so an unquoted `0`,
/// `-0` or `+0` is a zero duration exactly as its quoted form is (#376).
#[test]
fn an_unquoted_zero_duration_is_zero() {
    for zero in ["0", "-0", "+0"] {
        let config = parse(&format!(
            "project_name: demo\n\
             containers:\n\
             \x20 app:\n\
             \x20   image: alpine\n\
             \x20   health_check:\n\
             \x20     interval: {zero}\n\
             \x20     start_period: {zero}\n\
             \x20     timeout: {zero}\n\
             tasks: {{}}\n"
        ));
        let health_check = config.containers["app"].health_check.as_ref().unwrap();
        assert_eq!(
            health_check.interval,
            Some(std::time::Duration::ZERO),
            "{zero}"
        );
        assert_eq!(
            health_check.start_period,
            Some(std::time::Duration::ZERO),
            "{zero}"
        );
        assert_eq!(
            health_check.timeout,
            Some(std::time::Duration::ZERO),
            "{zero}"
        );
    }
}

/// An unquoted non-zero number is no duration: it has no unit, so Batect
/// refuses `interval: 5` too. The refusal names the field and the missing
/// unit, not a type mismatch.
#[test]
fn an_unquoted_duration_without_a_unit_is_refused_naming_the_field_and_the_unit() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   health_check:\n\
         \x20     interval: 5\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("containers.app.health_check.interval: ")
            && message.contains("has no unit")
            && !message.contains("type mismatch"),
        "{message}"
    );
}

#[test]
fn base_path_for_a_config_file_in_a_subdirectory_is_that_subdirectory() {
    assert_eq!(
        base_path_for(Path::new("project/batect.yml")),
        Path::new("project")
    );
}

#[test]
fn base_path_for_an_absolute_config_file_is_its_directory() {
    assert_eq!(
        base_path_for(Path::new("/abs/project/batect.yml")),
        Path::new("/abs/project")
    );
}

#[test]
fn parses_containers_and_tasks() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    volumes:
      - code:/code
tasks:
  test:
    run:
      container: build-env
      command: echo hi
    prerequisites:
      - other
"#,
    );

    assert_eq!(config.project_name, "demo");

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.image.as_deref(), Some("alpine:3.18"));
    assert_eq!(
        container.volumes.as_ref().unwrap(),
        &vec![VolumeMount::Local(LocalVolumeMount {
            local: "code".to_string(),
            container: "/code".to_string(),
            options: None,
            compact: true,
        })]
    );

    let task = config.tasks.get("test").unwrap();
    assert_eq!(task.run.as_ref().unwrap().container, "build-env");
    assert_eq!(
        task.run.as_ref().unwrap().command.as_deref(),
        Some("echo hi")
    );
    assert_eq!(
        task.prerequisites.as_ref().unwrap(),
        &vec!["other".to_string()]
    );
}

#[test]
fn parses_a_task_with_only_prerequisites_and_no_run() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  other:
    run:
      container: build-env
  test:
    prerequisites:
      - other
"#,
    );

    let task = config.tasks.get("test").unwrap();
    assert!(task.run.is_none());
    assert_eq!(
        task.prerequisites.as_ref().unwrap(),
        &vec!["other".to_string()]
    );
}

#[test]
fn parses_task_description_and_group() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    description: Runs the test suite
    group: verification
    run:
      container: build-env
"#,
    );

    let task = config.tasks.get("test").unwrap();
    assert_eq!(task.description.as_deref(), Some("Runs the test suite"));
    assert_eq!(task.group.as_deref(), Some("verification"));
}

#[test]
fn task_description_and_group_default_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
"#,
    );

    let task = config.tasks.get("test").unwrap();
    assert_eq!(task.description, None);
    assert_eq!(task.group, None);
}

fn task_with_description_and_group(description: Option<&str>, group: Option<&str>) -> Task {
    Task {
        run: Some(TaskRun {
            container: "build-env".to_string(),
            command: None,
            environment: None,
            ports: None,
            working_directory: None,
            entrypoint: None,
        }),
        dependencies: None,
        prerequisites: None,
        description: description.map(str::to_string),
        group: group.map(str::to_string),
        customise: None,
    }
}

#[test]
fn format_task_list_is_a_flat_sorted_list_when_no_task_declares_a_group() {
    let tasks = IndexMap::from([
        (
            "build".to_string(),
            task_with_description_and_group(Some("Builds the app"), None),
        ),
        (
            "test".to_string(),
            task_with_description_and_group(None, None),
        ),
    ]);

    assert_eq!(
        format_task_list("demo", &tasks),
        "Tasks in demo:\n- build: Builds the app\n- test\n"
    );
}

/// #457: a blank description — empty or whitespace only — prints no `: `
/// separator, matching Batect's `isNotBlank` check and the quiet format.
#[test]
fn format_task_list_prints_no_separator_for_a_blank_description() {
    let tasks = IndexMap::from([
        (
            "a".to_string(),
            task_with_description_and_group(Some(""), None),
        ),
        (
            "b".to_string(),
            task_with_description_and_group(Some("   "), None),
        ),
    ]);

    assert_eq!(
        format_task_list("demo", &tasks),
        "Tasks in demo:\n- a\n- b\n"
    );
}

#[test]
fn format_task_list_groups_tasks_with_the_ungrouped_bucket_sorted_last() {
    let tasks = IndexMap::from([
        (
            "lint".to_string(),
            task_with_description_and_group(None, Some("verification")),
        ),
        (
            "test".to_string(),
            task_with_description_and_group(Some("Runs the test suite"), Some("verification")),
        ),
        (
            "build".to_string(),
            task_with_description_and_group(None, Some("compilation")),
        ),
        (
            "clean".to_string(),
            task_with_description_and_group(None, None),
        ),
    ]);

    assert_eq!(
        format_task_list("demo", &tasks),
        "Tasks in demo:\n\
             \n\
             compilation:\n\
             - build\n\
             \n\
             verification:\n\
             - lint\n\
             - test: Runs the test suite\n\
             \n\
             Ungrouped tasks:\n\
             - clean\n"
    );
}

/// #465: Batect reads an explicit `group: ""` as the same value an omitted
/// group defaults to, so both share the trailing `Ungrouped tasks:` bucket
/// rather than the empty string getting a bare `:` heading of its own.
#[test]
fn format_task_list_lists_an_empty_group_as_ungrouped() {
    let tasks = IndexMap::from([
        (
            "a".to_string(),
            task_with_description_and_group(None, Some("")),
        ),
        (
            "b".to_string(),
            task_with_description_and_group(None, Some("G")),
        ),
        ("d".to_string(), task_with_description_and_group(None, None)),
    ]);

    assert_eq!(
        format_task_list("demo", &tasks),
        "Tasks in demo:\n\
             \n\
             G:\n\
             - b\n\
             \n\
             Ungrouped tasks:\n\
             - a\n\
             - d\n"
    );
}

/// #465: a project whose only `group` values are empty declares no group, so
/// it gets the flat list rather than a single `Ungrouped tasks:` heading.
#[test]
fn format_task_list_is_a_flat_list_when_every_group_is_empty() {
    let tasks = IndexMap::from([
        (
            "b".to_string(),
            task_with_description_and_group(None, Some("")),
        ),
        ("a".to_string(), task_with_description_and_group(None, None)),
    ]);

    assert_eq!(
        format_task_list("demo", &tasks),
        "Tasks in demo:\n- a\n- b\n"
    );
}

#[test]
fn format_task_list_quiet_is_sorted_tab_separated_and_ignores_groups() {
    let tasks = IndexMap::from([
        (
            "test".to_string(),
            task_with_description_and_group(Some("Runs the test suite"), Some("verification")),
        ),
        (
            "build".to_string(),
            task_with_description_and_group(None, Some("compilation")),
        ),
        (
            "clean".to_string(),
            // A whitespace-only description gets no tab either,
            // matching Batect's `isNotBlank` check.
            task_with_description_and_group(Some("   "), None),
        ),
    ]);

    assert_eq!(
        format_task_list_quiet(&tasks),
        "build\nclean\ntest\tRuns the test suite\n"
    );
}

/// #471: with no tasks there are no lines, so nothing at all — not a lone
/// newline a line-counting consumer would read as one unnamed task.
#[test]
fn format_task_list_quiet_is_empty_when_there_are_no_tasks() {
    assert_eq!(format_task_list_quiet(&IndexMap::new()), "");
}

#[test]
fn load_errors_when_a_task_has_neither_run_nor_prerequisites() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test: {}
"#,
    );

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    assert!(format!("{:#}", result.unwrap_err())
        .contains("Task 'test' must have at least one of 'run' or 'prerequisites'"));
}

#[test]
fn load_errors_when_a_task_has_empty_prerequisites_and_no_run() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    prerequisites: []
"#,
    );

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    assert!(format!("{:#}", result.unwrap_err())
        .contains("Task 'test' must have at least one of 'run' or 'prerequisites'"));
}

#[test]
fn parses_task_level_dependencies() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
  queue:
    image: redis:7-alpine
tasks:
  test:
    run:
      container: build-env
    dependencies:
      - queue
"#,
    );

    let task = config.tasks.get("test").unwrap();
    assert_eq!(
        task.dependencies.as_ref().unwrap(),
        &vec!["queue".to_string()]
    );
}

#[test]
fn load_errors_when_a_task_has_dependencies_but_no_run() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
  queue:
    image: redis:7-alpine
  other:
    image: alpine:3.18
tasks:
  other:
    run:
      container: other
  test:
    prerequisites:
      - other
    dependencies:
      - queue
"#,
    );

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    assert!(format!("{:#}", result.unwrap_err())
        .contains("'run' is required if 'dependencies' is provided"));
}

#[test]
fn load_errors_when_a_task_dependency_names_its_own_main_container() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
    dependencies:
      - build-env
"#,
    );

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    let message = result.unwrap_err().to_string();
    assert!(message.contains("Task 'test'"), "message: {message}");
    assert!(
        message.contains("both the main task container (via 'run') and a task-level dependency"),
        "message: {message}"
    );
}

#[test]
fn parses_task_customise() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
  queue:
    image: redis:7-alpine
tasks:
  test:
    run:
      container: build-env
    dependencies:
      - queue
    customise:
      queue:
        environment:
          FOO: bar
        ports:
          - 6543:6543
        working_directory: /custom
"#,
    );

    let task = config.tasks.get("test").unwrap();
    let customisation = task.customise.as_ref().unwrap().get("queue").unwrap();
    assert_eq!(
        customisation.environment.as_ref().unwrap().get("FOO"),
        Some(&"bar".to_string())
    );
    assert_eq!(customisation.ports.as_ref().unwrap().len(), 1);
    assert_eq!(customisation.working_directory.as_deref(), Some("/custom"));
}

#[test]
fn load_errors_when_customise_targets_the_main_task_container() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
    customise:
      build-env:
        working_directory: /custom
"#,
    );

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    assert!(format!("{:#}", result.unwrap_err())
        .contains("Cannot apply customisations to main task container 'build-env'"));
}

#[test]
fn customise_targeting_a_container_outside_the_tasks_graph_is_rejected() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
  unrelated:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
    customise:
      unrelated:
        working_directory: /custom
"#,
    );

    // The rule's own function rather than the expression pass it used to
    // live in: membership walks container `dependencies`, which `extends`
    // can supply, so it runs after inheritance.
    let result = reject_customisations_outside_the_task_graph(&config);

    assert!(format!("{:#}", result.unwrap_err()).contains(
        "Task 'test' has customisations for container 'unrelated', but the container \
             'unrelated' will not be started as part of the task"
    ));
}

#[test]
fn load_allows_customise_for_a_task_level_dependency() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
  queue:
    image: redis:7-alpine
tasks:
  test:
    run:
      container: build-env
    dependencies:
      - queue
    customise:
      queue:
        working_directory: /custom
"#,
    );

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    assert!(result.is_ok(), "{:?}", result.unwrap_err());
}

#[test]
fn parses_build_directory_and_build_args() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    build_directory: ./docker
    build_args:
      VERSION: "1.2.3"
tasks: {}
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.build_directory.as_deref(), Some("./docker"));
    assert_eq!(container.build_args.as_ref().unwrap()["VERSION"], "1.2.3");
}

#[test]
fn parses_dockerfile_and_build_target() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    build_directory: ./docker
    dockerfile: docker/Dockerfile.prod
    build_target: builder
tasks: {}
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(
        container.dockerfile.as_deref(),
        Some("docker/Dockerfile.prod")
    );
    assert_eq!(container.build_target.as_deref(), Some("builder"));
}

#[test]
fn dockerfile_and_build_target_default_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    build_directory: ./docker
tasks: {}
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.dockerfile, None);
    assert_eq!(container.build_target, None);
}

#[test]
fn parses_container_and_run_working_directory() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    working_directory: /app
tasks:
  test:
    run:
      container: build-env
      command: echo hi
      working_directory: /app/subdir
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.working_directory.as_deref(), Some("/app"));
    let task = config.tasks.get("test").unwrap();
    assert_eq!(
        task.run.as_ref().unwrap().working_directory.as_deref(),
        Some("/app/subdir")
    );
}

#[test]
fn working_directory_defaults_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.working_directory, None);
    let task = config.tasks.get("test").unwrap();
    assert_eq!(task.run.as_ref().unwrap().working_directory, None);
}

#[test]
fn yaml_anchors_aliases_and_merge_keys_are_resolved() {
    // Not a Ratect-specific feature to implement — anchors (`&name`),
    // aliases (`*name`), and merge keys (`<<:`) are core YAML syntax, so
    // any spec-compliant parser (including `noyalib`) resolves them
    // before Ratect's own `Deserialize` impls ever see the document.
    // Locked in here as a regression test rather than left as an
    // untested assumption, since a future parser swap could plausibly
    // regress it silently.
    let config = parse(
        r#"
project_name: demo
containers:
  build-env: &base
    image: alpine:3.18
    environment:
      SHARED_VAR: shared-value
  other-env:
    <<: *base
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let base = config.containers.get("build-env").unwrap();
    let merged = config.containers.get("other-env").unwrap();
    assert_eq!(merged.image, base.image);
    assert_eq!(merged.environment, base.environment);
    assert_eq!(
        merged.environment.as_ref().unwrap().get("SHARED_VAR"),
        Some(&"shared-value".to_string())
    );
}

/// Batect's *extensions*: a top-level key starting with `.` exists only to
/// hold an anchor and is ignored, so a config that factors shared values
/// out that way loads rather than being rejected as an unknown field. Goes
/// through `parse_yaml_config_file` (not the `parse` helper) because
/// stripping happens there. Real-world shape, from a Batect bundle: the
/// extension is aliased into a *second* extension, which is then merged
/// into a container — so it also proves the anchors are resolved before the
/// extension keys are dropped.
#[test]
fn top_level_extension_keys_are_ignored() {
    let dir = unique_temp_dir();
    let path = dir.join("batect-bundle.yml");
    std::fs::write(
        &path,
        r#"
.aws-environment: &aws-environment
  AWS_REGION: eu-west-2

.terraform-environment: &terraform-environment
  <<: *aws-environment
  COMPONENT: infra

project_name: demo
containers:
  terraform:
    image: alpine:3.18
    environment:
      <<: *terraform-environment
      EXTRA: yes
tasks: {}
"#,
    )
    .unwrap();

    let file = parse_yaml_config_file(&path, &format!("{path:?}"), None)
        .expect("extensions should be ignored, not rejected");
    let environment = file.containers["terraform"].environment.as_ref().unwrap();
    assert_eq!(environment.get("AWS_REGION").unwrap(), "eu-west-2");
    assert_eq!(environment.get("COMPONENT").unwrap(), "infra");
    assert_eq!(environment.get("EXTRA").unwrap(), "yes");

    std::fs::remove_dir_all(&dir).ok();
}

/// Only *top-level* keys are extensions, matching kaml's own rule — a
/// `.`-prefixed key anywhere else is still an unknown field, so a typo
/// nested inside a container isn't silently swallowed.
#[test]
fn a_dot_prefixed_key_below_the_top_level_is_still_rejected() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  app:\n    image: alpine\n    .oops: x\ntasks: {}\n",
    )
    .unwrap();
    let message = format!(
        "{:#}",
        parse_yaml_config_file(&path, &format!("{path:?}"), None).unwrap_err()
    );
    assert!(
        message.contains("unknown field: .oops") && message.contains("line 5, column"),
        "{message}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// The full error chain `parse_yaml_config_file` gives for `yaml`, written
/// to a file first — the deserialization tests on `try_parse` bypass that
/// function, so a location assertion made with them would pass against a
/// path that drops locations (#415).
fn yaml_config_file_error(yaml: &str) -> String {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(&path, yaml).unwrap();
    let message = format!(
        "{:#}",
        parse_yaml_config_file(&path, &format!("{path:?}"), None).unwrap_err()
    );
    std::fs::remove_dir_all(&dir).ok();
    message
}

/// Every error the deserializer raises for a YAML config file says where
/// the bad value is — its line, column and YAML path in the file as
/// written (#415). The cases below are the error kinds the deserializer
/// raises: a custom validation (a port range), a type mismatch, a scalar-only
/// map's null, an unknown field (at the top level, in a derived struct, in
/// a hand-written visitor's mapping) and a missing field. An unknown
/// field's location is its entry's — the column is the value's — and its
/// path names the key; a missing field's is the mapping's.
#[test]
fn a_malformed_port_in_a_second_entry_is_located() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   ports:\n\
         \x20     - local: 1\n\
         \x20       container: 2\n\
         \x20     - local: '1-a'\n\
         \x20       container: 3\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("line 8, column 16")
            && message.contains("containers.app.ports[1].local: Port range '1-a' is invalid"),
        "{message}"
    );
}

#[test]
fn a_sequence_where_a_string_is_expected_is_located() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image:\n\
         \x20     - alpine\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("line 5, column 7") && message.contains("containers.app.image: "),
        "{message}"
    );
}

#[test]
fn a_null_environment_value_is_located() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   environment:\n\
         \x20     THING:\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("line 6, column 12")
            && message.contains("containers.app.environment.THING: "),
        "{message}"
    );
}

/// A null that is refused says so, whatever kind of value it stands in
/// for: a string, a value only a hand-written visitor reads (a size, or a
/// volume, port or device entry), a capability or a flag. Its path names
/// the field and the container it belongs to (#542).
#[test]
fn a_refused_null_says_it_is_null_at_its_path() {
    for (entry, path) in [
        (
            "environment: {THING: ~}",
            "containers.app.environment.THING",
        ),
        ("shm_size: ~", "containers.app.shm_size"),
        ("labels: {team: ~}", "containers.app.labels.team"),
        ("dependencies: [~]", "containers.app.dependencies[0]"),
        ("volumes: [~]", "containers.app.volumes[0]"),
        ("ports: [~]", "containers.app.ports[0]"),
        ("devices: [~]", "containers.app.devices[0]"),
        (
            "capabilities_to_add: [~]",
            "containers.app.capabilities_to_add[0]",
        ),
        (
            "capabilities_to_drop: [~]",
            "containers.app.capabilities_to_drop[0]",
        ),
        (
            "run_as_current_user: {enabled: ~}",
            "containers.app.run_as_current_user.enabled",
        ),
    ] {
        let message = yaml_config_file_error(&format!(
            "project_name: demo\n\
             containers:\n\
             \x20 app:\n\
             \x20   image: alpine\n\
             \x20   {entry}\n\
             tasks: {{}}\n"
        ));
        assert!(
            message.contains(&format!("{path}: invalid type: null, expected ")),
            "{entry}: {message}"
        );
    }
}

/// A refused null in a task names the task, and whether it sits under the
/// task's `run` (#542).
#[test]
fn a_refused_null_in_a_task_says_it_is_null_at_its_path() {
    for (entry, path) in [
        (
            "run: {container: app, environment: {THING: ~}}",
            "tasks.build.run.environment.THING",
        ),
        ("prerequisites: [~]", "tasks.build.prerequisites[0]"),
    ] {
        let message = yaml_config_file_error(&format!(
            "project_name: demo\n\
             containers:\n\
             \x20 app:\n\
             \x20   image: alpine\n\
             tasks:\n\
             \x20 build:\n\
             \x20   {entry}\n"
        ));
        assert!(
            message.contains(&format!("{path}: invalid type: null, expected ")),
            "{entry}: {message}"
        );
    }
}

/// A null rejected in an included YAML file is reported against that file,
/// whichever format the project is — a native project can include a `.yml`
/// (#542).
#[tokio::test]
async fn a_refused_null_in_an_included_file_names_the_file_and_its_path() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("containers.yml"),
        "containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   shm_size: ~\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ninclude:\n  - containers.yml\ntasks: {}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [{ path = \"containers.yml\" }]\n",
    )
    .unwrap();

    for message in [
        format!(
            "{:#}",
            load_project(&dir.join("batect.yml"), &LoadOutput::default())
                .await
                .unwrap_err()
        ),
        format!(
            "{:#}",
            load_project_native(
                &dir.join("ratect.toml"),
                running_0_12(),
                &LoadOutput::default()
            )
            .await
            .unwrap_err()
        ),
    ] {
        assert!(
            message.contains("Failed to parse config file")
                && message.contains("containers.yml")
                && message.contains("containers.app.shm_size: invalid type: null, expected "),
            "{message}"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Refusing a null where a string, flag, number or enum is read leaves
/// every null that meant "left out" still meaning it (#397's recorded
/// divergence), including on fields of those types.
#[test]
fn a_null_that_loaded_as_left_out_still_does() {
    let config = parse(
        "project_name: demo\n\
         forbid_telemetry: ~\n\
         config_variables:\n\
         \x20 var:\n\
         \x20   default: ~\n\
         \x20   description: ~\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   volumes: ~\n\
         \x20   ports: ~\n\
         \x20   environment: ~\n\
         \x20   health_check: ~\n\
         \x20   run_as_current_user: ~\n\
         \x20   privileged: ~\n\
         \x20   image_pull_policy: ~\n\
         \x20 db:\n\
         \x20   image: alpine\n\
         \x20   health_check: {retries: ~}\n\
         tasks:\n\
         \x20 build:\n\
         \x20   prerequisites: ~\n\
         \x20   dependencies: ~\n\
         \x20   customise: ~\n\
         \x20   run:\n\
         \x20     container: app\n\
         \x20     command: ~\n\
         \x20     working_directory: ~\n",
    );
    let app = &config.containers["app"];
    assert_eq!(app.volumes, None);
    assert_eq!(app.ports, None);
    assert_eq!(app.environment, None);
    assert!(app.health_check.is_none());
    assert!(app.run_as_current_user.is_none());
    assert_eq!(app.privileged, None);
    assert_eq!(app.image_pull_policy, None);
    assert_eq!(
        config.containers["db"]
            .health_check
            .as_ref()
            .unwrap()
            .retries,
        None
    );
    assert_eq!(
        config.config_variables.as_ref().unwrap()["var"].default,
        None
    );
    let task = &config.tasks["build"];
    assert!(task.customise.is_none());
    let run = task.run.as_ref().unwrap();
    assert_eq!(run.command, None);
    assert_eq!(run.working_directory, None);
}

#[test]
fn an_unknown_top_level_key_is_located() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         thing: 1\n\
         containers: {}\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("line 2, column 8") && message.contains("thing: unknown field: thing"),
        "{message}"
    );
}

#[test]
fn an_unknown_key_in_a_container_is_located() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   not_a_real_field: x\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("line 5, column 23")
            && message.contains("containers.app.not_a_real_field: unknown field: not_a_real_field"),
        "{message}"
    );
}

#[test]
fn an_unknown_key_in_an_expanded_volume_mount_is_located() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   volumes:\n\
         \x20     - local: .\n\
         \x20       container: /code\n\
         \x20       something_else: x\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("line 8, column 25")
            && message.contains(
                "containers.app.volumes[0].something_else: unknown field: something_else"
            ),
        "{message}"
    );
}

/// A task `run` port in object form, with `container` missing, then with
/// `local` missing — both located at the mapping they're about — then with
/// a key that isn't a field, located at that key's entry.
#[test]
fn a_run_port_missing_a_field_or_holding_an_unknown_one_is_located() {
    let run_port = |entry: &str| {
        yaml_config_file_error(&format!(
            "project_name: demo\n\
             containers:\n\
             \x20 app:\n\
             \x20   image: alpine\n\
             tasks:\n\
             \x20 t:\n\
             \x20   run:\n\
             \x20     container: app\n\
             \x20     ports:\n\
             \x20       - {entry}\n"
        ))
    };
    for (entry, location, expected) in [
        (
            "local: 1",
            "line 10, column 11",
            "tasks.t.run.ports[0]: missing field: container",
        ),
        (
            "container: 1",
            "line 10, column 11",
            "tasks.t.run.ports[0]: missing field: local",
        ),
        (
            "local: 1\n          container: 2\n          something_else: 3",
            "line 12, column 27",
            "tasks.t.run.ports[0].something_else: unknown field: something_else",
        ),
    ] {
        let message = run_port(entry);
        assert!(
            message.contains(location) && message.contains(expected),
            "{entry}: {message}"
        );
    }
}

/// Dropping the top-level extension entries doesn't shift a line number:
/// the location names the line of the file as the user wrote it, with the
/// extensions (and their anchors, resolved before anything is dropped)
/// still counted.
#[test]
fn extension_entries_before_a_malformed_field_do_not_shift_its_line() {
    let message = yaml_config_file_error(
        ".common: &common\n\
         \x20 AWS_REGION: eu-west-2\n\
         .more: &more\n\
         \x20 <<: *common\n\
         project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   environment:\n\
         \x20     <<: *more\n\
         \x20   ports:\n\
         \x20     - local: zz\n\
         \x20       container: 1\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("line 12, column 16")
            && message.contains("containers.app.ports[0].local: Port range 'zz' is invalid"),
        "{message}"
    );
}

#[test]
fn a_yaml_syntax_error_is_located() {
    let message = yaml_config_file_error("project_name: demo\ncontainers:\n  app: [unclosed\n");
    assert!(
        message.contains("line ") && message.contains(", column "),
        "{message}"
    );
}

/// Reading the file straight from text, rather than through a
/// `noyalib::Value`, keeps noyalib's guard against two distinct keys that
/// read as the same string — `1` and `"1"` — so the second still can't
/// silently replace the first (#415's change of parse path).
#[test]
fn keys_colliding_after_string_conversion_are_still_rejected() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   environment:\n\
         \x20     1: a\n\
         \x20     \"1\": b\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("collide") && message.contains("line 7, column 7"),
        "{message}"
    );
}

/// An object-form entry's present key must hold a value: a null `options`
/// isn't read as leaving it out. Pinned when the visitors that read these
/// entries moved to derived structs for #415.
#[test]
fn an_object_form_entry_rejects_a_null() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   devices:\n\
         \x20     - local: /dev/a\n\
         \x20       container: /dev/b\n\
         \x20       options: ~\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("containers.app.devices[0].options: "),
        "{message}"
    );
}

/// A null on a *required* object-form field is rejected too, as a value of
/// the wrong type rather than read as the field being left out — pinned
/// when those fields became plain types in the derived structs for #415.
#[test]
fn an_object_form_entry_rejects_a_null_required_field() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   ports:\n\
         \x20     - local: ~\n\
         \x20       container: 1\n\
         tasks: {}\n",
    );
    assert!(
        message.contains("line 6, column 16")
            && message.contains("containers.app.ports[0].local: invalid type"),
        "{message}"
    );
}

/// An included file's error names the include's own path and the location
/// inside *that* file.
#[tokio::test]
async fn an_error_in_an_included_file_is_located_in_the_include() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("containers.yml"),
        "containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   ports:\n\
         \x20     - local: zz\n\
         \x20       container: 1\n",
    )
    .unwrap();
    let config_path = dir.join("batect.yml");
    std::fs::write(
        &config_path,
        "project_name: demo\ninclude:\n  - containers.yml\ntasks: {}\n",
    )
    .unwrap();

    let message = format!(
        "{:#}",
        load_project(&config_path, &LoadOutput::default())
            .await
            .unwrap_err()
    );
    assert!(
        message.contains("containers.yml")
            && message.contains("line 5, column 16")
            && message.contains("containers.app.ports[0].local: Port range 'zz' is invalid"),
        "{message}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A key given twice in one mapping of a config file is refused, naming
/// the key and its line, wherever it sits — rather than the last value
/// silently winning, which changed which definition ran (#372).
#[test]
fn a_repeated_key_in_a_config_file_is_refused_naming_it() {
    let container = "containers:\n  app:\n    image: alpine\n";
    let task = "tasks:\n  t:\n    run:\n      container: app\n";
    for (key, line, yaml) in [
        (
            "project_name",
            "line 2",
            format!("project_name: first\nproject_name: demo\n{container}tasks: {{}}\n"),
        ),
        (
            "t",
            "line 8",
            format!(
                "project_name: demo\n{container}tasks:\n  t:\n    description: first\n  t:\n    description: second\n"
            ),
        ),
        (
            "app",
            "line 5",
            "project_name: demo\ncontainers:\n  app:\n    image: busybox\n  app:\n    image: alpine\ntasks: {}\n"
                .to_string(),
        ),
        (
            "v",
            "line 5",
            "project_name: demo\nconfig_variables:\n  v:\n    default: one\n  v:\n    default: two\ntasks: {}\n"
                .to_string(),
        ),
        (
            "THING",
            "line 7",
            "project_name: demo\ncontainers:\n  app:\n    image: alpine\n    environment:\n      THING: first\n      THING: second\ntasks: {}\n"
                .to_string(),
        ),
        (
            "RT",
            "line 11",
            format!(
                "project_name: demo\n{container}{task}      environment:\n        RT: first\n        RT: second\n"
            ),
        ),
        (
            "image",
            "line 5",
            "project_name: demo\ncontainers:\n  app:\n    image: busybox\n    image: alpine\ntasks: {}\n"
                .to_string(),
        ),
        (
            "container",
            "line 8",
            "project_name: demo\n\
             containers:\n\
             \x20 app:\n\
             \x20   image: alpine\n\
             \x20   volumes:\n\
             \x20     - local: .\n\
             \x20       container: /first\n\
             \x20       container: /second\n\
             tasks: {}\n"
                .to_string(),
        ),
    ] {
        let message = yaml_config_file_error(&yaml);
        assert!(
            message.contains("Failed to parse config file")
                && message.contains(&format!("duplicate key \"{key}\""))
                && message.contains(&format!("{line}, column")),
            "{key}: {message}"
        );
    }
}

/// A repeat inside an included file fails the whole project, naming that
/// file.
#[tokio::test]
async fn a_repeated_key_in_an_included_file_fails_the_project() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("containers.yml"),
        "containers:\n  app:\n    image: busybox\n  app:\n    image: alpine\n",
    )
    .unwrap();
    let config_path = dir.join("batect.yml");
    std::fs::write(
        &config_path,
        "project_name: demo\ninclude:\n  - containers.yml\ntasks: {}\n",
    )
    .unwrap();

    let message = format!(
        "{:#}",
        load_project(&config_path, &LoadOutput::default())
            .await
            .unwrap_err()
    );
    assert!(
        message.contains("containers.yml") && message.contains("duplicate key \"app\""),
        "{message}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// What a repeat is not: a container key set beside `<<: *base` overrides
/// the merged one (the local value kept, as in kaml), the same key in two
/// mappings is two keys, so are `t` and `T`, and an end-of-line comment is
/// no part of a value.
#[test]
fn a_merged_override_two_mappings_and_two_cases_are_not_repeats() {
    let config = parse(
        "project_name: p # eol\n\
         containers:\n\
         \x20 base: &base\n\
         \x20   image: alpine:3.18\n\
         \x20   environment:\n\
         \x20     THING: base\n\
         \x20 other:\n\
         \x20   <<: *base\n\
         \x20   image: alpine:3.20\n\
         \x20   environment:\n\
         \x20     THING: other\n\
         tasks:\n\
         \x20 t:\n\
         \x20   run:\n\
         \x20     container: base\n\
         \x20 T:\n\
         \x20   run:\n\
         \x20     container: other\n",
    );
    assert_eq!(config.project_name, "p");
    assert_eq!(
        config.containers["other"].image.as_deref(),
        Some("alpine:3.20")
    );
    assert_eq!(
        config.containers["base"].image.as_deref(),
        Some("alpine:3.18")
    );
    assert_eq!(
        config.containers["other"].environment.as_ref().unwrap()["THING"],
        "other"
    );
    assert_eq!(
        config.containers["base"].environment.as_ref().unwrap()["THING"],
        "base"
    );
    assert!(config.tasks.contains_key("t") && config.tasks.contains_key("T"));
}

#[test]
fn parses_container_and_run_command() {
    let config = parse(
        r#"
project_name: demo
containers:
  database:
    image: postgres:16
    command: postgres -c max_connections=200
tasks:
  test:
    run:
      container: database
      command: echo hi
"#,
    );

    let container = config.containers.get("database").unwrap();
    assert_eq!(
        container.command.as_deref(),
        Some("postgres -c max_connections=200")
    );
    let task = config.tasks.get("test").unwrap();
    assert_eq!(
        task.run.as_ref().unwrap().command.as_deref(),
        Some("echo hi")
    );
}

#[test]
fn container_command_defaults_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  database:
    image: postgres:16
tasks:
  test:
    run:
      container: database
"#,
    );

    let container = config.containers.get("database").unwrap();
    assert_eq!(container.command, None);
}

#[test]
fn parses_container_and_run_entrypoint() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    entrypoint: /bin/sh -c
tasks:
  test:
    run:
      container: build-env
      command: echo hi
      entrypoint: /bin/bash -c
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.entrypoint.as_deref(), Some("/bin/sh -c"));
    let task = config.tasks.get("test").unwrap();
    assert_eq!(
        task.run.as_ref().unwrap().entrypoint.as_deref(),
        Some("/bin/bash -c")
    );
}

#[test]
fn entrypoint_defaults_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.entrypoint, None);
    let task = config.tasks.get("test").unwrap();
    assert_eq!(task.run.as_ref().unwrap().entrypoint, None);
}

#[test]
fn parses_labels() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    labels:
      com.example.owner: platform-team
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(
        container.labels,
        Some(HashMap::from([(
            "com.example.owner".to_string(),
            "platform-team".to_string()
        )]))
    );
}

#[test]
fn labels_defaults_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.labels, None);
}

#[test]
fn parses_capabilities_to_add_and_drop() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    capabilities_to_add:
      - NET_ADMIN
      - SYS_PTRACE
    capabilities_to_drop:
      - CHOWN
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(
        container.capabilities_to_add,
        Some(HashSet::from([Capability::NetAdmin, Capability::SysPtrace]))
    );
    assert_eq!(
        container.capabilities_to_drop,
        Some(HashSet::from([Capability::Chown]))
    );
}

#[test]
fn parses_capabilities_missing_from_batects_own_stale_list() {
    // BPF/CHECKPOINT_RESTORE/PERFMON, added to Docker in 20.10 — after
    // Batect's own Capability enum was last updated. See the doc
    // comment on `Capability` for why this is a deliberate superset,
    // not a strict Batect port.
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    capabilities_to_add:
      - BPF
      - CHECKPOINT_RESTORE
      - PERFMON
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(
        container.capabilities_to_add,
        Some(HashSet::from([
            Capability::Bpf,
            Capability::CheckpointRestore,
            Capability::Perfmon,
        ]))
    );
}

#[test]
fn capabilities_default_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.capabilities_to_add, None);
    assert_eq!(container.capabilities_to_drop, None);
}

#[test]
fn parses_privileged() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    privileged: true
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.privileged, Some(true));
}

#[test]
fn privileged_defaults_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.privileged, None);
}

#[test]
fn parse_byte_size_handles_batects_own_format() {
    assert_eq!(parse_byte_size("0"), Ok(0));
    assert_eq!(parse_byte_size("128"), Ok(128));
    assert_eq!(parse_byte_size("128b"), Ok(128));
    assert_eq!(parse_byte_size("128B"), Ok(128));
    assert_eq!(parse_byte_size("128k"), Ok(128 * 1024));
    assert_eq!(parse_byte_size("128K"), Ok(128 * 1024));
    assert_eq!(parse_byte_size("128m"), Ok(128 * 1024 * 1024));
    assert_eq!(parse_byte_size("1g"), Ok(1024 * 1024 * 1024));
    // Trimmed, though Batect isn't: a divergence kept under ADR 0013 rule 2.
    assert_eq!(parse_byte_size(" 128m "), Ok(128 * 1024 * 1024));
}

#[test]
fn parse_byte_size_rejects_invalid_input() {
    assert!(parse_byte_size("").is_err());
    assert!(parse_byte_size("m").is_err());
    assert!(parse_byte_size("128x").is_err());
    assert!(parse_byte_size("-128m").is_err());
    assert!(parse_byte_size("128m b").is_err());
}

#[test]
fn parses_shm_size_as_a_batect_style_string() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    shm_size: 128m
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.shm_size, Some(128 * 1024 * 1024));
}

#[test]
fn parses_shm_size_as_a_plain_integer() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    shm_size: 268435456
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.shm_size, Some(268435456));
}

#[test]
fn shm_size_defaults_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.shm_size, None);
}

#[test]
fn an_invalid_shm_size_string_is_rejected() {
    let yaml = r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    shm_size: not-a-size
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#;
    let result: Result<Config, _> = crate::yaml::from_str(yaml);
    let message = result.unwrap_err().to_string();
    assert!(
        message.contains(
            "Invalid size 'not-a-size'. It must be in the format '123', '123b', '123k', '123m' \
             or '123g'."
        ),
        "{message}"
    );
}

/// `batect.yml` text with `value` written as a container's `shm_size`.
fn yaml_with_shm_size(value: &str) -> String {
    format!(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   shm_size: {value}\n\
         tasks: {{}}\n"
    )
}

/// Docker refuses a negative `/dev/shm` size when it creates the container,
/// so a YAML integer below zero is refused when the file loads, as Batect
/// refuses one (its regex has no sign), in the words a malformed size
/// string gets (#375).
#[test]
fn a_negative_shm_size_integer_is_refused_at_its_entry() {
    let message = yaml_config_file_error(&yaml_with_shm_size("-2"));
    assert!(
        message.contains("Invalid size '-2'. It must be in the format")
            && message.contains("containers.app.shm_size: "),
        "{message}"
    );
}

/// Zero isn't negative, however it's spelled.
#[test]
fn a_zero_shm_size_integer_is_accepted() {
    for zero in ["0", "-0"] {
        let config = parse(&yaml_with_shm_size(zero));
        assert_eq!(config.containers["app"].shm_size, Some(0), "{zero}");
    }
}

/// A divergence kept under ADR 0013 rule 2: a YAML integer is read as the
/// number it denotes, whatever its spelling, though Batect's anchored regex
/// sees the text and refuses each of these.
#[test]
fn a_shm_size_integer_is_read_as_the_number_it_denotes() {
    for (written, bytes) in [("+5", 5), ("0x10", 16), ("0o17", 15)] {
        let config = parse(&yaml_with_shm_size(written));
        assert_eq!(config.containers["app"].shm_size, Some(bytes), "{written}");
    }
}

/// A divergence kept under ADR 0013 rule 2: whitespace around a size string
/// is trimmed, though Batect refuses leading whitespace and whitespace after
/// a unit or `b`.
#[test]
fn a_shm_size_string_is_trimmed() {
    let config = parse(&yaml_with_shm_size("' 128m '"));
    assert_eq!(config.containers["app"].shm_size, Some(128 * 1024 * 1024));
}

/// An integer too big for a byte count is refused rather than wrapped to a
/// negative one. Neither format hands one over today — `noyalib` reads it as
/// a float and TOML's integers are 64-bit signed — so it's driven directly.
#[test]
fn a_shm_size_integer_beyond_i64_is_refused() {
    let message = deserialize_shm_size(
        serde::de::value::U64Deserializer::<serde::de::value::Error>::new(u64::MAX),
    )
    .unwrap_err()
    .to_string();
    assert!(
        message.contains("Invalid size '18446744073709551615'."),
        "{message}"
    );
}

/// `ratect.toml` shares the field's reader, so a negative integer is refused
/// there too.
#[test]
fn a_negative_shm_size_integer_is_refused_in_toml() {
    let message = toml::from_str::<ConfigFile>(
        "project_name = \"demo\"\n\
         [containers.app]\n\
         image = \"alpine\"\n\
         shm_size = -2\n",
    )
    .unwrap_err()
    .to_string();
    assert!(message.contains("Invalid size '-2'."), "{message}");
}

#[test]
fn device_mapping_parse_string_handles_batects_own_format() {
    assert_eq!(
        DeviceMapping::parse_string("/dev/sda:/dev/xvda").unwrap(),
        DeviceMapping {
            local: "/dev/sda".to_string(),
            container: "/dev/xvda".to_string(),
            options: None,
        }
    );
    assert_eq!(
        DeviceMapping::parse_string("/dev/sda:/dev/xvda:rwm").unwrap(),
        DeviceMapping {
            local: "/dev/sda".to_string(),
            container: "/dev/xvda".to_string(),
            options: Some("rwm".to_string()),
        }
    );
}

/// The message a malformed `volumes` or `devices` string is refused with —
/// `kind` is `"Volume"` or `"Device"`.
fn invalid_mount_message(kind: &str, value: &str) -> String {
    format!(
        "{kind} mount definition '{value}' is invalid. It must be in the form \
         'local_path:container_path' or 'local_path:container_path:options'."
    )
}

#[test]
fn device_mapping_parse_string_rejects_invalid_input() {
    assert_eq!(
        DeviceMapping::parse_string("").unwrap_err().to_string(),
        "Device mount definition cannot be empty."
    );
    for value in [
        // Batect's own invalid inputs, from its `DeviceMountSpec`.
        "thing:",
        ":thing",
        "thing",
        " ",
        ":",
        "thing:thing:",
        "thing:thing:options:",
        // An options segment that's present but empty — Batect's regex
        // requires at least one character after the second colon (#381).
        "/dev/null:/dev/xnull:",
        "/dev/sda",
        "/dev/sda:/dev/xvda:rwm:extra",
        ":/dev/xvda",
        "/dev/sda:",
    ] {
        assert_eq!(
            DeviceMapping::parse_string(value).unwrap_err().to_string(),
            invalid_mount_message("Device", value),
            "{value}"
        );
    }
}

/// The empty-options refusal happens at load. The value has to be quoted:
/// unquoted, `thing:thing:` is a YAML mapping and never reaches the string
/// parser.
#[tokio::test]
async fn a_string_device_with_an_empty_options_segment_fails_to_load() {
    let dir = unique_temp_dir();
    let config_path = dir.join("batect.yml");
    std::fs::write(
        &config_path,
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   devices:\n\
         \x20     - 'thing:thing:'\n\
         tasks: {}\n",
    )
    .unwrap();

    let message = format!(
        "{:#}",
        load_project(&config_path, &LoadOutput::default())
            .await
            .unwrap_err()
    );
    assert!(
        message.contains(&invalid_mount_message("Device", "thing:thing:")),
        "{message}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// `ratect.toml` shares the string form's parser, so it refuses an empty
/// options segment too, and the error gives the entry's line and column.
#[tokio::test]
async fn a_string_device_with_an_empty_options_segment_fails_to_load_in_toml() {
    let message = format!(
        "{:#}",
        load_native_toml(
            "project_name = \"demo\"\n\
             [containers.app]\n\
             image = \"alpine\"\n\
             devices = [\"thing:thing:\"]\n"
        )
        .await
        .unwrap_err()
    );
    assert!(
        message.contains("line 4, column")
            && message.contains(&invalid_mount_message("Device", "thing:thing:")),
        "{message}"
    );
}

#[test]
fn parses_devices_as_strings_and_objects() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    devices:
      - /dev/sda:/dev/xvda
      - local: /dev/sdb
        container: /dev/xvdb
        options: rwm
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(
        container.devices,
        Some(vec![
            DeviceMapping {
                local: "/dev/sda".to_string(),
                container: "/dev/xvda".to_string(),
                options: None,
            },
            DeviceMapping {
                local: "/dev/sdb".to_string(),
                container: "/dev/xvdb".to_string(),
                options: Some("rwm".to_string()),
            },
        ])
    );
}

#[test]
fn devices_object_form_without_options_keeps_its_paths_as_written() {
    let mut config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    devices:
      - local: ./dev/a
        container: $VAR/b
tasks: {}
"#,
    );

    // Neither path is resolved or evaluated, as in Batect: a relative
    // `local` stays relative and `$VAR` stays literal.
    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            Some("value".to_string())
        })
        .unwrap();

    assert_eq!(
        config.containers["build-env"].devices,
        Some(vec![DeviceMapping {
            local: "./dev/a".to_string(),
            container: "$VAR/b".to_string(),
            options: None,
        }])
    );
}

#[test]
fn devices_object_form_names_a_missing_local_or_container() {
    // `{}` lacks both and names `local`, Batect's order too.
    for (entry, field) in [
        ("{container: /dev/b}", "local"),
        ("{local: /dev/a}", "container"),
        ("{}", "local"),
    ] {
        let yaml = format!(
            "project_name: demo\ncontainers:\n  build-env:\n    image: alpine:3.18\n    \
             devices:\n      - {entry}\ntasks: {{}}\n"
        );
        let message = format!("{:#}", try_parse(&yaml).unwrap_err());
        assert!(
            message.contains(&format!("missing field: {field}")),
            "{entry}: {message}"
        );
    }
}

#[test]
fn devices_defaults_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.devices, None);
}

/// One ulimit entry, parsed the only way one can now be written — the
/// object form, in a native file (ratect#214 removed the compact string,
/// which had no legal home once native fields became TOML-only).
fn parse_ulimit(entry: &str) -> Result<Ulimit> {
    toml::from_str::<Ulimit>(entry).map_err(anyhow::Error::from)
}

#[test]
fn a_ulimit_sets_both_limits_when_hard_is_omitted() {
    assert_eq!(
        parse_ulimit(
            r#"name = "nofile"
soft = 1024
hard = 2048"#
        )
        .unwrap(),
        Ulimit {
            name: UlimitResource::Nofile,
            soft: 1024,
            hard: 2048,
        }
    );
    // One value sets both limits, matching `docker run --ulimit name=limit`.
    assert_eq!(
        parse_ulimit(
            r#"name = "nproc"
soft = 512"#
        )
        .unwrap(),
        Ulimit {
            name: UlimitResource::Nproc,
            soft: 512,
            hard: 512,
        }
    );
    // -1 is Docker's own "unlimited".
    assert_eq!(
        parse_ulimit(
            r#"name = "core"
soft = -1
hard = -1"#
        )
        .unwrap(),
        Ulimit {
            name: UlimitResource::Core,
            soft: -1,
            hard: -1,
        }
    );
}

/// Docker's own soft-below-hard rule, including its -1 handling: an
/// unlimited hard limit permits any soft limit, but an unlimited soft limit
/// under a finite hard one does not. Checked here because the daemon
/// doesn't check it — such a pair reaches the runtime and fails there,
/// naming a number rather than the field you wrote.
#[test]
fn a_ulimit_soft_limit_above_its_hard_limit_is_rejected() {
    assert!(parse_ulimit("name = \"nofile\"\nsoft = 2048\nhard = 1024").is_err());
    assert!(parse_ulimit("name = \"nofile\"\nsoft = -1\nhard = 1024").is_err());
    assert_eq!(
        parse_ulimit("name = \"nofile\"\nsoft = 1024\nhard = -1").unwrap(),
        Ulimit {
            name: UlimitResource::Nofile,
            soft: 1024,
            hard: -1,
        }
    );
}

/// The object form is the only form: a container's `ulimits` may only be
/// written in a native file, where objects are canonical (ratect#214).
#[tokio::test]
async fn parses_ulimits_as_objects() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.build-env]
image = "alpine:3.18"
ulimits = [
    { name = "nofile", soft = 1024, hard = 2048 },
    { name = "nproc", soft = 512, hard = 1024 },
    { name = "core", soft = 0 },
]

[tasks.test]
run = { container = "build-env", command = "echo hi" }
"#,
    )
    .await
    .unwrap();

    assert_eq!(
        project.config.containers["build-env"].ulimits,
        Some(vec![
            Ulimit {
                name: UlimitResource::Nofile,
                soft: 1024,
                hard: 2048,
            },
            Ulimit {
                name: UlimitResource::Nproc,
                soft: 512,
                hard: 1024,
            },
            Ulimit {
                name: UlimitResource::Core,
                soft: 0,
                hard: 0,
            },
        ])
    );
}

/// The resource name is checked when the file loads, against the set
/// `docker run --ulimit` documents — the same treatment `capabilities_to_add`
/// gets, and for the same reason. Docker's own API doesn't check it: an
/// unknown name is accepted at container *creation* and only fails when the
/// container starts, as `wrong rlimit value: RLIMIT_BOGUS` out of runc.
#[test]
fn an_unknown_ulimit_resource_is_rejected() {
    let error = parse_ulimit("name = \"bogus\"\nsoft = 10")
        .expect_err("'bogus' is not a resource Docker supports")
        .to_string();
    assert!(
        error.contains("bogus") && error.contains("nofile"),
        "the error should name the unknown resource and the accepted ones: {error}"
    );
}

/// `as` is the one name Docker deliberately does *not* support (its own
/// documentation calls it deprecated, and `go-units` has it commented out
/// as unusable with the way Docker initializes a container), so it isn't
/// accepted here either.
#[test]
fn the_deprecated_as_resource_is_not_accepted() {
    assert!(parse_ulimit("name = \"as\"\nsoft = 10").is_err());
}

/// Every name `docker run --ulimit` documents round-trips: parsed from its
/// own spelling, and rendered back as exactly what Docker's API expects.
#[test]
fn every_documented_ulimit_resource_parses_and_renders_unchanged() {
    for name in [
        "core",
        "cpu",
        "data",
        "fsize",
        "locks",
        "memlock",
        "msgqueue",
        "nice",
        "nofile",
        "nproc",
        "rss",
        "rtprio",
        "rttime",
        "sigpending",
        "stack",
    ] {
        let ulimit = parse_ulimit(&format!("name = \"{name}\"\nsoft = 1"))
            .unwrap_or_else(|error| panic!("'{name}' should be an accepted resource: {error}"));
        assert_eq!(ulimit.name.as_str(), name);
    }
}

#[test]
fn ulimits_defaults_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.ulimits, None);
}

#[test]
fn parses_enable_init_process() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    enable_init_process: true
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.enable_init_process, Some(true));
}

#[test]
fn enable_init_process_defaults_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.enable_init_process, None);
}

#[test]
fn parses_log_driver_and_log_options() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    log_driver: json-file
    log_options:
      max-size: 10m
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.log_driver.as_deref(), Some("json-file"));
    assert_eq!(container.log_options.as_ref().unwrap()["max-size"], "10m");
}

#[test]
fn log_driver_and_log_options_default_to_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.log_driver, None);
    assert_eq!(container.log_options, None);
}

#[test]
fn parses_image_pull_policy() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    image_pull_policy: Always
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.image_pull_policy, Some(ImagePullPolicy::Always));
}

#[test]
fn image_pull_policy_defaults_to_none_which_means_if_not_present() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(container.image_pull_policy, None);
    assert_eq!(
        container.image_pull_policy.unwrap_or_default(),
        ImagePullPolicy::IfNotPresent
    );
}

#[test]
fn an_unknown_image_pull_policy_is_rejected() {
    let yaml = r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    image_pull_policy: WheneverIFeelLikeIt
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#;
    let result: Result<Config, _> = crate::yaml::from_str(yaml);
    assert!(result.is_err());
}

#[test]
fn an_unknown_capability_name_is_rejected() {
    let yaml = r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    capabilities_to_add:
      - NOT_A_REAL_CAPABILITY
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#;
    let result: Result<Config, _> = crate::yaml::from_str(yaml);
    assert!(result.is_err());
}

#[test]
fn parses_build_secrets_environment_and_path_variants() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    build_directory: ./docker
    build_secrets:
      token:
        environment: TOKEN
      cert:
        path: ./cert.pem
tasks: {}
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    let secrets = container.build_secrets.as_ref().unwrap();
    assert_eq!(
        secrets["token"],
        BuildSecret::Environment("TOKEN".to_string())
    );
    assert_eq!(secrets["cert"], BuildSecret::Path("./cert.pem".to_string()));
}

#[test]
fn build_secret_with_both_environment_and_path_is_rejected() {
    let err = try_parse(
        r#"
project_name: demo
containers:
  build-env:
    build_directory: ./docker
    build_secrets:
      token:
        environment: TOKEN
        path: ./cert.pem
tasks: {}
"#,
    )
    .unwrap_err();

    assert!(format!("{err:#}").contains("either 'environment' or 'path', but both"));
}

#[test]
fn build_secret_with_neither_environment_nor_path_is_rejected() {
    let err = try_parse(
        r#"
project_name: demo
containers:
  build-env:
    build_directory: ./docker
    build_secrets:
      token: {}
tasks: {}
"#,
    )
    .unwrap_err();

    assert!(format!("{err:#}").contains("either 'environment' or 'path', but neither"));
}

#[test]
fn parses_build_ssh_default_agent() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    build_directory: ./docker
    build_ssh:
      - id: default
tasks: {}
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    let agents = container.build_ssh.as_ref().unwrap();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].id, "default");
    assert!(agents[0].paths.is_empty());
}

fn no_host_env(_: &str) -> Option<String> {
    None
}

/// Unwraps a `VolumeMount` expected to be `Local` — most tests only
/// care about the `local`/`container` fields, not the enum wrapper.
fn expect_local(mount: &VolumeMount) -> &LocalVolumeMount {
    match mount {
        VolumeMount::Local(local) => local,
        VolumeMount::Cache(_) => panic!("expected a local volume mount, got a cache mount"),
        VolumeMount::Tmpfs(_) => panic!("expected a local volume mount, got a tmpfs mount"),
    }
}

#[test]
fn volume_mount_parses_two_part_string_as_local() {
    let mount = VolumeMount::parse_string("code:/code").unwrap();
    assert_eq!(
        mount,
        VolumeMount::Local(LocalVolumeMount {
            local: "code".to_string(),
            container: "/code".to_string(),
            options: None,
            compact: true,
        })
    );
}

#[test]
fn volume_mount_parses_three_part_string_with_options_as_local() {
    // Previously left completely unresolved (no interpolation at all —
    // see git history), since the old string-splitting resolver
    // couldn't tell an options suffix apart from a Windows
    // drive-letter host path. `VolumeMount` now separates
    // local/container/options at parse time (mirroring
    // `DeviceMapping::parse_string`), so this is unambiguous — Ratect
    // has no Windows support to preserve the old ambiguity for.
    let mount = VolumeMount::parse_string("code:/code:ro").unwrap();
    assert_eq!(
        mount,
        VolumeMount::Local(LocalVolumeMount {
            local: "code".to_string(),
            container: "/code".to_string(),
            options: Some("ro".to_string()),
            compact: true,
        })
    );
}

#[test]
fn volume_mount_rejects_an_empty_string() {
    assert_eq!(
        VolumeMount::parse_string("").unwrap_err().to_string(),
        "Volume mount definition cannot be empty."
    );
}

#[test]
fn volume_mount_rejects_a_string_with_too_many_colon_separated_parts() {
    assert_eq!(
        VolumeMount::parse_string("C:/data:/code:ro")
            .unwrap_err()
            .to_string(),
        invalid_mount_message("Volume", "C:/data:/code:ro")
    );
}

#[test]
fn volume_mount_rejects_a_string_missing_a_container_path() {
    for value in ["code", "code:"] {
        assert_eq!(
            VolumeMount::parse_string(value).unwrap_err().to_string(),
            invalid_mount_message("Volume", value)
        );
    }
}

#[test]
fn volume_mount_rejects_a_string_missing_a_local_path() {
    assert_eq!(
        VolumeMount::parse_string(":/code").unwrap_err().to_string(),
        invalid_mount_message("Volume", ":/code")
    );
}

/// Batect's regex requires at least one character after the second colon,
/// and its own `VolumeMountSpec` lists `'thing:thing:'` as invalid (#380).
#[test]
fn volume_mount_rejects_a_string_with_an_empty_options_segment() {
    assert_eq!(
        VolumeMount::parse_string("thing:thing:")
            .unwrap_err()
            .to_string(),
        invalid_mount_message("Volume", "thing:thing:")
    );
}

/// The empty-options refusal happens at load. The value has to be quoted:
/// unquoted, `thing:thing:` is a YAML mapping and never reaches the string
/// parser.
#[tokio::test]
async fn a_string_volume_with_an_empty_options_segment_fails_to_load() {
    let dir = unique_temp_dir();
    let config_path = dir.join("batect.yml");
    std::fs::write(
        &config_path,
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine\n\
         \x20   volumes:\n\
         \x20     - 'thing:thing:'\n\
         tasks: {}\n",
    )
    .unwrap();

    let message = format!(
        "{:#}",
        load_project(&config_path, &LoadOutput::default())
            .await
            .unwrap_err()
    );
    assert!(
        message.contains(&invalid_mount_message("Volume", "thing:thing:")),
        "{message}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// `ratect.toml` shares the string form's parser, so it refuses an empty
/// options segment too, and the error gives the entry's line and column.
#[tokio::test]
async fn a_string_volume_with_an_empty_options_segment_fails_to_load_in_toml() {
    let message = format!(
        "{:#}",
        load_native_toml(
            "project_name = \"demo\"\n\
             [containers.app]\n\
             image = \"alpine\"\n\
             volumes = [\"thing:thing:\"]\n"
        )
        .await
        .unwrap_err()
    );
    assert!(
        message.contains("line 4, column")
            && message.contains(&invalid_mount_message("Volume", "thing:thing:")),
        "{message}"
    );
}

#[test]
fn volume_mount_parses_cache_object_form() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    volumes:
      - type: cache
        name: gradle-cache
        container: /root/.gradle
        options: rw
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(
        container.volumes.as_ref().unwrap(),
        &vec![VolumeMount::Cache(CacheVolumeMount {
            name: "gradle-cache".to_string(),
            container: "/root/.gradle".to_string(),
            options: Some("rw".to_string()),
            scope: Default::default(),
        })]
    );
}

/// The rendered cause chain of a config whose one container has the single
/// `volumes` entry `entry` (a YAML flow value), which must fail to parse.
fn volume_entry_error(entry: &str) -> String {
    let yaml = format!(
        "project_name: demo\n\
         containers:\n  build-env:\n    image: alpine:3.18\n    volumes:\n      - {entry}\n\
         tasks: {{}}\n"
    );
    format!("{:#}", try_parse(&yaml).unwrap_err())
}

#[test]
fn volume_mount_cache_object_form_requires_name() {
    let message = volume_entry_error("{type: cache, container: /root/.gradle}");
    assert!(message.contains("missing field: name"), "{message}");
}

#[test]
fn volume_mount_cache_object_form_forbids_local() {
    let message = volume_entry_error(
        "{type: cache, name: gradle-cache, local: /host/path, container: /root/.gradle}",
    );
    assert!(
        message.contains("Field 'local' is not permitted for cache mounts."),
        "{message}"
    );
}

#[test]
fn volume_mount_local_object_form_forbids_name() {
    let message =
        volume_entry_error("{local: /host/path, name: not-allowed-here, container: /code}");
    assert!(
        message.contains("Field 'name' is not permitted for local path mounts."),
        "{message}"
    );
}

#[test]
fn volume_mount_parses_tmpfs_object_form() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    volumes:
      - type: tmpfs
        container: /code/tmp
        options: ro
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(
        container.volumes.as_ref().unwrap(),
        &vec![VolumeMount::Tmpfs(TmpfsVolumeMount {
            container: "/code/tmp".to_string(),
            options: Some("ro".to_string()),
        })]
    );
}

#[test]
fn volume_mount_parses_tmpfs_object_form_without_options() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    volumes:
      - type: tmpfs
        container: /code/tmp
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(
        container.volumes.as_ref().unwrap(),
        &vec![VolumeMount::Tmpfs(TmpfsVolumeMount {
            container: "/code/tmp".to_string(),
            options: None,
        })]
    );
}

#[test]
fn volume_mount_tmpfs_object_form_requires_container() {
    let message = volume_entry_error("{type: tmpfs}");
    assert!(message.contains("missing field: container"), "{message}");
}

#[test]
fn volume_mount_tmpfs_object_form_forbids_local() {
    let message = volume_entry_error("{type: tmpfs, local: /host/path, container: /code/tmp}");
    assert!(
        message.contains("Field 'local' is not permitted for tmpfs mounts."),
        "{message}"
    );
}

#[test]
fn volume_mount_tmpfs_object_form_forbids_name() {
    let message = volume_entry_error("{type: tmpfs, name: not-allowed-here, container: /code/tmp}");
    assert!(
        message.contains("Field 'name' is not permitted for tmpfs mounts."),
        "{message}"
    );
}

#[test]
fn volume_mount_rejects_unknown_type() {
    let message = volume_entry_error("{type: bogus, container: /code/tmp}");
    assert!(
        message.contains(
            "Unknown volume mount type 'bogus'. It must be 'local', 'cache', or 'tmpfs'."
        ),
        "{message}"
    );
}

#[test]
fn volume_mount_local_object_form_requires_local() {
    let message = volume_entry_error("{container: /code}");
    assert!(message.contains("missing field: local"), "{message}");
}

#[test]
fn volume_mount_parses_local_object_form_with_options() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    volumes:
      - local: /host/path
        container: /code
        options: ro
      - type: local
        local: /host/path
        container: /code
        options: ro
tasks: {}
"#,
    );

    let mount = VolumeMount::Local(LocalVolumeMount {
        local: "/host/path".to_string(),
        container: "/code".to_string(),
        options: Some("ro".to_string()),
        compact: false,
    });
    assert_eq!(
        config.containers["build-env"].volumes,
        Some(vec![mount.clone(), mount])
    );
}

#[test]
fn volume_mount_object_form_reports_a_missing_container_before_its_type_rules() {
    // Ratect's own order, a recorded divergence ("Load errors"): don't fix it towards Batect.
    for entry in ["{type: cache}", "{type: blah}"] {
        let message = volume_entry_error(entry);
        assert!(
            message.contains("missing field: container"),
            "{entry}: {message}"
        );
    }
}

#[test]
fn volume_mount_local_object_form_reports_name_before_a_missing_local() {
    // Ratect's own order, a recorded divergence ("Load errors"): don't fix it towards Batect.
    let message = volume_entry_error("{name: n, container: /code}");
    assert!(
        message.contains("Field 'name' is not permitted for local path mounts."),
        "{message}"
    );
}

#[test]
fn volume_mount_cache_object_form_reports_local_before_a_missing_name() {
    // Ratect's own order, a recorded divergence ("Load errors"): don't fix it towards Batect.
    let message = volume_entry_error("{type: cache, local: /host/path, container: /code}");
    assert!(
        message.contains("Field 'local' is not permitted for cache mounts."),
        "{message}"
    );
}

#[test]
fn volume_mount_tmpfs_object_form_reports_local_before_name() {
    // Ratect's own order, a recorded divergence ("Load errors"): don't fix it towards Batect.
    let message = volume_entry_error("{type: tmpfs, local: /host/path, name: n, container: /code}");
    assert!(
        message.contains("Field 'local' is not permitted for tmpfs mounts."),
        "{message}"
    );
}

#[test]
fn volume_mount_object_form_reports_an_unknown_field_before_an_unknown_type() {
    // Ratect's own order, a recorded divergence ("Load errors"): don't fix it towards Batect.
    let message = volume_entry_error("{type: blah, container: /code, thing: z}");
    assert!(message.contains("unknown field: thing"), "{message}");
}

#[test]
fn volume_mount_object_form_rejects_an_unknown_field() {
    let message = volume_entry_error("{local: /host/path, container: /code, thing: z}");
    assert!(message.contains("unknown field: thing"), "{message}");
}

#[test]
fn volume_mount_rejects_an_entry_that_is_neither_string_nor_object() {
    let expected = "a volume mount string ('local_path:container_path[:options]') or an object \
                    with 'local'/'container'/'options'/'name'/'type' fields";
    for (entry, found) in [("[a, b]", "sequence"), ("5", "integer `5`")] {
        let message = volume_entry_error(entry);
        assert!(
            message.contains(&format!("invalid type: {found}, expected {expected}")),
            "{entry}: {message}"
        );
    }
}

#[test]
fn volume_mount_tmpfs_serializes_to_object_form() {
    let mount = VolumeMount::Tmpfs(TmpfsVolumeMount {
        container: "/code/tmp".to_string(),
        options: Some("ro".to_string()),
    });
    let json = serde_json::to_value(&mount).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "type": "tmpfs",
            "container": "/code/tmp",
            "options": "ro",
        })
    );
}

#[test]
fn evaluate_makes_relative_local_volume_host_path_absolute() {
    let mut container = container_with_environment(HashMap::new());
    container.volumes = Some(vec![VolumeMount::Local(LocalVolumeMount {
        local: "code".to_string(),
        container: "/code".to_string(),
        options: None,
        compact: false,
    })]);
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    let VolumeMount::Local(resolved) = &config.containers["build-env"].volumes.as_ref().unwrap()[0]
    else {
        panic!("expected a local volume mount");
    };
    assert_eq!(resolved.local, "/base/code");
}

/// Two spellings of one host path evaluate to the same string, which is what
/// lets the engine collapse them into one bind (ratect#390).
#[test]
fn evaluate_resolves_dot_relative_and_bare_relative_host_paths_alike() {
    let mount = |local: &str| {
        VolumeMount::Local(LocalVolumeMount {
            local: local.to_string(),
            container: "/a".to_string(),
            options: None,
            compact: false,
        })
    };
    let mut container = container_with_environment(HashMap::new());
    container.volumes = Some(vec![mount("./a"), mount("a")]);
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    let volumes = config.containers["build-env"].volumes.as_ref().unwrap();
    assert_eq!(expect_local(&volumes[0]).local, "/base/a");
    assert_eq!(expect_local(&volumes[1]).local, "/base/a");
}

#[test]
fn evaluate_leaves_absolute_local_volume_host_path_unchanged() {
    let mut container = container_with_environment(HashMap::new());
    container.volumes = Some(vec![VolumeMount::Local(LocalVolumeMount {
        local: "/already/absolute".to_string(),
        container: "/code".to_string(),
        options: None,
        compact: false,
    })]);
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    let VolumeMount::Local(resolved) = &config.containers["build-env"].volumes.as_ref().unwrap()[0]
    else {
        panic!("expected a local volume mount");
    };
    assert_eq!(resolved.local, "/already/absolute");
}

#[test]
fn evaluate_interpolates_relative_local_volume_host_path_expression() {
    let mut container = container_with_environment(HashMap::new());
    container.volumes = Some(vec![VolumeMount::Local(LocalVolumeMount {
        local: "<subdir".to_string(),
        container: "/code".to_string(),
        options: None,
        compact: false,
    })]);
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: Some(IndexMap::from([(
            "subdir".to_string(),
            ConfigVariable {
                default: Some("code".to_string()),
                description: None,
            },
        )])),
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    let VolumeMount::Local(resolved) = &config.containers["build-env"].volumes.as_ref().unwrap()[0]
    else {
        panic!("expected a local volume mount");
    };
    assert_eq!(resolved.local, "/base/code");
}

#[test]
fn evaluate_interpolates_absolute_local_volume_host_path_expression_without_prefixing_base_path() {
    // `<project_root` resolving to an absolute path must be used as-is,
    // not treated as a literal relative fragment of `base_path` the way
    // it would be if resolution happened before interpolation.
    let mut container = container_with_environment(HashMap::new());
    container.volumes = Some(vec![VolumeMount::Local(LocalVolumeMount {
        local: "<project_root".to_string(),
        container: "/code".to_string(),
        options: None,
        compact: false,
    })]);
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: Some(IndexMap::from([(
            "project_root".to_string(),
            ConfigVariable {
                default: Some("/abs/root".to_string()),
                description: None,
            },
        )])),
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    let VolumeMount::Local(resolved) = &config.containers["build-env"].volumes.as_ref().unwrap()[0]
    else {
        panic!("expected a local volume mount");
    };
    assert_eq!(resolved.local, "/abs/root");
}

#[test]
fn evaluate_does_not_touch_cache_volume_mounts() {
    let mut container = container_with_environment(HashMap::new());
    container.volumes = Some(vec![VolumeMount::Cache(CacheVolumeMount {
        name: "gradle-cache".to_string(),
        container: "/root/.gradle".to_string(),
        options: None,
        scope: Default::default(),
    })]);
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    assert_eq!(
        config.containers["build-env"].volumes.as_ref().unwrap()[0],
        VolumeMount::Cache(CacheVolumeMount {
            name: "gradle-cache".to_string(),
            container: "/root/.gradle".to_string(),
            options: None,
            scope: Default::default(),
        })
    );
}

/// Evaluates then anchors one host path, as `evaluate_container` does for
/// each.
fn evaluate_path(
    path: &str,
    base_path: &Path,
    host_env: &impl Fn(&str) -> Option<String>,
    config_vars: &HashMap<String, Option<String>>,
    boundary: Option<(&Boundary, &Path)>,
) -> Result<String> {
    let evaluated = evaluate_value("'volumes'", path, host_env, config_vars)?;
    let anchor = Anchor {
        base_path,
        boundary,
        batect_shaped: false,
    };
    Ok(anchor_path(&evaluated, &anchor, HostPathField::Volumes)?
        .display()
        .to_string())
}

#[test]
fn evaluate_path_makes_relative_path_absolute() {
    let resolved = evaluate_path(
        "docker",
        Path::new("/base"),
        &no_host_env,
        &HashMap::new(),
        None,
    )
    .unwrap();
    assert_eq!(resolved, "/base/docker");
}

/// A leading `~` resolves to the host user's home directory rather than
/// being joined onto the config file's directory as a literal — matching
/// Batect's own `PathResolver.resolveHomeDir`, and what a config like
/// `local: ~/.cache/trivy` obviously intends.
#[test]
fn evaluate_path_expands_a_leading_tilde_to_the_home_directory() {
    let home = crate::user::home().unwrap().unwrap();
    for (path, expected) in [
        ("~/.cache/trivy", home.join(".cache/trivy")),
        ("~", home.clone()),
    ] {
        let resolved = evaluate_path(
            path,
            Path::new("/base"),
            &no_host_env,
            &HashMap::new(),
            None,
        )
        .unwrap();
        assert_eq!(resolved, expected.display().to_string(), "for '{path}'");
    }
}

/// An option's path is resolved as Batect's `PathResolver` resolves it
/// (ratect#437): a leading `~` component is the passwd home, and `.` and an
/// interior `..` are removed lexically — so `link/../batect.yml` is
/// `batect.yml`, symlink or not. A leading `..` stays, as Java's
/// `normalize()` keeps it, so `-f ../proj/batect.yml` reaches
/// `project_directory_path` exactly as written (ratect#402). `~user` and a
/// later `~` are left alone.
#[test]
fn resolve_option_path_expands_a_leading_tilde_and_normalises_lexically() {
    let home = crate::user::home().unwrap().unwrap();
    for (given, expected) in [
        ("~/x.yml", home.join("x.yml")),
        ("~", home.clone()),
        ("~/a/../b", home.join("b")),
        ("link/../batect.yml", PathBuf::from("batect.yml")),
        ("./a/./b/", PathBuf::from("a/b")),
        ("../proj/batect.yml", PathBuf::from("../proj/batect.yml")),
        ("../a/b/../c", PathBuf::from("../a/c")),
        ("/a/../../b", PathBuf::from("/b")),
        ("~user/x", PathBuf::from("~user/x")),
        ("a/~/x", PathBuf::from("a/~/x")),
    ] {
        assert_eq!(
            resolve_option_path(Path::new(given)).unwrap(),
            expected,
            "{given}"
        );
    }
}

/// Only a whole leading `~` *component* expands, matching Batect's own
/// component-wise check: `~user` (bash's "another user's home", which
/// Batect doesn't support either) and a `~` anywhere but the front stay
/// literal.
#[test]
fn evaluate_path_leaves_a_tilde_that_is_not_a_leading_component_alone() {
    for (path, expected) in [
        ("~notauser/x", "/base/~notauser/x"),
        ("sub/~/x", "/base/sub/~/x"),
    ] {
        let resolved = evaluate_path(
            path,
            Path::new("/base"),
            &no_host_env,
            &HashMap::new(),
            None,
        )
        .unwrap();
        assert_eq!(resolved, expected, "for '{path}'");
    }
}

#[test]
fn evaluate_path_cleans_dot_components_from_the_joined_path() {
    let resolved = evaluate_path(
        "./docker",
        Path::new("/base"),
        &no_host_env,
        &HashMap::new(),
        None,
    )
    .unwrap();
    assert_eq!(
        resolved, "/base/docker",
        "a leading './' shouldn't survive into the resolved path"
    );
}

#[test]
fn evaluate_path_does_not_join_an_absolute_path_onto_the_base() {
    let resolved = evaluate_path(
        "/already/absolute",
        Path::new("/base"),
        &no_host_env,
        &HashMap::new(),
        None,
    )
    .unwrap();
    assert_eq!(resolved, "/already/absolute");
}

/// An absolute path is cleaned lexically like a relative one, with no
/// containment boundary involved: Batect's `PathResolver` runs
/// `normalize()` on every path, absolute or not (ratect#327).
#[test]
fn evaluate_path_cleans_an_absolute_path() {
    let resolved = evaluate_path(
        "/a/../b/./",
        Path::new("/base"),
        &no_host_env,
        &HashMap::new(),
        None,
    )
    .unwrap();
    assert_eq!(resolved, "/b");
}

#[test]
fn evaluate_path_cleans_an_absolute_path_an_expression_resolves_to() {
    let config_vars = HashMap::from([("root".to_string(), Some("/abs/../root/".to_string()))]);
    let resolved = evaluate_path(
        "<root",
        Path::new("/base"),
        &no_host_env,
        &config_vars,
        None,
    )
    .unwrap();
    assert_eq!(resolved, "/root");
}

#[test]
fn evaluate_path_interpolates_expression_before_resolving() {
    let config_vars = HashMap::from([("project_root".to_string(), Some("/abs/root".to_string()))]);
    let resolved = evaluate_path(
        "<project_root",
        Path::new("/base"),
        &no_host_env,
        &config_vars,
        None,
    )
    .unwrap();
    assert_eq!(resolved, "/abs/root");
}

/// A bundle granted nothing, for the containment checks below — the only
/// interesting case, since `allow_host_paths` waives them outright and
/// [`crate::include_trust`] is where whether it was granted is decided and
/// tested.
fn ungranted_git_boundary() -> Boundary {
    ungranted_git_boundary_at(PathBuf::from("/repo"))
}

/// The same, rooted at a real directory — for the checks below that need a
/// filesystem to plant a symlink in.
fn ungranted_git_boundary_at(repo_dir: PathBuf) -> Boundary {
    Boundary {
        repo_dir,
        bundle: Bundle {
            id: BundleId {
                remote: Remote::from("https://example.com/bundle.git"),
                git_ref: "v1.0.0".to_string(),
            },
            trust: Trust::NONE,
        },
    }
}

#[test]
fn evaluate_path_rejects_a_git_included_containers_absolute_path_outside_both_allowed_roots() {
    let boundary = ungranted_git_boundary();
    let result = evaluate_path(
        "/etc",
        Path::new("/repo/sub"),
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, Path::new("/project"))),
    );
    assert!(format!("{:?}", result.unwrap_err()).contains("escapes both the Git repository"));
}

/// `~` expansion widens what a path can reach, so it must not become a way
/// around the Git-include containment check: a third-party bundle asking
/// for `~/.ssh` resolves to the real home directory and is then rejected
/// for escaping both allowed roots, exactly as a literal `/home/...` would
/// be. (Before expansion existed this was inert — it resolved to a
/// harmless `<repo>/~/.ssh` — so it's newly load-bearing.)
#[test]
fn evaluate_path_rejects_a_git_included_containers_home_directory_path() {
    let boundary = ungranted_git_boundary();
    let result = evaluate_path(
        "~/.ssh",
        Path::new("/repo/sub"),
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, Path::new("/project"))),
    );
    assert!(format!("{:?}", result.unwrap_err()).contains("escapes both the Git repository"));
}

#[test]
fn evaluate_path_rejects_a_git_included_containers_dot_dot_traversal_outside_both_allowed_roots() {
    let boundary = ungranted_git_boundary();
    let result = evaluate_path(
        "../../etc",
        Path::new("/repo/sub"),
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, Path::new("/project"))),
    );
    assert!(format!("{:?}", result.unwrap_err()).contains("escapes both the Git repository"));
}

/// The traversal above written as an *absolute* path, which is the form a
/// bundle can build without knowing anything about the machine it runs on:
/// `batect.project_directory` is a built-in config variable, so
/// `<{batect.project_directory}/../../../etc` needs no guess at the project's
/// location or at the sha256-named clone directory. `Path::starts_with`
/// compares components without interpreting `..`, so before the paths were
/// normalized this passed containment and was handed to Docker as a
/// bind-mount source.
#[test]
fn evaluate_path_rejects_a_git_included_containers_absolute_path_with_a_traversal() {
    let boundary = ungranted_git_boundary();
    for path in [
        "/repo/../../etc/shadow",
        "<{batect.project_directory}/../../../etc/shadow",
    ] {
        let result = evaluate_path(
            path,
            Path::new("/repo/sub"),
            &no_host_env,
            &HashMap::from([(
                "batect.project_directory".to_string(),
                Some("/home/dev/project".to_string()),
            )]),
            Some((&boundary, Path::new("/home/dev/project"))),
        );
        assert!(
            format!("{:?}", result).contains("escapes both the Git repository"),
            "'{path}' must not reach outside both allowed roots: {result:?}"
        );
    }
}

/// The `..` escape above closed only the *lexical* half of the containment
/// check. Its surviving sibling: a bundle commits a symlink inside its own
/// clone, so the path is lexically within an allowed root while its real
/// target is not, and Docker dereferences it at bind-mount time.
#[cfg(unix)]
#[test]
fn evaluate_path_rejects_a_symlink_inside_the_clone_that_points_outside_both_roots() {
    let repo_dir = unique_temp_dir();
    let outside = unique_temp_dir();
    std::os::unix::fs::symlink(&outside, repo_dir.join("escape")).unwrap();
    let project_dir = unique_temp_dir();
    let boundary = ungranted_git_boundary_at(repo_dir.clone());

    let result = evaluate_path(
        "escape",
        &repo_dir,
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, &project_dir)),
    );

    assert!(
        format!("{:?}", result).contains("escapes both its checkout"),
        "a symlink out of the clone must not pass containment: {result:?}"
    );
}

/// The check above must not reject the ordinary case it sits in front of.
#[cfg(unix)]
#[test]
fn evaluate_path_allows_a_real_path_inside_the_clone() {
    let repo_dir = unique_temp_dir();
    std::fs::create_dir(repo_dir.join("data")).unwrap();
    let project_dir = unique_temp_dir();
    let boundary = ungranted_git_boundary_at(repo_dir.clone());

    let resolved = evaluate_path(
        "data",
        &repo_dir,
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, &project_dir)),
    )
    .unwrap();

    assert!(
        resolved.ends_with("data"),
        "unexpected resolution: {resolved}"
    );
}

/// A `volumes` host path need not exist when the config is resolved —
/// Ratect or Docker creates it — so resolving symlinks must not turn a
/// missing path into a rejection.
#[cfg(unix)]
#[test]
fn evaluate_path_allows_a_path_inside_the_clone_that_does_not_exist_yet() {
    let repo_dir = unique_temp_dir();
    let project_dir = unique_temp_dir();
    let boundary = ungranted_git_boundary_at(repo_dir.clone());

    let resolved = evaluate_path(
        "not-created-yet/output",
        &repo_dir,
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, &project_dir)),
    )
    .unwrap();

    assert!(
        resolved.ends_with("not-created-yet/output"),
        "unexpected resolution: {resolved}"
    );
}

/// The allowed roots themselves may sit under a symlink — `/tmp` is one on
/// macOS, and `std::env::temp_dir()` lands under it — so the comparison has
/// to canonicalize both sides or every path under such a root is rejected.
#[cfg(unix)]
#[test]
fn evaluate_path_allows_a_project_directory_that_is_itself_reached_through_a_symlink() {
    let real_project = unique_temp_dir();
    let link_parent = unique_temp_dir();
    let linked_project = link_parent.join("project");
    std::os::unix::fs::symlink(&real_project, &linked_project).unwrap();
    std::fs::create_dir(real_project.join("output")).unwrap();
    let boundary = ungranted_git_boundary_at(unique_temp_dir());

    let resolved = evaluate_path(
        "output",
        &linked_project,
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, &linked_project)),
    )
    .unwrap();

    assert!(
        resolved.ends_with("output"),
        "a project directory behind a symlink must stay usable: {resolved}"
    );
}

/// Resolving stops at the first component that exists, so a component that
/// exists but cannot be *resolved* leaves everything below it unresolved. The
/// path would then be judged on its spelling alone — while the Docker daemon
/// that dereferences it is under no such limit. A containment check that
/// cannot see where a path points has to refuse it, not wave it through.
///
/// Uses a symlink loop rather than an unsearchable directory: `ELOOP` comes
/// back at any privilege level, where a mode-`000` ancestor is walked straight
/// through by root — which would quietly retire this test wherever the suite
/// runs as one, as the dogfooded `batect.yml` tasks do.
#[cfg(unix)]
#[test]
fn evaluate_path_refuses_a_path_whose_real_location_cannot_be_determined() {
    let repo_dir = unique_temp_dir();
    std::os::unix::fs::symlink("loop", repo_dir.join("loop")).unwrap();
    let project_dir = unique_temp_dir();
    let boundary = ungranted_git_boundary_at(repo_dir.clone());

    let result = evaluate_path(
        "loop",
        &repo_dir,
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, &project_dir)),
    );

    assert!(
        format!("{result:?}").contains("cannot be checked"),
        "an unresolvable path must be refused, not judged on its spelling: {result:?}"
    );
}

/// The normalization above must not narrow what a bundle may legitimately
/// reach: a `..` that stays inside an allowed root is still allowed, and the
/// resolved path comes back normalized rather than as written.
#[test]
fn evaluate_path_allows_a_traversal_that_stays_inside_an_allowed_root() {
    let boundary = ungranted_git_boundary();
    let resolved = evaluate_path(
        "/repo/sub/../docker",
        Path::new("/repo/sub"),
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, Path::new("/project"))),
    )
    .expect("a traversal that lands back inside the clone is not an escape");
    assert_eq!(resolved, "/repo/docker");
}

#[test]
fn evaluate_path_allows_a_git_included_containers_path_within_the_clone_directory() {
    let boundary = ungranted_git_boundary();
    let resolved = evaluate_path(
        "sub/docker",
        Path::new("/repo"),
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, Path::new("/project"))),
    )
    .unwrap();
    assert_eq!(resolved, "/repo/sub/docker");
}

#[test]
fn evaluate_path_allows_a_git_included_containers_path_under_the_project_directory() {
    // A shared bundle referencing the caller's own project directory
    // (e.g. `<{batect.project_directory}/output`) is a legitimate use
    // case, not an escape — the project directory is the caller's own,
    // fully-trusted tree, distinct from the untrusted repository the
    // container definition itself came from.
    let boundary = ungranted_git_boundary();
    let resolved = evaluate_path(
        "/project/output",
        Path::new("/repo"),
        &no_host_env,
        &HashMap::new(),
        Some((&boundary, Path::new("/project"))),
    )
    .unwrap();
    assert_eq!(resolved, "/project/output");
}

fn container_with_build(build_directory: &str, build_args: HashMap<String, String>) -> Container {
    Container {
        extends: None,
        image: None,
        image_pull_policy: None,
        build_directory: Some(build_directory.to_string()),
        build_directory_in_bundle: None,
        build_args: Some(build_args),
        dockerfile: None,
        build_target: None,
        build_secrets: None,
        build_ssh: None,
        volumes: None,
        dependencies: None,
        environment: None,
        run_as_current_user: None,
        additional_hostnames: None,
        additional_hosts: None,
        ports: None,
        health_check: None,
        setup_commands: None,
        run_to_completion: None,
        external_health_check: None,
        reports_readiness_for: None,
        working_directory: None,
        command: None,
        entrypoint: None,
        labels: None,
        capabilities_to_add: None,
        capabilities_to_drop: None,
        privileged: None,
        shm_size: None,
        devices: None,
        enable_init_process: None,
        log_driver: None,
        log_options: None,
        stop_signal: None,
        stop_grace_period: None,
        ulimits: None,
        dns: None,
        dns_search: None,
        dns_options: None,
        network_mode: None,
        user: None,
        group: None,
        groups: None,
        identity: None,
    }
}

#[test]
fn evaluate_resolves_build_directory_relative_path() {
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_build("docker", HashMap::new()),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(
            Path::new("/base"),
            &HashMap::new(),
            &HashMap::new(),
            no_host_env,
        )
        .unwrap();

    assert_eq!(
        config.containers["build-env"].build_directory.as_deref(),
        Some("/base/docker")
    );
}

#[test]
fn evaluate_interpolates_build_args() {
    let mut build_args = HashMap::new();
    build_args.insert("MESSAGE".to_string(), "$HOST_VAR".to_string());
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_build("./docker", build_args),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(
            Path::new("/base"),
            &HashMap::new(),
            &HashMap::new(),
            |name| (name == "HOST_VAR").then(|| "host-value".to_string()),
        )
        .unwrap();

    assert_eq!(
        config.containers["build-env"].build_args.as_ref().unwrap()["MESSAGE"],
        "host-value"
    );
}

#[test]
fn evaluate_resolves_build_secret_path_relative_to_base() {
    let mut container = container_with_build("./docker", HashMap::new());
    container.build_secrets = Some(HashMap::from([(
        "cert".to_string(),
        BuildSecret::Path("./cert.pem".to_string()),
    )]));
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(
            Path::new("/base"),
            &HashMap::new(),
            &HashMap::new(),
            no_host_env,
        )
        .unwrap();

    assert_eq!(
        config.containers["build-env"]
            .build_secrets
            .as_ref()
            .unwrap()["cert"],
        BuildSecret::Path("/base/cert.pem".to_string())
    );
}

#[test]
fn evaluate_leaves_build_secret_environment_name_unresolved() {
    let mut container = container_with_build("./docker", HashMap::new());
    container.build_secrets = Some(HashMap::from([(
        "token".to_string(),
        BuildSecret::Environment("$HOST_VAR".to_string()),
    )]));
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(
            Path::new("/base"),
            &HashMap::new(),
            &HashMap::new(),
            |name| (name == "HOST_VAR").then(|| "host-value".to_string()),
        )
        .unwrap();

    assert_eq!(
        config.containers["build-env"]
            .build_secrets
            .as_ref()
            .unwrap()["token"],
        BuildSecret::Environment("$HOST_VAR".to_string())
    );
}

/// Batect rejects each `build_*` field alongside `image`, because none
/// of them mean anything for a pulled image. Ratect read none of them in
/// that case and said nothing — the silent half of this gap, and the
/// worse half: a configured `build_secrets` that is quietly ignored
/// looks exactly like one that worked.
#[test]
fn compat_rejects_build_only_fields_alongside_an_image() {
    for (field, mutate) in [
        (
            "build_args",
            Box::new(|c: &mut Container| {
                c.build_args = Some(HashMap::from([("A".to_string(), "b".to_string())]))
            }) as Box<dyn Fn(&mut Container)>,
        ),
        (
            "build_target",
            Box::new(|c: &mut Container| c.build_target = Some("stage".to_string())),
        ),
        (
            "dockerfile",
            Box::new(|c: &mut Container| c.dockerfile = Some("Dockerfile".to_string())),
        ),
        (
            "build_secrets",
            Box::new(|c: &mut Container| c.build_secrets = Some(HashMap::new())),
        ),
        (
            "build_ssh",
            Box::new(|c: &mut Container| c.build_ssh = Some(Vec::new())),
        ),
    ] {
        let mut container = image_container();
        mutate(&mut container);
        let containers = IndexMap::from([("app".to_string(), container)]);

        let err = validate_image_sources_in_compat(&batect_shaped_for_test(&containers))
            .expect_err("{field} alongside 'image' should be rejected");

        assert!(
            format!("{err:#}").contains(&format!("'{field}', which cannot be used with 'image'")),
            "unexpected error for {field}: {err:#}"
        );
    }
}

/// Batect's `resolveImageSource` checks `build_ssh` before
/// `build_secrets`, so a container with both reports `build_ssh` (#406).
#[test]
fn compat_reports_build_ssh_before_build_secrets_alongside_an_image() {
    let mut container = image_container();
    container.build_ssh = Some(Vec::new());
    container.build_secrets = Some(HashMap::new());
    let containers = IndexMap::from([("app".to_string(), container)]);

    let err = validate_image_sources_in_compat(&batect_shaped_for_test(&containers))
        .expect_err("build fields alongside 'image' should be rejected");

    assert!(
        format!("{err:#}").contains("'build_ssh', which cannot be used with 'image'"),
        "unexpected error: {err:#}"
    );
}

/// Of two build-only fields alongside `image`, the one Batect's
/// `resolveImageSource` checks first is the one reported (#406).
#[test]
fn compat_reports_build_only_fields_in_batects_order() {
    type SetField = fn(&mut Container);
    let set: [(&str, SetField); 5] = [
        ("build_args", |c| c.build_args = Some(HashMap::new())),
        ("build_target", |c| {
            c.build_target = Some("stage".to_string())
        }),
        ("dockerfile", |c| {
            c.dockerfile = Some("Dockerfile".to_string())
        }),
        ("build_ssh", |c| c.build_ssh = Some(Vec::new())),
        ("build_secrets", |c| c.build_secrets = Some(HashMap::new())),
    ];
    for pair in set.windows(2) {
        let [(earlier, set_earlier), (later, set_later)] = pair else {
            unreachable!()
        };
        let mut container = image_container();
        set_earlier(&mut container);
        set_later(&mut container);
        let containers = IndexMap::from([("app".to_string(), container)]);

        let err = validate_image_sources_in_compat(&batect_shaped_for_test(&containers))
            .expect_err("build fields alongside 'image' should be rejected");

        assert!(
            format!("{err:#}").contains(&format!("'{earlier}', which cannot be used with 'image'")),
            "{earlier} with {later} should report {earlier}: {err:#}"
        );
    }
}

/// Batect checks the image source before any build-only field, so a
/// build field never displaces the both/neither message.
#[test]
fn compat_reports_the_image_source_before_a_build_only_field() {
    let mut both = image_container();
    both.build_directory = Some("./docker".to_string());
    both.build_ssh = Some(Vec::new());
    let mut neither = image_container();
    neither.image = None;
    neither.build_ssh = Some(Vec::new());

    for (container, expected) in [
        (both, "has both 'image' and 'build_directory'"),
        (neither, "has neither 'image' nor 'build_directory' set."),
    ] {
        let containers = IndexMap::from([("app".to_string(), container)]);
        let err = validate_image_sources_in_compat(&batect_shaped_for_test(&containers))
            .expect_err("an invalid image source should be rejected");
        assert!(format!("{err:#}").contains(expected), "{err:#}");
    }
}

/// `resolve_image` prefers `image`, so a container with both silently
/// never built — the configuration said to build and Ratect pulled.
#[test]
fn compat_rejects_a_container_with_both_image_and_build_directory() {
    let mut container = image_container();
    container.build_directory = Some("./docker".to_string());
    let containers = IndexMap::from([("app".to_string(), container)]);

    let err = validate_image_sources_in_compat(&batect_shaped_for_test(&containers))
        .expect_err("both an image and a build directory should be rejected");

    assert!(
        format!("{err:#}").contains("has both 'image' and 'build_directory'"),
        "unexpected error: {err:#}"
    );
}

/// The eager check exists to move this diagnostic from "when the task
/// ran" to "when the file loaded", so it has to use the wording
/// `engine.rs` already uses — the native format and any `Config` built
/// without `load_project` still reach the lazy one.
#[test]
fn compat_rejects_a_container_with_neither_image_nor_build_directory() {
    let mut container = image_container();
    container.image = None;
    let containers = IndexMap::from([("app".to_string(), container)]);

    let err = validate_image_sources_in_compat(&batect_shaped_for_test(&containers))
        .expect_err("a container with no image source should be rejected");

    assert!(
        format!("{err:#}")
            .contains("Container 'app' has neither 'image' nor 'build_directory' set"),
        "unexpected error: {err:#}"
    );
}

/// A container with a plain pulled image and no build fields at all —
/// the valid baseline each rejection test above perturbs by one field.
fn image_container() -> Container {
    let mut container = container_with_build("./docker", HashMap::new());
    container.build_directory = None;
    // `container_with_build` sets `build_args`, which is itself one of
    // the fields under test — clear every build-only field so each case
    // below perturbs exactly one.
    container.build_args = None;
    container.build_target = None;
    container.dockerfile = None;
    container.build_secrets = None;
    container.build_ssh = None;
    container.image = Some("alpine:3.18".to_string());
    container
}

/// `run_as_current_user` takes ownership of each cache mount, which means
/// uploading an archive to that path — so a non-absolute one has to be
/// caught, and caught here, where every other config error names the
/// container the user wrote. Previously it surfaced from the Docker layer
/// against a 64-hex container id.
#[test]
fn a_relative_cache_path_under_run_as_current_user_is_rejected_naming_the_container() {
    let mut container = container_with_run_as_current_user(true, Some("/home/x"));
    container.volumes = Some(vec![VolumeMount::Cache(CacheVolumeMount {
        name: "c".to_string(),
        container: "relative/path".to_string(),
        options: None,
        scope: Default::default(),
    })]);
    let config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    // The rule's own function rather than the expression pass it used to
    // live in: it spans `volumes` and `run_as_current_user`, so it runs
    // after `extends` (see that function, and the sibling test covering an
    // inherited split).
    let err = reject_relative_cache_mounts_under_user_mapping(&config).unwrap_err();

    let message = format!("{err:#}");
    assert!(
        message.contains("Container 'build-env'") && message.contains("not an absolute path"),
        "unexpected error: {message}"
    );
}

/// Deliberately scoped to what Batect checks. It never validates a `local`
/// or `tmpfs` destination, so rejecting one here would stop a
/// Windows-container config (`container: C:\code`) from even loading,
/// while it still runs under `batect` — a `--list-tasks` that fails is a
/// worse divergence than a mount Docker rejects later.
#[test]
fn load_accepts_a_non_slash_local_mount_path() {
    let mut container = container_with_build("./docker", HashMap::new());
    container.volumes = Some(vec![VolumeMount::Local(LocalVolumeMount {
        local: ".".to_string(),
        container: "C:\\code".to_string(),
        options: None,
        compact: false,
    })]);
    let config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_with(Path::new("/base"), &HashMap::new())
        .expect("a Windows-style container path should still load");
}

/// `scope` is `ratect`-native, so a `batect.yml` using it is rejected rather
/// than silently given the default — the same treatment `extends` gets, and
/// for the same reason: a config accepted here that real `batect` refuses is
/// one-way lock-in, which is the whole thing the compat binary exists to
/// avoid.
#[tokio::test]
async fn a_shared_cache_is_rejected_in_a_batect_yml() {
    let dir = std::env::temp_dir().join(format!("ratect-scope-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    volumes:\n      \
         - type: cache\n        name: registry\n        container: /registry\n        \
         scope: shared\ntasks:\n  t:\n    run:\n      container: app\n",
    )
    .unwrap();

    let err = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .expect_err("scope is native-only");
    std::fs::remove_dir_all(&dir).ok();

    let message = format!("{err:#}");
    assert!(
        message.contains("not supported in Batect-compatible configuration"),
        "unexpected error: {message}"
    );
}

/// One cache name means one piece of storage, so a project cannot give the
/// same name two scopes — `caches clean <name>` would have no way to resolve
/// it. Two *containers* naming one cache is the ordinary way to share it
/// between them, so the check is per project rather than per container.
#[test]
fn load_rejects_one_cache_name_with_two_scopes() {
    let cache = |scope| {
        VolumeMount::Cache(CacheVolumeMount {
            name: "registry".to_string(),
            container: "/registry".to_string(),
            options: None,
            scope,
        })
    };
    let mut first = container_with_build("./docker", HashMap::new());
    first.volumes = Some(vec![cache(Some(CacheScope::Project))]);
    let mut second = container_with_build("./docker", HashMap::new());
    second.volumes = Some(vec![cache(Some(CacheScope::Shared))]);

    let config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("a".to_string(), first), ("b".to_string(), second)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    let err = reject_conflicting_cache_scopes(&config)
        .expect_err("one name cannot mean two pieces of storage");
    assert!(
        format!("{err:#}").contains("both 'project' and 'shared' scope"),
        "unexpected error: {err:#}"
    );
}

/// The scope-conflict error names one cache, and which one must not depend on
/// `HashMap` iteration order — a message that changes between identical runs
/// is unquotable in a bug report and undiffable in a test.
///
/// The containers here are deliberately symmetric: each declares both names,
/// so both share a lowest cache name and sorting on that alone leaves them
/// tied. Every iteration builds a fresh `HashMap`, which is what varies the
/// order — one build would pass whether or not the tie is broken.
#[test]
fn the_reported_scope_conflict_does_not_depend_on_hashmap_order() {
    let cache = |name: &str, scope| {
        VolumeMount::Cache(CacheVolumeMount {
            name: name.to_string(),
            container: format!("/{name}"),
            options: None,
            scope: Some(scope),
        })
    };

    let messages: std::collections::HashSet<String> = (0..64)
        .map(|_| {
            let mut first = container_with_build("./docker", HashMap::new());
            first.volumes = Some(vec![
                cache("y", CacheScope::Project),
                cache("x", CacheScope::Shared),
            ]);
            let mut second = container_with_build("./docker", HashMap::new());
            second.volumes = Some(vec![
                cache("x", CacheScope::Project),
                cache("y", CacheScope::Shared),
            ]);

            let config = Config {
                project_name: "demo".to_string(),
                containers: IndexMap::from([("a".to_string(), first), ("b".to_string(), second)]),
                tasks: IndexMap::new(),
                config_variables: None,
                forbid_telemetry: None,
                services: IndexMap::new(),
            };

            let err = reject_conflicting_cache_scopes(&config)
                .expect_err("one name cannot mean two pieces of storage");
            format!("{err:#}")
        })
        .collect();

    assert_eq!(
        messages.len(),
        1,
        "the same project reported different conflicts: {messages:?}"
    );
}

/// A cache `name` becomes a host directory under `--cache-type directory`,
/// and `Path::join` neither rejects `..` nor refuses an absolute path — it
/// replaces the base with one. Both forms escaped the cache root and got an
/// arbitrary host directory bind-mounted read-write into the container.
///
/// The reachable version of this is a Git-included bundle, which is
/// configuration the project owner may not have written: containment checks
/// `local` mounts and include paths, and deliberately skips `cache` mounts,
/// on the reasoning that a cache name was never a path.
#[test]
fn load_rejects_a_cache_name_that_is_a_path() {
    for name in [
        "/etc",
        "../../.ssh",
        "..",
        "nested/name",
        "-leading-dash",
        "",
        "with space",
    ] {
        let mut container = container_with_build("./docker", HashMap::new());
        container.volumes = Some(vec![VolumeMount::Cache(CacheVolumeMount {
            name: name.to_string(),
            container: "/cache".to_string(),
            options: None,
            scope: Default::default(),
        })]);
        let config = Config {
            project_name: "demo".to_string(),
            containers: IndexMap::from([("build-env".to_string(), container)]),
            tasks: IndexMap::new(),
            config_variables: None,
            forbid_telemetry: None,
            services: IndexMap::new(),
        };

        let err = config
            .check_with(Path::new("/base"), &HashMap::new())
            .unwrap_err();
        assert!(
            format!("{err:#}").contains("not a valid cache name"),
            "{name:?} should be rejected, got: {err:#}"
        );
    }
}

/// The names real projects use must keep working — the check is Docker's own
/// volume-name character set, which `--cache-type volume` already enforces,
/// so this only brings the directory form in line.
#[test]
fn load_accepts_ordinary_cache_names() {
    for name in [
        "gradle-cache",
        "cargo_registry",
        "node.modules",
        "batect-cache-mount-journey-test-cache",
        "a",
        "9lives",
    ] {
        let mut container = container_with_build("./docker", HashMap::new());
        container.volumes = Some(vec![VolumeMount::Cache(CacheVolumeMount {
            name: name.to_string(),
            container: "/cache".to_string(),
            options: None,
            scope: Default::default(),
        })]);
        let config = Config {
            project_name: "demo".to_string(),
            containers: IndexMap::from([("build-env".to_string(), container)]),
            tasks: IndexMap::new(),
            config_variables: None,
            forbid_telemetry: None,
            services: IndexMap::new(),
        };

        config
            .check_with(Path::new("/base"), &HashMap::new())
            .unwrap_or_else(|e| panic!("{name:?} should be accepted: {e:#}"));
    }
}

/// `scope` has to survive serialization, or `ratect config convert` and any
/// native round trip silently downgrade a shared cache to project-scoped —
/// pointing the project at different storage without saying so.
///
/// The existing round-trip assertion could not catch this: the field was
/// dropped on both sides of the comparison, so they agreed.
#[test]
fn a_shared_cache_survives_a_serialization_round_trip() {
    let mount = VolumeMount::Cache(CacheVolumeMount {
        name: "registry".to_string(),
        container: "/registry".to_string(),
        options: None,
        scope: Some(CacheScope::Shared),
    });

    let json = serde_json::to_string(&mount).unwrap();
    assert!(
        json.contains("\"scope\":\"shared\""),
        "scope should be emitted: {json}"
    );

    let VolumeMount::Cache(round_tripped) = serde_json::from_str::<VolumeMount>(&json).unwrap()
    else {
        panic!("a cache mount should round-trip as one");
    };
    assert_eq!(round_tripped.scope, Some(CacheScope::Shared));
}

/// An omitted `scope` must stay omitted. `config convert` writes a
/// `ratect.toml` from a `batect.yml`, where the field cannot appear, so
/// inventing `scope = "project"` on the way out would put a native-only
/// field into every converted file.
#[test]
fn an_absent_cache_scope_is_not_invented_on_the_way_out() {
    let mount = VolumeMount::Cache(CacheVolumeMount {
        name: "registry".to_string(),
        container: "/registry".to_string(),
        options: None,
        scope: None,
    });

    let json = serde_json::to_string(&mount).unwrap();
    assert!(
        !json.contains("scope"),
        "an absent scope should stay absent: {json}"
    );
}

/// `ratect-compat` rejects the *field*, not the value `shared`. Real
/// `batect` refuses any unknown property, so `scope: project` in a
/// `batect.yml` is just as unloadable there — accepting it here would be
/// exactly the one-way lock-in the compat binary exists to avoid.
#[tokio::test]
async fn even_a_project_scope_is_rejected_in_a_batect_yml() {
    let dir = std::env::temp_dir().join(format!("ratect-scope-p-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    volumes:\n      \
         - type: cache\n        name: registry\n        container: /registry\n        \
         scope: project\ntasks:\n  t:\n    run:\n      container: app\n",
    )
    .unwrap();

    let err = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .expect_err("the field itself is native-only");
    std::fs::remove_dir_all(&dir).ok();

    assert!(
        format!("{err:#}").contains("not supported in Batect-compatible configuration"),
        "unexpected error: {err:#}"
    );
}

fn container_with_build_ssh(agents: Vec<SshAgent>) -> Container {
    let mut container = container_with_build("./docker", HashMap::new());
    container.build_ssh = Some(agents);
    container
}

#[test]
fn load_accepts_a_single_default_ssh_agent() {
    let config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_build_ssh(vec![SshAgent {
                id: "default".to_string(),
                paths: Vec::new(),
            }]),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_with(Path::new("/base"), &HashMap::new())
        .unwrap();
}

/// Batect's own `SSHAgent.id` has no default, so a `build_ssh` entry
/// omitting it is invalid there. Accepting it here would let a config
/// work under `ratect-compat` and fail under `batect`, which is the one
/// direction a drop-in replacement must not diverge in — BuildKit's
/// implicit `default` id has to be written out.
#[test]
fn parsing_rejects_a_build_ssh_agent_with_no_id() {
    let err = try_parse(
        r#"
project_name: demo
containers:
  build-env:
    build_directory: ./docker
    build_ssh:
      - paths:
          - keys/id_ed25519
tasks: {}
"#,
    )
    .unwrap_err();

    assert!(
        format!("{err:#}").contains("id"),
        "the error should name the missing field: {err:#}"
    );
}

/// Several agents under distinct ids is Batect's own behaviour, and
/// what a Dockerfile selecting `--mount=type=ssh,id=deploy` needs.
#[test]
fn load_accepts_several_distinctly_named_build_ssh_agents() {
    let config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_build_ssh(vec![
                SshAgent {
                    id: "default".to_string(),
                    paths: Vec::new(),
                },
                SshAgent {
                    id: "deploy".to_string(),
                    paths: Vec::new(),
                },
            ]),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_with(Path::new("/base"), &HashMap::new())
        .unwrap();
}

/// A `paths` entry is a host path, resolved against the config file's
/// own directory exactly like `build_directory` and `build_secrets`
/// — so `id_ed25519` means one next to the config file, not one in
/// whatever directory `ratect` happened to be run from.
#[test]
fn evaluate_resolves_build_ssh_paths_against_the_config_directory() {
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_build_ssh(vec![SshAgent {
                id: "default".to_string(),
                paths: vec![
                    "keys/id_ed25519".to_string(),
                    "/etc/keys/id_rsa".to_string(),
                ],
            }]),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(
            Path::new("/base"),
            &HashMap::new(),
            &HashMap::new(),
            no_host_env,
        )
        .unwrap();

    let agents = config.containers["build-env"].build_ssh.as_ref().unwrap();
    assert_eq!(
        agents[0].paths,
        vec![
            "/base/keys/id_ed25519".to_string(),
            "/etc/keys/id_rsa".to_string(),
        ]
    );
}

/// A Dockerfile picks an agent by id, so two entries claiming one id
/// have no defined meaning — matching Batect, which rejects them too.
#[test]
fn load_rejects_duplicate_build_ssh_agent_ids() {
    let config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_build_ssh(vec![
                SshAgent {
                    id: "deploy".to_string(),
                    paths: Vec::new(),
                },
                SshAgent {
                    id: "deploy".to_string(),
                    paths: Vec::new(),
                },
            ]),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    let err = config
        .check_with(Path::new("/base"), &HashMap::new())
        .unwrap_err();

    assert!(
        format!("{err:#}").contains("more than one 'build_ssh' entry with the id 'deploy'"),
        "unexpected error: {err:#}"
    );
}

fn container_with_run_as_current_user(enabled: bool, home_directory: Option<&str>) -> Container {
    Container {
        extends: None,
        image: Some("alpine:3.18".to_string()),
        image_pull_policy: None,
        build_directory: None,
        build_directory_in_bundle: None,
        build_args: None,
        dockerfile: None,
        build_target: None,
        build_secrets: None,
        build_ssh: None,
        volumes: None,
        dependencies: None,
        environment: None,
        run_as_current_user: Some(RunAsCurrentUser {
            enabled,
            home_directory: home_directory.map(|s| s.to_string()),
        }),
        additional_hostnames: None,
        additional_hosts: None,
        ports: None,
        health_check: None,
        setup_commands: None,
        run_to_completion: None,
        external_health_check: None,
        reports_readiness_for: None,
        working_directory: None,
        command: None,
        entrypoint: None,
        labels: None,
        capabilities_to_add: None,
        capabilities_to_drop: None,
        privileged: None,
        shm_size: None,
        devices: None,
        enable_init_process: None,
        log_driver: None,
        log_options: None,
        stop_signal: None,
        stop_grace_period: None,
        ulimits: None,
        dns: None,
        dns_search: None,
        dns_options: None,
        network_mode: None,
        user: None,
        group: None,
        groups: None,
        identity: None,
    }
}

fn config_with_container(container: Container) -> Config {
    Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    }
}

#[test]
fn parses_run_as_current_user() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    run_as_current_user:
      enabled: true
      home_directory: /home/container-user
tasks: {}
"#,
    );

    let run_as_current_user = config.containers["build-env"]
        .run_as_current_user
        .as_ref()
        .unwrap();
    assert!(run_as_current_user.enabled);
    assert_eq!(
        run_as_current_user.home_directory.as_deref(),
        Some("/home/container-user")
    );
}

#[test]
fn parses_additional_hostnames_and_hosts() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    additional_hostnames:
      - db-alias
      - cache-alias
    additional_hosts:
      external-service: 10.0.0.1
tasks: {}
"#,
    );

    let container = &config.containers["build-env"];
    assert_eq!(
        container.additional_hostnames,
        Some(vec!["db-alias".to_string(), "cache-alias".to_string()])
    );
    assert_eq!(
        container.additional_hosts,
        Some(HashMap::from([(
            "external-service".to_string(),
            "10.0.0.1".to_string()
        )]))
    );
}

#[test]
fn parses_absent_additional_hostnames_and_hosts_as_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks: {}
"#,
    );

    let container = &config.containers["build-env"];
    assert_eq!(container.additional_hostnames, None);
    assert_eq!(container.additional_hosts, None);
}

#[test]
fn evaluate_leaves_additional_hostnames_and_hosts_untouched() {
    let mut config = config_with_container(Container {
        additional_hostnames: Some(vec!["db-alias".to_string()]),
        additional_hosts: Some(HashMap::from([(
            "external-service".to_string(),
            "10.0.0.1".to_string(),
        )])),
        ..container_with_build("docker", HashMap::new())
    });

    config
        .check_and_evaluate_with(
            Path::new("/base"),
            &HashMap::new(),
            &HashMap::new(),
            no_host_env,
        )
        .unwrap();

    let container = &config.containers["build-env"];
    assert_eq!(
        container.additional_hostnames,
        Some(vec!["db-alias".to_string()])
    );
    assert_eq!(
        container.additional_hosts,
        Some(HashMap::from([(
            "external-service".to_string(),
            "10.0.0.1".to_string()
        )]))
    );
}

fn port_mapping(local: (u16, u16), container: (u16, u16), protocol: &str) -> PortMapping {
    PortMapping {
        local: PortRange {
            from: local.0,
            to: local.1,
        },
        container: PortRange {
            from: container.0,
            to: container.1,
        },
        protocol: protocol.to_string(),
    }
}

#[test]
fn parses_ports_string_form() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    ports:
      - "8080:80"
      - "9000:9000/udp"
tasks: {}
"#,
    );

    let container = &config.containers["build-env"];
    assert_eq!(
        container.ports,
        Some(vec![
            port_mapping((8080, 8080), (80, 80), "tcp"),
            port_mapping((9000, 9000), (9000, 9000), "udp"),
        ])
    );
}

#[test]
fn parses_ports_string_form_with_ranges() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    ports:
      - "8000-8002:9000-9002/udp"
tasks: {}
"#,
    );

    assert_eq!(
        config.containers["build-env"].ports,
        Some(vec![port_mapping((8000, 8002), (9000, 9002), "udp")])
    );
}

#[test]
fn parses_ports_object_form() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    ports:
      - local: 8080
        container: 80
      - local: 8000-8002
        container: 9000-9002
        protocol: udp
tasks: {}
"#,
    );

    assert_eq!(
        config.containers["build-env"].ports,
        Some(vec![
            port_mapping((8080, 8080), (80, 80), "tcp"),
            port_mapping((8000, 8002), (9000, 9002), "udp"),
        ])
    );
}

fn try_parse(yaml: &str) -> Result<Config> {
    crate::yaml::from_str(yaml).context("failed to parse")
}

#[test]
fn parsing_ports_string_form_rejects_mismatched_range_sizes() {
    let result = try_parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    ports:
      - "8000-8002:9000-9001"
tasks: {}
"#,
    );
    assert!(format!("{:#}", result.unwrap_err()).contains(
        "Port mapping definition is invalid. The local port range has 3 ports and the \
             container port range has 2 ports, but the ranges must be the same size."
    ));
}

#[test]
fn parsing_ports_object_form_rejects_mismatched_range_sizes() {
    let result = try_parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    ports:
      - local: 8000-8002
        container: 9000-9001
tasks: {}
"#,
    );
    assert!(format!("{:#}", result.unwrap_err()).contains(
        "Port mapping definition is invalid. The local port range has 3 ports and the \
             container port range has 2 ports, but the ranges must be the same size."
    ));
}

#[test]
fn a_mismatched_port_range_size_of_one_is_a_single_port() {
    for (value, local, container) in [
        ("10:20-23", "1 port", "4 ports"),
        ("10-13:20", "4 ports", "1 port"),
    ] {
        let message = PortMapping::parse_string(value).unwrap_err().to_string();
        assert_eq!(
            message,
            format!(
                "Port mapping definition is invalid. The local port range has {local} and the \
                 container port range has {container}, but the ranges must be the same size."
            ),
            "{value}"
        );
    }
}

#[test]
fn parses_absent_ports_as_none() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
tasks: {}
"#,
    );

    assert_eq!(config.containers["build-env"].ports, None);
}

#[test]
fn parses_health_check_config() {
    let config = parse(
        r#"
project_name: demo
containers:
  database:
    image: postgres:13
    health_check:
      command: pg_isready -h localhost
      interval: 2s
      retries: 5
      start_period: 1m30s
      timeout: 500ms
tasks: {}
"#,
    );

    let health_check = config.containers["database"].health_check.as_ref().unwrap();
    assert_eq!(
        health_check.command.as_deref(),
        Some("pg_isready -h localhost")
    );
    assert_eq!(
        health_check.interval,
        Some(std::time::Duration::from_secs(2))
    );
    assert_eq!(health_check.retries, Some(5));
    assert_eq!(
        health_check.start_period,
        Some(std::time::Duration::from_secs(90))
    );
    assert_eq!(
        health_check.timeout,
        Some(std::time::Duration::from_millis(500))
    );
}

#[test]
fn parses_partial_health_check_config() {
    let config = parse(
        r#"
project_name: demo
containers:
  database:
    image: postgres:13
    health_check:
      command: pg_isready
tasks: {}
"#,
    );

    let health_check = config.containers["database"].health_check.as_ref().unwrap();
    assert_eq!(health_check.command.as_deref(), Some("pg_isready"));
    assert_eq!(health_check.interval, None);
    assert_eq!(health_check.retries, None);
    assert_eq!(health_check.start_period, None);
    assert_eq!(health_check.timeout, None);
}

#[test]
fn parsing_health_check_rejects_invalid_duration() {
    let result = try_parse(
        r#"
project_name: demo
containers:
  database:
    image: postgres:13
    health_check:
      interval: 2 seconds
tasks: {}
"#,
    );
    assert!(result.is_err());
}

#[test]
fn parsing_health_check_rejects_unknown_fields() {
    let result = try_parse(
        r#"
project_name: demo
containers:
  database:
    image: postgres:13
    health_check:
      cmd: pg_isready
tasks: {}
"#,
    );
    assert!(result.is_err());
}

#[test]
fn parses_setup_commands() {
    let config = parse(
        r#"
project_name: demo
containers:
  database:
    image: postgres:13
    setup_commands:
      - command: ./apply-migrations.sh
      - command: ./seed-data.sh
        working_directory: /setup
tasks: {}
"#,
    );

    let commands = config.containers["database"]
        .setup_commands
        .as_ref()
        .unwrap();
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].command, "./apply-migrations.sh");
    assert_eq!(commands[0].working_directory, None);
    assert_eq!(commands[1].command, "./seed-data.sh");
    assert_eq!(commands[1].working_directory.as_deref(), Some("/setup"));
}

#[test]
fn parsing_setup_commands_rejects_missing_command() {
    let result = try_parse(
        r#"
project_name: demo
containers:
  database:
    image: postgres:13
    setup_commands:
      - working_directory: /setup
tasks: {}
"#,
    );
    assert!(result.is_err());
}

#[test]
fn parse_duration_handles_batect_formats() {
    use std::time::Duration;

    assert_eq!(parse_duration("0").unwrap(), Duration::ZERO);
    assert_eq!(parse_duration("+0").unwrap(), Duration::ZERO);
    assert_eq!(parse_duration("-0").unwrap(), Duration::ZERO);
    assert_eq!(parse_duration("100ns").unwrap(), Duration::from_nanos(100));
    assert_eq!(parse_duration("2us").unwrap(), Duration::from_micros(2));
    assert_eq!(parse_duration("2µs").unwrap(), Duration::from_micros(2));
    assert_eq!(parse_duration("500ms").unwrap(), Duration::from_millis(500));
    assert_eq!(parse_duration("2s").unwrap(), Duration::from_secs(2));
    assert_eq!(parse_duration("2.5s").unwrap(), Duration::from_millis(2500));
    assert_eq!(parse_duration(".5s").unwrap(), Duration::from_millis(500));
    assert_eq!(parse_duration("2.s").unwrap(), Duration::from_secs(2));
    assert_eq!(parse_duration("1m").unwrap(), Duration::from_secs(60));
    assert_eq!(parse_duration("1m30s").unwrap(), Duration::from_secs(90));
    assert_eq!(parse_duration("1.5h").unwrap(), Duration::from_secs(5400));
    assert_eq!(
        parse_duration("1h2m3s4ms").unwrap(),
        Duration::from_millis(3_723_004)
    );
    assert_eq!(parse_duration("+5s").unwrap(), Duration::from_secs(5));
    // #431: the Greek small letter mu (U+03BC), not only the micro sign
    // (U+00B5) above — the two glyphs look identical — and components in
    // any order.
    assert_eq!(
        parse_duration("2\u{3bc}s").unwrap(),
        Duration::from_micros(2)
    );
    assert_eq!(
        parse_duration("10.5s4m").unwrap(),
        Duration::from_millis(250_500)
    );
    assert_eq!(
        parse_duration("1h2m3s4ms5us6ns").unwrap(),
        Duration::from_nanos(3_723_004_005_006)
    );
}

/// #401: a sign in front of a value that is zero anyway is no reason to
/// refuse it — Batect loads these as zero, and Docker accepts a zero.
#[test]
fn parse_duration_accepts_a_negative_zero_however_it_is_spelled() {
    for zero in ["-0", "-0s", "-0ms", "-0.0s", "-.0s", "-0s0ms", "-00h"] {
        assert_eq!(
            parse_duration(zero).unwrap(),
            std::time::Duration::ZERO,
            "expected '{zero}' to load as zero"
        );
    }
}

/// #401: a non-zero negative is still refused at load, unlike Batect —
/// see `docs/differences-from-batect.md` — including one too small to
/// survive rounding to whole nanoseconds.
#[test]
fn parse_duration_refuses_a_non_zero_negative() {
    for negative in ["-2s", "-2m3.4s", "-0s1ns", "-0.0001ns"] {
        assert_eq!(
            parse_duration(negative).unwrap_err().to_string(),
            format!("The duration '{negative}' is negative. Durations must be positive."),
        );
    }
}

/// #430: Batect's own wording for each of its `DurationSerializerSpec`'s
/// invalid inputs — including `-` and `-.`, which aren't durations at all,
/// so aren't negative ones either.
#[test]
fn parse_duration_reports_an_invalid_duration_in_batects_words() {
    for invalid in [
        "", "+", "-", "s", ".", "-.", ".s", "+.s", "-s", "-foo", "-2s-1s",
    ] {
        assert_eq!(
            parse_duration(invalid).unwrap_err().to_string(),
            format!("The value '{invalid}' is not a valid duration."),
        );
    }
    // A number with no unit says why, past Batect's own sentence — kept
    // from before #430, for an unquoted `interval: 5`.
    assert_eq!(
        parse_duration("3").unwrap_err().to_string(),
        "The value '3' is not a valid duration: '3' has no unit, such as 's' or 'ms'."
    );
}

#[test]
fn parse_duration_rejects_invalid_input() {
    for invalid in [
        "",
        "2",
        "s",
        ".s",
        "2 s",
        "2 seconds",
        "2S",
        "abc",
        "2ss",
        "2.5.3s",
        "-2s",
        "2s-1s",
    ] {
        assert!(
            parse_duration(invalid).is_err(),
            "expected '{invalid}' to be rejected"
        );
    }
}

#[test]
fn evaluate_leaves_ports_untouched() {
    let mut config = config_with_container(Container {
        ports: Some(vec![port_mapping((8080, 8080), (80, 80), "tcp")]),
        ..container_with_build("docker", HashMap::new())
    });

    config
        .check_and_evaluate_with(
            Path::new("/base"),
            &HashMap::new(),
            &HashMap::new(),
            no_host_env,
        )
        .unwrap();

    assert_eq!(
        config.containers["build-env"].ports,
        Some(vec![port_mapping((8080, 8080), (80, 80), "tcp")])
    );
}

#[test]
fn port_range_parses_a_single_port() {
    assert_eq!(
        PortRange::parse("8080").unwrap(),
        PortRange {
            from: 8080,
            to: 8080
        }
    );
}

#[test]
fn port_range_parses_a_range() {
    assert_eq!(
        PortRange::parse("8000-8002").unwrap(),
        PortRange {
            from: 8000,
            to: 8002
        }
    );
}

#[test]
fn port_range_rejects_zero() {
    assert_eq!(
        PortRange::parse("0").unwrap_err().to_string(),
        "Port range '0' is invalid. Ports must be positive integers."
    );
}

#[test]
fn port_range_rejects_descending_bounds() {
    assert_eq!(
        PortRange::parse("8002-8000").unwrap_err().to_string(),
        "Port range '8002-8000' is invalid. Port range limits must be given in ascending order."
    );
}

#[test]
fn port_range_rejects_non_numeric_input() {
    assert_eq!(
        PortRange::parse("abc").unwrap_err().to_string(),
        "Port range 'abc' is invalid. It must be in the form 'port' or 'from-to' and each port \
         must be a positive integer."
    );
}

#[test]
fn port_mapping_expand_yields_one_triple_for_a_single_port() {
    let mapping = port_mapping((8080, 8080), (80, 80), "tcp");
    assert_eq!(mapping.expand(), vec![(8080, 80, "tcp".to_string())]);
}

#[test]
fn port_mapping_expand_zips_a_range_by_position() {
    let mapping = port_mapping((8000, 8002), (9000, 9002), "udp");
    assert_eq!(
        mapping.expand(),
        vec![
            (8000, 9000, "udp".to_string()),
            (8001, 9001, "udp".to_string()),
            (8002, 9002, "udp".to_string()),
        ]
    );
}

#[test]
fn port_mapping_parse_string_rejects_an_empty_definition() {
    assert_eq!(
        PortMapping::parse_string("").unwrap_err().to_string(),
        "Port mapping definition cannot be empty."
    );
}

/// `PortMapping::parse_string`'s own message for `value`.
fn invalid_port_mapping_message(value: &str) -> String {
    format!(
        "Port mapping definition '{value}' is invalid. It must be in the form 'local:container', \
         'local:container/protocol', 'from-to:from-to' or 'from-to:from-to/protocol' and each \
         port must be a positive integer."
    )
}

#[test]
fn port_mapping_parse_string_rejects_a_definition_without_a_colon() {
    for value in ["8080", "thing"] {
        assert_eq!(
            PortMapping::parse_string(value).unwrap_err().to_string(),
            invalid_port_mapping_message(value)
        );
    }
}

#[test]
fn port_mapping_parse_string_rejects_an_empty_component() {
    for value in [":12", "12:", "1:2/", "/thing"] {
        assert_eq!(
            PortMapping::parse_string(value).unwrap_err().to_string(),
            invalid_port_mapping_message(value),
        );
    }
}

/// A side `PortRange::parse` refuses reports the range's own error, where
/// Batect rewraps it in the mapping-level message — a wording divergence
/// recorded under "Load errors" in docs/differences-from-batect.md.
#[test]
fn port_mapping_parse_string_reports_a_refused_side_with_its_port_range_error() {
    for (value, message) in [
        (
            "abc123:1000",
            "Port range 'abc123' is invalid. It must be in the form 'port' or 'from-to' and \
             each port must be a positive integer.",
        ),
        (
            "1/2:thing",
            "Port range '1/2' is invalid. It must be in the form 'port' or 'from-to' and each \
             port must be a positive integer.",
        ),
        (
            "0:12",
            "Port range '0' is invalid. Ports must be positive integers.",
        ),
        (
            "12:0",
            "Port range '0' is invalid. Ports must be positive integers.",
        ),
        (
            "5-3:1-3",
            "Port range '5-3' is invalid. Port range limits must be given in ascending order.",
        ),
    ] {
        assert_eq!(
            PortMapping::parse_string(value).unwrap_err().to_string(),
            message,
            "{value}"
        );
    }
}

#[test]
fn port_mapping_parse_string_keeps_any_protocol_as_written() {
    assert_eq!(
        PortMapping::parse_string("123:456/abc").unwrap(),
        port_mapping((123, 123), (456, 456), "abc")
    );
}

#[test]
fn port_mapping_parse_string_defaults_a_range_mapping_to_tcp() {
    assert_eq!(
        PortMapping::parse_string("123-126:456-459").unwrap(),
        port_mapping((123, 126), (456, 459), "tcp")
    );
}

/// Every site a `ports` list appears at — a container's, a task's `run`, and
/// a dependency's `customise` — reports a refused entry at that entry.
#[test]
fn a_refused_port_mapping_is_reported_at_its_own_entry_on_every_site() {
    let abc123 = "Port range 'abc123' is invalid. It must be in the form 'port' or 'from-to' \
                  and each port must be a positive integer.";
    let in_container = |entry: &str| {
        format!(
            "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    ports:\n      \
             - {entry}\ntasks: {{}}\n"
        )
    };
    let in_run = |entry: &str| {
        format!(
            "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\ntasks:\n  t:\n    \
             run:\n      container: app\n      ports:\n        - {entry}\n"
        )
    };
    let in_customise = |entry: &str| {
        format!(
            "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n  db:\n    \
             image: alpine:3.18\ntasks:\n  t:\n    dependencies: [db]\n    customise:\n      \
             db:\n        ports:\n          - {entry}\n    run:\n      container: app\n"
        )
    };
    for (yaml, at) in [
        (in_container("'abc123:1000'"), "containers.app.ports[0]"),
        (
            in_container("{local: abc123, container: 1000}"),
            "containers.app.ports[0].local",
        ),
        (
            in_container("{local: 1000, container: abc123}"),
            "containers.app.ports[0].container",
        ),
        (in_run("'abc123:1000'"), "tasks.t.run.ports[0]"),
        (
            in_run("{local: abc123, container: 1000}"),
            "tasks.t.run.ports[0].local",
        ),
        (
            in_run("{local: 1000, container: abc123}"),
            "tasks.t.run.ports[0].container",
        ),
        (
            in_customise("'abc123:1000'"),
            "tasks.t.customise.db.ports[0]",
        ),
    ] {
        let message = format!("{:#}", try_parse(&yaml).unwrap_err());
        assert!(message.contains(&format!("{at}: {abc123}")), "{message}");
    }
}

#[test]
fn parsing_ports_object_form_rejects_an_unknown_field() {
    let result = try_parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    ports:
      - local: 8080
        container: 80
        banana: 1
tasks: {}
"#,
    );
    // `{:?}` renders anyhow's full context chain — the serde detail
    // naming the field sits below `try_parse`'s own outer context.
    assert!(format!("{:?}", result.unwrap_err()).contains("banana"));
}

#[test]
fn parsing_ports_object_form_names_a_missing_local_or_container() {
    for (object, missing) in [("local: 8080", "container"), ("container: 80", "local")] {
        let result = try_parse(&format!(
            r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    ports:
      - {object}
tasks: {{}}
"#,
        ));
        let message = format!("{:#}", result.unwrap_err());
        assert!(
            message.contains(&format!("missing field: {missing}")),
            "'{object}' alone: {message}"
        );
    }
}

#[test]
fn parses_ports_object_form_range_with_the_default_protocol() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    ports:
      - local: 123-126
        container: 456-459
tasks: {}
"#,
    );

    assert_eq!(
        config.containers["build-env"].ports,
        Some(vec![port_mapping((123, 126), (456, 459), "tcp")])
    );
}

#[test]
fn parsing_a_port_mapping_that_is_neither_string_nor_object_is_an_error() {
    let result = try_parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    ports:
      - true
tasks: {}
"#,
    );
    assert!(result.is_err());
}

#[test]
fn parsing_a_port_range_that_is_neither_number_nor_string_is_an_error() {
    let result = try_parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    ports:
      - local: true
        container: 80
tasks: {}
"#,
    );
    assert!(result.is_err());
}

#[test]
fn port_mapping_serializes_to_its_string_form_and_round_trips() {
    let single = port_mapping((8080, 8080), (80, 80), "tcp");
    let ranged = port_mapping((8000, 8002), (9000, 9002), "udp");

    for mapping in [single, ranged] {
        let yaml = noyalib::to_string(&mapping).expect("should serialize");
        let reparsed: PortMapping =
            crate::yaml::from_str(&yaml).expect("the serialized form should re-parse");
        assert_eq!(reparsed, mapping, "round-trip through: {yaml}");
    }
}

#[test]
fn load_errors_when_run_as_current_user_enabled_without_home_directory() {
    let config = config_with_container(container_with_run_as_current_user(true, None));

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    assert!(format!("{:#}", result.unwrap_err()).contains("no 'home_directory' was provided"));
}

#[test]
fn load_errors_when_home_directory_given_without_run_as_current_user_enabled() {
    let config = config_with_container(container_with_run_as_current_user(
        false,
        Some("/home/container-user"),
    ));

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    assert!(
        format!("{:#}", result.unwrap_err()).contains("'run_as_current_user.enabled' is not true")
    );
}

#[test]
fn load_errors_when_run_as_current_user_home_directory_is_not_absolute() {
    let config = config_with_container(container_with_run_as_current_user(
        true,
        Some("home/container-user"),
    ));

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    assert!(format!("{:#}", result.unwrap_err()).contains("is not an absolute path"));
}

/// The host user's home is created by uploading its leaf into its parent,
/// so a home with no leaf used to reach Docker and fail there, after the
/// container existed. Checked on the path as written: `/srv/x/..` cleans
/// to `/srv`, which has a leaf, but the raw path is what Docker is given.
#[test]
fn load_errors_when_run_as_current_user_home_directory_has_no_leaf() {
    for home in ["/", "/srv/..", "/srv/x/.."] {
        let config = config_with_container(container_with_run_as_current_user(true, Some(home)));

        let result = config.check_with(Path::new("/base"), &HashMap::new());

        let message = format!("{:#}", result.unwrap_err());
        assert!(
            message.contains(&format!("'{home}' has no directory name to create")),
            "{home}: got {message}"
        );
    }
}

/// A trailing `/` still leaves the home a leaf to create, as Batect's
/// `splitToPathSegments` trims it.
#[test]
fn run_as_current_user_accepts_a_home_directory_with_a_trailing_slash() {
    let config = config_with_container(container_with_run_as_current_user(
        true,
        Some("/home/some-user/"),
    ));

    config
        .check_with(Path::new("/base"), &HashMap::new())
        .unwrap();
}

#[test]
fn load_errors_when_run_as_current_user_home_directory_contains_a_colon() {
    // SEC-002: a ':' would shift the fields of the colon-delimited
    // /etc/passwd line `home_directory` is interpolated into.
    let config = config_with_container(container_with_run_as_current_user(
        true,
        Some("/home/x:0:0:root:/root:/bin/sh"),
    ));

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    assert!(format!("{:#}", result.unwrap_err()).contains("contains a ':' or a control character"));
}

#[test]
fn load_errors_when_run_as_current_user_home_directory_contains_a_newline() {
    // SEC-002: a newline would inject an entirely new, attacker-chosen
    // /etc/passwd/etc/shadow entry rather than just extending this one.
    let config = config_with_container(container_with_run_as_current_user(
        true,
        Some("/home/x\nbackdoor:x:0:0::/root:/bin/sh"),
    ));

    let result = config.check_with(Path::new("/base"), &HashMap::new());

    assert!(format!("{:#}", result.unwrap_err()).contains("contains a ':' or a control character"));
}

#[test]
fn load_leaves_disabled_run_as_current_user_unaffected() {
    let config = config_with_container(container_with_run_as_current_user(false, None));

    config
        .check_with(Path::new("/base"), &HashMap::new())
        .unwrap();

    let run_as_current_user = config.containers["build-env"]
        .run_as_current_user
        .as_ref()
        .unwrap();
    assert!(!run_as_current_user.enabled);
    assert_eq!(run_as_current_user.home_directory, None);
}

/// Loads `yaml` as a `batect.yml` through the compat loader.
async fn load_compat_yaml(yaml: &str) -> Result<LoadedProject> {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(&path, yaml).unwrap();
    let result = load_project(&path, &LoadOutput::default()).await;
    std::fs::remove_dir_all(&dir).ok();
    result
}

/// A container `app` whose `run_as_current_user` is `entry`, as YAML.
fn yaml_with_run_as_current_user(entry: &str) -> String {
    format!(
        "project_name: demo\n\
         containers:\n\
         \x20 app:\n\
         \x20   image: alpine:3.18\n\
         \x20   run_as_current_user: {entry}\n\
         tasks:\n\
         \x20 t:\n\
         \x20   run:\n\
         \x20     container: app\n"
    )
}

/// Batect defaults `enabled` to false (#374), so an empty mapping is the
/// same as `enabled: false`: the container runs as the image's own user.
#[tokio::test]
async fn an_empty_run_as_current_user_in_yaml_loads_as_disabled() {
    let project = load_compat_yaml(&yaml_with_run_as_current_user("{}"))
        .await
        .expect("Batect accepts an empty mapping");
    let run_as_current_user = project.config.containers["app"]
        .run_as_current_user
        .as_ref()
        .unwrap();
    assert!(!run_as_current_user.enabled);
    assert_eq!(run_as_current_user.home_directory, None);
}

/// With `enabled` left out, a `home_directory` is refused by the pairing
/// rule, as Batect refuses it — not as a missing field (#374).
#[tokio::test]
async fn a_yaml_home_directory_without_enabled_fails_the_pairing_rule() {
    let error = load_compat_yaml(&yaml_with_run_as_current_user("{home_directory: /home/x}"))
        .await
        .expect_err("a home directory needs enabled: true");
    let message = format!("{error:#}");
    assert!(
        message.contains(
            "Container 'app': has 'run_as_current_user.home_directory' set, but \
             'run_as_current_user.enabled' is not true"
        ),
        "{message}"
    );
    assert!(!message.contains("missing field"), "{message}");
}

/// A TOML file can't set `run_as_current_user` at all (#238), whatever it
/// wrote there, so the refusal names the container and `identity` rather than
/// a key of a field that no longer exists. In the root and in a TOML include.
#[tokio::test]
async fn run_as_current_user_in_a_toml_file_is_refused_naming_the_container_and_identity() {
    for value in [
        "{ enabled = true, home_directory = \"/home/me\" }",
        "{ enabled = false }",
        "{ enabled = false, home_directory = \"/home/me\" }",
        "{}",
        "{ foo = 1 }",
        "3",
    ] {
        let container =
            format!("[containers.app]\nimage = \"alpine\"\nrun_as_current_user = {value}\n");
        let (_, included) = load_native_including("frag.toml", &container).await;
        for result in [
            load_native_toml(&format!("project_name = \"demo\"\n{container}")).await,
            included,
        ] {
            let error = format!("{:#}", result.expect_err(value));
            assert!(error.contains("'app'"), "{value}: {error}");
            assert!(error.contains("'run_as_current_user'"), "{value}: {error}");
            assert!(error.contains("'identity'"), "{value}: {error}");
        }
    }
}

/// `project_name` and a container `base` in `extra.yml`, with `base_fields`
/// on it, and `child_fields` on a TOML container `app` extending it.
async fn load_native_extending_yaml(
    base_fields: &str,
    child_fields: &str,
) -> Result<LoadedProject> {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("extra.yml"),
        format!("containers:\n  base:\n    image: alpine:3.18\n{base_fields}"),
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\ninclude = [{{ path = \"extra.yml\" }}]\n\n\
             [containers.app]\nextends = \"base\"\n{child_fields}\n"
        ),
    )
    .unwrap();
    let result = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await;
    std::fs::remove_dir_all(&dir).ok();
    result
}

const ENABLED_IN_YAML: &str =
    "    run_as_current_user:\n      enabled: true\n      home_directory: /home/me\n";

/// `extends` can carry the field across the format boundary, and a TOML child
/// can neither override nor remove it, so the refusal also names the parent.
/// A disabled one says nothing about who the container runs as, so it loads.
#[tokio::test]
async fn a_toml_child_inheriting_an_enabled_run_as_current_user_from_yaml_is_refused() {
    let error = load_native_extending_yaml(ENABLED_IN_YAML, "")
        .await
        .expect_err("a TOML container can't run Batect's replace path");
    let error = format!("{error:#}");
    for named in ["'app'", "'base'", "'run_as_current_user'", "'identity'"] {
        assert!(error.contains(named), "{named} in: {error}");
    }

    let project = load_native_extending_yaml(
        "    run_as_current_user:\n      enabled: false\n",
        "identity = { home = \"/home/me\" }",
    )
    .await
    .expect("a disabled field names no user");
    assert!(project.config.containers["app"].identity.is_some());
}

/// The existing refusals still answer first where the child has another
/// identity source, naming the two it can't have together.
#[tokio::test]
async fn an_inherited_enabled_run_as_current_user_is_refused_beside_user_and_identity() {
    for (child, expected) in [
        ("user = \"app\"", "'user'"),
        ("identity = { home = \"/home/me\" }", "'identity'"),
    ] {
        let error = load_native_extending_yaml(ENABLED_IN_YAML, child)
            .await
            .expect_err(child);
        let error = format!("{error:#}");
        for named in ["'app'", "'run_as_current_user'", expected] {
            assert!(error.contains(named), "{named} in: {error}");
        }
    }
}

/// A container declared in a `.yml` gets Batect's default whichever project
/// includes it (ratect#214).
#[tokio::test]
async fn an_empty_run_as_current_user_in_a_yaml_include_of_a_native_project_loads() {
    let (_, result) = load_native_including(
        "frag.yml",
        "containers:\n  app:\n    image: alpine:3.18\n    run_as_current_user: {}\n",
    )
    .await;
    let project = result.expect("a YAML-declared container gets Batect's default");
    assert!(
        !project.config.containers["app"]
            .run_as_current_user
            .as_ref()
            .unwrap()
            .enabled
    );
}

/// Defaulting `enabled` doesn't loosen the mapping: an unknown key is still
/// refused.
#[test]
fn an_unknown_run_as_current_user_key_is_refused_in_yaml() {
    let yaml = yaml_config_file_error(&yaml_with_run_as_current_user("{foo: 1}"));
    assert!(yaml.contains("unknown field"), "{yaml}");
}

/// A fresh, unique scratch directory for tests that need to write real
/// files to disk (e.g. to exercise `load_from_file`'s own file I/O,
/// not just YAML parsing). Caller is responsible for cleanup via
/// `std::fs::remove_dir_all`.
///
/// Includes a monotonic counter alongside the PID/timestamp: tests run
/// in parallel by default, and two calls landing in the same clock tick
/// (observed in practice — coarser than nanosecond resolution on some
/// platforms) would otherwise collide on the same directory and produce
/// flaky failures.
fn unique_temp_dir() -> std::path::PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    let dir = std::env::temp_dir().join(format!(
        "ratect-test-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        count
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn load_from_file_then_evaluate_resolves_paths() {
    let dir = unique_temp_dir();
    let config_path = dir.join("batect.yml");
    std::fs::write(
        &config_path,
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    volumes:
      - code:/code
tasks: {}
"#,
    )
    .unwrap();

    let mut loaded = Config::load_from_file(&config_path).await.unwrap();
    loaded.check_and_evaluate(&dir, &HashMap::new()).unwrap();

    let volume = expect_local(
        &loaded.config.containers["build-env"]
            .volumes
            .as_ref()
            .unwrap()[0],
    );
    assert_eq!(volume.local, dir.join("code").display().to_string());
    assert_eq!(volume.container, "/code");

    std::fs::remove_dir_all(&dir).unwrap();
}

/// The native TOML front-end must produce the *same* resolved `Config` as
/// the YAML it replaces — the whole promise of the format being a
/// re-spelling, not a redesign, of what `ratect-core` consumes. The same
/// project is written in both formats (inline tables for the object-shape
/// fields), loaded through each path, and compared after resolution.
#[tokio::test]
async fn native_toml_loads_identically_to_the_yaml_twin() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    volumes:
      - code:/code
tasks:
  test:
    run:
      container: build-env
      command: cargo test
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        r#"
project_name = "demo"

[containers.build-env]
image = "alpine:3.18"
volumes = [{ local = "code", container = "/code" }]

[tasks.test]
run = { container = "build-env", command = "cargo test" }
"#,
    )
    .unwrap();

    let mut yaml = Config::load_from_file(&dir.join("batect.yml"))
        .await
        .unwrap();
    yaml.check_and_evaluate(&dir, &HashMap::new()).unwrap();
    let mut toml = Config::load_from_file_native(&dir.join("ratect.toml"))
        .await
        .unwrap();
    toml.check_and_evaluate(&dir, &HashMap::new()).unwrap();

    assert_eq!(yaml.config.project_name, toml.config.project_name);
    assert_eq!(
        yaml.config.containers["build-env"].image,
        toml.config.containers["build-env"].image
    );
    let yaml_volume = expect_local(
        &yaml.config.containers["build-env"]
            .volumes
            .as_ref()
            .unwrap()[0],
    );
    let toml_volume = expect_local(
        &toml.config.containers["build-env"]
            .volumes
            .as_ref()
            .unwrap()[0],
    );
    assert_eq!(yaml_volume.local, toml_volume.local);
    assert_eq!(toml_volume.local, dir.join("code").display().to_string());
    assert_eq!(toml_volume.container, "/code");
    assert!(toml.config.tasks.contains_key("test"));

    std::fs::remove_dir_all(&dir).unwrap();
}

/// The repository ships its own dev-task config in *both* formats —
/// `batect.yml` (run via `ratect-compat`) and `ratect.toml` (run via
/// `ratect`) — so the project dogfoods both binaries. The two must describe
/// the same project; comparing their resolved `Config`s (as JSON, so field
/// order doesn't matter) fails loudly if an edit to one isn't mirrored in
/// the other.
#[tokio::test]
async fn the_two_root_dev_configs_agree() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let batect = root.join("batect.yml");
    let ratect = root.join("ratect.toml");

    let mut from_yaml = Config::load_from_file(&batect).await.unwrap();
    from_yaml
        .check_and_evaluate(base_path_for(&batect), &HashMap::new())
        .unwrap();

    let mut from_toml = Config::load_from_file_native(&ratect).await.unwrap();
    from_toml
        .check_and_evaluate(base_path_for(&ratect), &HashMap::new())
        .unwrap();

    assert_eq!(
        serde_json::to_value(&from_yaml.config).unwrap(),
        serde_json::to_value(&from_toml.config).unwrap(),
        "batect.yml and ratect.toml describe different projects — keep them in sync"
    );
}

/// Under native mode the parser follows the *extension*, so a YAML root
/// (or include) still loads — that's what lets a project migrate its root
/// to TOML while a `.yml` include stays as-is.
#[tokio::test]
async fn native_mode_still_parses_a_yaml_file_by_extension() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers: {}\ntasks: {}\n",
    )
    .unwrap();
    let loaded = Config::load_from_file_native(&dir.join("batect.yml"))
        .await
        .unwrap();
    assert_eq!(loaded.config.project_name, "demo");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// An unrecognized extension is rejected rather than guessed at — TOML and
/// YAML are too easy to confuse for a simple document to sniff safely.
#[tokio::test]
async fn native_mode_rejects_an_unrecognized_config_extension() {
    let dir = unique_temp_dir();
    std::fs::write(dir.join("config.txt"), "project_name = \"demo\"\n").unwrap();
    let result = Config::load_from_file_native(&dir.join("config.txt")).await;
    let message = format!("{:#}", result.unwrap_err());
    assert!(
        message.contains("Unrecognized config file extension"),
        "got: {message}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `ratect-compat` must not newly accept TOML: a `.toml` handed to the
/// compat path is parsed as YAML (exactly Batect's behavior) and fails,
/// rather than being silently understood as TOML.
#[tokio::test]
async fn compat_mode_does_not_accept_toml() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.toml"),
        "project_name = \"demo\"\n[containers.build-env]\nimage = \"alpine\"\n",
    )
    .unwrap();
    let result = Config::load_from_file(&dir.join("batect.toml")).await;
    assert!(result.is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn load_from_file_missing_file_errors() {
    let result = Config::load_from_file(Path::new("/nonexistent/batect.yml")).await;
    assert!(result.is_err());
}

/// The offline names primitive shell completion uses: sorted task names
/// from one file (TOML or YAML by extension), and — crucially — an empty
/// list rather than an error on a missing or broken file, so a `<TAB>` on a
/// half-written config stays silent.
#[test]
fn task_names_for_completion_reads_names_offline() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\n[tasks.check]\nrun = { container = \"a\" }\n\
             [tasks.build]\nrun = { container = \"a\" }\n",
    )
    .unwrap();
    assert_eq!(
        task_names_for_completion(&dir.join("ratect.toml")),
        vec!["build".to_string(), "check".to_string()]
    );

    // A YAML file works too — parsed by extension.
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ntasks:\n  ci:\n    prerequisites: [build]\n",
    )
    .unwrap();
    assert_eq!(
        task_names_for_completion(&dir.join("batect.yml")),
        vec!["ci".to_string()]
    );

    // Missing and broken files yield no completions, never an error.
    assert!(task_names_for_completion(&dir.join("nope.toml")).is_empty());
    std::fs::write(dir.join("broken.toml"), "this = is [not valid").unwrap();
    assert!(task_names_for_completion(&dir.join("broken.toml")).is_empty());

    std::fs::remove_dir_all(&dir).ok();
}

/// Completion follows local includes, and an include cycle (here the root
/// includes itself, and a fragment includes the root back) terminates
/// instead of looping — the `visited` set does both jobs.
#[test]
fn task_names_for_completion_follows_local_includes_without_looping() {
    let dir = unique_temp_dir();
    std::fs::create_dir_all(dir.join("ci")).unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\n\
             include = [{ path = \"ci/more.toml\" }, { path = \"ratect.toml\" }]\n\
             [tasks.build]\nrun = { container = \"a\" }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ci/more.toml"),
        "include = [{ path = \"../ratect.toml\" }]\n\
             [tasks.deploy]\nrun = { container = \"a\" }\n",
    )
    .unwrap();

    assert_eq!(
        task_names_for_completion(&dir.join("ratect.toml")),
        vec!["build".to_string(), "deploy".to_string()]
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// Completion still offers a `.yml`'s tasks when the loader refuses it for
/// using a native field (ratect#216): that refusal fails the load but stops
/// no file being read, and completion mirrors only the second (see
/// `task_names_for_completion`).
#[test]
fn completion_offers_the_tasks_of_a_yml_that_uses_a_native_field() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [{ path = \"frag.yml\" }]\n\
         [tasks.build]\nrun = { container = \"a\" }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("frag.yml"),
        "containers:\n  a:\n    image: alpine\n    stop_signal: SIGINT\n\
         tasks:\n  deploy:\n    run:\n      container: a\n",
    )
    .unwrap();

    let names = task_names_for_completion(&dir.join("ratect.toml"));
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(names, vec!["build".to_string(), "deploy".to_string()]);
}

/// Completion resolves a `~/...` local include where the loader does — the
/// home directory — so a project directory that happens to be named `~` is
/// not where it reads tasks from.
#[test]
fn task_names_for_completion_resolves_a_tilde_include_to_the_home_directory() {
    let dir = unique_temp_dir();
    let (name, _) = absent_from_home(&dir, "toml");
    std::fs::create_dir_all(dir.join("~")).unwrap();
    std::fs::write(
        dir.join("~").join(&name),
        "[tasks.shadow-task]\nrun = { container = \"a\" }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\ninclude = [{{ path = \"~/{name}\" }}]\n\
             [tasks.build]\nrun = {{ container = \"a\" }}\n"
        ),
    )
    .unwrap();

    assert_eq!(
        task_names_for_completion(&dir.join("ratect.toml")),
        vec!["build".to_string()]
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// Completion is confined to a bundle's clone exactly as loading is: a
/// `<TAB>` must not read a file the bundle picked from anywhere on the host,
/// which is what pulling only the *grants* half of a boundary through this
/// walk allowed until 0.25.0.
///
/// The bundle's own task is asserted too, and is not decoration: without it
/// the test passes just as well when the `type: git` arm is never reached at
/// all, which — given completion silently declines everything it cannot read
/// — is the likeliest way for it to rot.
#[test]
fn completion_will_not_follow_a_bundle_include_out_of_its_clone() {
    let scratch = unique_temp_dir();
    let cache_root = scratch.join("incl");
    let remote = "https://example.com/bundle.git";
    let clone = cache_root.join(crate::git_include::cache_key(&Remote::from(remote), "v1"));
    std::fs::create_dir_all(&clone).unwrap();

    // `../..` from the clone directory lands beside the cache root, so the
    // escape target is this test's own scratch space rather than whatever
    // else the temp directory happens to hold.
    std::fs::write(
        scratch.join("outside.toml"),
        "[tasks.leaked-task]\nrun = { container = \"a\" }\n",
    )
    .unwrap();
    std::fs::write(
        clone.join("ratect-bundle.toml"),
        "include = [{ path = \"../../outside.toml\" }]\n\
         [tasks.bundle-task]\nrun = { container = \"a\" }\n",
    )
    .unwrap();

    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        // Both ways out of a clone: the bundle's own local include (above),
        // and a `path` on the Git entry itself.
        format!(
            "project_name = \"demo\"\n\
             include = [\n\
             \x20 {{ type = \"git\", repo = \"{remote}\", ref = \"v1\" }},\n\
             \x20 {{ type = \"git\", repo = \"{remote}\", ref = \"v1\", path = \"../../outside.toml\" }},\n\
             ]\n"
        ),
    )
    .unwrap();

    assert_eq!(
        task_names_for_completion_in(&project.join("ratect.toml"), Some(&cache_root)),
        vec!["bundle-task".to_string()],
        "the bundle's own tasks are offered; the file outside its clone is not read"
    );

    std::fs::remove_dir_all(&scratch).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// Completion excludes a nested Git include the loader would also refuse —
/// a `<TAB>` must not offer a task belonging to a bundle `ratect run` would
/// then fail on. `collect_completion_task_names` already called
/// `include_trust::refusing_nested_git` before this test existed; nothing
/// asserted it (see RELEASES.md's `ContainerSpec`-adjacent candidate on
/// unifying this walk with the loader's).
#[test]
fn completion_excludes_a_nested_git_include_the_bundle_was_not_granted() {
    let scratch = unique_temp_dir();
    let cache_root = scratch.join("incl");
    let outer_remote = "https://example.com/outer.git";
    let inner_remote = "https://example.com/inner.git";
    let outer_clone = cache_root.join(crate::git_include::cache_key(
        &Remote::from(outer_remote),
        "v1",
    ));
    let inner_clone = cache_root.join(crate::git_include::cache_key(
        &Remote::from(inner_remote),
        "v1",
    ));
    std::fs::create_dir_all(&outer_clone).unwrap();
    std::fs::create_dir_all(&inner_clone).unwrap();

    // The outer bundle declares a nested Git include of its own, without
    // `allow_nested_git_includes` — refused, so its tasks must never appear.
    std::fs::write(
        outer_clone.join("ratect-bundle.toml"),
        format!(
            "include = [{{ type = \"git\", repo = \"{inner_remote}\", ref = \"v1\" }}]\n\
             [tasks.outer-task]\nrun = {{ container = \"a\" }}\n"
        ),
    )
    .unwrap();
    std::fs::write(
        inner_clone.join("ratect-bundle.toml"),
        "[tasks.inner-task]\nrun = { container = \"a\" }\n",
    )
    .unwrap();

    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n\
             include = [{{ type = \"git\", repo = \"{outer_remote}\", ref = \"v1\" }}]\n"
        ),
    )
    .unwrap();

    assert_eq!(
        task_names_for_completion_in(&project.join("ratect.toml"), Some(&cache_root)),
        vec!["outer-task".to_string()],
        "the outer bundle's own task is offered; the nested bundle it was not granted is not"
    );

    std::fs::remove_dir_all(&scratch).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// Completion declines a Git include whose entry the loader refuses for a
/// native-only field written in a `.yml` (decisions/0021), as it declines one
/// refused for nesting: that include's tasks are not offered. Like that
/// refusal, it fails the whole load, but completion still offers the rest.
#[test]
fn completion_excludes_a_git_include_whose_yaml_entry_sets_a_native_only_field() {
    let scratch = unique_temp_dir();
    let cache_root = scratch.join("incl");
    let remote = "https://example.com/bundle.git";
    let clone = cache_root.join(crate::git_include::cache_key(&Remote::from(remote), "v1"));
    std::fs::create_dir_all(&clone).unwrap();
    std::fs::write(
        clone.join("ratect-bundle.toml"),
        "[tasks.bundle-task]\nrun = { container = \"a\" }\n",
    )
    .unwrap();

    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [{ path = \"shared.yml\" }]\n\
         [tasks.root-task]\nrun = { container = \"a\" }\n",
    )
    .unwrap();
    for (entry, offered) in [
        ("", vec!["bundle-task", "root-task"]),
        ("    allow_nested_git_includes: false\n", vec!["root-task"]),
    ] {
        std::fs::write(
            project.join("shared.yml"),
            format!("include:\n  - type: git\n    repo: {remote}\n    ref: v1\n{entry}"),
        )
        .unwrap();
        assert_eq!(
            task_names_for_completion_in(&project.join("ratect.toml"), Some(&cache_root)),
            offered,
            "entry: {entry:?}"
        );
    }

    std::fs::remove_dir_all(&scratch).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// A helper: run the native load-and-resolve path on a single TOML string
/// written to a temp `ratect.toml`, returning the resolved project.
async fn load_native_toml(body: &str) -> Result<LoadedProject> {
    let dir = unique_temp_dir();
    let path = dir.join("ratect.toml");
    std::fs::write(&path, body).unwrap();
    let result = load_project_native(&path, running_0_12(), &LoadOutput::default()).await;
    std::fs::remove_dir_all(&dir).ok();
    result
}

/// A `ratect.toml` `environment` value of any TOML type still loads as that
/// value's string form: keeping a YAML scalar's source text (#378) changed
/// nothing for the native format, whose parser hands the string read a
/// typed value rather than text.
#[tokio::test]
async fn a_native_environment_value_of_any_toml_type_loads_as_its_string_form() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.app]
image = "alpine:3.18"
environment = { A = 1, B = 1.5, C = true }

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    let env = project.config.containers["app"]
        .environment
        .as_ref()
        .unwrap();
    assert_eq!(env["A"], "1");
    assert_eq!(env["B"], "1.5");
    assert_eq!(env["C"], "true");
}

/// The heart of `extends`: a child inherits every field it doesn't set,
/// and a field it *does* set replaces the parent's outright (shallow —
/// here `environment` is fully the child's, not merged).
#[tokio::test]
async fn extends_inherits_unset_fields_and_child_overrides_win() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"
working_directory = "/base"
environment = { TZ = "UTC", CI = "true" }

[containers.app]
extends = "base"
working_directory = "/app"
environment = { TZ = "Europe/London" }

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    let app = &project.config.containers["app"];
    // Inherited (child left unset).
    assert_eq!(app.image.as_deref(), Some("alpine:3.18"));
    // Overridden (child set its own).
    assert_eq!(app.working_directory.as_deref(), Some("/app"));
    // Shallow: the child's environment replaces the parent's entirely, so
    // the parent's CI entry is gone, not merged in.
    let env = app.environment.as_ref().unwrap();
    assert_eq!(env.get("TZ").map(String::as_str), Some("Europe/London"));
    assert!(!env.contains_key("CI"));
    // The `extends` field is consumed — the resolved container has none.
    assert!(app.extends.is_none());
}

/// `extends` chains transitively: `a` -> `b` -> `c`, each level filling
/// what the one below left unset.
#[tokio::test]
async fn extends_chains_transitively() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.c]
image = "alpine:3.18"
working_directory = "/c"

[containers.b]
extends = "c"
working_directory = "/b"
command = "b-cmd"

[containers.a]
extends = "b"
command = "a-cmd"

[tasks.t]
run = { container = "a" }
"#,
    )
    .await
    .unwrap();

    let a = &project.config.containers["a"];
    assert_eq!(a.image.as_deref(), Some("alpine:3.18")); // from c
    assert_eq!(a.working_directory.as_deref(), Some("/b")); // from b
    assert_eq!(a.command.as_deref(), Some("a-cmd")); // a's own
}

/// An inherited relative path is resolved against the file of the
/// container that supplied it, so the child gets the parent's absolute
/// path, not one re-anchored to the child's own location. Here both
/// containers share the root file, so the point is simply that the
/// inherited `build_directory` is evaluated to an absolute, correct path.
#[tokio::test]
async fn extends_inherits_a_path_resolved_against_its_supplier() {
    let dir = unique_temp_dir();
    std::fs::create_dir_all(dir.join("ctx")).unwrap();
    let path = dir.join("ratect.toml");
    std::fs::write(
        &path,
        r#"
project_name = "demo"

[containers.base]
build_directory = "ctx"

[containers.app]
extends = "base"

[tasks.t]
run = { container = "app" }
"#,
    )
    .unwrap();
    let project = load_project_native(&path, running_0_12(), &LoadOutput::default())
        .await
        .unwrap();
    let evaluated = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap();
    assert_eq!(
        evaluated.containers["app"].build_directory,
        Some(dir.join("ctx").display().to_string())
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// The reason `extends` records each field's supplier: a `base` in an
/// included file in a *different directory* has its relative
/// `build_directory` anchored to *its own* file's directory, and a child
/// in the root that inherits it must keep that anchoring — not resolve it
/// against the child's own directory. This is the cross-boundary case the
/// supplier exists to protect (`extends_inherits_a_path_resolved_against_its_supplier`
/// only covers the same-directory case); evaluating against the child's
/// own file would silently re-anchor the path here.
#[tokio::test]
async fn extends_across_an_include_boundary_keeps_the_parents_path_anchoring() {
    let dir = unique_temp_dir();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(
        dir.join("sub/base.toml"),
        "[containers.base]\nbuild_directory = \"ctx\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        r#"
project_name = "demo"
include = [{ path = "sub/base.toml" }]

[containers.app]
extends = "base"

[tasks.t]
run = { container = "app" }
"#,
    )
    .unwrap();

    let project = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap();
    let evaluated = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap();
    let build_directory = evaluated.containers["app"].build_directory.clone().unwrap();
    // Anchored to the parent's own directory (`sub/`), not the child's root.
    assert_eq!(
        build_directory,
        dir.join("sub").join("ctx").display().to_string()
    );
    assert_ne!(build_directory, dir.join("ctx").display().to_string());

    std::fs::remove_dir_all(&dir).ok();
}

/// The slice `validate_image_sources_in_compat` and its siblings now take
/// (ratect#214), for a test that builds containers by hand rather than
/// loading a file: no origin, so every one is judged — which is what a
/// hand-built `Config` means.
fn batect_shaped_for_test(containers: &IndexMap<String, Container>) -> Vec<BatectShaped<'_>> {
    containers
        .iter()
        .map(|(name, container)| BatectShaped {
            name: name.as_str(),
            container,
            origin: None,
        })
        .collect()
}

/// A native project whose root `ratect.toml` includes one fragment — the
/// shape ratect#214's rule is about: the *file* a container is declared in
/// decides which fields and semantics apply to it, not the project that
/// includes it. Returns the fragment's own path so a test can assert the
/// error names it.
async fn load_native_including(
    fragment_name: &str,
    fragment: &str,
) -> (std::path::PathBuf, Result<LoadedProject>) {
    let dir = unique_temp_dir();
    let fragment_path = dir.join(fragment_name);
    std::fs::write(&fragment_path, fragment).unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\ninclude = [{{ path = \"{fragment_name}\" }}]\n\n\
             [tasks.t]\nrun = {{ container = \"app\" }}\n"
        ),
    )
    .unwrap();
    let result = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await;
    std::fs::remove_dir_all(&dir).ok();
    (fragment_path, result)
}

/// A `.yml` file is Batect-shaped wherever it is included (ratect#214): a
/// native-only field declared in one is rejected even though the project
/// including it is native, because the file — not the project — is what
/// decides. [decisions/0003](../../decisions/0003-ratect-native-config-format.md)
/// says as much of `extends` ("never the reverse"); this covers every
/// native-only field, and the error must name the file that declared it,
/// which is the only way to find it among several includes.
#[tokio::test]
async fn native_only_fields_are_rejected_in_a_yaml_include_of_a_native_project() {
    for (field, declaration) in [
        ("extends", "    extends: base\n"),
        ("run_to_completion", "    run_to_completion: true\n"),
        (
            "external_health_check",
            "    external_health_check:\n      type: tcp\n      port: 8080\n",
        ),
        ("stop_signal", "    stop_signal: SIGINT\n"),
        ("stop_grace_period", "    stop_grace_period: 30s\n"),
        (
            "ulimits",
            "    ulimits:\n      - name: nofile\n        soft: 10\n",
        ),
        ("dns", "    dns:\n      - 1.1.1.1\n"),
        ("dns_search", "    dns_search:\n      - corp.example.com\n"),
        ("dns_options", "    dns_options:\n      - ndots:2\n"),
        ("network_mode", "    network_mode: host\n"),
        ("user", "    user: app\n"),
        ("user", "    user: 1000\n"),
        ("group", "    group: staff\n"),
        ("groups", "    groups:\n      - docker\n      - 999\n"),
        ("identity", "    identity:\n      home: /home/me\n"),
        (
            "scope",
            "    volumes:\n      - type: cache\n        name: c\n        container: /c\n        \
             scope: shared\n",
        ),
        (
            "run_in",
            "    setup_commands:\n      - command: echo hi\n        run_in: other\n",
        ),
    ] {
        let fragment =
            format!("containers:\n  app:\n    image: alpine:3.18\n{declaration}  base:\n    image: alpine:3.18\n  other:\n    image: alpine:3.18\n");
        let (path, result) = load_native_including("frag.yml", &fragment).await;
        let error = format!(
            "{:#}",
            result.err().unwrap_or_else(|| panic!(
                "'{field}' is native-only and must be rejected in a YAML include"
            ))
        );
        assert!(
            error.contains(field),
            "the error for '{field}' should name the field: {error}"
        );
        assert!(
            error.contains(&path.display().to_string()),
            "the error for '{field}' should name the file that declared it: {error}"
        );
    }
}

/// A rejection has to name a file the reader can go and edit. For a
/// Git-included container that is the bundle, not the `~/.ratect/incl`
/// clone-cache path Ratect actually read — the same identity
/// `include_trust`'s own refusals use (ratect#214).
#[test]
fn a_git_included_file_is_named_by_its_bundle_not_the_clone_cache() {
    let boundary = ungranted_git_boundary_at(PathBuf::from("/cache/abc123"));
    let described = describe_origin(
        Path::new("/cache/abc123/containers/base.yml"),
        Some(&boundary),
    );

    assert_eq!(
        described,
        "'containers/base.yml' from the bundle 'https://example.com/bundle.git' at 'v1.0.0'"
    );
    assert!(
        !described.contains("/cache/abc123"),
        "the clone-cache path is not somewhere anyone can edit: {described}"
    );
}

/// A locally-included file is its own path — there is no bundle to name,
/// and the path is exactly where to go.
#[test]
fn a_local_file_is_named_by_its_own_path() {
    assert_eq!(
        describe_origin(Path::new("/project/frag.yml"), None),
        "\"/project/frag.yml\""
    );
}

/// The rule reaches a native project's *root* file too, not only its
/// includes: `ratect -f batect.yml` reads a Batect file, so it reads it as
/// one. The docs and changelog both promise this case specifically.
#[tokio::test]
async fn a_yaml_root_file_is_batect_shaped_even_under_the_native_binary() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    \
         stop_signal: SIGINT\ntasks:\n  t:\n    run:\n      container: app\n",
    )
    .unwrap();
    let error = load_project_native(&path, running_0_12(), &LoadOutput::default())
        .await
        .expect_err("a YAML root file keeps Batect's rules");
    let error = format!("{error:#}");
    std::fs::remove_dir_all(&dir).ok();

    assert!(
        error.contains("stop_signal"),
        "the error should name the field: {error}"
    );
    assert!(
        error.contains(&path.display().to_string()),
        "the error should name the file that declared it: {error}"
    );
}

/// An abstract `extends` base needs a native file: it has neither `image`
/// nor `build_directory`, which is Batect's own one-image-source rule, and
/// a YAML file has no `extends` to justify the exception.
#[tokio::test]
async fn an_abstract_base_declared_in_a_yaml_include_is_rejected() {
    let (_, result) = load_native_including(
        "frag.yml",
        "containers:\n  base:\n    working_directory: /code\n  app:\n    image: alpine:3.18\n",
    )
    .await;
    let error = format!(
        "{:#}",
        result.expect_err("a YAML file may not declare a container with no image source")
    );
    assert!(
        error.contains("base") && error.contains("neither 'image' nor 'build_directory'"),
        "the error should name the base and what it lacks: {error}"
    );
    assert!(
        error.contains("frag.yml"),
        "the error should name the file that declared it: {error}"
    );
}

/// The semantic half of the same rule: `batect.yml` resolves no expression
/// in `image`, so a container declared in a `.yml` doesn't either, however
/// native the project including it is.
#[tokio::test]
async fn an_image_expression_is_rejected_in_a_yaml_include_of_a_native_project() {
    let (_, result) = load_native_including(
        "frag.yml",
        "containers:\n  app:\n    image: \"alpine:${TAG:-3.18}\"\n",
    )
    .await;
    let error = format!(
        "{:#}",
        result.expect_err("a YAML file resolves no image expression")
    );
    assert!(
        error.contains("image"),
        "the error should name the field: {error}"
    );
}

/// And the other semantic divergence: exactly one of `image`/
/// `build_directory` is Batect's rule, and a `.yml` file keeps it. The
/// native relaxation exists only because `extends` needs a way to override
/// an inherited build — and a YAML file has no `extends` to begin with.
#[tokio::test]
async fn a_yaml_included_container_with_both_image_and_build_directory_is_rejected() {
    let (_, result) = load_native_including(
        "frag.yml",
        "containers:\n  app:\n    image: alpine:3.18\n    build_directory: ctx\n",
    )
    .await;
    let error = format!(
        "{:#}",
        result.expect_err("a YAML file keeps Batect's one-image-source rule")
    );
    assert!(
        error.contains("app"),
        "the error should name the container: {error}"
    );
}

/// The control: the very same fields in a `.toml` fragment of the same
/// project are fine. Without this, the rule above could be "native fields
/// are rejected in any included file", which is not the rule.
#[tokio::test]
async fn the_same_native_fields_are_accepted_in_a_toml_include() {
    let (_, result) = load_native_including(
        "frag.toml",
        r#"
[containers.app]
image = "alpine:${TAG:-3.18}"
stop_signal = "SIGINT"
ulimits = [{ name = "nofile", soft = 10 }]
"#,
    )
    .await;
    let project = result.expect("a TOML fragment of a native project keeps native rules");
    assert_eq!(
        project.config.containers["app"].stop_signal.as_deref(),
        Some("SIGINT")
    );
    let evaluated = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap();
    assert_eq!(
        evaluated.containers["app"].image.as_deref(),
        Some("alpine:3.18"),
        "a TOML-declared container still resolves expressions in image"
    );
}

/// The dialect is the project's, not the file's: a task container declared
/// in a `.yml` include of a native project is still run under native rules
/// (no task-container readiness gate — decisions/0012), even though the
/// same file keeps Batect's rules for which fields it may use.
#[tokio::test]
async fn a_native_project_is_native_whatever_file_declares_its_task_container() {
    let (_, result) = load_native_including(
        "frag.yml",
        "containers:\n  app:\n    image: alpine:3.18\n    setup_commands:\n      - command: ./migrate.sh\n",
    )
    .await;
    let project = result.expect("a YAML fragment of a native project loads");
    assert_eq!(project.dialect, Dialect::Native);
}

#[tokio::test]
async fn a_batect_compatible_project_is_batect_compatible() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n",
    )
    .unwrap();
    let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(project.dialect, Dialect::BatectCompatible);
}

/// `extends` reaches across the *format* boundary: a native container
/// inherits from one defined in an included YAML file, because the
/// container namespace is flat once includes are merged (ADR-0003's
/// "flows one way"). Also covers per-extension parser selection for local
/// includes from a native root — a `.yml` and a `.toml` fragment in one
/// project, each parsed as its own format.
#[tokio::test]
async fn extends_can_inherit_from_a_container_defined_in_a_yaml_include() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("base.yml"),
        "containers:\n  base:\n    image: alpine:3.18\n    working_directory: /base\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("more.toml"),
        "[containers.sidecar]\nimage = \"redis:7\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        r#"
project_name = "demo"
include = [{ path = "base.yml" }, { path = "more.toml" }]

[containers.app]
extends = "base"

[tasks.t]
run = { container = "app" }
"#,
    )
    .unwrap();

    let project = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap();
    let app = &project.config.containers["app"];
    assert_eq!(app.image.as_deref(), Some("alpine:3.18"));
    assert_eq!(app.working_directory.as_deref(), Some("/base"));
    // The TOML fragment came through its own parser.
    assert_eq!(
        project.config.containers["sidecar"].image.as_deref(),
        Some("redis:7")
    );

    std::fs::remove_dir_all(&dir).ok();
}

/// A longer cycle than the two-node and self-cases already covered, so the
/// ancestor-path walk is pinned for a chain rather than just an immediate
/// repeat.
#[tokio::test]
async fn a_three_container_extends_cycle_errors() {
    let err = load_native_toml(
        r#"
project_name = "demo"
[containers.a]
extends = "b"
[containers.b]
extends = "c"
[containers.c]
extends = "a"
[tasks.t]
run = { container = "a" }
"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("cyclic 'extends'"),
        "got: {err:#}"
    );
}

#[tokio::test]
async fn extends_a_missing_container_errors() {
    let err = load_native_toml(
        r#"
project_name = "demo"
[containers.app]
extends = "nope"
image = "alpine"
[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains("extends 'nope', which is not defined"),
        "got: {message}"
    );
}

#[tokio::test]
async fn extends_a_cycle_errors() {
    let err = load_native_toml(
        r#"
project_name = "demo"
[containers.a]
extends = "b"
[containers.b]
extends = "a"
[tasks.t]
run = { container = "a" }
"#,
    )
    .await
    .unwrap_err();
    let message = format!("{err:#}");
    assert!(message.contains("cyclic 'extends'"), "got: {message}");
}

#[tokio::test]
async fn a_container_extending_itself_is_a_cycle() {
    let err = load_native_toml(
        r#"
project_name = "demo"
[containers.a]
extends = "a"
[tasks.t]
run = { container = "a" }
"#,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:#}").contains("cyclic 'extends'"));
}

/// `extends` is native-only: a `batect.yml` using it is rejected (not
/// silently ignored), keeping `ratect-compat` a faithful Batect match.
#[tokio::test]
async fn extends_is_rejected_in_compat_mode() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
            &path,
            "project_name: demo\ncontainers:\n  app:\n    extends: base\n    image: alpine\ntasks: {}\n",
        )
        .unwrap();
    let err = load_project(&path, &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        format!("{err:#}").contains("uses 'extends'"),
        "expected a compat rejection"
    );
}

#[tokio::test]
async fn parses_run_to_completion() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.migrate]
image = "alpine:3.18"
run_to_completion = true

[containers.app]
image = "alpine:3.18"
dependencies = ["migrate"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    assert_eq!(
        project.config.containers["migrate"].run_to_completion,
        Some(true)
    );
}

/// `run_in` (ratect#111): a setup command can name one of the declaring
/// container's own dependencies to exec into instead of the container that
/// declares it.
#[tokio::test]
async fn parses_setup_command_run_in() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.db-seed-client]
image = "my-org/db-tools:latest"
command = "sleep infinity"

[containers.db]
image = "postgres:16"
dependencies = ["db-seed-client"]
setup_commands = [{ command = "./seed.sh", run_in = "db-seed-client" }]

[containers.app]
image = "alpine:3.18"
dependencies = ["db"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    assert_eq!(
        project.config.containers["db"]
            .setup_commands
            .as_ref()
            .unwrap()[0]
            .run_in
            .as_deref(),
        Some("db-seed-client")
    );
}

/// A sibling is exactly the case the dependency restriction exists to
/// refuse: nothing orders it against the declaring container, so the target
/// may not be running when the command would exec into it.
#[tokio::test]
async fn setup_command_run_in_rejects_a_container_that_is_not_a_dependency() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.db-seed-client]
image = "my-org/db-tools:latest"

[containers.db]
image = "postgres:16"
setup_commands = [{ command = "./seed.sh", run_in = "db-seed-client" }]

[tasks.t]
run = { container = "db" }
"#,
    )
    .await
    .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains("'run_in' set to 'db-seed-client'")
            && message.contains("not one of that container's own dependencies"),
        "got: {message}"
    );
}

/// A *task's* own `dependencies` is refused too, even though it genuinely
/// does order the target ahead of that task's main container. The ordering
/// holds for one task, and a container is not owned by one task — the same
/// one used as an ordinary dependency elsewhere would silently lose it. This
/// pins the judgement, so the next reader finds it deliberate rather than
/// assuming the runtime simply couldn't resolve the target.
#[tokio::test]
async fn setup_command_run_in_rejects_a_task_level_dependency() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.db-seed-client]
image = "my-org/db-tools:latest"

[containers.db]
image = "postgres:16"
setup_commands = [{ command = "./seed.sh", run_in = "db-seed-client" }]

[tasks.t]
dependencies = ["db-seed-client"]
run = { container = "db" }
"#,
    )
    .await
    .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains("not one of that container's own dependencies")
            && message.contains("Ordering it from a task's own 'dependencies' is not enough"),
        "got: {message}"
    );
}

/// Naming the declaring container itself is what omitting `run_in` means, so
/// it has to be accepted rather than caught by the dependency rule.
#[tokio::test]
async fn setup_command_run_in_may_name_the_declaring_container_itself() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.db]
image = "postgres:16"
setup_commands = [{ command = "./seed.sh", run_in = "db" }]

[tasks.t]
run = { container = "db" }
"#,
    )
    .await
    .unwrap();

    assert_eq!(
        project.config.containers["db"]
            .setup_commands
            .as_ref()
            .unwrap()[0]
            .run_in
            .as_deref(),
        Some("db")
    );
}

/// A `run_to_completion` dependency has already exited by the time it counts
/// as ready, so there is no live process for `docker exec` to target — a
/// load-time error rather than an obscure Docker one mid-run.
#[tokio::test]
async fn setup_command_run_in_rejects_a_run_to_completion_dependency() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.migrate]
image = "alpine:3.18"
run_to_completion = true

[containers.db]
image = "postgres:16"
dependencies = ["migrate"]
setup_commands = [{ command = "./seed.sh", run_in = "migrate" }]

[containers.app]
image = "alpine:3.18"
dependencies = ["db"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains("'run_in' set to 'migrate'")
            && message.contains("run-to-completion dependency"),
        "got: {message}"
    );
}

/// The `dependencies` a `run_in` target has to be in may have been inherited
/// — which is why the check runs after `extends` resolution, not during the
/// per-container validation pass that precedes it.
#[tokio::test]
async fn setup_command_run_in_counts_dependencies_inherited_via_extends() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.db-seed-client]
image = "my-org/db-tools:latest"

[containers.base-db]
image = "postgres:16"
dependencies = ["db-seed-client"]

[containers.db]
extends = "base-db"
setup_commands = [{ command = "./seed.sh", run_in = "db-seed-client" }]

[tasks.t]
run = { container = "db" }
"#,
    )
    .await
    .unwrap();

    assert_eq!(
        project.config.containers["db"].dependencies.as_deref(),
        Some(&["db-seed-client".to_string()][..])
    );
}

/// `run_in` is native-only, same reasoning as `run_to_completion` below:
/// Batect has no equivalent (batect#286 is still unbuilt), so a `batect.yml`
/// using it is rejected rather than quietly running the command in the
/// declaring container instead.
#[tokio::test]
async fn setup_command_run_in_is_rejected_in_compat_mode() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  seed-client:\n    image: alpine\n  db:\n    \
         image: postgres\n    dependencies: [seed-client]\n    setup_commands:\n      - \
         command: ./seed.sh\n        run_in: seed-client\ntasks: {}\n",
    )
    .unwrap();
    let err = load_project(&path, &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        format!("{err:#}").contains("has a setup command using 'run_in'"),
        "expected a compat rejection, got: {err:#}"
    );
}

/// `run_to_completion` is native-only, same reasoning as `extends`: a
/// `batect.yml` using it is rejected rather than silently ignored, since
/// Batect has no such concept.
#[tokio::test]
async fn run_to_completion_is_rejected_in_compat_mode() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  migrate:\n    image: alpine\n    run_to_completion: true\ntasks: {}\n",
    )
    .unwrap();
    let err = load_project(&path, &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        format!("{err:#}").contains("uses 'run_to_completion'"),
        "expected a compat rejection, got: {err:#}"
    );
}

#[tokio::test]
async fn run_to_completion_rejects_a_health_check() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.migrate]
image = "alpine:3.18"
run_to_completion = true
[containers.migrate.health_check]
command = "true"

[containers.app]
image = "alpine:3.18"
dependencies = ["migrate"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("'run_to_completion' set, but also has 'health_check'"),
        "got: {err:#}"
    );
}

#[tokio::test]
async fn run_to_completion_rejects_setup_commands() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.migrate]
image = "alpine:3.18"
run_to_completion = true
setup_commands = [{ command = "./migrate.sh" }]

[containers.app]
image = "alpine:3.18"
dependencies = ["migrate"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("'run_to_completion' set, but also has 'setup_commands'"),
        "got: {err:#}"
    );
}

#[tokio::test]
async fn run_to_completion_is_inherited_via_extends() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"
run_to_completion = true

[containers.migrate]
extends = "base"

[containers.app]
image = "alpine:3.18"
dependencies = ["migrate"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    assert_eq!(
        project.config.containers["migrate"].run_to_completion,
        Some(true)
    );
}

/// `stop_signal` is native-only (ratect#112), same reasoning as `extends`: a
/// `batect.yml` using it is rejected rather than silently ignored, since
/// Batect has no such field.
#[tokio::test]
async fn stop_signal_is_rejected_in_compat_mode() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  app:\n    image: alpine\n    stop_signal: SIGINT\ntasks: {}\n",
    )
    .unwrap();
    let err = load_project(&path, &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        format!("{err:#}").contains("uses 'stop_signal'"),
        "expected a compat rejection, got: {err:#}"
    );
}

/// `stop_grace_period` is native-only (ratect#112), same reasoning as
/// `stop_signal` above.
#[tokio::test]
async fn stop_grace_period_is_rejected_in_compat_mode() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  app:\n    image: alpine\n    stop_grace_period: 30s\ntasks: {}\n",
    )
    .unwrap();
    let err = load_project(&path, &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        format!("{err:#}").contains("uses 'stop_grace_period'"),
        "expected a compat rejection, got: {err:#}"
    );
}

#[tokio::test]
async fn stop_signal_and_stop_grace_period_are_inherited_via_extends() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"
stop_signal = "SIGINT"
stop_grace_period = "30s"

[containers.app]
extends = "base"

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    assert_eq!(
        project.config.containers["app"].stop_signal,
        Some("SIGINT".to_string())
    );
    assert_eq!(
        project.config.containers["app"].stop_grace_period,
        Some(std::time::Duration::from_secs(30))
    );
}

/// `ulimits` is native-only (ratect#95), same reasoning as `stop_signal`
/// above: Batect has no such field, so a `batect.yml` using it is rejected
/// rather than silently ignored.
#[tokio::test]
async fn ulimits_are_rejected_in_compat_mode() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  app:\n    image: alpine\n    ulimits:\n      - name: nofile\n        soft: 1024\ntasks: {}\n",
    )
    .unwrap();
    let err = load_project(&path, &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        format!("{err:#}").contains("uses 'ulimits'"),
        "expected a compat rejection, got: {err:#}"
    );
}

#[tokio::test]
async fn ulimits_parse_from_the_native_object_form_and_are_inherited_via_extends() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"
ulimits = [{ name = "nofile", soft = 1024, hard = 2048 }]

[containers.app]
extends = "base"

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    assert_eq!(
        project.config.containers["app"].ulimits,
        Some(vec![Ulimit {
            name: UlimitResource::Nofile,
            soft: 1024,
            hard: 2048,
        }])
    );
}

/// A child's own `ulimits` replaces the inherited list outright, like every
/// other `extends` field — no per-resource merging.
#[tokio::test]
async fn a_childs_own_ulimits_replace_the_inherited_list() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"
ulimits = [{ name = "nofile", soft = 1024, hard = 2048 }]

[containers.app]
extends = "base"
ulimits = [{ name = "nproc", soft = 512, hard = 512 }]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    assert_eq!(
        project.config.containers["app"].ulimits,
        Some(vec![Ulimit {
            name: UlimitResource::Nproc,
            soft: 512,
            hard: 512,
        }])
    );
}

/// `dns`/`dns_search`/`dns_options` (ratect#105) parse from a native
/// container's own definition, and are inherited via `extends` like every
/// other field.
#[tokio::test]
async fn dns_fields_parse_from_native_and_are_inherited_via_extends() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"
dns = ["1.1.1.1", "2606:4700:4700::1111"]
dns_search = ["corp.example.com"]
dns_options = ["ndots:2", "timeout:3"]

[containers.app]
extends = "base"

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    let app = &project.config.containers["app"];
    assert_eq!(
        app.dns,
        Some(vec![
            "1.1.1.1".to_string(),
            "2606:4700:4700::1111".to_string(),
        ])
    );
    assert_eq!(app.dns_search, Some(vec!["corp.example.com".to_string()]));
    assert_eq!(
        app.dns_options,
        Some(vec!["ndots:2".to_string(), "timeout:3".to_string()])
    );
}

/// Each of the three is independent: setting one leaves the other two unset.
#[tokio::test]
async fn dns_fields_are_independent_and_default_to_none() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.app]
image = "alpine:3.18"
dns_search = ["corp.example.com"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    let app = &project.config.containers["app"];
    assert_eq!(app.dns, None);
    assert_eq!(app.dns_search, Some(vec!["corp.example.com".to_string()]));
    assert_eq!(app.dns_options, None);
}

/// A `dns` entry that isn't an IP address is rejected when the file loads.
/// Docker's API rejects it too, but only at container creation and in terms
/// of its own JSON decoding (`invalid JSON: ParseAddr("…")`), naming no
/// field.
#[tokio::test]
async fn a_dns_entry_that_is_not_an_ip_address_is_rejected() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.app]
image = "alpine:3.18"
dns = ["resolver.example.com"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains("'app'")
            && message.contains("'dns'")
            && message.contains("'resolver.example.com'")
            && message.contains("not an IP address"),
        "the error should name the container, the field and the entry, and say why: \
         {message}"
    );
}

/// In a Batect-format file, any `dns` is rejected as native-only — including
/// one that isn't an IP address, which must get that same rejection rather
/// than an address-syntax error naming neither the field nor the container.
#[tokio::test]
async fn a_dns_entry_that_is_not_an_ip_address_is_rejected_as_native_only_in_compat_mode() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  app:\n    image: alpine\n    dns:\n      - resolver.example.com\ntasks: {}\n",
    )
    .unwrap();
    let err = load_project(&path, &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        format!("{err:#}").contains("uses 'dns'"),
        "expected the native-only rejection, got: {err:#}"
    );
}

/// All three are native-only (ratect#105) — Batect's own `Container` has no
/// equivalent — so a `batect.yml` using any of them is rejected rather than
/// silently ignored.
#[tokio::test]
async fn dns_fields_are_rejected_in_compat_mode() {
    for (field, declaration) in [
        ("dns", "    dns:\n      - 1.1.1.1\n"),
        ("dns_search", "    dns_search:\n      - corp.example.com\n"),
        ("dns_options", "    dns_options:\n      - ndots:2\n"),
    ] {
        let dir = unique_temp_dir();
        let path = dir.join("batect.yml");
        std::fs::write(
            &path,
            format!(
                "project_name: demo\ncontainers:\n  app:\n    image: alpine\n{declaration}tasks: {{}}\n"
            ),
        )
        .unwrap();
        let err = load_project(&path, &LoadOutput::default())
            .await
            .unwrap_err();
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            format!("{err:#}").contains(&format!("uses '{field}'")),
            "expected a compat rejection of '{field}', got: {err:#}"
        );
    }
}

/// Fixed at the container's own definition (ratect#105): neither a task's
/// `run` block nor a dependency's `customise` overlay has these fields, so
/// `deny_unknown_fields` rejects them structurally.
#[tokio::test]
async fn dns_fields_are_rejected_on_a_tasks_run_block_and_customise_overlay() {
    for field in ["dns", "dns_search", "dns_options"] {
        let value = if field == "dns" { "1.1.1.1" } else { "x" };
        for (place, table) in [
            ("run", "[tasks.t.run]\ncontainer = \"app\""),
            (
                "customise",
                "[tasks.t]\nrun = { container = \"app\" }\n\n[tasks.t.customise.db]",
            ),
        ] {
            let err = load_native_toml(&format!(
                "project_name = \"demo\"\n\n\
                 [containers.app]\nimage = \"alpine:3.18\"\ndependencies = [\"db\"]\n\n\
                 [containers.db]\nimage = \"alpine:3.18\"\n\n\
                 {table}\n{field} = [\"{value}\"]\n"
            ))
            .await
            .err()
            .unwrap_or_else(|| panic!("'{field}' must be rejected on a task's {place}"));
            let message = format!("{err:#}");
            assert!(
                message.contains(&format!("unknown field `{field}`")),
                "'{field}' on {place} should be an unknown field: {message}"
            );
        }
    }
}

/// `network_mode` (ratect#106) parses all three of Docker's own spellings
/// from a native container's definition, and is inherited via `extends`.
#[tokio::test]
async fn network_mode_parses_each_form_and_is_inherited_via_extends() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"
network_mode = "host"

[containers.inherits]
extends = "base"

[containers.isolated]
image = "alpine:3.18"
network_mode = "none"

[containers.peer]
image = "alpine:3.18"

[containers.sharer]
image = "alpine:3.18"
dependencies = ["peer"]
network_mode = "container:peer"

[containers.app]
image = "alpine:3.18"
dependencies = ["inherits", "isolated", "sharer"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    let containers = &project.config.containers;
    assert_eq!(containers["inherits"].network_mode, Some(NetworkMode::Host));
    assert_eq!(containers["isolated"].network_mode, Some(NetworkMode::None));
    assert_eq!(
        containers["sharer"].network_mode,
        Some(NetworkMode::Container("peer".to_string()))
    );
    assert_eq!(containers["app"].network_mode, None);
}

/// Anything other than `host`, `none` or `container:<name>` — including a
/// `container:` with no name — is refused, naming the accepted forms.
#[tokio::test]
async fn a_network_mode_that_is_not_one_of_the_three_forms_is_rejected() {
    for value in ["bridge", "container:", "Host"] {
        let err = load_native_toml(&format!(
            "project_name = \"demo\"\n\n[containers.app]\nimage = \"alpine:3.18\"\n\
             network_mode = \"{value}\"\n\n[tasks.t]\nrun = {{ container = \"app\" }}\n"
        ))
        .await
        .err()
        .unwrap_or_else(|| panic!("'{value}' must be rejected"));
        let message = format!("{err:#}");
        assert!(
            message.contains(&format!("'{value}' is not a network mode"))
                && message.contains("'container:<name>'"),
            "the error should name the value and the accepted forms: {message}"
        );
    }
}

/// A `container:<name>` target has to be one of the container's own
/// `dependencies` — the graph that already orders startup — and that is
/// judged after `extends`, so an inherited dependency counts.
#[tokio::test]
async fn a_network_mode_container_target_must_be_one_of_its_own_dependencies() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.peer]
image = "alpine:3.18"

[containers.app]
image = "alpine:3.18"
network_mode = "container:peer"

[tasks.t]
run = { container = "app" }
dependencies = ["peer"]
"#,
    )
    .await
    .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains("'app'")
            && message.contains("'network_mode'")
            && message.contains("'peer'")
            && message.contains("'dependencies'"),
        "the error should name the container, the field, the target and where it has to be \
         listed: {message}"
    );

    load_native_toml(
        r#"
project_name = "demo"

[containers.peer]
image = "alpine:3.18"

[containers.base]
image = "alpine:3.18"
dependencies = ["peer"]

[containers.app]
extends = "base"
network_mode = "container:peer"

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .expect("a dependency supplied by `extends` should satisfy the check");
}

/// A run-to-completion target has exited by the time it counts as ready, so
/// there is no namespace left to share.
#[tokio::test]
async fn a_network_mode_container_target_may_not_run_to_completion() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.init]
image = "alpine:3.18"
run_to_completion = true

[containers.app]
image = "alpine:3.18"
dependencies = ["init"]
network_mode = "container:init"

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains("'app'")
            && message.contains("'init'")
            && message.contains("run-to-completion"),
        "{message}"
    );
}

/// Fields that only mean something on the task's own network are refused
/// alongside any `network_mode` (`ports`, `additional_hostnames`,
/// `external_health_check`), and the ones Docker refuses to combine with a
/// shared namespace alongside `container:` only (`additional_hosts` and the
/// `dns` family) — each naming both fields and saying what to do instead:
/// under `container:`, set the field on the target, whose network the
/// container shares; under `host`/`none`, where there is no network of the
/// task's to apply it to, remove it.
#[tokio::test]
async fn fields_that_need_the_tasks_network_are_rejected_alongside_network_mode() {
    let every_mode = [
        ("ports", "ports = [{ local = 8080, container = 80 }]"),
        ("additional_hostnames", "additional_hostnames = [\"other\"]"),
        (
            "external_health_check",
            "external_health_check = { type = \"tcp\", port = 80 }",
        ),
    ];
    for mode in ["host", "none", "container:peer"] {
        for (field, declaration) in every_mode {
            let err = load_native_toml(&format!(
                "project_name = \"demo\"\n\n[containers.peer]\nimage = \"alpine:3.18\"\n\n\
                 [containers.dep]\nimage = \"alpine:3.18\"\ndependencies = [\"peer\"]\n\
                 network_mode = \"{mode}\"\n{declaration}\n\n\
                 [containers.app]\nimage = \"alpine:3.18\"\ndependencies = [\"dep\"]\n\n\
                 [tasks.t]\nrun = {{ container = \"app\" }}\n"
            ))
            .await
            .err()
            .unwrap_or_else(|| panic!("'{field}' must be rejected with '{mode}'"));
            let message = format!("{err:#}");
            let remedy = if mode.starts_with("container:") {
                format!("set '{field}' on 'peer'")
            } else {
                format!("remove '{field}'")
            };
            assert!(
                message.contains("'dep'")
                    && message.contains("'network_mode'")
                    && message.contains(&remedy),
                "'{field}' with '{mode}' should say to {remedy}: {message}"
            );
        }
    }

    let container_only = [
        (
            "additional_hosts",
            "additional_hosts = { other = \"10.0.0.1\" }",
        ),
        ("dns", "dns = [\"1.1.1.1\"]"),
        ("dns_search", "dns_search = [\"corp.example.com\"]"),
        ("dns_options", "dns_options = [\"ndots:2\"]"),
    ];
    for (field, declaration) in container_only {
        for mode in ["host", "none"] {
            load_native_toml(&format!(
                "project_name = \"demo\"\n\n[containers.app]\nimage = \"alpine:3.18\"\n\
                 network_mode = \"{mode}\"\n{declaration}\n\n\
                 [tasks.t]\nrun = {{ container = \"app\" }}\n"
            ))
            .await
            .unwrap_or_else(|err| panic!("'{field}' is fine with '{mode}': {err:#}"));
        }
        let err = load_native_toml(&format!(
            "project_name = \"demo\"\n\n[containers.peer]\nimage = \"alpine:3.18\"\n\n\
             [containers.app]\nimage = \"alpine:3.18\"\ndependencies = [\"peer\"]\n\
             network_mode = \"container:peer\"\n{declaration}\n\n\
             [tasks.t]\nrun = {{ container = \"app\" }}\n"
        ))
        .await
        .err()
        .unwrap_or_else(|| panic!("'{field}' must be rejected with 'container:'"));
        let message = format!("{err:#}");
        assert!(
            message.contains("'app'")
                && message.contains("'network_mode'")
                && message.contains(&format!("set '{field}' on 'peer'")),
            "'{field}' with 'container:': {message}"
        );
    }
}

/// `ports` reach a container from a task's `run` block or a `customise`
/// overlay too, so those are refused against a `network_mode` container just
/// as its own `ports` are — naming the task, the container and both fields,
/// with the same remedy as the container's own `ports` would get.
#[tokio::test]
async fn overlay_ports_are_rejected_on_a_network_mode_container() {
    for (place, table) in [
        (
            "run",
            "[tasks.t.run]\ncontainer = \"app\"\nports = [{ local = 8080, container = 80 }]\n",
        ),
        (
            "customise",
            "[tasks.t]\nrun = { container = \"app\" }\n\n[tasks.t.customise.db]\n\
             ports = [{ local = 8080, container = 80 }]\n",
        ),
    ] {
        let err = load_native_toml(&format!(
            "project_name = \"demo\"\n\n\
             [containers.app]\nimage = \"alpine:3.18\"\ndependencies = [\"db\"]\n\
             network_mode = \"host\"\n\n\
             [containers.db]\nimage = \"alpine:3.18\"\nnetwork_mode = \"none\"\n\n\
             {table}"
        ))
        .await
        .err()
        .unwrap_or_else(|| panic!("'ports' on a task's {place} must be rejected"));
        let message = format!("{err:#}");
        assert!(
            message.contains("'t'")
                && message.contains("'network_mode'")
                && message.contains("remove 'ports'"),
            "'ports' on {place}: {message}"
        );
    }
}

/// Under `container:`, a task's `ports` for the sharing container belong on
/// the target instead: published there, they reach the namespace both share.
#[tokio::test]
async fn overlay_ports_on_a_container_mode_container_point_at_its_target() {
    for (place, table) in [
        (
            "run",
            "[tasks.t.run]\ncontainer = \"app\"\nports = [{ local = 8080, container = 80 }]\n",
        ),
        (
            "customise",
            "[tasks.t]\nrun = { container = \"other\" }\n\n[tasks.t.customise.app]\n\
             ports = [{ local = 8080, container = 80 }]\n",
        ),
    ] {
        let err = load_native_toml(&format!(
            "project_name = \"demo\"\n\n\
             [containers.peer]\nimage = \"alpine:3.18\"\n\n\
             [containers.app]\nimage = \"alpine:3.18\"\ndependencies = [\"peer\"]\n\
             network_mode = \"container:peer\"\n\n\
             [containers.other]\nimage = \"alpine:3.18\"\ndependencies = [\"app\"]\n\n\
             {table}"
        ))
        .await
        .err()
        .unwrap_or_else(|| panic!("'ports' on a task's {place} must be rejected"));
        let message = format!("{err:#}");
        assert!(
            message.contains("'t'")
                && message.contains("'app'")
                && message.contains("set 'ports' for 'peer'"),
            "'ports' on {place}: {message}"
        );
    }
}

/// A `container:` target can share another container's network in turn.
/// The remedy then names the container at the end of that chain — the one
/// whose network they all share — and when that one is on `host` or `none`
/// itself, a field that needs the task's network can only be removed, while
/// `additional_hosts` and the `dns` family, which those modes accept, still
/// go on it.
#[tokio::test]
async fn a_network_mode_remedy_follows_a_chain_of_container_targets() {
    let project = |owner_mode: &str, app_field: &str| {
        format!(
            "project_name = \"demo\"\n\n\
             [containers.db]\nimage = \"alpine:3.18\"\n{owner_mode}\n\n\
             [containers.peer]\nimage = \"alpine:3.18\"\ndependencies = [\"db\"]\n\
             network_mode = \"container:db\"\n\n\
             [containers.app]\nimage = \"alpine:3.18\"\ndependencies = [\"peer\"]\n\
             network_mode = \"container:peer\"\n{app_field}\n\n\
             [tasks.t]\nrun = {{ container = \"app\" }}\n"
        )
    };
    for (owner_mode, field, declaration, remedy) in [
        (
            "",
            "ports",
            "ports = [{ local = 8080, container = 80 }]",
            "set 'ports' on 'db'",
        ),
        (
            "network_mode = \"host\"",
            "ports",
            "ports = [{ local = 8080, container = 80 }]",
            "remove 'ports'",
        ),
        (
            "network_mode = \"none\"",
            "additional_hostnames",
            "additional_hostnames = [\"other\"]",
            "remove 'additional_hostnames'",
        ),
        (
            "network_mode = \"host\"",
            "dns",
            "dns = [\"1.1.1.1\"]",
            "set 'dns' on 'db'",
        ),
    ] {
        let err = load_native_toml(&project(owner_mode, declaration))
            .await
            .err()
            .unwrap_or_else(|| panic!("'{field}' must be rejected ({owner_mode:?})"));
        let message = format!("{err:#}");
        assert!(
            message.contains("'app'")
                && message.contains("'db'")
                && message.contains("'peer'")
                && message.contains(remedy),
            "'{field}' with the chain ending at {owner_mode:?} should say to {remedy}: \
             {message}"
        );
    }
}

/// A task's `ports` follow the same chain.
#[tokio::test]
async fn overlay_ports_remedy_follows_a_chain_of_container_targets() {
    for (owner_mode, remedy) in [
        ("", "set 'ports' for 'db'"),
        ("network_mode = \"host\"", "remove 'ports'"),
    ] {
        let err = load_native_toml(&format!(
            "project_name = \"demo\"\n\n\
             [containers.db]\nimage = \"alpine:3.18\"\n{owner_mode}\n\n\
             [containers.peer]\nimage = \"alpine:3.18\"\ndependencies = [\"db\"]\n\
             network_mode = \"container:db\"\n\n\
             [containers.app]\nimage = \"alpine:3.18\"\ndependencies = [\"peer\"]\n\
             network_mode = \"container:peer\"\n\n\
             [tasks.t.run]\ncontainer = \"app\"\nports = [{{ local = 8080, container = 80 }}]\n"
        ))
        .await
        .err()
        .unwrap_or_else(|| panic!("'ports' must be rejected ({owner_mode:?})"));
        let message = format!("{err:#}");
        assert!(
            message.contains("'t'") && message.contains("'peer'") && message.contains(remedy),
            "chain ending at {owner_mode:?} should say to {remedy}: {message}"
        );
    }
}

/// Two containers naming each other as `container:` targets form a loop in
/// which no container has a network of its own to share. Only a task run
/// would otherwise catch it, as a dependency cycle; the chain walk above
/// meets it when the file loads, so it is refused there, by name — and must
/// terminate rather than follow the loop forever.
#[tokio::test]
async fn a_network_mode_chain_that_loops_is_rejected_when_the_file_loads() {
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        load_native_toml(
            "project_name = \"demo\"\n\n\
             [containers.a]\nimage = \"alpine:3.18\"\ndependencies = [\"b\"]\n\
             network_mode = \"container:b\"\n\n\
             [containers.b]\nimage = \"alpine:3.18\"\ndependencies = [\"a\"]\n\
             network_mode = \"container:a\"\n\n\
             [tasks.t]\nrun = { container = \"a\" }\n",
        ),
    )
    .await
    .expect("the loader must not loop following 'container:' targets");
    let message = format!("{:#}", result.unwrap_err());
    assert!(
        message.contains("'network_mode'") && message.contains("loop"),
        "the loop should be named as one: {message}"
    );
}

/// A `container:` target that isn't a container in this project — directly
/// or further along a chain — is refused when the file loads, before any
/// advice about moving a field onto it, and before the complaint that it
/// isn't a dependency. Listing it in `dependencies` as well is refused
/// earlier still, as a reference to an undeclared container
/// (`a_reference_to_an_undeclared_container_is_rejected_when_the_file_loads`).
#[tokio::test]
async fn a_network_mode_container_target_that_does_not_exist_is_rejected() {
    for (label, containers, expected) in [
        (
            "direct",
            "[containers.app]\nimage = \"alpine:3.18\"\n\
             network_mode = \"container:ghost\"\nports = [{ local = 8080, container = 80 }]\n",
            "'ghost'",
        ),
        (
            "through a chain",
            "[containers.b]\nimage = \"alpine:3.18\"\n\
             network_mode = \"container:ghost\"\n\n\
             [containers.app]\nimage = \"alpine:3.18\"\ndependencies = [\"b\"]\n\
             network_mode = \"container:b\"\ndns = [\"1.1.1.1\"]\n",
            "'ghost'",
        ),
    ] {
        let err = load_native_toml(&format!(
            "project_name = \"demo\"\n\n{containers}\n\
             [tasks.t]\nrun = {{ container = \"app\" }}\n"
        ))
        .await
        .err()
        .unwrap_or_else(|| panic!("{label}: an undeclared target must be rejected"));
        let message = format!("{err:#}");
        assert!(
            message.contains("'network_mode'")
                && message.contains(expected)
                && message.contains("not a container in this project")
                && !message.contains("instead"),
            "{label}: {message}"
        );
    }
}

/// The most basic problem is reported first: a target missing from
/// `dependencies` is named before any advice about a conflicting field,
/// so fixing what the first error says never uncovers a second.
#[tokio::test]
async fn a_missing_dependency_is_reported_before_a_conflicting_field() {
    let err = load_native_toml(
        "project_name = \"demo\"\n\n[containers.db]\nimage = \"alpine:3.18\"\n\n\
         [containers.app]\nimage = \"alpine:3.18\"\nnetwork_mode = \"container:db\"\n\
         ports = [{ local = 8080, container = 80 }]\n\n\
         [tasks.t]\nrun = { container = \"app\" }\n",
    )
    .await
    .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains("'dependencies'") && !message.contains("'ports'"),
        "{message}"
    );
}

/// A loop is reported by its own members, whether the container being
/// checked is part of it or only leads into it — and a container naming
/// itself is a loop of one.
#[tokio::test]
async fn a_network_mode_loop_names_its_own_members() {
    for (label, containers, members) in [
        (
            "led into",
            "[containers.a]\nimage = \"alpine:3.18\"\ndependencies = [\"b\"]\n\
             network_mode = \"container:b\"\n\n\
             [containers.b]\nimage = \"alpine:3.18\"\ndependencies = [\"c\"]\n\
             network_mode = \"container:c\"\n\n\
             [containers.c]\nimage = \"alpine:3.18\"\ndependencies = [\"b\"]\n\
             network_mode = \"container:b\"\n",
            "'b' → 'c' → 'b'",
        ),
        (
            "itself",
            "[containers.a]\nimage = \"alpine:3.18\"\ndependencies = [\"a\"]\n\
             network_mode = \"container:a\"\n",
            "'a' → 'a'",
        ),
    ] {
        let err = load_native_toml(&format!(
            "project_name = \"demo\"\n\n{containers}\n\
             [tasks.t]\nrun = {{ container = \"a\" }}\n"
        ))
        .await
        .err()
        .unwrap_or_else(|| panic!("{label}: a loop must be rejected"));
        let message = format!("{err:#}");
        assert!(
            message.contains("loop") && message.contains(members),
            "{label}: expected the loop {members}: {message}"
        );
    }
}

/// Native-only (ratect#106) — Batect has no network-mode concept — so a
/// `batect.yml` using it is rejected rather than silently ignored.
#[tokio::test]
async fn network_mode_is_rejected_in_compat_mode() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  app:\n    image: alpine\n    network_mode: host\ntasks: {}\n",
    )
    .unwrap();
    let err = load_project(&path, &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        format!("{err:#}").contains("uses 'network_mode'"),
        "expected the native-only rejection, got: {err:#}"
    );
}

/// Fixed at the container's own definition, like `dns`: neither a task's
/// `run` block nor a `customise` overlay has the field.
#[tokio::test]
async fn network_mode_is_rejected_on_a_tasks_run_block_and_customise_overlay() {
    for (place, table) in [
        ("run", "[tasks.t.run]\ncontainer = \"app\""),
        (
            "customise",
            "[tasks.t]\nrun = { container = \"app\" }\n\n[tasks.t.customise.db]",
        ),
    ] {
        let err = load_native_toml(&format!(
            "project_name = \"demo\"\n\n\
             [containers.app]\nimage = \"alpine:3.18\"\ndependencies = [\"db\"]\n\n\
             [containers.db]\nimage = \"alpine:3.18\"\n\n\
             {table}\nnetwork_mode = \"host\"\n"
        ))
        .await
        .err()
        .unwrap_or_else(|| panic!("'network_mode' must be rejected on a task's {place}"));
        let message = format!("{err:#}");
        assert!(
            message.contains("unknown field `network_mode`"),
            "'network_mode' on {place} should be an unknown field: {message}"
        );
    }
}

/// `run_to_completion` exists only on `Container` — a task's own `run` block
/// (a distinct, fixed-field [`TaskRun`]) has no such field to set in the
/// first place, so this is caught structurally by `deny_unknown_fields`
/// rather than a dedicated runtime check.
#[tokio::test]
async fn run_to_completion_is_rejected_on_a_tasks_own_run_block() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.app]
image = "alpine:3.18"

[tasks.t.run]
container = "app"
run_to_completion = true
"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("run_to_completion"),
        "got: {err:#}"
    );
}

/// `run_to_completion` on a container some task runs as its own
/// `run.container` is accepted, and inert there — the rule decisions/0012
/// gives `health_check`, `setup_commands` and `external_health_check`: the
/// same container can be one task's main container and another task's
/// dependency, and it is only the latter role the flag applies to. What the
/// engine does with each role is `engine_tests`'
/// `run_to_completion_is_inert_on_a_tasks_own_container`.
#[tokio::test]
async fn run_to_completion_is_accepted_on_a_container_that_is_also_a_tasks_own() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.c]
image = "alpine:3.18"
run_to_completion = true

[containers.app]
image = "alpine:3.18"

[tasks.a]
run = { container = "c" }

[tasks.b]
run = { container = "app" }
dependencies = ["c"]
"#,
    )
    .await
    .unwrap();

    assert_eq!(project.config.containers["c"].run_to_completion, Some(true));
}

/// `external_health_check` (ratect#98): the HTTP form parses into
/// [`ExternalHealthCheckKind::Http`], with `path`/`expected_status` taking
/// their defaults when omitted.
#[tokio::test]
async fn parses_an_http_external_health_check() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "http"
port = 8080

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    let check = project.config.containers["api"]
        .external_health_check
        .as_ref()
        .unwrap();
    assert!(matches!(
        check.kind,
        ExternalHealthCheckKind::Http {
            port: 8080,
            ref path,
            expected_status: 200,
        } if path == "/"
    ));
}

/// The TCP form needs nothing but a port, and carries the same
/// `interval`/`retries`/`timeout` as the HTTP one.
#[tokio::test]
async fn parses_a_tcp_external_health_check() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.db]
image = "postgres:16"
[containers.db.external_health_check]
type = "tcp"
port = 5432
interval = "2s"
retries = 5
timeout = "500ms"

[containers.app]
image = "alpine:3.18"
dependencies = ["db"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    let check = project.config.containers["db"]
        .external_health_check
        .as_ref()
        .unwrap();
    assert!(matches!(
        check.kind,
        ExternalHealthCheckKind::Tcp { port: 5432 }
    ));
    assert_eq!(check.interval, Some(std::time::Duration::from_secs(2)));
    assert_eq!(check.retries, Some(5));
    assert_eq!(check.timeout, Some(std::time::Duration::from_millis(500)));
}

/// The whole mechanism: a checked container gets a generated
/// `run_to_completion` companion (ratect#97), depending on the checked
/// container, and every *dependent* of the checked container gains the
/// companion as a dependency too — so the wait happens through the existing
/// dependency graph rather than a second readiness path.
#[tokio::test]
async fn an_external_health_check_generates_a_run_to_completion_companion() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "http"
port = 8080
path = "/healthz"

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = { container = "app" }
dependencies = ["api"]
"#,
    )
    .await
    .unwrap();

    let companion = external_health_check_container_name("api");
    let generated = &project.config.containers[&companion];
    assert_eq!(generated.run_to_completion, Some(true));
    assert_eq!(generated.dependencies, Some(vec!["api".to_string()]));
    assert_eq!(
        generated.image.as_deref(),
        Some(EXTERNAL_HEALTH_CHECK_IMAGE)
    );
    assert!(
        project.config.containers["app"]
            .dependencies
            .as_ref()
            .unwrap()
            .contains(&companion),
        "a dependent of the checked container must wait on the companion too"
    );
    assert!(
        project.config.tasks["t"]
            .dependencies
            .as_ref()
            .unwrap()
            .contains(&companion),
        "a task-level dependency on the checked container must wait on the companion too"
    );
}

/// The companion's own output is the only place its failure diagnosis
/// survives, and it is read back after the container exits — so its log
/// driver must be one Docker can read back, whatever the daemon's default
/// (`"log-driver": "none"` answers 501 to a `logs` call). Pinned rather
/// than inherited from the checked container, whose own `log_driver` is the
/// user's choice for *that* container (ratect#694).
#[tokio::test]
async fn an_external_health_checks_companion_logs_to_json_file() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
log_driver = "none"
[containers.api.external_health_check]
type = "tcp"
port = 8080

[tasks.t]
run = { container = "api" }
"#,
    )
    .await
    .unwrap();

    let generated = &project.config.containers[&external_health_check_container_name("api")];
    assert_eq!(generated.log_driver.as_deref(), Some("json-file"));
    assert_eq!(
        project.config.containers["api"].log_driver.as_deref(),
        Some("none"),
        "the checked container keeps the log driver its user chose"
    );
}

/// The generated command is what actually performs the check, so it is
/// asserted directly rather than only end-to-end: it reaches the checked
/// container by its own network alias (no published host port), asks for the
/// configured path, and compares the configured status.
#[tokio::test]
async fn the_generated_http_command_checks_over_the_internal_network() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "http"
port = 8080
path = "/healthz"
expected_status = 204
retries = 3
interval = "2s"
timeout = "1s"

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    let command = project.config.containers[&external_health_check_container_name("api")]
        .command
        .clone()
        .unwrap();
    assert!(
        command.contains("http://api:8080/healthz"),
        "got: {command}"
    );
    assert!(command.contains("= \"204\""), "got: {command}");
    assert!(command.contains("-lt 3"), "got: {command}");
    assert!(command.contains("sleep 2"), "got: {command}");
    assert!(command.contains("-m 1"), "got: {command}");
    // A `\`-continued Rust string literal is one accidental keystroke away
    // from baking its own source indentation into the script — invisible in
    // the source, obvious in `docker logs`.
    assert!(
        !command.contains("  "),
        "the script must carry no run of source indentation: {command}"
    );
    // Single-quoted for `tokenize_command_line`, so a stray `'` anywhere in
    // the script would split the argument rather than being passed to `sh`.
    assert!(
        !command
            .trim_start_matches("-c '")
            .trim_end_matches('\'')
            .contains('\''),
        "the script must contain no single quote of its own: {command}"
    );
}

/// The TCP form's command uses `nc`, whose `-w` takes whole seconds — a
/// sub-second `timeout` rounds up to 1 rather than truncating to 0, which
/// `nc` reads as "no timeout".
#[tokio::test]
async fn the_generated_tcp_command_rounds_a_sub_second_timeout_up() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.db]
image = "postgres:16"
[containers.db.external_health_check]
type = "tcp"
port = 5432
timeout = "100ms"

[containers.app]
image = "alpine:3.18"
dependencies = ["db"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    let command = project.config.containers[&external_health_check_container_name("db")]
        .command
        .clone()
        .unwrap();
    assert!(command.contains("nc -z -w 1 db 5432"), "got: {command}");
}

#[tokio::test]
async fn external_health_check_rejects_a_health_check() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
health_check = { command = "true" }
[containers.api.external_health_check]
type = "tcp"
port = 8080

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("'external_health_check' set, but also has 'health_check'"),
        "got: {err:#}"
    );
}

/// A `run_to_completion` dependency has already exited by the time anything
/// could connect to it, so an external check on one could never pass.
#[tokio::test]
async fn external_health_check_rejects_run_to_completion() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.migrate]
image = "my-org/migrate:1.0.0"
run_to_completion = true
[containers.migrate.external_health_check]
type = "tcp"
port = 8080

[containers.app]
image = "alpine:3.18"
dependencies = ["migrate"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}")
            .contains("'external_health_check' set, but also has 'run_to_completion'"),
        "got: {err:#}"
    );
}

/// The companion's name is reserved: a container the user declared under it
/// would otherwise be silently replaced by the generated one.
#[tokio::test]
async fn external_health_check_rejects_a_companion_name_collision() {
    let err = load_native_toml(&format!(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "tcp"
port = 8080

[containers."{}"]
image = "alpine:3.18"

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = {{ container = "app" }}
"#,
        external_health_check_container_name("api")
    ))
    .await
    .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains(&external_health_check_container_name("api")) && message.contains("'api'"),
        "expected the error to name both the collision and the checked container, got: {message}"
    );
}

/// Native-only, same reasoning as `run_to_completion`: Batect has no
/// equivalent, so a `batect.yml` using it is rejected rather than silently
/// ignored.
#[tokio::test]
async fn external_health_check_is_rejected_in_compat_mode() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  api:\n    image: alpine\n    external_health_check:\n      type: tcp\n      port: 8080\ntasks: {}\n",
    )
    .unwrap();
    let err = load_project(&path, &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        format!("{err:#}").contains("uses 'external_health_check'"),
        "expected a compat rejection, got: {err:#}"
    );
}

/// Expansion runs after `extends`, so a check reached only by inheritance
/// still generates its companion.
#[tokio::test]
async fn external_health_check_is_inherited_via_extends() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "my-org/api:1.0.0"
[containers.base.external_health_check]
type = "tcp"
port = 8080

[containers.api]
extends = "base"

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    assert!(
        project
            .config
            .containers
            .contains_key(&external_health_check_container_name("api")),
        "the inheriting container should have its own companion"
    );
    assert!(project.config.containers["app"]
        .dependencies
        .as_ref()
        .unwrap()
        .contains(&external_health_check_container_name("api")));
}

/// The path is interpolated into a `sh -c` script inside the companion, so
/// a quote or a space in it would break out of that script rather than
/// being requested as a URL.
#[tokio::test]
async fn external_health_check_rejects_an_unsafe_path() {
    for path in [r#"/health"; rm -rf /; echo ""#, "/health check", "healthz"] {
        let err = load_native_toml(&format!(
            r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "http"
port = 8080
path = {path:?}

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = {{ container = "app" }}
"#
        ))
        .await
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("'external_health_check.path'"),
            "expected {path:?} to be rejected, got: {err:#}"
        );
    }
}

#[tokio::test]
async fn external_health_check_rejects_an_unknown_type() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "grpc"
port = 8080

[tasks.t]
run = { container = "api" }
"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("'http'") && format!("{err:#}").contains("'tcp'"),
        "expected the error to list the accepted types, got: {err:#}"
    );
}

/// The reserved name is reserved against every way a config can *refer* to
/// it, not only against declaring a container under it. The `run.container`
/// case is the one with teeth: by the time a task is run the companion is a
/// real container, so without this the task would run the check script with
/// its own command spliced in, failing with a shell error about a config it
/// never wrote.
///
/// A `customise` entry isn't here because it cannot reach this check:
/// `customise` keys are validated against the task's own graph *before*
/// expansion, when no companion exists at all, so one naming a companion is
/// already rejected as a container "not started as part of the task".
#[tokio::test]
async fn external_health_check_rejects_every_reference_to_its_reserved_name() {
    let companion = external_health_check_container_name("api");
    let cases = [
        format!("[containers.other]\nimage = \"alpine:3.18\"\ndependencies = [\"{companion}\"]"),
        format!("[tasks.other]\nrun = {{ container = \"{companion}\" }}"),
        format!("[tasks.other]\nrun = {{ container = \"app\" }}\ndependencies = [\"{companion}\"]"),
    ];
    for case in cases {
        let err = load_native_toml(&format!(
            r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "tcp"
port = 8080

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = {{ container = "app" }}

{case}
"#
        ))
        .await
        .unwrap_err();
        assert!(
            format!("{err:#}").contains(&companion) && format!("{err:#}").contains("reserved"),
            "expected {case:?} to be rejected as a reserved-name reference, got: {err:#}"
        );
    }
}

/// A count or listing shown back to the user is built from the containers
/// they wrote, so the generated companion is excluded from it — while
/// `containers` itself still carries it, since it genuinely runs.
#[tokio::test]
async fn declared_containers_excludes_the_generated_companion() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "tcp"
port = 8080

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    assert_eq!(project.config.containers.len(), 3);
    let mut declared: Vec<&str> = project
        .config
        .declared_containers()
        .map(|(name, _)| name.as_str())
        .collect();
    declared.sort_unstable();
    assert_eq!(declared, ["api", "app"]);
}

/// The companion is a sibling of the checked container, not a gate on it,
/// so a setup command cannot be ordered after the check — it would run
/// against the very service the check exists to wait for.
#[tokio::test]
async fn external_health_check_rejects_setup_commands() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
setup_commands = [{ command = "./seed.sh" }]
[containers.api.external_health_check]
type = "tcp"
port = 8080

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("'external_health_check' set, but also has 'setup_commands'"),
        "got: {err:#}"
    );
}

/// The checked container's own name reaches the companion's `sh -c` script
/// and is the host it reaches, which is safe only because every container
/// name is an image-name component (#290): nothing a shell reads specially,
/// and no leading `-` (read by `nc` as an option) or `.` (resolves nowhere).
#[tokio::test]
async fn an_externally_checked_container_name_holds_nothing_a_shell_or_host_lookup_misreads() {
    for name in ["api$(id)", "api'x", "api space", "-api", ".api", ""] {
        let err = load_native_toml(&format!(
            r#"
project_name = "demo"

[containers."{name}"]
image = "my-org/api:1.0.0"
[containers."{name}".external_health_check]
type = "tcp"
port = 8080
"#
        ))
        .await
        .unwrap_err();
        assert!(
            format!("{err:#}").contains(&format!("Invalid container name '{name}'.")),
            "expected {name:?} to be rejected, got: {err:#}"
        );
    }
}

/// Nothing listens on port 0, and the committed schema already says
/// `minimum: 1` — the loader has to agree, or an editor accepts what will
/// never pass.
#[tokio::test]
async fn external_health_check_rejects_a_zero_port() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "tcp"
port = 0

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("'external_health_check.port' of zero"),
        "got: {err:#}"
    );
}

/// The other half of that filter, and the half a careless simplification
/// would lose: the name alone doesn't make a container generated. A project
/// may legitimately declare `ratect-health-check-foo` itself as long as
/// `foo` has no external check to generate one — nothing collides, so
/// nothing is rejected, and it is the user's own container to be counted.
/// A bare `starts_with` would silently under-report such a project while
/// keeping the exclusion test above green.
#[tokio::test]
async fn declared_containers_counts_a_user_container_that_merely_looks_generated() {
    let project = load_native_toml(&format!(
        r#"
project_name = "demo"

[containers.foo]
image = "alpine:3.18"

[containers."{}"]
image = "alpine:3.18"

[tasks.t]
run = {{ container = "foo" }}
"#,
        external_health_check_container_name("foo")
    ))
    .await
    .unwrap();

    let mut declared: Vec<&str> = project
        .config
        .declared_containers()
        .map(|(name, _)| name.as_str())
        .collect();
    declared.sort_unstable();
    assert_eq!(
        declared,
        ["foo", external_health_check_container_name("foo").as_str()],
        "a container Ratect did not generate is the user's own, whatever it is called"
    );
}

/// Pins the *order* of two load steps, which is otherwise only a line
/// position: `reject_customisations_outside_the_task_graph` has to run
/// before `expand_external_health_checks`, or a `customise` entry keyed on a
/// generated companion's reserved name is judged against a graph that
/// already contains it — and is accepted, reaching into a container the user
/// never wrote. The reserved-name check deliberately has no `customise` arm
/// *because* of this ordering, so nothing else would notice it changing.
#[tokio::test]
async fn a_customise_entry_cannot_reach_a_generated_health_check_companion() {
    let err = load_native_toml(&format!(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "tcp"
port = 8080

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = {{ container = "app", command = "true" }}
[tasks.t.customise."{companion}"]
environment = {{ A = "b" }}
"#,
        companion = external_health_check_container_name("api")
    ))
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains(&external_health_check_container_name("api")),
        "got: {err:#}"
    );
}

/// The third rule of this class, and the only one that was wrong in the
/// *rejecting* direction: membership comes from `container_names_in_task`,
/// which walks container `dependencies`, so a task customising a dependency
/// its container inherited failed to load even though the task does start
/// it.
#[tokio::test]
async fn a_customised_container_reached_through_an_inherited_dependency_is_accepted() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.db]
image = "alpine:3.18"

[containers.base]
image = "alpine:3.18"
dependencies = ["db"]

[containers.app]
extends = "base"

[tasks.t]
run = { container = "app", command = "true" }
[tasks.t.customise.db]
environment = { A = "b" }
"#,
    )
    .await
    .expect("the task does start 'db', through an inherited dependencies list");
    assert!(project.config.tasks["t"]
        .customise
        .as_ref()
        .unwrap()
        .contains_key("db"));
}

/// A container the task genuinely never starts is still rejected — the rule
/// moved, it did not weaken.
#[tokio::test]
async fn a_customised_container_outside_the_task_graph_is_still_rejected() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.nowhere]
image = "alpine:3.18"

[containers.app]
image = "alpine:3.18"

[tasks.t]
run = { container = "app", command = "true" }
[tasks.t.customise.nowhere]
environment = { A = "b" }
"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("will not be started as part of the task"),
        "got: {err:#}"
    );
}

/// The same class as the `run_to_completion` conflict below: a rule
/// spanning `volumes` and `run_as_current_user` cannot run before
/// `extends`, because a YAML parent can supply the second to a TOML child
/// adding the first. It loads cleanly if it does, and the relative path then
/// surfaces from the Docker layer identified only by a container id — the
/// failure the rule exists to prevent.
#[tokio::test]
async fn a_relative_cache_mount_is_rejected_beside_an_inherited_run_as_current_user() {
    let err = load_native_extending_yaml(
        ENABLED_IN_YAML,
        r#"volumes = [{ type = "cache", name = "c", container = "relative/path" }]"#,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("is not an absolute path")
            && format!("{err:#}").contains("'app'"),
        "expected the inherited combination to be rejected, naming the container, \
         got: {err:#}"
    );
}

/// The conflict rules are about a container's *effective* configuration, so
/// they have to run after `extends` has supplied it. This is the gap that
/// existed while the check sat in the pass before `extends` (now
/// `check_values`): the child's own `setup_commands`/`health_check` were
/// still unset at that point, so the config loaded and `engine.rs` then
/// returned at the run-to-completion branch, dropping the inherited setup
/// commands in silence.
#[tokio::test]
async fn run_to_completion_conflicts_are_judged_after_extends_resolves() {
    for inherited in [
        "setup_commands = [{ command = \"echo seeding\" }]",
        "health_check = { command = \"true\" }",
    ] {
        let err = load_native_toml(&format!(
            r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"
{inherited}

[containers.migrate]
extends = "base"
run_to_completion = true

[containers.app]
image = "alpine:3.18"
dependencies = ["migrate"]

[tasks.t]
run = {{ container = "app" }}
"#
        ))
        .await
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("'migrate'")
                && format!("{err:#}").contains("'run_to_completion' set, but also has"),
            "an inherited {inherited} must be judged too, got: {err:#}"
        );
    }
}

/// An explicitly empty `setup_commands` is how an `extends` child *clears*
/// an inherited one, so it declares no setup commands rather than declaring
/// none-of-them. Rejecting it would leave a child that inherits
/// `setup_commands` no way to opt into either of the two fields that forbid
/// them.
#[tokio::test]
async fn an_empty_setup_commands_list_does_not_count_as_declaring_any() {
    for field in [
        "run_to_completion = true",
        "external_health_check = { type = \"tcp\", port = 8080 }",
    ] {
        let project = load_native_toml(&format!(
            r#"
project_name = "demo"

[containers.base]
image = "my-org/api:1.0.0"
setup_commands = [{{ command = "./seed.sh" }}]

[containers.api]
extends = "base"
setup_commands = []
{field}

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = {{ container = "app" }}
"#
        ))
        .await
        .unwrap_or_else(|error| panic!("{field} with a cleared list should load: {error:#}"));
        assert_eq!(
            project.config.containers["api"]
                .setup_commands
                .as_ref()
                .map(Vec::len),
            Some(0),
            "the child's empty list must win over the inherited one"
        );
    }
}

/// The same "can never pass" class as a zero port: curl's `%{http_code}` is
/// always three digits, so nothing below 100 can ever equal it — and `000`
/// is what curl reports for a connection that failed outright.
#[tokio::test]
async fn external_health_check_rejects_an_impossible_expected_status() {
    for status in ["0", "99", "1000"] {
        let err = load_native_toml(&format!(
            r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "http"
port = 8080
expected_status = {status}

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = {{ container = "app" }}
"#
        ))
        .await
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("'external_health_check.expected_status'"),
            "expected {status} to be rejected, got: {err:#}"
        );
    }
}

/// `curl -m 0` and `nc -w 0` both mean "no timeout", so a zero `timeout`
/// would produce the opposite of what it reads as — and zero `retries` a
/// check that never runs. Both are rejected rather than clamped, since
/// either clamp would be a guess at what was meant.
#[tokio::test]
async fn external_health_check_rejects_a_zero_timeout_or_retry_count() {
    for (field, value) in [("timeout", "\"0\""), ("retries", "0")] {
        let err = load_native_toml(&format!(
            r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "tcp"
port = 8080
{field} = {value}

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = {{ container = "app" }}
"#
        ))
        .await
        .unwrap_err();
        assert!(
            format!("{err:#}").contains(&format!("'external_health_check.{field}'")),
            "expected a zero {field} to be rejected, got: {err:#}"
        );
    }
}

/// A `timeout` too small to survive the script's own three-decimal
/// formatting must not round down to `0`, which `curl` reads as no timeout
/// at all — the same hazard the zero check above rejects outright, reached
/// by arithmetic rather than by writing it.
#[tokio::test]
async fn a_sub_millisecond_timeout_does_not_round_down_to_no_timeout() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "http"
port = 8080
timeout = "1ns"

[containers.app]
image = "alpine:3.18"
dependencies = ["api"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap();

    let command = project.config.containers[&external_health_check_container_name("api")]
        .command
        .clone()
        .unwrap();
    assert!(command.contains("-m 0.001"), "got: {command}");
}

/// `path`/`expected_status` belong to the HTTP form only — accepting them on
/// a TCP check would silently do nothing.
#[tokio::test]
async fn a_tcp_external_health_check_rejects_http_only_fields() {
    let err = load_native_toml(
        r#"
project_name = "demo"

[containers.db]
image = "postgres:16"
[containers.db.external_health_check]
type = "tcp"
port = 5432
path = "/healthz"

[tasks.t]
run = { container = "db" }
"#,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:#}").contains("'path'"), "got: {err:#}");
}

/// `load_project` then `evaluate` is the whole sequence both binaries use,
/// so this proves the steps happen *and* happen in the right order: the
/// volume path below is only correct if it was anchored on the included
/// file the container came from, and the override only wins if it's
/// applied at evaluation rather than being ignored.
#[tokio::test]
async fn load_project_then_evaluate_resolves_includes_expressions_and_the_project_directory() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("containers.yml"),
        r#"
containers:
  build-env:
    image: alpine:3.18
    volumes:
      - code:/code
    environment:
      GREETING: <greeting
"#,
    )
    .unwrap();
    let config_path = dir.join("batect.yml");
    std::fs::write(
        &config_path,
        r#"
project_name: demo
include:
  - containers.yml
config_variables:
  greeting:
    default: from-the-default
tasks:
  test:
    run:
      container: build-env
      command: echo hi
"#,
    )
    .unwrap();

    let overrides = HashMap::from([("greeting".to_string(), "from-the-override".to_string())]);
    let project = load_project(&config_path, &LoadOutput::default())
        .await
        .unwrap();
    let evaluated = project
        .evaluate(["build-env"], [], &overrides, no_host_env)
        .unwrap();

    assert_eq!(project.project_directory, dir.clean());
    let container = &evaluated.containers["build-env"];
    assert_eq!(
        container.environment.as_ref().unwrap()["GREETING"],
        "from-the-override"
    );
    assert_eq!(
        expect_local(&container.volumes.as_ref().unwrap()[0]).local,
        dir.join("code").display().to_string()
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// The config the next few tests share: `app` is all literal, `deploy`
/// reads a value from the machine in every field that may hold one.
const ONE_CONTAINER_NEEDS_THE_MACHINE: &str = r#"
project_name: demo
config_variables:
  region: {}
containers:
  app:
    image: alpine:3.18
    volumes:
      - code:/code
  deploy:
    build_directory: $DEPLOY_DIR
    build_args:
      PROFILE: $AWS_PROFILE
    build_secrets:
      token:
        path: $TOKEN_FILE
    build_ssh:
      - id: default
        paths:
          - $SSH_KEY
    volumes:
      - local: $CREDENTIALS
        container: /root/.aws
    environment:
      REGION: <region
  orphan:
    image: alpine:3.18
    environment:
      UNDECLARED: <nowhere
tasks:
  test:
    run:
      container: app
      environment:
        CI_ONLY: $CI_TOKEN
"#;

/// ADR 0014: load is a check of the file, and a value only some machines
/// have is not a mistake in the file — so a container reading one loads,
/// and the task list needs nothing evaluated.
#[tokio::test]
async fn load_project_evaluates_no_expression() {
    let dir = unique_temp_dir();
    let config_path = dir.join("batect.yml");
    std::fs::write(&config_path, ONE_CONTAINER_NEEDS_THE_MACHINE).unwrap();

    let project = load_project(&config_path, &LoadOutput::default())
        .await
        .unwrap();

    let deploy = &project.config.containers["deploy"];
    assert_eq!(deploy.environment.as_ref().unwrap()["REGION"], "<region");
    assert_eq!(deploy.build_directory.as_deref(), Some("$DEPLOY_DIR"));
    assert_eq!(
        project.config.tasks["test"]
            .run
            .as_ref()
            .unwrap()
            .environment
            .as_ref()
            .unwrap()["CI_ONLY"],
        "$CI_TOKEN"
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// The evaluation entry point evaluates what it is asked for and nothing
/// else: `deploy`'s values are never looked at when only `app` and `test`
/// are.
#[tokio::test]
async fn evaluate_leaves_containers_it_was_not_asked_for_alone() {
    let dir = unique_temp_dir();
    let config_path = dir.join("batect.yml");
    std::fs::write(&config_path, ONE_CONTAINER_NEEDS_THE_MACHINE).unwrap();
    let project = load_project(&config_path, &LoadOutput::default())
        .await
        .unwrap();

    let evaluated = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap();

    assert_eq!(
        evaluated.containers.keys().collect::<Vec<_>>(),
        vec!["app"],
        "only what was asked for comes back"
    );
    assert_eq!(
        expect_local(&evaluated.containers["app"].volumes.as_ref().unwrap()[0]).local,
        dir.join("code").display().to_string()
    );
    assert!(evaluated.tasks.is_empty());

    std::fs::remove_dir_all(&dir).unwrap();
}

/// #297's wording, for every field that may hold an expression: the error
/// names the container, the field and the expression, not only the
/// variable.
#[tokio::test]
async fn an_unevaluable_value_names_its_container_field_and_expression() {
    let dir = unique_temp_dir();
    let config_path = dir.join("batect.yml");
    std::fs::write(&config_path, ONE_CONTAINER_NEEDS_THE_MACHINE).unwrap();
    let project = load_project(&config_path, &LoadOutput::default())
        .await
        .unwrap();
    let region = HashMap::from([("region".to_string(), "eu-west-2".to_string())]);

    // Each case supplies every variable but the one under test, so the
    // field it names is the only one that can fail.
    let cases = [
        ("DEPLOY_DIR", "'build_directory'", "$DEPLOY_DIR"),
        ("AWS_PROFILE", "'build_args.PROFILE'", "$AWS_PROFILE"),
        ("TOKEN_FILE", "'build_secrets.token'", "$TOKEN_FILE"),
        ("SSH_KEY", "'build_ssh' entry 'default'", "$SSH_KEY"),
        ("CREDENTIALS", "'volumes'", "$CREDENTIALS"),
    ];
    for (unset, field, expression) in cases {
        let host_env = |name: &str| (name != unset).then(|| format!("/set/{name}"));
        let err = project
            .evaluate(["deploy"], [], &region, host_env)
            .expect_err("an unset variable cannot be evaluated");
        let message = format!("{err:#}");
        assert!(message.contains("Container 'deploy'"), "{unset}: {message}");
        assert!(message.contains(field), "{unset}: {message}");
        assert!(message.contains(expression), "{unset}: {message}");
        assert!(message.contains(unset), "{unset}: {message}");
    }

    // An undeclared config variable, which only `<nowhere` references.
    let every_host_var = |name: &str| Some(format!("/set/{name}"));
    let message = format!(
        "{:#}",
        project
            .evaluate(["orphan"], [], &region, every_host_var)
            .unwrap_err()
    );
    assert!(message.contains("Container 'orphan'"), "{message}");
    assert!(message.contains("'environment.UNDECLARED'"), "{message}");
    assert!(message.contains("<nowhere"), "{message}");
    assert!(message.contains("is not declared"), "{message}");

    // A task's own `run.environment`, named by the task.
    let message = format!(
        "{:#}",
        project
            .evaluate([], ["test"], &HashMap::new(), no_host_env)
            .unwrap_err()
    );
    assert!(message.contains("Task 'test'"), "{message}");
    assert!(message.contains("'run.environment.CI_ONLY'"), "{message}");
    assert!(message.contains("$CI_TOKEN"), "{message}");

    std::fs::remove_dir_all(&dir).unwrap();
}

/// A `--config-var` naming an undeclared variable is a mistake in how the
/// project was run, and evaluation is where overrides are read.
#[tokio::test]
async fn evaluate_rejects_an_override_for_an_undeclared_config_variable() {
    let dir = unique_temp_dir();
    let config_path = dir.join("batect.yml");
    std::fs::write(&config_path, ONE_CONTAINER_NEEDS_THE_MACHINE).unwrap();
    let project = load_project(&config_path, &LoadOutput::default())
        .await
        .unwrap();

    let overrides = HashMap::from([("nope".to_string(), "x".to_string())]);
    let err = project
        .evaluate(["app"], [], &overrides, no_host_env)
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("'nope'"),
        "the error should name the override: {err:#}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// A `home_directory` written as a literal is judged where the file is: a
/// relative one never loads. Written as an expression it can only be
/// judged once evaluated, so it loads and fails then.
#[tokio::test]
async fn a_home_directory_is_judged_at_load_only_when_it_is_a_literal() {
    let dir = unique_temp_dir();
    let path = dir.join("ratect.toml");
    let config = |home_directory: &str| {
        format!(
            r#"
project_name = "demo"

[containers.app]
image = "alpine:3.18"
identity = {{ home = "{home_directory}" }}

[tasks.test.run]
container = "app"
"#
        )
    };

    std::fs::write(&path, config("relative/home")).unwrap();
    let err = load_project_native(&path, running_0_12(), &LoadOutput::default())
        .await
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("is not an absolute path"),
        "a literal relative home is a mistake in the file: {err:#}"
    );

    std::fs::write(&path, config("$HOME_DIR")).unwrap();
    let project = load_project_native(&path, running_0_12(), &LoadOutput::default())
        .await
        .expect("an expression can't be judged before it is evaluated");
    let relative = |_: &str| Some("relative/home".to_string());
    let err = project
        .evaluate(["app"], [], &HashMap::new(), relative)
        .unwrap_err();
    let message = format!("{err:#}");
    assert!(message.contains("Container 'app'"), "{message}");
    assert!(message.contains("is not an absolute path"), "{message}");
    let absolute = |_: &str| Some("/home/me".to_string());
    let evaluated = project
        .evaluate(["app"], [], &HashMap::new(), absolute)
        .unwrap();
    assert_eq!(
        evaluated.containers["app"].identity.as_ref().unwrap().home,
        "/home/me"
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// decisions/0014: `config validate` and `doctor` evaluate the whole project
/// and report every value this machine can't evaluate — each one, not only
/// the first, naming its container or task, field and expression — and keep
/// every container that did evaluate for the checks that need its values.
#[tokio::test]
async fn evaluating_the_whole_project_reports_every_failure_and_keeps_the_rest() {
    let dir = unique_temp_dir();
    let config_path = dir.join("batect.yml");
    std::fs::write(&config_path, ONE_CONTAINER_NEEDS_THE_MACHINE).unwrap();
    let project = load_project(&config_path, &LoadOutput::default())
        .await
        .unwrap();
    let region = HashMap::from([("region".to_string(), "eu-west-2".to_string())]);
    // Everything but `$AWS_PROFILE` and `$CREDENTIALS`, two fields of one
    // container, and `$CI_TOKEN`, a task's.
    let host_env = |name: &str| {
        (!["AWS_PROFILE", "CREDENTIALS", "CI_TOKEN"].contains(&name))
            .then(|| format!("/set/{name}"))
    };

    let WholeProjectEvaluation {
        evaluated,
        failures,
    } = project
        .evaluate_whole_project(&region, host_env)
        .expect("only an override for an undeclared variable fails outright");
    let messages: Vec<String> = failures.iter().map(|error| format!("{error:#}")).collect();

    let expected = [
        ("Container 'deploy'", "'volumes'", "$CREDENTIALS"),
        ("Container 'deploy'", "'build_args.PROFILE'", "$AWS_PROFILE"),
        ("Container 'orphan'", "'environment.UNDECLARED'", "<nowhere"),
        ("Task 'test'", "'run.environment.CI_ONLY'", "$CI_TOKEN"),
    ];
    assert_eq!(messages.len(), expected.len(), "{messages:#?}");
    for (message, (owner, field, expression)) in messages.iter().zip(expected) {
        assert!(message.contains(owner), "{message}");
        assert!(message.contains(field), "{message}");
        assert!(message.contains(expression), "{message}");
    }

    // `app` evaluated; the two containers with a failure aren't offered as
    // evaluated, half-done.
    let mut containers: Vec<&str> = evaluated.containers.keys().map(String::as_str).collect();
    containers.sort_unstable();
    assert_eq!(containers, ["app"]);
    assert!(evaluated.tasks.is_empty(), "{:?}", evaluated.tasks);

    // With every variable set, nothing fails.
    let every_host_var = |name: &str| Some(format!("/set/{name}"));
    let mut without_orphan = project;
    without_orphan.config.containers.shift_remove("orphan");
    let whole = without_orphan
        .evaluate_whole_project(&region, every_host_var)
        .unwrap();
    assert!(whole.failures.is_empty(), "{:?}", whole.failures);
    assert_eq!(whole.evaluated.containers.len(), 2);
    assert_eq!(whole.evaluated.tasks.len(), 1);

    // An override for an undeclared variable is how the project was run,
    // not a value, so it still fails outright.
    let overrides = HashMap::from([("nope".to_string(), "x".to_string())]);
    assert!(without_orphan
        .evaluate_whole_project(&overrides, every_host_var)
        .is_err());

    std::fs::remove_dir_all(&dir).unwrap();
}

/// A check deferred from load to evaluation names the field and the
/// expression too, not only the value it evaluated to — the value alone
/// doesn't say where to look.
#[tokio::test]
async fn a_deferred_check_names_the_field_and_the_expression() {
    let dir = unique_temp_dir();
    let path = dir.join("ratect.toml");
    std::fs::write(
        &path,
        r#"
project_name = "demo"

[containers.app]
image = "alpine:3.18"
identity = { home = "$HOME_DIR" }
"#,
    )
    .unwrap();
    let project = load_project_native(&path, running_0_12(), &LoadOutput::default())
        .await
        .unwrap();

    let relative = |_: &str| Some("relative/home".to_string());
    let whole = project
        .evaluate_whole_project(&HashMap::new(), relative)
        .unwrap();
    let messages: Vec<String> = whole
        .failures
        .iter()
        .map(|error| format!("{error:#}"))
        .collect();
    assert_eq!(messages.len(), 1, "{messages:?}");
    let message = &messages[0];
    assert!(message.contains("Container 'app'"), "{message}");
    assert!(message.contains("'identity.home'"), "{message}");
    assert!(message.contains("$HOME_DIR"), "{message}");
    assert!(message.contains("is not an absolute path"), "{message}");

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn load_project_fails_fast_when_the_config_file_is_missing() {
    let error = load_project(Path::new("/nonexistent/batect.yml"), &LoadOutput::default())
        .await
        .expect_err("a missing config file should be an error, not an empty config");
    assert!(
        error.to_string().contains("not found"),
        "the error should say the file is missing: {error}"
    );
}

#[tokio::test]
async fn load_from_file_unsupported_key_errors() {
    let dir = unique_temp_dir();
    let config_path = dir.join("batect.yml");
    std::fs::write(
        &config_path,
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    not_a_real_field: json-file
tasks: {}
"#,
    )
    .unwrap();

    let result = Config::load_from_file(&config_path).await;
    assert!(result.is_err());

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn include_merges_containers_tasks_and_config_variables_from_another_file() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
include:
  - extra.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("extra.yml"),
        r#"
tasks:
  extra-task:
    run:
      container: build-env
config_variables:
  extra_var:
    default: value
"#,
    )
    .unwrap();

    let loaded = Config::load_from_file(&dir.join("batect.yml"))
        .await
        .unwrap();
    assert!(loaded.config.containers.contains_key("build-env"));
    assert!(loaded.config.tasks.contains_key("extra-task"));
    assert!(loaded
        .config
        .config_variables
        .as_ref()
        .unwrap()
        .contains_key("extra_var"));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn nested_includes_are_resolved_transitively() {
    let dir = unique_temp_dir();
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - a.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("a.yml"),
        r#"
containers:
  build-env:
    image: alpine:3.18
include:
  - nested/b.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("nested/b.yml"),
        r#"
tasks:
  deep-task:
    run:
      container: build-env
"#,
    )
    .unwrap();

    let loaded = Config::load_from_file(&dir.join("batect.yml"))
        .await
        .unwrap();
    assert!(loaded.config.containers.contains_key("build-env"));
    assert!(loaded.config.tasks.contains_key("deep-task"));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_file_included_from_two_places_is_only_loaded_once() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - a.yml
  - b.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("a.yml"),
        r#"
include:
  - shared.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("b.yml"),
        r#"
include:
  - shared.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("shared.yml"),
        r#"
tasks:
  shared-task:
    run:
      container: build-env
"#,
    )
    .unwrap();

    // If `shared.yml` were (incorrectly) loaded twice, this would fail
    // with a "defined in multiple files" error instead.
    let loaded = Config::load_from_file(&dir.join("batect.yml"))
        .await
        .unwrap();
    assert!(loaded.config.tasks.contains_key("shared-task"));

    std::fs::remove_dir_all(&dir).unwrap();
}

/// Batect's include cycle (`ConfigurationLoaderSpec`, CL4-1): `1.yml` and
/// `2.yml` include each other, and loading merges both, once each (#429).
/// The root declares `project_name`, so it being parsed a second time — as
/// `2.yml`'s include — would fail the load rather than merge.
#[tokio::test]
async fn an_include_cycle_loads_each_file_once() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("1.yml"),
        r#"
project_name: demo
config_variables:
  config-var-1: {}
tasks:
  task-1:
    run:
      container: build-env
include:
  - 2.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("2.yml"),
        r#"
config_variables:
  config-var-2: {}
tasks:
  task-2:
    run:
      container: build-env
include:
  - 1.yml
"#,
    )
    .unwrap();

    let loaded = Config::load_from_file(&dir.join("1.yml")).await.unwrap();
    let config_variables: Vec<&str> = loaded
        .config
        .config_variables
        .as_ref()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(config_variables, ["config-var-1", "config-var-2"]);
    assert!(loaded.config.tasks.contains_key("task-1"));
    assert!(loaded.config.tasks.contains_key("task-2"));

    std::fs::remove_dir_all(&dir).unwrap();
}

/// A root that includes itself, by its own name or another spelling of it,
/// is loaded once — even when the root path itself holds a `..`, since the
/// root and its includes are compared after the same cleaning (#429). A `.`
/// would prove nothing here: `Path` equality already ignores one.
#[tokio::test]
async fn a_root_that_includes_itself_is_loaded_once() {
    let dir = unique_temp_dir();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
tasks:
  the-task:
    run:
      container: build-env
include:
  - batect.yml
  - ./sub/../batect.yml
"#,
    )
    .unwrap();

    for root in [
        dir.join("batect.yml"),
        dir.join("sub").join("..").join("batect.yml"),
    ] {
        let loaded = Config::load_from_file(&root).await.unwrap();
        assert_eq!(
            loaded.config.tasks.keys().collect::<Vec<_>>(),
            ["the-task"],
            "{}",
            root.display()
        );
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_task_defined_in_two_different_files_is_an_error() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
tasks:
  build:
    run:
      container: build-env
include:
  - extra.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("extra.yml"),
        r#"
tasks:
  build:
    run:
      container: build-env
"#,
    )
    .unwrap();

    let result = Config::load_from_file(&dir.join("batect.yml")).await;
    let d = dir.display();
    assert_eq!(
        format!("{:#}", result.unwrap_err()),
        format!(
            "The task 'build' is defined in multiple files: '{d}/batect.yml' and '{d}/extra.yml'"
        )
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn project_name_in_an_included_file_is_an_error() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - extra.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("extra.yml"),
        r#"
project_name: not-allowed
"#,
    )
    .unwrap();

    let result = Config::load_from_file(&dir.join("batect.yml")).await;
    assert!(format!("{:?}", result.unwrap_err()).contains("project_name"));

    std::fs::remove_dir_all(&dir).unwrap();
}

/// Loads a compat project whose root is `root` beside `files`, and returns
/// the result plus the project directory, which the caller removes.
async fn load_compat_with(
    root: &str,
    files: &[(&str, &str)],
) -> (Result<LoadedProject>, std::path::PathBuf) {
    let dir = unique_temp_dir();
    std::fs::write(dir.join("batect.yml"), root).unwrap();
    for (name, body) in files {
        std::fs::write(dir.join(name), body).unwrap();
    }
    (
        load_project(&dir.join("batect.yml"), &LoadOutput::default()).await,
        dir,
    )
}

/// Batect's `checkForConfigurationOnlyAllowedInRootFile`, run on every
/// include but never the root (ratect#394).
#[tokio::test]
async fn an_included_file_forbidding_telemetry_is_an_error() {
    for (files, named) in [
        (vec![("1.yml", "forbid_telemetry: true\n")], "1.yml"),
        (
            vec![
                ("1.yml", "include:\n  - 2.yml\n"),
                ("2.yml", "forbid_telemetry: true\n"),
            ],
            "2.yml",
        ),
    ] {
        let (result, dir) =
            load_compat_with("project_name: demo\ninclude:\n  - 1.yml\n", &files).await;
        assert_eq!(
            format!("{:#}", result.unwrap_err()),
            format!(
                "Included file '{}' sets 'forbid_telemetry' to true, but only the root \
                 configuration file can forbid telemetry.",
                dir.join(named).display()
            )
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Only `true` is refused: Batect's field is a non-null `Boolean = false`.
#[tokio::test]
async fn an_included_file_allowing_telemetry_loads() {
    let (result, dir) = load_compat_with(
        "project_name: demo\ninclude:\n  - 1.yml\n",
        &[("1.yml", "forbid_telemetry: false\n")],
    )
    .await;
    assert_eq!(result.unwrap().config.forbid_telemetry, None);
    std::fs::remove_dir_all(&dir).unwrap();
}

// CL1-10
#[tokio::test]
async fn the_root_file_may_forbid_telemetry() {
    let (result, dir) = load_compat_with("project_name: demo\nforbid_telemetry: true\n", &[]).await;
    assert_eq!(result.unwrap().config.forbid_telemetry, Some(true));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Batect's `File contains no configuration.`, for an include (ratect#394).
#[tokio::test]
async fn an_included_file_with_no_document_is_an_error() {
    for body in ["", "  \n\n", "# nothing\n", "---\n"] {
        let (result, dir) = load_compat_with(
            "project_name: demo\ninclude:\n  - 1.yml\n",
            &[("1.yml", body)],
        )
        .await;
        assert_eq!(
            format!("{:#}", result.unwrap_err()),
            format!(
                "Configuration file {:?} contains no configuration.",
                dir.join("1.yml")
            ),
            "{body:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// A document that sets nothing is still a document.
#[tokio::test]
async fn an_included_file_holding_an_empty_mapping_loads() {
    let (result, dir) = load_compat_with(
        "project_name: demo\ninclude:\n  - 1.yml\n",
        &[("1.yml", "{}\n")],
    )
    .await;
    result.unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Both checks apply in `ratect` too: the telemetry one to any include, the
/// empty-document one to any YAML file — TOML has no such case.
#[tokio::test]
async fn native_includes_follow_the_same_rules() {
    let (fragment, result) = load_native_including(
        "extra.yml",
        "forbid_telemetry: true\ncontainers:\n  app:\n    image: alpine:3.18\n",
    )
    .await;
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("can forbid telemetry"), "{error}");
    assert!(error.contains(&fragment.display().to_string()), "{error}");

    let (fragment, result) = load_native_including(
        "extra.toml",
        "forbid_telemetry = true\n\n[containers.app]\nimage = \"alpine:3.18\"\n",
    )
    .await;
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("can forbid telemetry"), "{error}");
    assert!(error.contains(&fragment.display().to_string()), "{error}");

    let (fragment, result) = load_native_including("extra.yml", "# nothing\n").await;
    assert_eq!(
        format!("{:#}", result.unwrap_err()),
        format!("Configuration file {fragment:?} contains no configuration.")
    );

    let dir = unique_temp_dir();
    std::fs::write(dir.join("extra.toml"), "# nothing\n").unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [{ path = \"extra.toml\" }]\n",
    )
    .unwrap();
    load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `ratect_version` — decisions/0015. The root `ratect.toml` may set it; the
/// check against it runs before loading, in `crate::written_for`, so loading
/// only has to accept it there and refuse it everywhere else.
#[tokio::test]
async fn a_root_ratect_toml_may_declare_its_written_for_version() {
    load_native_toml(
        "ratect_version = \"0.11.0\"\nproject_name = \"demo\"\n\n\
         [containers.app]\nimage = \"alpine:3.18\"\n",
    )
    .await
    .unwrap();
}

/// Root-only, like `project_name`: it is the project's version, not a file's.
#[tokio::test]
async fn ratect_version_in_an_included_file_is_an_error() {
    let (fragment, result) = load_native_including(
        "extra.toml",
        "ratect_version = \"0.11.0\"\n\n[containers.app]\nimage = \"alpine:3.18\"\n",
    )
    .await;
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("'ratect_version'"), "{error}");
    assert!(error.contains(&fragment.display().to_string()), "{error}");
}

/// A YAML file keeps Batect's shape — whichever project includes it, and
/// whichever binary loads it — so it can't declare a version.
#[tokio::test]
async fn ratect_version_in_a_yaml_file_is_an_error() {
    let (fragment, result) = load_native_including(
        "extra.yml",
        "ratect_version: 0.11.0\ncontainers:\n  app:\n    image: alpine:3.18\n",
    )
    .await;
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("'ratect_version'"), "{error}");
    assert!(error.contains(&fragment.display().to_string()), "{error}");

    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "ratect_version: 0.11.0\nproject_name: demo\n",
    )
    .unwrap();
    let error = format!(
        "{:#}",
        load_project(&dir.join("batect.yml"), &LoadOutput::default())
            .await
            .unwrap_err()
    );
    assert!(error.contains("'ratect_version'"), "{error}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_missing_include_path_errors_clearly() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - does-not-exist.yml
"#,
    )
    .unwrap();

    let result = Config::load_from_file(&dir.join("batect.yml")).await;
    assert!(format!("{:?}", result.unwrap_err()).contains("does not exist"));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn an_include_path_that_is_a_directory_errors_clearly() {
    let dir = unique_temp_dir();
    std::fs::create_dir_all(dir.join("a-directory")).unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - a-directory
"#,
    )
    .unwrap();

    let result = Config::load_from_file(&dir.join("batect.yml")).await;
    assert!(format!("{:?}", result.unwrap_err()).contains("is not a file"));

    std::fs::remove_dir_all(&dir).unwrap();
}

/// A file name no home directory holds — the scratch directory's own unique
/// name — so the `~` tests below can assert where an include was looked for
/// without writing anything into the real home. Ratect, like Batect, takes `~`
/// from the passwd entry, never `$HOME`, so the home directory can't be
/// steered.
fn absent_from_home(dir: &Path, extension: &str) -> (String, PathBuf) {
    let name = format!("{}.{extension}", dir.file_name().unwrap().to_string_lossy());
    let in_home = crate::user::home().unwrap().unwrap().join(&name);
    assert!(!in_home.exists(), "{} must not exist", in_home.display());
    (name, in_home)
}

/// A leading `~` in a local include's path means the home directory, in
/// both the bare-string and `type: file` forms — Batect resolves the path
/// through the same `PathResolver` it uses for a volume (#386).
#[tokio::test]
async fn a_leading_tilde_in_a_local_include_means_the_home_directory() {
    let dir = unique_temp_dir();
    let (name, in_home) = absent_from_home(&dir, "yml");
    for include in [
        format!("  - ~/{name}"),
        format!("  - type: file\n    path: ~/{name}"),
    ] {
        std::fs::write(
            dir.join("batect.yml"),
            format!("project_name: demo\ninclude:\n{include}\n"),
        )
        .unwrap();

        let error = format!(
            "{:#}",
            Config::load_from_file(&dir.join("batect.yml"))
                .await
                .unwrap_err()
        );
        assert_eq!(
            error,
            format!("Included file '{}' does not exist.", in_home.display()),
            "{include}"
        );
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

/// The same holds for a `ratect.toml` project: the loader is shared.
#[tokio::test]
async fn a_leading_tilde_in_a_native_local_include_means_the_home_directory() {
    let dir = unique_temp_dir();
    let (name, in_home) = absent_from_home(&dir, "toml");
    std::fs::write(
        dir.join("ratect.toml"),
        format!("project_name = \"demo\"\ninclude = [{{ path = \"~/{name}\" }}]\n"),
    )
    .unwrap();

    let error = format!(
        "{:#}",
        Config::load_from_file_native(&dir.join("ratect.toml"))
            .await
            .unwrap_err()
    );
    assert_eq!(
        error,
        format!("Included file '{}' does not exist.", in_home.display())
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// A directory the project happens to have named `~` is not where a
/// `~/...` include is looked for, so its file is never loaded in place of
/// the home directory's.
#[tokio::test]
async fn a_project_directory_named_tilde_does_not_shadow_the_home_directory() {
    let dir = unique_temp_dir();
    let (name, in_home) = absent_from_home(&dir, "yml");
    std::fs::create_dir_all(dir.join("~")).unwrap();
    std::fs::write(
        dir.join("~").join(&name),
        "tasks:\n  shadow-task:\n    run:\n      container: a\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        format!("project_name: demo\ninclude:\n  - ~/{name}\n"),
    )
    .unwrap();

    let error = format!(
        "{:#}",
        Config::load_from_file(&dir.join("batect.yml"))
            .await
            .unwrap_err()
    );
    assert_eq!(
        error,
        format!("Included file '{}' does not exist.", in_home.display())
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// Only a first component that is exactly `~` expands: `~` later in the
/// path, or as part of a longer first component, is an ordinary name.
#[tokio::test]
async fn a_tilde_that_is_not_the_whole_first_component_is_an_ordinary_name() {
    let dir = unique_temp_dir();
    std::fs::create_dir_all(dir.join("sub/~")).unwrap();
    std::fs::write(
        dir.join("sub/~/nested.yml"),
        "tasks:\n  nested-task:\n    run:\n      container: a\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("~named.yml"),
        "tasks:\n  named-task:\n    run:\n      container: a\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  a:\n    image: alpine\n\
         include:\n  - sub/~/nested.yml\n  - ~named.yml\n",
    )
    .unwrap();

    let loaded = Config::load_from_file(&dir.join("batect.yml"))
        .await
        .unwrap();
    assert!(loaded.config.tasks.contains_key("nested-task"));
    assert!(loaded.config.tasks.contains_key("named-task"));

    std::fs::remove_dir_all(&dir).unwrap();
}

/// A Git include's own `path` is never expanded: Batect's is a plain string
/// that doesn't pass through its `PathResolver`, so `~/...` names a `~`
/// directory inside the clone.
#[tokio::test]
async fn a_git_includes_own_path_is_not_tilde_expanded() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
containers:
  a:
    image: alpine
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
    path: ~/bundle.yml
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "~/bundle.yml".to_string(),
        "tasks:\n  bundle-task:\n    run:\n      container: a\n".to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    assert!(loaded.config.tasks.contains_key("bundle-task"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// A local `~/...` include declared inside a Git bundle expands like any
/// other, and so points outside the clone — refused by the bundle's
/// containment, never read from the home directory.
#[tokio::test]
async fn a_tilde_local_include_inside_a_git_bundle_is_refused_by_containment() {
    let dir = unique_temp_dir();
    let (name, _) = absent_from_home(&dir, "yml");
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        format!("include:\n  - ~/{name}\n"),
    );
    // A literal `~` directory in the clone holding that name — what the
    // path would have meant before it expanded.
    files.insert(format!("~/{name}"), "tasks: {}\n".to_string());
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let result = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    assert!(
        format!("{:#}", result.unwrap_err()).contains("escapes the Git repository"),
        "a `~` include in a bundle points outside its clone"
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_relative_volume_path_in_an_included_file_resolves_against_its_own_directory() {
    let dir = unique_temp_dir();
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - nested/extra.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("nested/extra.yml"),
        r#"
containers:
  build-env:
    image: alpine:3.18
    volumes:
      - code:/code
"#,
    )
    .unwrap();

    let mut loaded = Config::load_from_file(&dir.join("batect.yml"))
        .await
        .unwrap();
    loaded.check_and_evaluate(&dir, &HashMap::new()).unwrap();

    let volume = expect_local(
        &loaded.config.containers["build-env"]
            .volumes
            .as_ref()
            .unwrap()[0],
    );
    assert_eq!(
        volume.local,
        dir.join("nested").join("code").display().to_string()
    );
    assert_eq!(volume.container, "/code");

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn project_directory_var_in_an_included_file_resolves_to_the_root_directory() {
    let dir = unique_temp_dir();
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - nested/extra.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("nested/extra.yml"),
        r#"
containers:
  build-env:
    image: alpine:3.18
    environment:
      PROJECT_DIR: <{batect.project_directory}
"#,
    )
    .unwrap();

    let mut loaded = Config::load_from_file(&dir.join("batect.yml"))
        .await
        .unwrap();
    loaded.check_and_evaluate(&dir, &HashMap::new()).unwrap();

    let value = &loaded.config.containers["build-env"]
        .environment
        .as_ref()
        .unwrap()["PROJECT_DIR"];
    assert_eq!(*value, dir.display().to_string());

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn include_accepts_both_bare_string_and_object_form() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("extra.yml"),
        r#"
tasks:
  extra-task:
    run:
      container: build-env
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("string-form.yml"),
        r#"
project_name: demo
include:
  - extra.yml
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("object-form.yml"),
        r#"
project_name: demo
include:
  - type: file
    path: extra.yml
"#,
    )
    .unwrap();

    let loaded = Config::load_from_file(&dir.join("string-form.yml"))
        .await
        .unwrap();
    assert!(loaded.config.tasks.contains_key("extra-task"));

    let loaded = Config::load_from_file(&dir.join("object-form.yml"))
        .await
        .unwrap();
    assert!(loaded.config.tasks.contains_key("extra-task"));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn include_with_unsupported_type_errors_clearly() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: bundle
    path: bundle.yml
"#,
    )
    .unwrap();

    let result = Config::load_from_file(&dir.join("batect.yml")).await;
    assert!(format!("{:?}", result.unwrap_err()).contains("not supported"));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_git_include_clones_the_repo_and_merges_containers_and_tasks() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
    path: bundle.yml
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "bundle.yml".to_string(),
        r#"
containers:
  bundled:
    image: alpine:3.18
tasks:
  bundled-task:
    run:
      container: bundled
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    assert!(loaded.config.containers.contains_key("bundled"));
    assert!(loaded.config.tasks.contains_key("bundled-task"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_git_include_without_an_explicit_path_defaults_to_batect_bundle_yml() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        r#"
tasks:
  bundled-task:
    run:
      container: build-env
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    assert!(loaded.config.tasks.contains_key("bundled-task"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// Runs a sequence of `git` subcommands in `repo`, isolated from the
/// developer's own global/system git config (which might set a signing
/// key, hooks, or a template) and with a fixed identity, so the result is
/// deterministic wherever it runs.
fn run_git(repo: &Path, args: &[&str]) {
    let output = crate::git_include::git_for_tests()
        .args(args)
        .current_dir(repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Ratect Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Ratect Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .expect("failed to run git — is it installed and on PATH?");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The counterpart to the `FakeGitClient` tests above, run against the
/// *real* [`SystemGitClient`]: a `type: git` include of an actual local
/// git repository, checked out at a real tag. The fake client just writes
/// pre-registered files, so it never exercises the one thing that can
/// only go wrong in production — the real `git clone`/`checkout`/ref
/// resolution and the default `batect-bundle.yml` path applied to a real
/// clone tree. Deliberately hermetic: a locally-built repo stands in for
/// a published bundle (no network — see ROADMAP's conformance section for
/// why a live remote is out) and a fixed temp cache root keeps it out of
/// `~/.ratect`.
#[tokio::test]
async fn a_git_include_clones_a_real_local_repository_with_the_system_client() {
    let bundle = unique_temp_dir();
    std::fs::write(
        bundle.join("batect-bundle.yml"),
        r#"
containers:
  bundled:
    image: alpine:3.18
tasks:
  bundled-task:
    run:
      container: bundled
"#,
    )
    .unwrap();
    run_git(&bundle, &["init", "--quiet"]);
    run_git(&bundle, &["add", "-A"]);
    run_git(&bundle, &["commit", "--quiet", "-m", "the bundle"]);
    run_git(&bundle, &["tag", "v1"]);

    let project = unique_temp_dir();
    std::fs::write(
        project.join("batect.yml"),
        // No `path:`, so the include must default to batect-bundle.yml —
        // resolved against the real clone tree, not a fake one.
        format!(
            "project_name: demo\ninclude:\n  - type: git\n    repo: {}\n    ref: v1\n",
            bundle.display()
        ),
    )
    .unwrap();

    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let loaded = Config::load_from_file_with_git_cache(&project.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    assert!(loaded.config.containers.contains_key("bundled"));
    assert!(loaded.config.tasks.contains_key("bundled-task"));

    std::fs::remove_dir_all(&bundle).unwrap();
    std::fs::remove_dir_all(&project).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// `allow_host_paths: true` on an include the *project owner* declared lets
/// that bundle's containers resolve host paths outside the containment —
/// the case that's otherwise a hard failure with no in-config workaround
/// (a shared tool cache at `~/.cache/<tool>`). See decisions/0004.
#[tokio::test]
async fn a_vouched_for_git_include_may_use_host_paths() {
    let bundle = git_bundle_repo(&[(
        "batect-bundle.yml",
        "containers:\n  trivy:\n    image: alpine:3.18\n    volumes:\n      \
             - local: ~/.cache/trivy\n        container: /cache\n",
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("batect.yml"),
        format!(
            "project_name: demo\ninclude:\n  - type: git\n    repo: {}\n    ref: v1\n    \
                 allow_host_paths: true\n",
            bundle.display()
        ),
    )
    .unwrap();

    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let mut loaded = Config::load_from_file_with_git_cache(&project.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    loaded
        .check_and_evaluate(&project, &HashMap::new())
        .expect("a vouched-for bundle's host path should be allowed");

    let volume = expect_local(&loaded.config.containers["trivy"].volumes.as_ref().unwrap()[0]);
    let home = crate::user::home().unwrap().unwrap();
    assert_eq!(
        volume.local,
        home.join(".cache/trivy").display().to_string()
    );

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// Property 2 of decisions/0004, and the one that makes the flag a control
/// rather than theatre: a bundle setting `allow_host_paths` on *its own*
/// nested include grants nothing. Here the project vouches for nothing, the
/// outer bundle tries to vouch for the inner one, and the inner one's host
/// path is still rejected.
#[tokio::test]
async fn a_bundle_cannot_grant_host_paths_to_its_own_nested_include() {
    let inner = git_bundle_repo(&[(
        "batect-bundle.yml",
        "containers:\n  inner:\n    image: alpine:3.18\n    volumes:\n      \
             - local: ~/.ssh\n        container: /keys\n",
    )]);
    let outer = git_bundle_repo(&[(
        "batect-bundle.yml",
        &format!(
            "include:\n  - type: git\n    repo: {}\n    ref: v1\n    allow_host_paths: true\n",
            inner.display()
        ),
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("batect.yml"),
        format!(
            "project_name: demo\ninclude:\n  - type: git\n    repo: {}\n    ref: v1\n",
            outer.display()
        ),
    )
    .unwrap();

    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let mut loaded = Config::load_from_file_with_git_cache(&project.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    let error = loaded
        .check_and_evaluate(&project, &HashMap::new())
        .expect_err("a bundle must not be able to grant host paths to what it includes");
    assert!(
        format!("{error:?}").contains("escapes both the Git repository"),
        "got: {error:?}"
    );

    std::fs::remove_dir_all(&inner).ok();
    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// Property 1: vouching for a bundle says nothing about bundles *it*
/// includes. The project trusts the outer bundle; the inner one — which the
/// owner never named — stays contained.
#[tokio::test]
async fn vouching_for_a_bundle_does_not_extend_to_its_nested_includes() {
    let inner = git_bundle_repo(&[(
        "batect-bundle.yml",
        "containers:\n  inner:\n    image: alpine:3.18\n    volumes:\n      \
             - local: ~/.ssh\n        container: /keys\n",
    )]);
    let outer = git_bundle_repo(&[(
        "batect-bundle.yml",
        &format!(
            "include:\n  - type: git\n    repo: {}\n    ref: v1\n",
            inner.display()
        ),
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("batect.yml"),
        format!(
            "project_name: demo\ninclude:\n  - type: git\n    repo: {}\n    ref: v1\n    \
                 allow_host_paths: true\n",
            outer.display()
        ),
    )
    .unwrap();

    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let mut loaded = Config::load_from_file_with_git_cache(&project.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    let error = loaded
        .check_and_evaluate(&project, &HashMap::new())
        .expect_err("trust must not extend to a nested include");
    assert!(
        format!("{error:?}").contains("escapes both the Git repository"),
        "got: {error:?}"
    );

    std::fs::remove_dir_all(&inner).ok();
    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// Sets up a native project whose root includes `outer`, which in turn
/// includes a bundle of its own — the shape the gate governs. `grant` is
/// written verbatim onto the root's include entry, so a test can supply
/// `allow_nested_git_includes: true`, the explicit `false`, or nothing.
fn native_project_with_a_nested_include(grant: &str) -> (PathBuf, PathBuf, PathBuf) {
    let inner = git_bundle_repo(&[(
        "ratect-bundle.toml",
        "[tasks.inner-task.run]\ncontainer = \"build-env\"\n",
    )]);
    let outer = git_bundle_repo(&[(
        "ratect-bundle.toml",
        &format!(
            "[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n",
            inner.display()
        ),
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n{grant}",
            outer.display()
        ),
    )
    .unwrap();
    (inner, outer, project)
}

/// The gate's default. A bundle the owner chose may not, on its own say-so,
/// send the loader to a remote the owner never named.
#[tokio::test]
async fn a_native_bundle_cannot_declare_a_git_include_by_default() {
    let (inner, outer, project) = native_project_with_a_nested_include("");
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let error =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect_err("a bundle must not redirect the load to a remote of its own choosing");
    let error = format!("{error:?}");
    assert!(
        error.contains("declares a Git include of its own"),
        "got: {error}"
    );
    assert!(
        error.contains("allow_nested_git_includes"),
        "the refusal must name the flag that lifts it: {error}"
    );

    std::fs::remove_dir_all(&inner).ok();
    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// Writing the default out explicitly means what leaving it off means. Worth
/// pinning separately: the flag is an `Option` so that a `batect.yml` can
/// reject the *field*, which makes "absent" and "present but false" different
/// values right up until the gate reads them.
#[tokio::test]
async fn an_explicit_false_refuses_like_an_absent_flag() {
    let (inner, outer, project) =
        native_project_with_a_nested_include("allow_nested_git_includes = false\n");
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let error =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect_err("an explicit false is still a refusal");
    assert!(
        format!("{error:?}").contains("declares a Git include of its own"),
        "got: {error:?}"
    );

    std::fs::remove_dir_all(&inner).ok();
    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// The grant works — otherwise the gate would just be a ban.
#[tokio::test]
async fn a_native_bundle_can_declare_a_git_include_when_granted() {
    let (inner, outer, project) =
        native_project_with_a_nested_include("allow_nested_git_includes = true\n");
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let loaded =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect("the owner accepted this bundle's own includes");
    assert!(loaded.config.tasks.contains_key("inner-task"));

    std::fs::remove_dir_all(&inner).ok();
    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// The grant is one level deep, like `allow_host_paths`: admitting a bundle's
/// own includes doesn't let *those* keep going. Writing the flag inside a
/// bundle is what a compromised bundle would try, so it has to be inert —
/// which it is, because the flag counts only in a file the owner controls.
#[tokio::test]
async fn a_granted_bundle_cannot_pass_the_grant_on() {
    let innermost = git_bundle_repo(&[(
        "ratect-bundle.toml",
        "[tasks.innermost-task.run]\ncontainer = \"build-env\"\n",
    )]);
    let inner = git_bundle_repo(&[(
        "ratect-bundle.toml",
        &format!(
            "[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n",
            innermost.display()
        ),
    )]);
    // The outer bundle grants its own child everything it can write down.
    let outer = git_bundle_repo(&[(
        "ratect-bundle.toml",
        &format!(
            "[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\nallow_nested_git_includes = true\n",
            inner.display()
        ),
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\nallow_nested_git_includes = true\n",
            outer.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let error =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect_err("a bundle cannot grant the permission it was given");
    assert!(
        format!("{error:?}").contains("declares a Git include of its own"),
        "got: {error:?}"
    );

    std::fs::remove_dir_all(&innermost).ok();
    std::fs::remove_dir_all(&inner).ok();
    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// `batect.yml` has no gate at all, so the field would describe a behaviour
/// that format doesn't have. Rejected rather than ignored, like `scope` —
/// and note this rejects the *field*, not the value: writing `false` is just
/// as wrong, since it claims a restriction compat never applies.
#[tokio::test]
async fn the_nested_include_flag_is_rejected_in_a_batect_yml() {
    for value in ["true", "false"] {
        let bundle = git_bundle_repo(&[(
            "batect-bundle.yml",
            "containers:\n  bundled:\n    image: alpine:3.18\n",
        )]);
        let project = unique_temp_dir();
        std::fs::write(
            project.join("batect.yml"),
            format!(
                "project_name: demo\ninclude:\n  - type: git\n    repo: {}\n    ref: v1\n    \
                 allow_nested_git_includes: {value}\n",
                bundle.display()
            ),
        )
        .unwrap();
        let cache_root = unique_temp_dir();
        let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

        let error = Config::load_from_file_with_git_cache(&project.join("batect.yml"), &git_cache)
            .await
            .expect_err("a native-only field must not be silently accepted here");
        assert!(
            format!("{error:?}").contains("ratect-native field"),
            "value {value} got: {error:?}"
        );

        std::fs::remove_dir_all(&bundle).ok();
        std::fs::remove_dir_all(&project).ok();
        std::fs::remove_dir_all(&cache_root).ok();
    }
}

/// A local include is still the owner's own configuration — what makes a
/// file owner-controlled is having no Git boundary, not its extension — so a
/// grant in a locally included TOML file is honoured. The same entry in a
/// `.yml` is refused: a native-only field follows its file (decisions/0021),
/// and the file is Batect's format.
#[tokio::test]
async fn the_grant_is_honoured_in_a_locally_included_toml_file_but_not_a_yaml_one() {
    let inner = git_bundle_repo(&[(
        "ratect-bundle.toml",
        "[tasks.inner-task.run]\ncontainer = \"build-env\"\n",
    )]);
    let outer = git_bundle_repo(&[(
        "ratect-bundle.toml",
        &format!(
            "[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n",
            inner.display()
        ),
    )]);
    for (name, body) in [
        (
            "bundles.toml",
            format!(
                "[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n\
                 allow_nested_git_includes = true\n",
                outer.display()
            ),
        ),
        (
            "bundles.yml",
            format!(
                "include:\n  - type: git\n    repo: {}\n    ref: v1\n    \
                 allow_nested_git_includes: true\n",
                outer.display()
            ),
        ),
    ] {
        let project = unique_temp_dir();
        std::fs::write(
            project.join("ratect.toml"),
            format!("project_name = \"demo\"\ninclude = [{{ path = \"{name}\" }}]\n"),
        )
        .unwrap();
        std::fs::write(project.join(name), body).unwrap();
        let cache_root = unique_temp_dir();
        let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

        let result =
            Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
                .await;
        if name.ends_with(".toml") {
            assert!(result
                .expect("a local TOML include is the owner's own configuration")
                .config
                .tasks
                .contains_key("inner-task"));
        } else {
            let error = format!("{:#}", result.expect_err("a .yml can't set the field"));
            assert!(
                error.contains(&format!(
                    "{:?} sets 'allow_nested_git_includes' on its Git include of '{}'",
                    project.join(name),
                    outer.display()
                )),
                "got: {error}"
            );
        }

        std::fs::remove_dir_all(&project).ok();
        std::fs::remove_dir_all(&cache_root).ok();
    }
    std::fs::remove_dir_all(&inner).ok();
    std::fs::remove_dir_all(&outer).ok();
}

/// Under `ratect`, each native-only include-entry field is refused in every
/// kind of `.yml` — the root, a local include of a `ratect.toml` root, and a
/// bundle file — `false` as well as `true` (decisions/0021). Refused before
/// any clone, so the remote it names is never reached; a bundle file is named
/// by its bundle, never by the clone cache's path. Each gets the way out its
/// place allows.
#[tokio::test]
async fn a_native_only_include_field_is_refused_in_every_kind_of_yaml_file() {
    const NEVER_CLONED: &str = "https://example.invalid/inner.git";
    let yaml_entry = |field: &str| {
        format!("include:\n  - type: git\n    repo: {NEVER_CLONED}\n    ref: v1\n    {field}\n")
    };
    for (field, written) in [
        (
            "allow_nested_git_includes",
            "allow_nested_git_includes: true",
        ),
        (
            "allow_nested_git_includes",
            "allow_nested_git_includes: false",
        ),
        ("reviewed_ratect_version", "reviewed_ratect_version: 0.12.0"),
    ] {
        // A `.yml` root, as `ratect -f batect.yml` loads it.
        let project = unique_temp_dir();
        std::fs::write(
            project.join("batect.yml"),
            format!("project_name: demo\n{}", yaml_entry(written)),
        )
        .unwrap();
        let root = project.join("batect.yml");
        let local_root = format!("{root:?}");

        // A local `.yml` included from a `ratect.toml` root.
        std::fs::write(
            project.join("ratect.toml"),
            "project_name = \"demo\"\ninclude = [{ path = \"shared.yml\" }]\n",
        )
        .unwrap();
        std::fs::write(project.join("shared.yml"), yaml_entry(written)).unwrap();
        let local_include = format!("{:?}", project.join("shared.yml"));

        // A YAML bundle file, its include granted nesting so the field is
        // the only thing refused.
        let bundle = git_bundle_repo(&[("batect-bundle.yml", &yaml_entry(written))]);
        let bundled = unique_temp_dir();
        std::fs::write(
            bundled.join("ratect.toml"),
            format!(
                "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\n\
                 ref = \"v1\"\nallow_nested_git_includes = true\n",
                bundle.display()
            ),
        )
        .unwrap();
        let bundle_file = format!(
            "'batect-bundle.yml' from the bundle '{}' at 'v1'",
            bundle.display()
        );

        for (path, declared_in, remedy) in [
            (root.clone(), local_root, "convert the project to TOML"),
            (
                project.join("ratect.toml"),
                local_include,
                "move that Git include into a TOML file",
            ),
            (
                bundled.join("ratect.toml"),
                bundle_file,
                "the bundle's author has to move that Git include",
            ),
        ] {
            let cache_root = unique_temp_dir();
            let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
            let error = format!(
                "{:#}",
                Config::load_from_file_native_with_git_cache(&path, &git_cache)
                    .await
                    .expect_err("a .yml can't set a native-only field")
            );
            for expected in [
                &format!("{declared_in} sets '{field}' on its Git include of '{NEVER_CLONED}'"),
                remedy,
            ] {
                assert!(
                    error.contains(expected),
                    "{written} via {path:?}: missing {expected:?} in: {error}"
                );
            }
            assert!(
                !error.contains(&cache_root.display().to_string()),
                "the clone cache's path leaked: {error}"
            );
            std::fs::remove_dir_all(&cache_root).ok();
        }

        std::fs::remove_dir_all(&bundle).ok();
        std::fs::remove_dir_all(&bundled).ok();
        std::fs::remove_dir_all(&project).ok();
    }
}

/// The suppression is native-only, like the gate. `ratect-compat` is a
/// drop-in for a tool that prints git's error here, and quietly withholding
/// it would be a parity break dressed as hardening — the compat binary's job
/// is to behave like Batect, including where Batect is less careful.
#[tokio::test]
async fn a_compat_nested_clone_failure_keeps_gits_stderr() {
    // `unique_temp_dir` creates the directory; keep the handle so the test
    // removes it, and point at a child that was never created.
    let missing_parent = unique_temp_dir();
    let missing = missing_parent.join("no-such-repo.git");
    let outer = git_bundle_repo(&[(
        "batect-bundle.yml",
        &format!(
            "include:\n  - type: git\n    repo: {}\n    ref: v1\n",
            missing.display()
        ),
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("batect.yml"),
        format!(
            "project_name: demo\ninclude:\n  - type: git\n    repo: {}\n    ref: v1\n",
            outer.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let error = Config::load_from_file_with_git_cache(&project.join("batect.yml"), &git_cache)
        .await
        .expect_err("the nested clone cannot succeed");
    assert!(
        format!("{error:?}").contains("git exited with"),
        "compat must keep git's own error: {error:?}"
    );

    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
    std::fs::remove_dir_all(&missing_parent).ok();
}

/// The field can be written inside a bundle, where a `ratect-compat` user
/// can't edit it. The error has to say which bundle, or it describes a
/// problem in a file they have never seen and cannot find.
#[tokio::test]
async fn the_compat_rejection_names_the_bundle_that_set_the_field() {
    let inner = git_bundle_repo(&[(
        "batect-bundle.yml",
        "containers:\n  bundled:\n    image: alpine:3.18\n",
    )]);
    let outer = git_bundle_repo(&[(
        "batect-bundle.yml",
        &format!(
            "include:\n  - type: git\n    repo: {}\n    ref: v1\n    \
             allow_nested_git_includes: true\n",
            inner.display()
        ),
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("batect.yml"),
        format!(
            "project_name: demo\ninclude:\n  - type: git\n    repo: {}\n    ref: v1\n",
            outer.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let error = Config::load_from_file_with_git_cache(&project.join("batect.yml"), &git_cache)
        .await
        .expect_err("a native-only field must not be silently accepted here");
    let error = format!("{error:?}");
    assert!(
        error.contains(&outer.display().to_string()),
        "the error must name the bundle that wrote the field: {error}"
    );

    std::fs::remove_dir_all(&inner).ok();
    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// A bundle's own include names a remote the project owner didn't choose, so
/// git's transport error is the bundle author's readout, not the owner's:
/// host-unreachable, connection-refused and repository-not-found are
/// distinguishable, and a CI log carrying them back to whoever can edit that
/// bundle maps an internal network one include at a time. The failure is
/// still reported — only the transport detail moves to `RUST_LOG=debug`.
#[tokio::test]
async fn a_nested_includes_clone_failure_does_not_leak_gits_stderr() {
    // `unique_temp_dir` creates the directory; keep the handle so the test
    // removes it, and point at a child that was never created.
    let missing_parent = unique_temp_dir();
    let missing = missing_parent.join("no-such-repo.git");
    let outer = git_bundle_repo(&[(
        "ratect-bundle.toml",
        &format!(
            "[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n",
            missing.display()
        ),
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\nallow_nested_git_includes = true\n",
            outer.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let error =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect_err("the nested clone cannot succeed");
    let error = format!("{error:?}");
    // Asserts on Ratect's own wrapper text, not git's "does not exist" —
    // git localizes its stderr, so a negative assertion against an English
    // string passes vacuously under any other locale, and the one assertion
    // guarding a security property would be the one that fails open.
    assert!(
        !error.contains("git exited with"),
        "git's own diagnosis leaked: {error}"
    );
    assert!(
        error.contains("RUST_LOG=debug"),
        "the detail has to be reachable by the person running the build: {error}"
    );

    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
    std::fs::remove_dir_all(&missing_parent).ok();
}

/// The other half of the rule. When the owner named the remote, the full
/// error is theirs — it describes a repo they wrote down, and hiding it
/// would just make their own typo harder to find.
#[tokio::test]
async fn an_owner_declared_includes_clone_failure_keeps_gits_stderr() {
    // `unique_temp_dir` creates the directory; keep the handle so the test
    // removes it, and point at a child that was never created.
    let missing_parent = unique_temp_dir();
    let missing = missing_parent.join("no-such-repo.git");
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n",
            missing.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let error =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect_err("the clone cannot succeed");
    let error = format!("{error:?}");
    assert!(
        error.contains("git exited with"),
        "the owner's own typo must stay diagnosable: {error}"
    );

    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
    std::fs::remove_dir_all(&missing_parent).ok();
}

/// Builds a git repo containing whichever bundle files `bundles` names
/// (path -> contents), commits them at tag `v1`, and returns its directory.
fn git_bundle_repo(bundles: &[(&str, &str)]) -> std::path::PathBuf {
    let repo = unique_temp_dir();
    for (name, contents) in bundles {
        std::fs::write(repo.join(name), contents).unwrap();
    }
    run_git(&repo, &["init", "--quiet"]);
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "--quiet", "-m", "bundles"]);
    run_git(&repo, &["tag", "v1"]);
    repo
}

/// A native project with a pathless `type: git` include prefers the repo's
/// `ratect-bundle.toml` over its `batect-bundle.yml` when both are present —
/// so a bundle author can ship both and native takes the TOML.
#[tokio::test]
async fn a_native_pathless_git_include_prefers_ratect_bundle_toml() {
    let bundle = git_bundle_repo(&[
        (
            "ratect-bundle.toml",
            "[containers.from_toml]\nimage = \"alpine:3.18\"\n",
        ),
        (
            "batect-bundle.yml",
            "containers:\n  from_yaml:\n    image: alpine:3.18\n",
        ),
    ]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n",
            bundle.display()
        ),
    )
    .unwrap();

    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let loaded =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .unwrap();
    assert!(loaded.config.containers.contains_key("from_toml"));
    assert!(!loaded.config.containers.contains_key("from_yaml"));

    std::fs::remove_dir_all(&bundle).unwrap();
    std::fs::remove_dir_all(&project).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// When only `batect-bundle.yml` is present, a native pathless include
/// falls back to it — an unmigrated Batect bundle stays usable from a
/// native project.
#[tokio::test]
async fn a_native_pathless_git_include_falls_back_to_batect_bundle_yml() {
    let bundle = git_bundle_repo(&[(
        "batect-bundle.yml",
        "containers:\n  from_yaml:\n    image: alpine:3.18\n",
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n",
            bundle.display()
        ),
    )
    .unwrap();

    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let loaded =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .unwrap();
    assert!(loaded.config.containers.contains_key("from_yaml"));

    std::fs::remove_dir_all(&bundle).unwrap();
    std::fs::remove_dir_all(&project).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// The one genuinely new error branch in the bundle-probe refactor: a
/// pathless `type: git` include whose repository contains *neither*
/// candidate reports both names it looked for, rather than the
/// single-candidate "does not exist" message.
#[tokio::test]
async fn a_pathless_git_include_with_no_bundle_file_names_both_candidates() {
    let bundle = git_bundle_repo(&[("something-else.yml", "containers: {}\n")]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n",
            bundle.display()
        ),
    )
    .unwrap();

    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let error =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect_err("a bundle with no recognised file should fail");
    let message = format!("{error:#}");
    assert!(
        message.contains("ratect-bundle.toml") && message.contains("batect-bundle.yml"),
        "the error should name both candidates: {message}"
    );

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// The compat path never looks for `ratect-bundle.toml` — Batect knows
/// nothing of it — so with both present it still takes `batect-bundle.yml`.
#[tokio::test]
async fn a_compat_pathless_git_include_ignores_a_ratect_bundle_toml() {
    let bundle = git_bundle_repo(&[
        (
            "ratect-bundle.toml",
            "[containers.from_toml]\nimage = \"alpine:3.18\"\n",
        ),
        (
            "batect-bundle.yml",
            "containers:\n  from_yaml:\n    image: alpine:3.18\n",
        ),
    ]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("batect.yml"),
        format!(
            "project_name: demo\ninclude:\n  - type: git\n    repo: {}\n    ref: v1\n",
            bundle.display()
        ),
    )
    .unwrap();

    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let loaded = Config::load_from_file_with_git_cache(&project.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    assert!(loaded.config.containers.contains_key("from_yaml"));
    assert!(!loaded.config.containers.contains_key("from_toml"));

    std::fs::remove_dir_all(&bundle).unwrap();
    std::fs::remove_dir_all(&project).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_relative_volume_path_in_a_git_included_file_resolves_against_the_clone_directory() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        r#"
containers:
  bundled:
    image: alpine:3.18
    volumes:
      - code:/code
tasks: {}
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let mut loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    loaded.check_and_evaluate(&dir, &HashMap::new()).unwrap();

    let volume = expect_local(
        &loaded.config.containers["bundled"]
            .volumes
            .as_ref()
            .unwrap()[0],
    );
    let clone_dir = cache_root.join(crate::git_include::cache_key(
        &Remote::from("https://example.com/bundle.git"),
        "v1.0.0",
    ));
    assert_eq!(volume.local, clone_dir.join("code").display().to_string());
    assert_eq!(volume.container, "/code");

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_git_included_containers_volume_with_an_absolute_host_path_outside_the_clone_and_project_directory_is_rejected(
) {
    // SEC-001: the 0.8.0 fix (commit 6fcd0b8) only contained an
    // `include`'s own `path` field to its Git repository's clone
    // directory — it didn't stop a container *declared inside* a
    // Git-included bundle from mounting an arbitrary host path via
    // `volumes`, which is exactly what this reproduces.
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        r#"
containers:
  bundled:
    image: alpine:3.18
    volumes:
      - /:/hostroot
tasks: {}
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let mut loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    let result = loaded.check_and_evaluate(&dir, &HashMap::new());
    assert!(
        format!("{:?}", result.unwrap_err()).contains("escapes both the Git repository"),
        "a container declared inside a Git include must not be able to mount an arbitrary \
             host path"
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// ADR 0014's split, for a bundle's host paths: a literal one escaping the
/// boundary is a mistake in the file and fails the load-time check on its
/// own, while one written as an expression passes that check and is
/// refused when evaluated — before anything could mount it.
#[tokio::test]
async fn a_git_included_containers_escaping_path_is_refused_at_load_when_literal_and_at_evaluation_otherwise(
) {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();
    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        r#"
containers:
  literal:
    image: alpine:3.18
    volumes:
      - /:/hostroot
  expression:
    image: alpine:3.18
    volumes:
      - local: $HOST_ROOT
        container: /hostroot
tasks: {}
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);
    let mut loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    let project_directory = project_directory_path(&dir).unwrap();

    let err = check_values(&loaded.config, &loaded.provenance(), &project_directory)
        .expect_err("a literal escaping path is a mistake in the file");
    let message = format!("{err:#}");
    assert!(message.contains("Container 'literal'"), "{message}");
    assert!(
        message.contains("escapes both the Git repository"),
        "{message}"
    );

    loaded.config.containers.shift_remove("literal");
    check_values(&loaded.config, &loaded.provenance(), &project_directory)
        .expect("an expression can't be judged before it is evaluated");
    let project = LoadedProject {
        provenance: loaded.provenance(),
        config: loaded.config,
        project_directory,
        dialect: Dialect::BatectCompatible,
        toml_files: Vec::new(),
        toml_sources: Vec::new(),
        other_sources: Vec::new(),
    };
    let root = |_: &str| Some("/".to_string());
    let err = project
        .evaluate(["expression"], [], &HashMap::new(), root)
        .expect_err("evaluated, it escapes just the same");
    let message = format!("{err:#}");
    assert!(message.contains("Container 'expression'"), "{message}");
    assert!(
        message.contains("escapes both the Git repository"),
        "{message}"
    );
    // `config validate` reports it as one failure among the rest, naming the
    // field and the expression the escaping path came from.
    let whole = project
        .evaluate_whole_project(&HashMap::new(), root)
        .unwrap();
    let messages: Vec<String> = whole.failures.iter().map(|e| format!("{e:#}")).collect();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(
        messages[0].contains("Container 'expression'"),
        "{messages:?}"
    );
    assert!(
        messages[0].contains("'volumes' ('$HOST_ROOT')"),
        "{messages:?}"
    );
    assert!(
        messages[0].contains("escapes both the Git repository"),
        "{messages:?}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// An inherited host path keeps its supplier's boundary as well as its
/// file: a root container extending a bundle's container may not mount
/// what the bundle couldn't, though the root itself has no boundary.
#[tokio::test]
async fn an_inherited_path_is_held_to_its_suppliers_boundary() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("ratect.toml"),
        r#"
project_name = "demo"
include = [{ type = "git", repo = "https://example.com/bundle.git", ref = "v1.0.0" }]

[containers.child]
extends = "base"
"#,
    )
    .unwrap();
    let mut files = HashMap::new();
    files.insert(
        "ratect-bundle.toml".to_string(),
        "[containers.base]\nimage = \"alpine:3.18\"\nvolumes = [\"$HOST_ROOT:/hostroot\"]\n"
            .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);
    let loaded = Config::load_from_file_native_with_git_cache(&dir.join("ratect.toml"), &git_cache)
        .await
        .unwrap();
    // `load_project_impl`'s own sequence, minus the real Git cache.
    let project_directory = project_directory_path(&dir).unwrap();
    let mut provenance = loaded.provenance();
    check_values(&loaded.config, &provenance, &project_directory).unwrap();
    let mut config = loaded.config;
    provenance.suppliers = resolve_extends(&mut config.containers).unwrap();
    let project = LoadedProject {
        config,
        project_directory,
        dialect: Dialect::Native,
        provenance,
        toml_files: Vec::new(),
        toml_sources: Vec::new(),
        other_sources: Vec::new(),
    };

    let root = |_: &str| Some("/".to_string());
    let err = project
        .evaluate(["child"], [], &HashMap::new(), root)
        .expect_err("the parent's boundary travels with the path it supplied");
    let message = format!("{err:#}");
    assert!(message.contains("Container 'child'"), "{message}");
    assert!(
        message.contains("escapes both the Git repository"),
        "{message}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// #639 through `extends`: an inherited `build_directory` is named by the
/// bundle that supplied it, and a child's own is named as it is, though
/// both extend the same bundle container.
#[tokio::test]
async fn an_inherited_build_directory_is_named_by_its_suppliers_bundle() {
    let dir = unique_temp_dir();
    std::fs::create_dir(dir.join("local")).unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        r#"
project_name = "demo"
include = [{ type = "git", repo = "https://example.com/bundle.git", ref = "v1.0.0" }]

[containers.inherits]
extends = "base"

[containers.overrides]
extends = "base"
build_directory = "local"
"#,
    )
    .unwrap();
    let git = FakeGitClient::new().with_files(
        "https://example.com/bundle.git",
        "v1.0.0",
        HashMap::from([
            (
                "ratect-bundle.toml".to_string(),
                "[containers.base]\nbuild_directory = \"docker\"\n\
                 dockerfile = \"Missing.Dockerfile\"\n"
                    .to_string(),
            ),
            ("docker/README".to_string(), String::new()),
        ]),
    );
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);
    let loaded = Config::load_from_file_native_with_git_cache(&dir.join("ratect.toml"), &git_cache)
        .await
        .unwrap();
    // `load_project_impl`'s own sequence, minus the real Git cache.
    let project_directory = project_directory_path(&dir).unwrap();
    let mut provenance = loaded.provenance();
    check_values(&loaded.config, &provenance, &project_directory).unwrap();
    let mut config = loaded.config;
    provenance.suppliers = resolve_extends(&mut config.containers).unwrap();
    let project = LoadedProject {
        config,
        project_directory: project_directory.clone(),
        dialect: Dialect::Native,
        provenance,
        toml_files: Vec::new(),
        toml_sources: Vec::new(),
        other_sources: Vec::new(),
    };

    let whole = project
        .evaluate_whole_project(&HashMap::new(), |_| None)
        .unwrap();
    let problems: Vec<String> = crate::diagnostics::config_findings(&project.config, &whole)
        .into_iter()
        .filter_map(|finding| match finding {
            crate::diagnostics::Finding::Problem(message) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(
        problems,
        [
            "container 'base': dockerfile 'Missing.Dockerfile' doesn't exist in build_directory \
             'docker' from the bundle 'https://example.com/bundle.git' at 'v1.0.0'"
                .to_string(),
            "container 'inherits': dockerfile 'Missing.Dockerfile' doesn't exist in \
             build_directory 'docker' from the bundle 'https://example.com/bundle.git' at \
             'v1.0.0'"
                .to_string(),
            format!(
                "container 'overrides': dockerfile 'Missing.Dockerfile' doesn't exist in \
                 build_directory '{}'",
                project_directory.join("local").display()
            ),
        ]
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_git_included_containers_build_directory_escaping_via_dot_dot_traversal_is_rejected() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        r#"
containers:
  bundled:
    build_directory: ../../../../../../etc
tasks: {}
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let mut loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    let result = loaded.check_and_evaluate(&dir, &HashMap::new());
    let message = format!("{:?}", result.unwrap_err());
    assert!(
        message.contains("escapes both the Git repository"),
        "{message}"
    );
    assert!(
        message.contains("a 'build_directory' path of a container"),
        "{message}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_git_included_containers_build_secret_path_escaping_via_dot_dot_traversal_is_rejected() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        r#"
containers:
  bundled:
    build_directory: .
    build_secrets:
      token:
        path: ../../../../../../etc/passwd
tasks: {}
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let mut loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    let result = loaded.check_and_evaluate(&dir, &HashMap::new());
    let message = format!("{:?}", result.unwrap_err());
    assert!(
        message.contains("escapes both the Git repository"),
        "{message}"
    );
    assert!(
        message.contains("a 'build_secrets' path of a container"),
        "{message}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// #180: the refusal names the field that escaped, not a fixed list of
/// two others.
#[tokio::test]
async fn a_git_included_containers_build_ssh_path_escaping_via_dot_dot_traversal_names_build_ssh() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        r#"
containers:
  bundled:
    build_directory: .
    build_ssh:
      - id: default
        paths:
          - ../../../../../../etc/ssh-key
tasks: {}
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let mut loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    let result = loaded.check_and_evaluate(&dir, &HashMap::new());
    let message = format!("{:?}", result.unwrap_err());
    assert!(
        message.contains("escapes both the Git repository"),
        "{message}"
    );
    assert!(
        message.contains("a 'build_ssh' path of a container"),
        "{message}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// #180's rule on the deferred side: a path judged only once evaluated names
/// its field too.
#[tokio::test]
async fn a_git_included_containers_build_ssh_expression_escaping_after_evaluation_names_build_ssh()
{
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        r#"
containers:
  bundled:
    build_directory: .
    build_ssh:
      - id: default
        paths:
          - <{batect.project_directory}/../../../../../../etc/ssh-key
tasks: {}
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let mut loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    let result = loaded.check_and_evaluate(&dir, &HashMap::new());
    let message = format!("{:?}", result.unwrap_err());
    assert!(
        message.contains("escapes both the Git repository"),
        "{message}"
    );
    assert!(
        message.contains("a 'build_ssh' path of a container"),
        "{message}"
    );
    assert!(message.contains("'build_ssh' entry 'default'"), "{message}");

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_git_included_containers_volume_referencing_the_project_directory_is_allowed() {
    // Referencing the caller's own project directory (as opposed to an
    // arbitrary host path) is a legitimate, expected use of a shared
    // bundle — e.g. mounting an output directory back into the
    // project. It must stay allowed even though it's outside the Git
    // repository's own clone directory.
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        r#"
containers:
  bundled:
    image: alpine:3.18
    volumes:
      - local: <{batect.project_directory}/output
        container: /output
tasks: {}
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let mut loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    loaded.check_and_evaluate(&dir, &HashMap::new()).unwrap();

    let volume = expect_local(
        &loaded.config.containers["bundled"]
            .volumes
            .as_ref()
            .unwrap()[0],
    );
    assert_eq!(volume.local, dir.join("output").display().to_string());
    assert_eq!(volume.container, "/output");

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_local_include_inside_a_git_bundle_resolves_against_the_clone_directory() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        r#"
include:
  - nested.yml
"#
        .to_string(),
    );
    files.insert(
        "nested.yml".to_string(),
        r#"
tasks:
  nested-task:
    run:
      container: build-env
"#
        .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    assert!(loaded.config.tasks.contains_key("nested-task"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_git_includes_own_path_escaping_via_an_absolute_path_is_rejected() {
    let dir = unique_temp_dir();
    let outside = unique_temp_dir();
    std::fs::write(
        outside.join("secret.yml"),
        "tasks:\n  leaked-task:\n    run:\n      container: build-env\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        format!(
            r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
    path: {}
"#,
            outside.join("secret.yml").display()
        ),
    )
    .unwrap();

    // The bundle itself doesn't even need to contain the target file —
    // an absolute `path` bypasses the clone directory entirely via
    // `PathBuf::join`'s own documented behavior, which is exactly the
    // bug being guarded against here.
    let git =
        FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", HashMap::new());
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let result = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    assert!(format!("{:?}", result.unwrap_err()).contains("escapes the Git repository"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_git_includes_own_path_escaping_via_dot_dot_traversal_is_rejected() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
    path: ../../../../../../etc/passwd
"#,
    )
    .unwrap();

    let git =
        FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", HashMap::new());
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let result = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    assert!(format!("{:?}", result.unwrap_err()).contains("escapes the Git repository"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_nested_local_include_inside_a_git_bundle_escaping_the_clone_is_rejected() {
    let dir = unique_temp_dir();
    let outside = unique_temp_dir();
    std::fs::write(
        outside.join("secret.yml"),
        "tasks:\n  leaked-task:\n    run:\n      container: build-env\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        format!(
            "include:\n  - path: {}\n",
            outside.join("secret.yml").display()
        ),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let result = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    assert!(format!("{:?}", result.unwrap_err()).contains("escapes the Git repository"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_nested_git_include_inside_a_git_bundle_still_works() {
    // A Git-included bundle composing in *another* Git repo (a fresh
    // boundary of its own) must not be rejected by the containment
    // check meant for local-file escapes.
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/outer.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let mut outer_files = HashMap::new();
    outer_files.insert(
        "batect-bundle.yml".to_string(),
        r#"
include:
  - type: git
    repo: https://example.com/inner.git
    ref: v2.0.0
"#
        .to_string(),
    );
    let mut inner_files = HashMap::new();
    inner_files.insert(
        "batect-bundle.yml".to_string(),
        "tasks:\n  inner-task:\n    run:\n      container: build-env\n".to_string(),
    );
    let git = FakeGitClient::new()
        .with_files("https://example.com/outer.git", "v1.0.0", outer_files)
        .with_files("https://example.com/inner.git", "v2.0.0", inner_files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    assert!(loaded.config.tasks.contains_key("inner-task"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_symlink_inside_a_git_bundle_escaping_the_clone_is_rejected() {
    let dir = unique_temp_dir();
    let outside = unique_temp_dir();
    std::fs::write(
        outside.join("secret.yml"),
        "tasks:\n  leaked-task:\n    run:\n      container: build-env\n",
    )
    .unwrap();

    // A real repo (needs real git — symlinks committed to a repo are
    // what this test is actually exercising) whose own bundle file
    // is a symlink pointing outside the clone entirely.
    let repo_dir = unique_temp_dir();
    let run = |args: &[&str]| {
        let status = crate::git_include::git_for_tests()
            .arg("-C")
            .arg(&repo_dir)
            .args(args)
            .status()
            .expect("git must be installed to run this test");
        assert!(status.success(), "git {args:?} failed");
    };
    run(&["init", "--quiet"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test"]);
    // The host's global git config must not leak into the scratch repo's
    // commits/tags — see the equivalent isolation in
    // `git_include.rs`'s `create_test_repo`.
    run(&["config", "commit.gpgsign", "false"]);
    run(&["config", "tag.gpgsign", "false"]);
    run(&["config", "tag.forceSignAnnotated", "false"]);
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        outside.join("secret.yml"),
        repo_dir.join("batect-bundle.yml"),
    )
    .unwrap();
    run(&["add", "batect-bundle.yml"]);
    run(&["commit", "--quiet", "-m", "initial"]);
    run(&["tag", "v1.0.0"]);

    std::fs::write(
        dir.join("batect.yml"),
        format!(
            r#"
project_name: demo
include:
  - type: git
    repo: {}
    ref: v1.0.0
"#,
            repo_dir.display()
        ),
    )
    .unwrap();

    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(
        cache_root.clone(),
        crate::git_include::SystemGitClient,
        1000,
    );

    let result = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    assert!(format!("{:?}", result.unwrap_err()).contains("escapes the Git repository"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
    std::fs::remove_dir_all(&repo_dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// A project whose only include is the bundle `https://example.com/bundle.git`
/// at `v1.0.0`, its checkout holding `files` and `symlinks` — for the tests
/// below, which pin how a refusal names a path reached through it. Returns
/// the project directory, the clone cache's root, and the load.
async fn load_with_a_bundle(
    files: &[(&str, &str)],
    symlinks: &[(&str, PathBuf)],
) -> (PathBuf, PathBuf, Result<LoadedConfig>) {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();
    let mut git = FakeGitClient::new().with_files(
        "https://example.com/bundle.git",
        "v1.0.0",
        files
            .iter()
            .map(|(path, content)| (path.to_string(), content.to_string()))
            .collect(),
    );
    for (link, target) in symlinks {
        git = git.with_symlink(
            "https://example.com/bundle.git",
            "v1.0.0",
            link,
            target.clone(),
        );
    }
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);
    let loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    (dir, cache_root, loaded)
}

/// Neither spelling of `cache_root` appears in `message` — `/tmp` is itself
/// a symlink on macOS, so the canonical form is checked too.
fn assert_names_no_clone_cache_path(message: &str, cache_root: &Path) {
    for root in [cache_root.to_path_buf(), cache_root.canonicalize().unwrap()] {
        assert!(
            !message.contains(&root.display().to_string()),
            "a refusal must not name the clone cache ('{}'): {message}",
            root.display()
        );
    }
}

/// #639: a bundle's volume reached through a symlink in its own checkout is
/// lexically inside the clone, so the path as resolved is a clone-cache path
/// nobody wrote. The refusal names it as the bundle does, and says where it
/// really leads, which is what has to be fixed.
#[cfg(unix)]
#[tokio::test]
async fn a_bundles_symlink_escape_names_the_path_within_the_bundle_and_its_real_target() {
    let outside = unique_temp_dir();
    let (dir, cache_root, loaded) = load_with_a_bundle(
        &[(
            "batect-bundle.yml",
            r#"
containers:
  bundled:
    image: alpine:3.18
    volumes:
      - escape/data:/data
tasks: {}
"#,
        )],
        &[("escape", outside.clone())],
    )
    .await;

    let error = loaded
        .unwrap()
        .check_and_evaluate(&dir, &HashMap::new())
        .expect_err("a symlink out of the clone must not pass containment");
    let message = format!("{error:#}");
    assert!(
        message.contains(
            "Path 'escape/data' from the bundle 'https://example.com/bundle.git' at 'v1.0.0' \
             escapes both its checkout and the project directory"
        ),
        "{message}"
    );
    assert!(
        message.contains(&format!(
            "(via a symlink, to '{}')",
            outside.canonicalize().unwrap().join("data").display()
        )),
        "{message}"
    );
    assert_names_no_clone_cache_path(&message, &cache_root);

    for path in [dir, outside, cache_root] {
        std::fs::remove_dir_all(path).unwrap();
    }
}

/// The other half of #639's rule: a path already outside the checkout is
/// something the bundle wrote, so it is named as written — describing it
/// relative to the clone would print a run of `..` that depends on where the
/// cache lives.
#[tokio::test]
async fn a_bundles_lexical_escape_names_the_path_as_written() {
    let (dir, cache_root, loaded) = load_with_a_bundle(
        &[(
            "batect-bundle.yml",
            r#"
containers:
  bundled:
    image: alpine:3.18
    volumes:
      - /:/hostroot
tasks: {}
"#,
        )],
        &[],
    )
    .await;

    let error = loaded
        .unwrap()
        .check_and_evaluate(&dir, &HashMap::new())
        .expect_err("a host path outside both roots is refused");
    let message = format!("{error:#}");
    assert!(
        message.contains(&format!(
            "Path '/' escapes both the Git repository 'https://example.com/bundle.git' at \
             'v1.0.0' it was included from and the project directory '{}' — ",
            project_directory_path(&dir).unwrap().display()
        )),
        "{message}"
    );
    assert_names_no_clone_cache_path(&message, &cache_root);

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// #639: a bundle path whose real location can't be found — a symlink loop
/// here — is named as the bundle names it, not by its clone-cache path.
#[cfg(unix)]
#[tokio::test]
async fn a_bundle_path_that_cannot_be_resolved_is_named_within_the_bundle() {
    let (dir, cache_root, loaded) = load_with_a_bundle(
        &[(
            "batect-bundle.yml",
            r#"
containers:
  bundled:
    image: alpine:3.18
    volumes:
      - loop/data:/data
tasks: {}
"#,
        )],
        &[("loop", PathBuf::from("loop"))],
    )
    .await;

    let error = loaded
        .unwrap()
        .check_and_evaluate(&dir, &HashMap::new())
        .expect_err("an unresolvable path is refused");
    let message = format!("{error:#}");
    assert!(
        message.contains(
            "Cannot determine where 'loop/data' from the bundle \
             'https://example.com/bundle.git' at 'v1.0.0' really points, so its containment \
             cannot be checked."
        ),
        "{message}"
    );
    assert_names_no_clone_cache_path(&message, &cache_root);

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// #419's refusal of a bundle file that is a symlink out of its checkout,
/// pinned now `FakeGitClient` can plant one: named within the bundle, never
/// by its clone-cache path.
#[cfg(unix)]
#[tokio::test]
async fn a_bundle_file_symlinked_out_of_the_checkout_is_named_within_the_bundle() {
    let outside = unique_temp_dir();
    std::fs::write(outside.join("secret.yml"), "tasks: {}\n").unwrap();
    let (dir, cache_root, loaded) =
        load_with_a_bundle(&[], &[("batect-bundle.yml", outside.join("secret.yml"))]).await;

    let message = format!(
        "{:#}",
        loaded.expect_err("a bundle file linked out of the checkout is refused")
    );
    assert!(
        message.contains(
            "Included file 'batect-bundle.yml' from the bundle 'https://example.com/bundle.git' \
             at 'v1.0.0' escapes the Git repository it was included from (via a symlink)"
        ),
        "{message}"
    );
    assert_names_no_clone_cache_path(&message, &cache_root);

    for path in [dir, outside, cache_root] {
        std::fs::remove_dir_all(path).unwrap();
    }
}

/// #639, for #296's build refusals: a bundle container's `build_directory`
/// is named as the bundle names it in each of them, never by the clone-cache
/// path it resolved to. `config validate`'s check is the run's own.
#[tokio::test]
async fn a_bundles_unbuildable_build_directory_is_named_within_the_bundle() {
    let (dir, cache_root, loaded) = load_with_a_bundle(
        &[
            (
                "batect-bundle.yml",
                r#"
containers:
  missing:
    build_directory: missing
  file:
    build_directory: batect-bundle.yml
  no-dockerfile:
    build_directory: docker
    dockerfile: Missing.Dockerfile
  outside:
    build_directory: docker
    dockerfile: ../batect-bundle.yml
tasks: {}
"#,
            ),
            ("docker/README", ""),
        ],
        &[],
    )
    .await;
    let loaded = loaded.unwrap();
    let project = LoadedProject {
        provenance: loaded.provenance(),
        config: loaded.config,
        project_directory: project_directory_path(&dir).unwrap(),
        dialect: Dialect::BatectCompatible,
        toml_files: Vec::new(),
        toml_sources: Vec::new(),
        other_sources: Vec::new(),
    };

    let whole = project
        .evaluate_whole_project(&HashMap::new(), |_| None)
        .unwrap();
    let findings = crate::diagnostics::config_findings(&project.config, &whole);
    let problems: Vec<String> = findings
        .iter()
        .filter_map(|finding| match finding {
            crate::diagnostics::Finding::Problem(message) => Some(message.clone()),
            _ => None,
        })
        .collect();
    let bundle = "from the bundle 'https://example.com/bundle.git' at 'v1.0.0'";
    assert_eq!(
        problems,
        [
            format!(
                "container 'file': build_directory 'batect-bundle.yml' {bundle} isn't a directory"
            ),
            format!("container 'missing': build_directory 'missing' {bundle} doesn't exist"),
            format!(
                "container 'no-dockerfile': dockerfile 'Missing.Dockerfile' doesn't exist in \
                 build_directory 'docker' {bundle}"
            ),
            format!(
                "container 'outside': dockerfile '../batect-bundle.yml' isn't inside \
                 build_directory 'docker' {bundle}"
            ),
        ]
    );
    for message in &problems {
        assert_names_no_clone_cache_path(message, &cache_root);
    }

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn two_git_includes_for_the_same_repo_and_ref_only_clone_once() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
    path: a.yml
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
    path: b.yml
"#,
    )
    .unwrap();

    let mut files = HashMap::new();
    files.insert(
        "a.yml".to_string(),
        "tasks:\n  a-task:\n    run:\n      container: build-env\n".to_string(),
    );
    files.insert(
        "b.yml".to_string(),
        "tasks:\n  b-task:\n    run:\n      container: build-env\n".to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git.clone(), 1000);

    let loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    assert!(loaded.config.tasks.contains_key("a-task"));
    assert!(loaded.config.tasks.contains_key("b-task"));
    assert_eq!(git.clone_count(), 1);

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[tokio::test]
async fn a_git_include_missing_repo_or_ref_is_a_clear_parse_error() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    ref: v1.0.0
"#,
    )
    .unwrap();

    // Bound, not inlined: `unique_temp_dir` creates the directory, so an
    // inlined call orphans it — these tests fail parsing before anything is
    // ever cloned into the cache, so nothing else would remove it.
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), FakeGitClient::new(), 1000);
    let result = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    assert!(result.is_err());

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).ok();
}

#[tokio::test]
async fn repo_and_ref_are_rejected_on_a_non_git_include() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - repo: https://example.com/bundle.git
    ref: v1.0.0
    path: extra.yml
"#,
    )
    .unwrap();

    // Bound, not inlined: `unique_temp_dir` creates the directory, so an
    // inlined call orphans it — these tests fail parsing before anything is
    // ever cloned into the cache, so nothing else would remove it.
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), FakeGitClient::new(), 1000);
    let result = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    assert!(format!("{:?}", result.unwrap_err()).contains("only valid on a Git include"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// A local file can't be the thing that redirects the load to a remote, so
/// permitting it there would describe a risk that doesn't exist.
#[tokio::test]
async fn the_nested_include_flag_is_rejected_on_a_non_git_include() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\n\n[[include]]\npath = \"extra.toml\"\n\
         allow_nested_git_includes = true\n",
    )
    .unwrap();

    // Bound, not inlined: `unique_temp_dir` creates the directory, so an
    // inlined call orphans it — these tests fail parsing before anything is
    // ever cloned into the cache, so nothing else would remove it.
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), FakeGitClient::new(), 1000);
    let result =
        Config::load_from_file_native_with_git_cache(&dir.join("ratect.toml"), &git_cache).await;
    assert!(format!("{:?}", result.unwrap_err())
        .contains("'allow_nested_git_includes' is only valid on a Git include"));

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).ok();
}

#[tokio::test]
async fn a_git_clone_failure_surfaces_a_clear_error() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();

    let git = FakeGitClient::new().failing("simulated network failure");
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let result = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    let error = format!("{:?}", result.unwrap_err());
    assert!(error.contains("simulated network failure"));
    // A pathless entry names the file it would have loaded, as Batect's
    // own `path` default does.
    assert!(
        error.contains(
            "Failed to resolve Git include 'batect-bundle.yml' from \
             'https://example.com/bundle.git' at 'v1.0.0'"
        ),
        "got: {error}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// What the user wrote in the entry is its `path` as well as its repository
/// and ref, so a failed clone's headline names all three — Batect's does.
#[tokio::test]
async fn a_git_clone_failure_names_the_include_path() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.2.3
    path: 1.yml
"#,
    )
    .unwrap();

    let git = FakeGitClient::new().failing("simulated network failure");
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let error = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .expect_err("the clone cannot succeed");
    let error = format!("{error:#}");
    assert!(
        error.contains(
            "Failed to resolve Git include '1.yml' from 'https://example.com/bundle.git' at 'v1.2.3'"
        ),
        "got: {error}"
    );
    assert!(error.contains("simulated network failure"), "got: {error}");

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// A pathless `ratect.toml` entry probes more than one name, so the headline
/// names every candidate rather than claiming one of them.
#[tokio::test]
async fn a_native_pathless_clone_failure_names_every_candidate() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\n\
         repo = \"https://example.com/bundle.git\"\nref = \"v1\"\n",
    )
    .unwrap();

    let git = FakeGitClient::new().failing("simulated network failure");
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let error = Config::load_from_file_native_with_git_cache(&dir.join("ratect.toml"), &git_cache)
        .await
        .expect_err("the clone cannot succeed");
    let error = format!("{error:#}");
    assert!(
        error.contains(
            "Failed to resolve Git include 'ratect-bundle.toml' or 'batect-bundle.yml' from \
             'https://example.com/bundle.git' at 'v1'"
        ),
        "got: {error}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

#[test]
fn load_config_vars_file_parses_a_flat_map() {
    let dir = unique_temp_dir();
    let vars_path = dir.join("vars.yml");
    std::fs::write(
        &vars_path,
        r#"
env_name: staging
region: eu
"#,
    )
    .unwrap();

    let vars = Config::load_config_vars_file(&vars_path).unwrap();
    assert_eq!(vars.get("env_name"), Some(&"staging".to_string()));
    assert_eq!(vars.get("region"), Some(&"eu".to_string()));

    std::fs::remove_dir_all(&dir).unwrap();
}

/// Batect decodes a config vars file's values as strings (#324), so an
/// unquoted number or boolean is read as the text written — never
/// reformatted, which would silently change `3.10` into `3.1`.
#[test]
fn load_config_vars_file_keeps_unquoted_scalars_as_written() {
    let dir = unique_temp_dir();
    let vars_path = dir.join("vars.yml");
    std::fs::write(
        &vars_path,
        "int: 1\nbool: true\ntrailing: 1.50\nwide: 12.6000\nhex: 0x1F\nzeros: 007\nversion: 3.10\nquoted: \"1\"\n",
    )
    .unwrap();

    let vars = Config::load_config_vars_file(&vars_path).unwrap();
    for (name, text) in [
        ("int", "1"),
        ("bool", "true"),
        ("trailing", "1.50"),
        ("wide", "12.6000"),
        ("hex", "0x1F"),
        ("zeros", "007"),
        ("version", "3.10"),
        ("quoted", "1"),
    ] {
        assert_eq!(vars.get(name).map(String::as_str), Some(text), "{name}");
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

/// The same with a tag in the file, which sends `noyalib` down its AST path
/// (re-formatting there until `noyalib` 0.0.59).
#[test]
fn load_config_vars_file_keeps_unquoted_scalars_as_written_beside_a_tag() {
    let dir = unique_temp_dir();
    let vars_path = dir.join("vars.yml");
    std::fs::write(
        &vars_path,
        "int: 1\nbool: true\ntrailing: 1.50\nwide: 12.6000\nhex: 0x1F\nzeros: 007\nversion: 3.10\nquoted: \"1\"\ntagged: !!str x\n",
    )
    .unwrap();

    let vars = Config::load_config_vars_file(&vars_path).unwrap();
    for (name, text) in [
        ("int", "1"),
        ("bool", "true"),
        ("trailing", "1.50"),
        ("wide", "12.6000"),
        ("hex", "0x1F"),
        ("zeros", "007"),
        ("version", "3.10"),
        ("quoted", "1"),
    ] {
        assert_eq!(vars.get(name).map(String::as_str), Some(text), "{name}");
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

/// What Batect still refuses: a value that isn't a scalar at all, and a
/// null — each named, with the file it came from.
#[test]
fn load_config_vars_file_rejects_null_and_sequence_values() {
    let dir = unique_temp_dir();
    for (name, body) in [
        ("tilde", "tilde: ~\n"),
        ("word", "word: null\n"),
        ("empty", "empty:\n"),
        ("list", "list:\n  - a\n"),
    ] {
        let vars_path = dir.join("vars.yml");
        std::fs::write(&vars_path, body).unwrap();
        let error = format!(
            "{:#}",
            Config::load_config_vars_file(&vars_path).unwrap_err()
        );
        assert!(error.contains(&format!("{name}: ")), "{name}: {error}");
        assert!(error.contains("vars.yml"), "{name}: {error}");
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

/// A config vars file naming a variable twice is refused, naming it — by
/// the native loader too, which reads a `.yml` file the same way (#372).
#[test]
fn load_config_vars_file_rejects_a_repeated_variable() {
    let dir = unique_temp_dir();
    let vars_path = dir.join("vars.yml");
    std::fs::write(&vars_path, "v: a\nv: b\n").unwrap();
    for error in [
        Config::load_config_vars_file(&vars_path).unwrap_err(),
        Config::load_config_vars_file_native(&vars_path).unwrap_err(),
    ] {
        let error = format!("{error:#}");
        assert!(
            error.contains("vars.yml") && error.contains("duplicate key \"v\""),
            "{error}"
        );
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn load_config_vars_file_missing_file_errors() {
    let result = Config::load_config_vars_file(Path::new("/nonexistent/vars.yml"));
    assert!(result.is_err());
}

/// The native config-vars loader picks its parser by extension, so a
/// `.toml` file (the `ratect.local.toml` default) and a `.yml` file (an
/// explicitly-named override, or a migrating `batect.local.yml`) both
/// produce the same flat map.
#[test]
fn load_config_vars_file_native_parses_toml_and_yaml_by_extension() {
    let dir = unique_temp_dir();

    let toml_path = dir.join("ratect.local.toml");
    std::fs::write(&toml_path, "env_name = \"staging\"\nregion = \"eu\"\n").unwrap();
    let from_toml = Config::load_config_vars_file_native(&toml_path).unwrap();
    assert_eq!(from_toml.get("env_name"), Some(&"staging".to_string()));
    assert_eq!(from_toml.get("region"), Some(&"eu".to_string()));

    let yaml_path = dir.join("overrides.yml");
    std::fs::write(&yaml_path, "env_name: staging\nregion: eu\n").unwrap();
    let from_yaml = Config::load_config_vars_file_native(&yaml_path).unwrap();
    assert_eq!(from_toml, from_yaml);

    let unquoted_path = dir.join("unquoted.yml");
    std::fs::write(&unquoted_path, "version: 3.10\n").unwrap();
    let unquoted = Config::load_config_vars_file_native(&unquoted_path).unwrap();
    assert_eq!(unquoted.get("version"), Some(&"3.10".to_string()));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn load_config_vars_file_malformed_yaml_errors() {
    let dir = unique_temp_dir();
    let vars_path = dir.join("vars.yml");
    // A YAML sequence, not the flat name/value map load_config_vars_file expects.
    std::fs::write(&vars_path, "- not\n- a map\n").unwrap();

    let result = Config::load_config_vars_file(&vars_path);
    assert!(result.is_err());

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn parses_container_and_task_run_environment() {
    let config = parse(
        r#"
project_name: demo
containers:
  build-env:
    image: alpine:3.18
    environment:
      CONTAINER_VAR: container-value
tasks:
  test:
    run:
      container: build-env
      command: echo hi
      environment:
        RUN_VAR: run-value
"#,
    );

    let container = config.containers.get("build-env").unwrap();
    assert_eq!(
        container.environment.as_ref().unwrap().get("CONTAINER_VAR"),
        Some(&"container-value".to_string())
    );

    let task = config.tasks.get("test").unwrap();
    assert_eq!(
        task.run
            .as_ref()
            .unwrap()
            .environment
            .as_ref()
            .unwrap()
            .get("RUN_VAR"),
        Some(&"run-value".to_string())
    );
}

#[test]
fn parses_config_variables() {
    let config = parse(
        r#"
project_name: demo
containers: {}
tasks: {}
config_variables:
  env_name:
    default: dev
  no_default: {}
"#,
    );

    let vars = config.config_variables.unwrap();
    assert_eq!(vars["env_name"].default.as_deref(), Some("dev"));
    assert_eq!(vars["no_default"].default, None);
}

#[test]
fn config_variables_accept_an_inert_description_field() {
    let config = parse(
        r#"
project_name: demo
containers: {}
tasks: {}
config_variables:
  env_name:
    default: dev
    description: "which environment to target"
"#,
    );

    let vars = config.config_variables.unwrap();
    assert_eq!(
        vars["env_name"].description.as_deref(),
        Some("which environment to target")
    );
}

#[test]
fn forbid_telemetry_is_accepted_but_inert() {
    let config = parse(
        r#"
project_name: demo
containers: {}
tasks: {}
forbid_telemetry: true
"#,
    );

    assert_eq!(config.forbid_telemetry, Some(true));
}

fn container_with_environment(environment: HashMap<String, String>) -> Container {
    Container {
        extends: None,
        build_args: None,
        image: Some("alpine:3.18".to_string()),
        image_pull_policy: None,
        build_directory: None,
        build_directory_in_bundle: None,
        dockerfile: None,
        build_target: None,
        build_secrets: None,
        build_ssh: None,
        volumes: None,
        dependencies: None,
        environment: Some(environment),
        run_as_current_user: None,
        additional_hostnames: None,
        additional_hosts: None,
        ports: None,
        health_check: None,
        setup_commands: None,
        run_to_completion: None,
        external_health_check: None,
        reports_readiness_for: None,
        working_directory: None,
        command: None,
        entrypoint: None,
        labels: None,
        capabilities_to_add: None,
        capabilities_to_drop: None,
        privileged: None,
        shm_size: None,
        devices: None,
        enable_init_process: None,
        log_driver: None,
        log_options: None,
        stop_signal: None,
        stop_grace_period: None,
        ulimits: None,
        dns: None,
        dns_search: None,
        dns_options: None,
        network_mode: None,
        user: None,
        group: None,
        groups: None,
        identity: None,
    }
}

#[test]
fn evaluate_expands_host_var() {
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "$HOST_VAR".to_string());
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(
            Path::new("/base"),
            &HashMap::new(),
            &HashMap::new(),
            |name| (name == "HOST_VAR").then(|| "host-value".to_string()),
        )
        .unwrap();

    assert_eq!(
        config.containers["build-env"].environment.as_ref().unwrap()["FOO"],
        "host-value"
    );
}

#[test]
fn evaluate_uses_default_when_host_var_unset() {
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "${HOST_VAR:-fallback}".to_string());
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    assert_eq!(
        config.containers["build-env"].environment.as_ref().unwrap()["FOO"],
        "fallback"
    );
}

#[test]
fn evaluate_errors_when_host_var_unset_without_default() {
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "$HOST_VAR".to_string());
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    let result = config.check_and_evaluate_with(
        Path::new("/base"),
        &HashMap::new(),
        &HashMap::new(),
        |_| None,
    );
    assert!(result.is_err());
}

#[test]
fn evaluate_prefers_cli_override_over_default() {
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "<env_name".to_string());
    let mut config_variables = IndexMap::new();
    config_variables.insert(
        "env_name".to_string(),
        ConfigVariable {
            default: Some("dev".to_string()),
            description: None,
        },
    );
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: Some(config_variables),
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    let overrides = HashMap::from([("env_name".to_string(), "prod".to_string())]);
    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &overrides, |_| None)
        .unwrap();

    assert_eq!(
        config.containers["build-env"].environment.as_ref().unwrap()["FOO"],
        "prod"
    );
}

#[test]
fn evaluate_falls_back_to_config_variable_default() {
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "<env_name".to_string());
    let mut config_variables = IndexMap::new();
    config_variables.insert(
        "env_name".to_string(),
        ConfigVariable {
            default: Some("dev".to_string()),
            description: None,
        },
    );
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: Some(config_variables),
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    assert_eq!(
        config.containers["build-env"].environment.as_ref().unwrap()["FOO"],
        "dev"
    );
}

#[test]
fn evaluate_errors_on_undeclared_config_variable_reference() {
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "<missing".to_string());
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    let err = config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap_err();
    // The other side of `evaluate_errors_on_declared_config_variable_with_no_value`:
    // absent from the map is "not declared", never "has no value".
    let chain = format!("{err:#}");
    assert!(
        chain.contains("Config variable 'missing' is not declared"),
        "{chain}"
    );
    assert!(!chain.contains("has no value"), "{chain}");
}

#[test]
fn evaluate_errors_on_declared_config_variable_with_no_value() {
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "<env_name".to_string());
    let mut config_variables = IndexMap::new();
    config_variables.insert(
        "env_name".to_string(),
        ConfigVariable {
            default: None,
            description: None,
        },
    );
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: Some(config_variables),
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    let err = config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap_err();
    // Declared with no default and no override is present-with-no-value
    // (Batect's `ConfigVariablesProvider` maps it to null, XCV-2), so it
    // must not be reported as undeclared.
    let chain = format!("{err:#}");
    assert!(
        chain.contains("Config variable 'env_name' has no value"),
        "{chain}"
    );
    assert!(!chain.contains("not declared"), "{chain}");
}

#[test]
fn evaluate_fills_a_declared_defaultless_config_variable_from_an_override() {
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "<env_name".to_string());
    let mut config_variables = IndexMap::new();
    config_variables.insert(
        "env_name".to_string(),
        ConfigVariable {
            default: None,
            description: None,
        },
    );
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: Some(config_variables),
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    let overrides = HashMap::from([("env_name".to_string(), "prod".to_string())]);
    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &overrides, |_| None)
        .unwrap();

    assert_eq!(
        config.containers["build-env"].environment.as_ref().unwrap()["FOO"],
        "prod"
    );
}

#[test]
fn evaluate_errors_on_unknown_cli_override() {
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::new(),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    let overrides = HashMap::from([("unknown".to_string(), "value".to_string())]);
    let result =
        config.check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &overrides, |_| None);
    assert!(result.is_err());
}

#[test]
fn evaluate_leaves_literal_values_unchanged() {
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "literal-value".to_string());
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    assert_eq!(
        config.containers["build-env"].environment.as_ref().unwrap()["FOO"],
        "literal-value"
    );
}

#[test]
fn evaluate_resolves_built_in_project_directory_var_in_environment() {
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "<{batect.project_directory}".to_string());
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    assert_eq!(
        config.containers["build-env"].environment.as_ref().unwrap()["FOO"],
        "/base"
    );
}

#[test]
fn evaluate_resolves_built_in_project_directory_var_in_volumes() {
    let mut container = container_with_environment(HashMap::new());
    container.volumes = Some(vec![VolumeMount::Local(LocalVolumeMount {
        local: "<{batect.project_directory}/scripts".to_string(),
        container: "/scripts".to_string(),
        options: None,
        compact: false,
    })]);
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([("build-env".to_string(), container)]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &HashMap::new(), |_| {
            None
        })
        .unwrap();

    let volume = expect_local(&config.containers["build-env"].volumes.as_ref().unwrap()[0]);
    assert_eq!(volume.local, "/base/scripts");
    assert_eq!(volume.container, "/scripts");
}

#[test]
fn evaluate_cleans_project_directory_var_when_base_path_is_empty() {
    // An empty `base_path` is what `main.rs` passes for a bare `-f
    // batect.yml` (no directory prefix) — `Path::parent()` on that
    // returns `Some("")`, not `None`. Without cleaning, joining an empty
    // path leaves a trailing slash on every value derived from it.
    let mut environment = HashMap::new();
    environment.insert("FOO".to_string(), "<{batect.project_directory}".to_string());
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::from([(
            "build-env".to_string(),
            container_with_environment(environment),
        )]),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    config
        .check_and_evaluate_with(Path::new(""), &HashMap::new(), &HashMap::new(), |_| None)
        .unwrap();

    let resolved = &config.containers["build-env"].environment.as_ref().unwrap()["FOO"];
    assert!(
        !resolved.ends_with('/'),
        "batect.project_directory shouldn't have a trailing slash: {resolved}"
    );
}

#[test]
fn evaluate_errors_if_project_directory_is_given_as_a_cli_override() {
    let mut config = Config {
        project_name: "demo".to_string(),
        containers: IndexMap::new(),
        tasks: IndexMap::new(),
        config_variables: None,
        forbid_telemetry: None,
        services: IndexMap::new(),
    };

    let overrides = HashMap::from([(
        "batect.project_directory".to_string(),
        "/hijacked".to_string(),
    )]);
    let result =
        config.check_and_evaluate_with(Path::new("/base"), &HashMap::new(), &overrides, |_| None);
    assert!(result.is_err());
}

/// The point of the feature: a pipeline picks its image per run without a
/// flag, defaulting sensibly when nothing overrides it.
#[tokio::test]
async fn a_native_image_resolves_a_config_variable() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("ratect.toml"),
        r#"
project_name = "demo"

[config_variables.tag]
default = "latest"

[containers.app]
image = "my-repo/my-image:<{tag}"

[tasks.t]
run = { container = "app" }
"#,
    )
    .unwrap();

    let project = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap();
    let defaulted = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap();
    assert_eq!(
        defaulted.containers["app"].image.as_deref(),
        Some("my-repo/my-image:latest")
    );

    let overrides = HashMap::from([("tag".to_string(), "1.2.3".to_string())]);
    let overridden = project
        .evaluate(["app"], [], &overrides, no_host_env)
        .unwrap();
    assert_eq!(
        overridden.containers["app"].image.as_deref(),
        Some("my-repo/my-image:1.2.3")
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// `batect` resolves nothing in `image`, so a `batect.yml` using an
/// expression would stop working under the tool this binary is a drop-in
/// for. Rejected rather than silently resolved — see
/// `reject_image_expressions_in_compat`.
#[tokio::test]
async fn an_image_expression_is_rejected_in_a_batect_yml() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: my-repo/my-image:${TAG:-latest}\n",
    )
    .unwrap();

    let err = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .expect_err("an expression here would not survive a move back to batect");
    let err = format!("{err:#}");
    assert!(err.contains("'app'"), "must name the container: {err}");
    assert!(
        err.contains("my-repo/my-image:${TAG:-latest}"),
        "must quote what was written: {err}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// The rejection must not fire on an ordinary image, or every existing
/// `batect.yml` stops loading. Includes the near-misses that a
/// "contains a sigil" check would wrongly catch.
#[tokio::test]
async fn an_ordinary_image_still_loads_in_a_batect_yml() {
    for image in ["alpine:3.18", "my-repo/my-image:1.2.3", "ubuntu"] {
        let dir = unique_temp_dir();
        std::fs::write(
            dir.join("batect.yml"),
            format!("project_name: demo\ncontainers:\n  app:\n    image: {image}\n"),
        )
        .unwrap();

        let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
            .await
            .unwrap_or_else(|e| panic!("{image} should still load: {e:#}"));
        assert_eq!(
            project.config.containers["app"].image.as_deref(),
            Some(image)
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// The error names one container, and which one must not depend on `HashMap`
/// iteration order — the same rule as
/// [`the_reported_scope_conflict_does_not_depend_on_hashmap_order`].
#[tokio::test]
async fn the_reported_image_expression_does_not_depend_on_hashmap_order() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  zebra:\n    image: img:$ONE\n  \
         alpha:\n    image: img:$TWO\n",
    )
    .unwrap();

    let mut messages = std::collections::HashSet::new();
    for _ in 0..32 {
        let err = load_project(&dir.join("batect.yml"), &LoadOutput::default())
            .await
            .expect_err("both containers use an expression");
        messages.insert(format!("{err:#}"));
    }
    assert_eq!(
        messages.len(),
        1,
        "the same project reported different containers: {messages:?}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// The rejection is whole-file, and that is the deliberate, *breaking* part:
/// a container nothing references never reaches Docker, so it worked here
/// before and still works under `batect` today. Rejected anyway, because the
/// file stops being portable the moment a task uses that container — better
/// found at load than on that day. Pinned so a later "fix" narrowing this to
/// referenced containers has to argue with the decision rather than assume
/// it was an oversight. See CHANGELOG's note on the breaking change.
#[tokio::test]
async fn an_image_expression_is_rejected_even_on_an_unreferenced_container() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  used:\n    image: alpine:3.18\n  \
         never-referenced:\n    image: my-repo/img:${TAG}\ntasks:\n  t:\n    run:\n      \
         container: used\n",
    )
    .unwrap();

    let err = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .expect_err("the check is whole-file, not per-used-container");
    let err = format!("{err:#}");
    assert!(err.contains("'never-referenced'"), "got: {err}");
    // Names what to do, not a flag that cannot get past a load-time check.
    assert!(
        err.contains("--override-image never-referenced="),
        "the remedy must be actionable: {err}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// A file is loaded once, so a repository reachable by two routes keeps
/// whichever boundary arrived first — see CONTEXT.md's "effective boundary".
/// A grant on the later route therefore does nothing, and used to do nothing
/// *silently*: the owner wrote `allow_host_paths`, the bundle's containers
/// were still contained, and no diagnostic said why.
///
/// The race needs both entries at the same traversal depth. A root-level
/// grant always wins (every root entry is drained before any bundle's own),
/// which `a_root_level_grant_wins_over_a_bundles_arrival` pins — so this one
/// puts the owner's entry inside a local include to lose the race.
#[tokio::test]
async fn a_grant_discarded_by_an_earlier_arrival_is_reported() {
    let inner = git_bundle_repo(&[(
        "ratect-bundle.toml",
        "[containers.a-con]\nimage = \"alpine:3.18\"\n",
    )]);
    let outer = git_bundle_repo(&[(
        "ratect-bundle.toml",
        &format!(
            "[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n",
            inner.display()
        ),
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n\
             allow_nested_git_includes = true\n\n[[include]]\npath = \"more.toml\"\n",
            outer.display()
        ),
    )
    .unwrap();
    std::fs::write(
        project.join("more.toml"),
        format!(
            "[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\nallow_host_paths = true\n",
            inner.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let error =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect_err("a permission that cannot take effect must not pass silently");
    let error = format!("{error:#}");
    assert!(error.contains("'allow_host_paths' was set"), "got: {error}");
    // The remedy has to be actionable: the competing entry lives inside a
    // bundle the reader cannot edit, so the only thing they *can* do is raise
    // their own include to the root file.
    assert!(
        error.contains("root configuration file"),
        "the error must say how to resolve it: {error}"
    );

    std::fs::remove_dir_all(&inner).ok();
    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// A *local* include carries its declaring file's boundary but asks for
/// nothing of its own, so it can reach the lost-grant check without any grant
/// being at stake. Here the owner's own `type: file` entry reaches a file
/// inside a clone (nothing contains an owned file's includes) and wins the
/// race, leaving the bundle's own local include of the same file arriving
/// second with the trust its Git entry was granted.
///
/// Nobody wrote a grant on either local entry, so refusing the load names a
/// field the reader never set — and, before this was gated, named it on "the
/// include of '(unknown)'", a placeholder no configuration can contain.
#[tokio::test]
async fn a_local_include_reaching_a_bundles_file_first_is_not_a_lost_grant() {
    let bundle = git_bundle_repo(&[
        ("ratect-bundle.toml", "[[include]]\npath = \"sub.toml\"\n"),
        ("sub.toml", "[containers.a-con]\nimage = \"alpine:3.18\"\n"),
    ]);
    let cache_root = unique_temp_dir();
    let remote = bundle.display().to_string();
    let clone_dir = cache_root.join(crate::git_include::cache_key(
        &Remote::from(remote.as_str()),
        "v1",
    ));

    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{remote}\"\n\
             ref = \"v1\"\nallow_host_paths = true\n\n[[include]]\npath = \"{}\"\n",
            clone_dir.join("sub.toml").display()
        ),
    )
    .unwrap();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let loaded =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect("no grant was written on either local include, so none can be lost");
    assert!(loaded.config.containers.contains_key("a-con"));

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// The race is between two entries reaching one *file*, not one repository.
/// Two entries naming the same repo with different `path`s pull in two
/// different files, so nothing is lost and nothing is refused — and each file
/// keeps only the grant written on the entry that reached it, which is what
/// stops "read once" being read as "trusted once".
#[tokio::test]
async fn two_paths_into_one_repository_each_keep_their_own_grant() {
    let bundle = git_bundle_repo(&[
        (
            "ratect-bundle.toml",
            "[containers.granted]\nimage = \"alpine:3.18\"\n\
             volumes = [{ local = \"~/.cache/tool\", container = \"/cache\" }]\n",
        ),
        (
            "extras.toml",
            "[containers.ungranted]\nimage = \"alpine:3.18\"\n\
             volumes = [{ local = \"~/.cache/tool\", container = \"/cache\" }]\n",
        ),
    ]);
    let project = unique_temp_dir();
    let root = project.join("ratect.toml");
    // The pathless entry carries the grant and resolves to `ratect-bundle.toml`;
    // the second names `extras.toml` and carries nothing.
    std::fs::write(
        &root,
        format!(
            "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{repo}\"\n\
             ref = \"v1\"\nallow_host_paths = true\n\n[[include]]\ntype = \"git\"\n\
             repo = \"{repo}\"\nref = \"v1\"\npath = \"extras.toml\"\n",
            repo = bundle.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let mut loaded = Config::load_from_file_native_with_git_cache(&root, &git_cache)
        .await
        .expect("two different files in one repository do not race");
    assert!(loaded.config.containers.contains_key("granted"));
    assert!(loaded.config.containers.contains_key("ungranted"));

    let error = loaded
        .check_and_evaluate(&project, &HashMap::new())
        .expect_err("the grant on one entry must not reach the file another pulled in");
    let error = format!("{error:#}");
    assert!(
        error.contains("ungranted"),
        "the refusal names the container in the file that was granted nothing: {error}"
    );
    assert!(
        !error.contains("'allow_host_paths' was set"),
        "nothing was lost: neither entry raced the other, so the lost-grant \
         refusal must not fire: {error}"
    );

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// The remedy the error names, and the reason it works: root entries are all
/// drained before any bundle's own, so a grant declared there beats a bundle
/// reaching the same repository — even when listed after it.
#[tokio::test]
async fn a_root_level_grant_wins_over_a_bundles_arrival() {
    let inner = git_bundle_repo(&[(
        "ratect-bundle.toml",
        "[containers.a-con]\nimage = \"alpine:3.18\"\n\n[tasks.a-task]\nrun = { container = \"a-con\" }\n",
    )]);
    let outer = git_bundle_repo(&[(
        "ratect-bundle.toml",
        &format!(
            "[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n",
            inner.display()
        ),
    )]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n\
             allow_nested_git_includes = true\n\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\n\
             ref = \"v1\"\nallow_host_paths = true\n",
            outer.display(),
            inner.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let loaded =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect("a root-level grant is never the loser of this race");
    assert!(loaded.config.tasks.contains_key("a-task"));

    std::fs::remove_dir_all(&inner).ok();
    std::fs::remove_dir_all(&outer).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// A grant is lost to an earlier arrival even when the *losing* entry is a
/// local include, which carries no grant of its own but does carry the
/// boundary of the bundle it sits in. Root entry one pulls `sub.toml` out of
/// the bundle with no grant; root entry two vouches for the same bundle; the
/// bundle's own local include of `sub.toml` then arrives second carrying the
/// grant, and finds the file already loaded without it.
///
/// Skipping every `type: file` entry — the first fix for a *different* defect
/// here — left exactly this case silent: the load succeeded and the owner
/// found out when a container they had vouched for was refused its host path,
/// with nothing connecting that to the flag they wrote.
#[tokio::test]
async fn a_grant_lost_through_a_bundles_own_local_include_is_reported() {
    let bundle = git_bundle_repo(&[
        (
            "ratect-bundle.toml",
            "include = [{ path = \"sub.toml\" }]\n[containers.a-con]\nimage = \"alpine:3.18\"\n",
        ),
        (
            "sub.toml",
            "[containers.b-con]\nimage = \"alpine:3.18\"\n\
             volumes = [{ local = \"~/.cache/tool\", container = \"/c\" }]\n",
        ),
    ]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{repo}\"\n\
             ref = \"v1\"\npath = \"sub.toml\"\n\n[[include]]\ntype = \"git\"\n\
             repo = \"{repo}\"\nref = \"v1\"\nallow_host_paths = true\n",
            repo = bundle.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);

    let error =
        Config::load_from_file_native_with_git_cache(&project.join("ratect.toml"), &git_cache)
            .await
            .expect_err("the grant reached the file too late and must not pass silently");
    let error = format!("{error:#}");
    assert!(
        error.contains("'allow_host_paths' was set on the include of"),
        "names the field that did nothing: {error}"
    );
    assert!(
        error.contains(&bundle.display().to_string()),
        "names the bundle whose include entry carries the flag, which is the \
         line the owner has to edit — a local include has no repository of its \
         own to name: {error}"
    );

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// A name used to refer to a container must name a declared one, in both
/// formats, and the error names both sides in Batect's own wording
/// (`ContainerDependencyGraph.kt`). Before ratect#280 every one of these
/// loaded cleanly and failed only once a task ran, as "Container 'ghost' not
/// found" — naming the reference but not where it was written.
#[tokio::test]
async fn a_reference_to_an_undeclared_container_is_rejected_when_the_file_loads() {
    let cases = [
        (
            "[containers.app]\nimage = \"alpine:3.18\"\ndependencies = [\"ghost\"]\n\
             [tasks.t]\nrun = { container = \"app\" }\n",
            "containers:\n  app:\n    image: alpine:3.18\n    dependencies: [ghost]\n\
             tasks:\n  t:\n    run:\n      container: app\n",
            "The container 'ghost' referenced by container 'app' does not exist.",
        ),
        (
            "[containers.app]\nimage = \"alpine:3.18\"\n\
             [tasks.t]\nrun = { container = \"app\" }\ndependencies = [\"ghost\"]\n",
            "containers:\n  app:\n    image: alpine:3.18\n\
             tasks:\n  t:\n    run:\n      container: app\n    dependencies: [ghost]\n",
            "The container 'ghost' referenced by task 't' does not exist.",
        ),
        (
            "[containers.app]\nimage = \"alpine:3.18\"\n\
             [tasks.t]\nrun = { container = \"ghost\" }\n",
            "containers:\n  app:\n    image: alpine:3.18\n\
             tasks:\n  t:\n    run:\n      container: ghost\n",
            "The container 'ghost' referenced by task 't' does not exist.",
        ),
    ];
    for (toml, yaml, expected) in cases {
        let err = load_native_toml(&format!("project_name = \"demo\"\n{toml}"))
            .await
            .unwrap_err();
        assert_eq!(format!("{err:#}"), expected, "native, for:\n{toml}");

        let dir = unique_temp_dir();
        let path = dir.join("batect.yml");
        std::fs::write(&path, format!("project_name: demo\n{yaml}")).unwrap();
        let err = load_project(&path, &LoadOutput::default())
            .await
            .unwrap_err();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(format!("{err:#}"), expected, "compat, for:\n{yaml}");
    }
}

/// Judged on what a container *effectively* depends on: a `dependencies`
/// list reached only through `extends` is checked too, and reported against
/// the inheriting container — which sorts ahead of its base here, so the
/// error can only name it if inheritance has been resolved first.
#[tokio::test]
async fn an_inherited_reference_to_an_undeclared_container_is_rejected() {
    let err = load_native_toml(
        r#"
project_name = "demo"
[containers.app]
extends = "base"
[containers.base]
image = "alpine:3.18"
dependencies = ["ghost"]
[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    assert_eq!(
        format!("{err:#}"),
        "The container 'ghost' referenced by container 'app' does not exist."
    );
}

/// Several bad references report the same one every time — containers
/// before tasks, each in the order the file declares them, and within each,
/// in the order written.
#[tokio::test]
async fn undeclared_container_references_are_reported_deterministically() {
    for _ in 0..8 {
        let err = load_native_toml(
            r#"
project_name = "demo"
[containers.b]
image = "alpine:3.18"
dependencies = ["ghost-b2", "ghost-b1"]
[containers.a]
image = "alpine:3.18"
dependencies = ["a2", "ghost-a"]
[containers.a2]
image = "alpine:3.18"
[tasks.s]
run = { container = "ghost-s" }
[tasks.r]
run = { container = "ghost-r" }
"#,
        )
        .await
        .unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            "The container 'ghost-b2' referenced by container 'b' does not exist."
        );
    }
}

/// Of several names the project doesn't declare, the first by name is
/// reported, whatever order the caller passes them in.
#[tokio::test]
async fn evaluating_several_undeclared_names_reports_the_first_by_name() {
    let project = load_native_toml("project_name = \"demo\"\n").await.unwrap();
    for names in [["y", "x"], ["x", "y"]] {
        let error = project
            .evaluate(names, [], &HashMap::new(), no_host_env)
            .unwrap_err();
        assert_eq!(format!("{error:#}"), "No container named 'x' is declared");
        let error = project
            .evaluate([], names, &HashMap::new(), no_host_env)
            .unwrap_err();
        assert_eq!(format!("{error:#}"), "No task named 'x' is declared");
    }
}

/// `run_in` must name one of the declaring container's dependencies, so with
/// every dependency checked to exist first, a `run_in` naming nothing is
/// reported as the missing dependency it is — rather than slipping past the
/// run-to-completion rule, which only ever fired for a target that exists.
#[tokio::test]
async fn a_run_in_naming_an_undeclared_dependency_is_rejected_when_the_file_loads() {
    let err = load_native_toml(
        r#"
project_name = "demo"
[containers.app]
image = "alpine:3.18"
dependencies = ["ghost"]
setup_commands = [{ command = "true", run_in = "ghost" }]
[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_err();
    assert_eq!(
        format!("{err:#}"),
        "The container 'ghost' referenced by container 'app' does not exist."
    );
}

/// `ratect resources` scopes itself by `project_name` alone (ratect#563), so
/// reading it must not depend on anything else in the configuration: not the
/// written-for check, not a field this binary doesn't know, not an
/// expression it can't evaluate here, not an include.
#[test]
fn project_name_is_read_from_the_root_file_alone() {
    let dir = unique_temp_dir();
    let toml = dir.join("ratect.toml");
    std::fs::write(
        &toml,
        "ratect_version = \"99.0.0\"\nproject_name = \"demo\"\nfuture_field = 1\n\
         include = [{ path = \"missing.toml\" }]\n\n\
         [containers.deploy]\nimage = \"$UNSET_RATECT_563_VARIABLE\"\n",
    )
    .unwrap();
    assert_eq!(project_name_of(&toml).unwrap(), "demo");

    let yaml = dir.join("batect.yml");
    std::fs::write(&yaml, ".anchor: &a 1\nproject_name: from-yaml\n").unwrap();
    assert_eq!(project_name_of(&yaml).unwrap(), "from-yaml");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_root_file_without_a_project_name_is_an_error_naming_it() {
    let dir = unique_temp_dir();
    let path = dir.join("ratect.toml");
    std::fs::write(&path, "[containers.app]\nimage = \"alpine:3.18\"\n").unwrap();
    let error = format!("{:#}", project_name_of(&path).unwrap_err());
    assert!(error.contains("'project_name'"), "{error}");
    assert!(error.contains(&path.display().to_string()), "{error}");

    let missing = dir.join("absent.toml");
    let error = project_name_of(&missing).unwrap_err();
    assert!(
        error.is::<crate::exit_code::InvalidOptionValue>(),
        "{error:#}"
    );
    let error = format!("{error:#}");
    assert!(error.contains(&missing.display().to_string()), "{error}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #462: Batect reads `run_as_current_user.home_directory` as a plain string,
/// so in a Batect-format file `$VAR` and `<var` stay literal — and an unset
/// variable in it fails nothing, even in a container the task never uses.
#[tokio::test]
async fn a_batect_format_home_directory_is_not_an_expression() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    \
         run_as_current_user:\n      enabled: true\n      \
         home_directory: /home/$RATECT_462_UNSET\n",
    )
    .unwrap();
    let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let evaluated = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap();
    assert_eq!(
        evaluated.containers["app"]
            .run_as_current_user
            .as_ref()
            .unwrap()
            .home_directory
            .as_deref(),
        Some("/home/$RATECT_462_UNSET")
    );
}

/// The file decides, not the project: a YAML file a native project includes
/// is Batect-shaped, so it keeps the field, its `home_directory` literal, while
/// the project's own TOML can't set the field at all (#238).
#[tokio::test]
async fn run_as_current_user_is_kept_in_a_yaml_include_and_refused_in_toml() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("extra.yml"),
        "containers:\n  from-yaml:\n    image: alpine:3.18\n    \
         run_as_current_user:\n      enabled: true\n      home_directory: /home/<user\n",
    )
    .unwrap();
    let root = "project_name = \"demo\"\ninclude = [{ path = \"extra.yml\" }]\n";
    std::fs::write(dir.join("ratect.toml"), root).unwrap();
    let project = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap();
    let evaluated = project
        .evaluate(["from-yaml"], [], &HashMap::new(), no_host_env)
        .expect("an undeclared '<user' is literal text here, never evaluated");
    assert_eq!(
        evaluated.containers["from-yaml"]
            .run_as_current_user
            .as_ref()
            .unwrap()
            .home_directory
            .as_deref(),
        Some("/home/<user")
    );

    std::fs::write(
        dir.join("ratect.toml"),
        format!(
            "{root}\n[containers.from-toml]\nimage = \"alpine:3.18\"\n\
             run_as_current_user = {{ enabled = true, home_directory = \"/home/<user\" }}\n"
        ),
    )
    .unwrap();
    let error = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .expect_err("a TOML file can't set the field");
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(format!("{error:#}").contains("'from-toml'"), "{error:#}");
}

/// Literal still gets the shape checks: a relative `home_directory` in a
/// Batect-format file is rejected when the file loads, as before.
#[tokio::test]
async fn a_literal_batect_format_home_directory_is_still_checked() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    \
         run_as_current_user:\n      enabled: true\n      home_directory: $HOME/me\n",
    )
    .unwrap();
    let error = format!(
        "{:#}",
        load_project(&dir.join("batect.yml"), &LoadOutput::default())
            .await
            .unwrap_err()
    );
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(error.contains("'$HOME/me'"), "{error}");
}

/// #379: Batect reads a compact `volumes` entry's host path as a plain
/// string — only the object form's `local` is an expression — so in a
/// Batect-format file `$VAR` and `<var` there are part of a relative path,
/// and an unset or undeclared one fails nothing.
#[tokio::test]
async fn a_batect_format_compact_volume_host_path_is_not_an_expression() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    volumes:\n      \
         - $RATECT_379_UNSET/x:/c\n      - <undeclared:/d:ro\n",
    )
    .unwrap();
    let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let evaluated = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap();
    let volumes = evaluated.containers["app"].volumes.as_ref().unwrap();
    assert_eq!(
        expect_local(&volumes[0]).local,
        dir.join("$RATECT_379_UNSET/x").display().to_string()
    );
    assert_eq!(
        expect_local(&volumes[1]).local,
        dir.join("<undeclared").display().to_string()
    );
}

/// The object form's `local` is still an expression in a Batect-format file,
/// as in Batect; and both forms still expand a leading `~` and resolve
/// against the file, which Batect's path resolution does for either.
#[tokio::test]
async fn a_batect_format_object_volume_host_path_is_still_an_expression() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    volumes:\n      \
         - local: $RATECT_379_SET/x\n        container: /c\n      - ~/.cache/tool:/cache\n",
    )
    .unwrap();
    let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let host_env = |name: &str| (name == "RATECT_379_SET").then(|| "set".to_string());
    let evaluated = project
        .evaluate(["app"], [], &HashMap::new(), host_env)
        .unwrap();
    let volumes = evaluated.containers["app"].volumes.as_ref().unwrap();
    assert_eq!(
        expect_local(&volumes[0]).local,
        dir.join("set/x").display().to_string()
    );
    let home = crate::user::home().unwrap().unwrap();
    assert_eq!(
        expect_local(&volumes[1]).local,
        home.join(".cache/tool").display().to_string()
    );
}

/// The file decides, not the project: a YAML file a native project includes
/// is Batect-shaped, so its compact entries are literal, while one in the
/// project's own TOML is still an expression.
#[tokio::test]
async fn a_compact_volume_is_literal_in_a_yaml_include_and_evaluated_in_toml() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("extra.yml"),
        "containers:\n  from-yaml:\n    image: alpine:3.18\n    volumes:\n      - <sub:/c\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [{ path = \"extra.yml\" }]\n\n\
         [config_variables.sub]\ndefault = \"dev\"\n\n\
         [containers.from-toml]\nimage = \"alpine:3.18\"\nvolumes = [\"<sub:/c\"]\n",
    )
    .unwrap();
    let project = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let evaluated = project
        .evaluate(["from-yaml", "from-toml"], [], &HashMap::new(), no_host_env)
        .unwrap();
    let local = |name: &str| {
        expect_local(&evaluated.containers[name].volumes.as_ref().unwrap()[0])
            .local
            .clone()
    };
    assert_eq!(local("from-yaml"), dir.join("<sub").display().to_string());
    assert_eq!(local("from-toml"), dir.join("dev").display().to_string());
}

/// Batect's `ConfigurationLoaderSpec`: with no expression in it, the expanded
/// form means what the compact form does, with `options` absent when omitted.
#[test]
fn compact_and_expanded_volume_forms_agree_when_expression_free() {
    let config = parse(
        r#"
project_name: demo
containers:
  app:
    image: alpine:3.18
    volumes:
      - ../:/here
      - /somewhere:/else:ro
      - local: ../
        container: /here
      - local: /somewhere
        container: /else
        options: ro
tasks: {}
"#,
    );
    let volumes = config.containers["app"].volumes.as_ref().unwrap();
    let shape = |mount: &VolumeMount| {
        let local = expect_local(mount);
        (
            local.local.clone(),
            local.container.clone(),
            local.options.clone(),
        )
    };
    assert_eq!(shape(&volumes[0]), ("../".into(), "/here".into(), None));
    assert_eq!(shape(&volumes[0]), shape(&volumes[2]));
    assert_eq!(shape(&volumes[1]), shape(&volumes[3]));
    assert_eq!(shape(&volumes[3]).2.as_deref(), Some("ro"));
}

/// Each local entry is written as an object, whichever form it was read in —
/// the only form the native schema admits. A compact entry's `local` means
/// what it did only once escaped, which `config convert` does before
/// serializing (see `convert`'s own tests).
#[test]
fn a_local_volume_serializes_as_an_object_whichever_form_it_was_read_in() {
    let config = parse(
        r#"
project_name: demo
containers:
  app:
    image: alpine:3.18
    volumes:
      - ./a:/a:ro
      - local: ./b
        container: /b
tasks: {}
"#,
    );
    let json = serde_json::to_value(config.containers["app"].volumes.as_ref().unwrap()).unwrap();
    assert_eq!(
        json,
        serde_json::json!([
            { "local": "./a", "container": "/a", "options": "ro" },
            { "local": "./b", "container": "/b" },
        ])
    );
}

/// A compact entry in a Git-included YAML bundle is a literal, so whether it
/// escapes the bundle is judged when the file loads, like any other literal —
/// not deferred as if `$` made it an expression.
#[tokio::test]
async fn a_bundles_literal_compact_volume_is_judged_at_load() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        r#"
project_name: demo
include:
  - type: git
    repo: https://example.com/bundle.git
    ref: v1.0.0
"#,
    )
    .unwrap();
    let mut files = HashMap::new();
    files.insert(
        "batect-bundle.yml".to_string(),
        "containers:\n  app:\n    image: alpine:3.18\n    volumes:\n      \
         - ../../$OUTSIDE:/c\ntasks: {}\n"
            .to_string(),
    );
    let git = FakeGitClient::new().with_files("https://example.com/bundle.git", "v1.0.0", files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);
    let loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .unwrap();
    let project_directory = project_directory_path(&dir).unwrap();

    let err = check_values(&loaded.config, &loaded.provenance(), &project_directory)
        .expect_err("a literal escaping path is a mistake in the file");
    assert!(
        format!("{err:#}").contains("escapes both the Git repository"),
        "{err:#}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).unwrap();
}

/// #365: no filesystem accepts a NUL in a path, so a host path holding one is
/// refused when evaluated — naming the container and the entry, as Batect's
/// "is not a valid path" does — rather than reaching `create_dir_all` or the
/// daemon, which fail later and, without `run_as_current_user`, only after
/// the container exists.
#[tokio::test]
async fn a_literal_volume_path_containing_a_nul_is_not_a_valid_path() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    \
         volumes:\n      - \"/tmp/ab\\0cd:/data\"\n",
    )
    .unwrap();
    let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let err = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap_err();
    let message = format!("{err:#}");
    assert!(message.contains("Container 'app'"), "{message}");
    assert!(
        message.contains(r"'/tmp/ab\0cd' is not a valid path"),
        "{message}"
    );
}

/// #365: the expression form names the expression as well as what it
/// evaluated to, since the value alone doesn't say where it came from.
#[tokio::test]
async fn an_expression_volume_path_evaluating_to_a_nul_is_not_a_valid_path() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\nconfig_variables:\n  badpath:\n    default: \"/tmp/ab\\0cd\"\n\
         containers:\n  app:\n    image: alpine:3.18\n    \
         volumes:\n      - local: <badpath\n        container: /data\n",
    )
    .unwrap();
    let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let err = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap_err();
    let message = format!("{err:#}");
    assert!(message.contains("'volumes' ('<badpath')"), "{message}");
    assert!(
        message.contains(r"'/tmp/ab\0cd' is not a valid path"),
        "{message}"
    );
}

/// #365: every host path is resolved by one function, so `build_directory`
/// (like `build_secrets` and `build_ssh` paths) is refused the same way —
/// Batect's own build step does too.
#[tokio::test]
async fn a_build_directory_containing_a_nul_is_not_a_valid_path() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    build_directory: \"ab\\0cd\"\n",
    )
    .unwrap();
    let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let err = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains(r"'build_directory' ('ab\0cd')"),
        "{message}"
    );
    assert!(message.contains("is not a valid path"), "{message}");
    assert!(
        !message.contains('\0'),
        "a raw NUL prints as nothing: {message}"
    );
}

/// #365: an include path is a host path too, and Batect refuses one holding
/// a NUL as not a valid path — not as a file that doesn't exist.
#[tokio::test]
async fn an_include_path_containing_a_nul_is_not_a_valid_path() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ninclude:\n  - \"ab\\0cd.yml\"\n",
    )
    .unwrap();
    let err = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).unwrap();
    let message = format!("{err:#}");
    assert!(
        message.contains(r"Include path 'ab\0cd.yml' is not a valid path"),
        "{message}"
    );
}

/// #365: a NUL written into the expression itself is escaped where the
/// message quotes the expression, not only where it quotes the value.
#[tokio::test]
async fn an_expression_holding_a_nul_is_escaped_where_it_is_quoted() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    \
         volumes:\n      - local: \"/tmp/ab\\0$RATECT_365\"\n        container: /data\n",
    )
    .unwrap();
    let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let env = |_: &str| Some("cd".to_string());
    let err = project
        .evaluate(["app"], [], &HashMap::new(), env)
        .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains(r"'volumes' ('/tmp/ab\0$RATECT_365')"),
        "{message}"
    );
    assert!(
        !message.contains('\0'),
        "a raw NUL prints as nothing: {message}"
    );
}

/// #365: the message refusing a `home_directory` for holding a control
/// character quotes it escaped, or the character it names isn't visible.
#[tokio::test]
async fn a_home_directory_refused_for_a_control_character_quotes_it_escaped() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    \
         run_as_current_user:\n      enabled: true\n      home_directory: \"/home/a\\nb\"\n",
    )
    .unwrap();
    let err = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).unwrap();
    let message = format!("{err:#}");
    assert!(
        message.contains(r"'/home/a\nb' contains a ':'"),
        "{message}"
    );
}

/// #365: a value that can't be evaluated is quoted escaped too.
#[tokio::test]
async fn a_value_that_cannot_be_evaluated_is_quoted_escaped() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    \
         volumes:\n      - local: \"/tmp/ab\\0$RATECT_365_UNSET\"\n        container: /data\n",
    )
    .unwrap();
    let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let err = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains(r"cannot evaluate 'volumes' ('/tmp/ab\0$RATECT_365_UNSET')"),
        "{message}"
    );
}

/// #365 in a `ratect.toml`, where a compact `volumes` entry is evaluated
/// rather than taken as written — the other branch of `evaluate_container`
/// from a `batect.yml`'s compact entry. TOML spells the NUL `\u0000`.
#[tokio::test]
async fn a_native_volume_path_containing_a_nul_is_not_a_valid_path() {
    let project = load_native_toml(
        "project_name = \"demo\"\n\n[containers.app]\nimage = \"alpine:3.18\"\n\
         volumes = [\"/tmp/ab\\u0000cd:/data\"]\n",
    )
    .await
    .unwrap();
    let err = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap_err();
    let message = format!("{err:#}");
    assert!(message.contains("Container 'app'"), "{message}");
    assert!(
        message.contains(r"'/tmp/ab\0cd' is not a valid path"),
        "{message}"
    );
}

/// The `.yaml` spelling of a YAML include is as Batect-shaped as `.yml`
/// (ratect#572's branch audit found neither `ConfigFormat::parse` nor
/// `batect_shaped_containers` ever exercised with it): the same native-only
/// field is refused in one and accepted in a `.toml` include.
#[tokio::test]
async fn a_yaml_extension_include_is_batect_shaped_like_a_yml_one() {
    let (fragment, result) = load_native_including(
        "frag.yaml",
        "containers:\n  app:\n    image: alpine:3.18\n    stop_signal: SIGINT\n",
    )
    .await;
    let error = format!(
        "{:#}",
        result.expect_err("a .yaml file keeps Batect's fields")
    );
    assert!(error.contains("stop_signal"), "{error}");
    assert!(error.contains(&fragment.display().to_string()), "{error}");

    let (_, result) = load_native_including(
        "frag.toml",
        "[containers.app]\nimage = \"alpine:3.18\"\nstop_signal = \"SIGINT\"\n",
    )
    .await;
    result.expect("the same field in a .toml include is native");
}

/// `ratect-compat` reads its file as YAML whatever it's called, as Batect
/// does; `ratect` picks the parser by extension and refuses one it doesn't
/// know rather than guessing.
#[tokio::test]
async fn compat_parses_any_extension_as_yaml_where_native_refuses_it() {
    let dir = unique_temp_dir();
    let path = dir.join("project.conf");
    std::fs::write(&path, "project_name: demo\ncontainers: {}\ntasks: {}\n").unwrap();
    let compat = Config::load_from_file(&path).await;
    let native = Config::load_from_file_native(&path).await;
    std::fs::remove_dir_all(&dir).unwrap();

    assert_eq!(compat.unwrap().config.project_name, "demo");
    let message = format!("{:#}", native.unwrap_err());
    assert!(
        message.contains("Unrecognized config file extension"),
        "{message}"
    );
}

/// A compact `volumes` entry inherited through `extends` is literal or an
/// expression according to the file that wrote it, not the child's — the
/// `volumes` counterpart of
/// `an_inherited_batect_format_home_directory_stays_literal`.
#[tokio::test]
async fn an_inherited_compact_volume_keeps_its_suppliers_format() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("extra.yml"),
        "containers:\n  yaml-base:\n    image: alpine:3.18\n    volumes:\n      - <sub:/c\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [{ path = \"extra.yml\" }]\n\n\
         [config_variables.sub]\ndefault = \"dev\"\n\n\
         [containers.toml-base]\nimage = \"alpine:3.18\"\nvolumes = [\"<sub:/c\"]\n\n\
         [containers.from-yaml]\nextends = \"yaml-base\"\n\n\
         [containers.from-toml]\nextends = \"toml-base\"\n",
    )
    .unwrap();
    let project = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let evaluated = project
        .evaluate(["from-yaml", "from-toml"], [], &HashMap::new(), no_host_env)
        .unwrap();
    let local = |name: &str| {
        expect_local(&evaluated.containers[name].volumes.as_ref().unwrap()[0])
            .local
            .clone()
    };
    assert_eq!(local("from-yaml"), dir.join("<sub").display().to_string());
    assert_eq!(local("from-toml"), dir.join("dev").display().to_string());
}

/// The image-source rules `ratect.toml` relaxes for `extends`' sake — `image`
/// alongside `build_directory`, or alongside a build-only field — still hold
/// in a `.yml` include of the same native project, and are lifted in a
/// `.toml` one.
#[tokio::test]
async fn image_alongside_a_build_field_is_refused_in_yaml_and_allowed_in_toml() {
    for (field, yaml, toml) in [
        (
            "build_directory",
            "    build_directory: ctx\n",
            "build_directory = \"ctx\"\n",
        ),
        (
            "build_args",
            "    build_args:\n      A: b\n",
            "build_args = { A = \"b\" }\n",
        ),
    ] {
        let (_, result) = load_native_including(
            "frag.yml",
            &format!("containers:\n  app:\n    image: alpine:3.18\n{yaml}"),
        )
        .await;
        let error = format!(
            "{:#}",
            result.expect_err("a YAML file keeps Batect's one-image-source rule")
        );
        assert!(error.contains(field), "{field}: {error}");

        let (_, result) = load_native_including(
            "frag.toml",
            &format!("[containers.app]\nimage = \"alpine:3.18\"\n{toml}"),
        )
        .await;
        let project = result.unwrap_or_else(|e| panic!("{field} in TOML: {e:#}"));
        assert_eq!(
            project.config.containers["app"].image.as_deref(),
            Some("alpine:3.18")
        );
    }
}

/// A Batect-format `home_directory` is literal, so it is judged when the file
/// loads even if it looks like an expression — in a `.yml` include of a native
/// project too, where the same text as a `.toml` include's `identity.home` is
/// deferred to evaluation (see
/// `a_home_directory_is_judged_at_load_only_when_it_is_a_literal`).
#[tokio::test]
async fn a_yaml_includes_home_directory_is_judged_at_load_and_a_toml_identity_home_is_not() {
    let (_, result) = load_native_including(
        "frag.yml",
        "containers:\n  app:\n    image: alpine:3.18\n    \
         run_as_current_user:\n      enabled: true\n      home_directory: $HOME/me\n",
    )
    .await;
    let error = format!("{:#}", result.expect_err("a literal relative path"));
    assert!(error.contains("'$HOME/me'"), "{error}");

    let (_, result) = load_native_including(
        "frag.toml",
        "[containers.app]\nimage = \"alpine:3.18\"\nidentity = { home = \"$HOME/me\" }\n",
    )
    .await;
    result.expect("an expression is judged when it is evaluated, not at load");
}

/// The error loading `body` reports, written to a temp file named
/// `file_name` (`batect.yml` loads through the compat path, `ratect.toml`
/// through the native one) and checked to be the same over several loads —
/// one load would pass by luck if the order came from a hash.
async fn the_load_error(file_name: &str, body: &str) -> String {
    let dir = unique_temp_dir();
    let path = dir.join(file_name);
    std::fs::write(&path, body).unwrap();
    let load = || async {
        let result = if file_name == "ratect.toml" {
            load_project_native(&path, running_0_12(), &LoadOutput::default()).await
        } else {
            load_project(&path, &LoadOutput::default()).await
        };
        format!("{:#}", result.unwrap_err())
    };
    let first = load().await;
    for _ in 0..8 {
        assert_eq!(load().await, first);
    }
    std::fs::remove_dir_all(&dir).ok();
    first
}

// Several offenders against one load-time check are reported in the order
// the file declares them, not by name (decisions/0014; #405, #433).

#[tokio::test]
async fn several_tasks_breaking_one_rule_report_the_first_declared_in_yaml() {
    let yaml = "project_name: demo\ntasks:\n  zz: {description: x}\n  mm: {description: x}\n  aa: {description: x}\n";
    assert_eq!(
        the_load_error("batect.yml", yaml).await,
        "Task 'zz' must have at least one of 'run' or 'prerequisites'"
    );
}

#[tokio::test]
async fn several_tasks_breaking_one_rule_report_the_first_declared_in_toml() {
    let toml = "project_name = \"demo\"\n[tasks.zz]\ndescription = \"x\"\n[tasks.mm]\ndescription = \"x\"\n[tasks.aa]\ndescription = \"x\"\n";
    assert_eq!(
        the_load_error("ratect.toml", toml).await,
        "Task 'zz' must have at least one of 'run' or 'prerequisites'"
    );
}

#[tokio::test]
async fn several_containers_without_an_image_source_report_the_first_declared() {
    let yaml = "project_name: demo\ncontainers:\n  zz: {command: x}\n  aa: {command: x}\n";
    let error = the_load_error("batect.yml", yaml).await;
    assert!(
        error.starts_with("Container 'zz' has neither 'image' nor 'build_directory' set"),
        "{error}"
    );
}

/// The loader appends the declaring file as a second sentence, so the
/// neither message has to end its own (#406).
#[tokio::test]
async fn a_container_without_an_image_source_is_one_sentence_before_its_origin() {
    for (case, yaml) in [
        (
            "no image source",
            "project_name: demo\ncontainers:\n  app: {command: x}\n",
        ),
        ("body-less key", "project_name: demo\ncontainers:\n  app:\n"),
    ] {
        let dir = unique_temp_dir();
        let path = dir.join("batect.yml");
        std::fs::write(&path, yaml).unwrap();

        let error = format!(
            "{:#}",
            load_project(&path, &LoadOutput::default())
                .await
                .unwrap_err()
        );

        assert_eq!(
            error,
            format!(
                "Container 'app' has neither 'image' nor 'build_directory' set. It is \
                 declared in {path:?}, and a container declared in a Batect-format (YAML) \
                 file follows Batect's rules wherever it is included."
            ),
            "{case}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[tokio::test]
async fn several_containers_with_a_home_directory_but_not_enabled_report_the_first_declared() {
    let yaml = "project_name: demo\ncontainers:\n  zz: {image: alpine, run_as_current_user: {enabled: false, home_directory: /h}}\n  mm: {image: alpine, run_as_current_user: {enabled: false, home_directory: /h}}\n  aa: {image: alpine, run_as_current_user: {enabled: false, home_directory: /h}}\n";
    let error = the_load_error("batect.yml", yaml).await;
    assert!(error.starts_with("Container 'zz': "), "{error}");
}

#[tokio::test]
async fn several_customisations_outside_the_task_graph_report_the_first_declared() {
    let yaml = "project_name: demo\ncontainers:\n  main: {image: alpine}\n  zz: {image: alpine}\n  aa: {image: alpine}\ntasks:\n  t:\n    run: {container: main}\n    customise:\n      zz: {working_directory: /w}\n      aa: {working_directory: /w}\n";
    let error = the_load_error("batect.yml", yaml).await;
    assert!(
        error.starts_with("Task 't' has customisations for container 'zz'"),
        "{error}"
    );
}

#[tokio::test]
async fn several_customisations_adding_ports_off_the_task_network_report_the_first_declared() {
    let toml = "project_name = \"demo\"\n[containers.main]\nimage = \"alpine\"\ndependencies = [\"zz\", \"aa\"]\n[containers.zz]\nimage = \"alpine\"\nnetwork_mode = \"host\"\n[containers.aa]\nimage = \"alpine\"\nnetwork_mode = \"host\"\n[tasks.t]\nrun = { container = \"main\" }\ncustomise.zz = { ports = [\"80:80\"] }\ncustomise.aa = { ports = [\"80:80\"] }\n";
    let error = the_load_error("ratect.toml", toml).await;
    assert!(
        error.starts_with("The task 't' sets 'ports' for the container 'zz'"),
        "{error}"
    );
}

/// Batect skips the main-container customisation check for a task with no
/// `run`, since it has no main container; so does Ratect.
#[tokio::test]
async fn a_task_without_run_may_customise_its_prerequisites_containers() {
    let yaml = "project_name: demo\ncontainers:\n  b: {image: alpine}\ntasks:\n  o:\n    run: {container: b}\n  t:\n    prerequisites: [o]\n    customise:\n      b: {working_directory: /w}\n";
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(&path, yaml).unwrap();
    let result = load_project(&path, &LoadOutput::default()).await;
    std::fs::remove_dir_all(&dir).ok();
    result.expect("a run-less task's customisations aren't checked against a main container");
}

/// Evaluation is one point of failure too: of several containers, or a
/// task's several customisations, the first declared is reported, whatever
/// order the caller names them in (decisions/0014).
#[tokio::test]
async fn evaluating_several_bad_values_reports_the_first_declared() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  main: {image: alpine, dependencies: [zz, aa]}\n  zz: {image: alpine, environment: {A: $UNSET}}\n  aa: {image: alpine, environment: {A: $UNSET}}\ntasks:\n  t:\n    run: {container: main}\n    customise:\n      zz: {environment: {B: $UNSET}}\n      aa: {environment: {B: $UNSET}}\n",
    )
    .unwrap();
    let project = load_project(&path, &LoadOutput::default()).await.unwrap();
    std::fs::remove_dir_all(&dir).ok();

    let error = project
        .evaluate(["aa", "zz"], [], &HashMap::new(), no_host_env)
        .unwrap_err();
    assert!(
        format!("{error:#}").starts_with("Container 'zz'"),
        "{error:#}"
    );

    let error = project
        .evaluate([], ["t"], &HashMap::new(), no_host_env)
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("'customise.zz.environment.B'"),
        "{error:#}"
    );
}

/// Writes `files` (name, body) into a fresh directory and loads its
/// `batect.yml`, returning the error and the directory.
async fn duplicate_definition_error(files: &[(&str, &str)]) -> (String, PathBuf) {
    let dir = unique_temp_dir();
    for (name, body) in files {
        std::fs::write(dir.join(name), body).unwrap();
    }
    let error = Config::load_from_file(&dir.join("batect.yml"))
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    (format!("{error:#}"), dir)
}

// A name defined in more than one file is reported once every file has
// loaded: tasks, then containers, then config variables, the first
// duplicated name as declared, naming every file that defines it (#432).

#[tokio::test]
async fn a_container_defined_in_three_files_names_all_three() {
    let (error, dir) = duplicate_definition_error(&[
        (
            "batect.yml",
            "project_name: demo\ninclude: [1.yml, 2.yml]\ncontainers:\n  c1: {image: alpine}\n",
        ),
        ("1.yml", "containers:\n  c1: {image: alpine}\n"),
        ("2.yml", "containers:\n  c1: {image: alpine}\n"),
    ])
    .await;
    let d = dir.display();
    assert_eq!(
        error,
        format!(
            "The container 'c1' is defined in multiple files: '{d}/batect.yml', '{d}/1.yml' and \
             '{d}/2.yml'"
        )
    );
}

#[tokio::test]
async fn a_task_defined_in_three_files_names_all_three() {
    let (error, dir) = duplicate_definition_error(&[
        (
            "batect.yml",
            "project_name: demo\ninclude: [1.yml, 2.yml]\ncontainers:\n  c: {image: alpine}\ntasks:\n  t1: {run: {container: c}}\n",
        ),
        ("1.yml", "tasks:\n  t1: {run: {container: c}}\n"),
        ("2.yml", "tasks:\n  t1: {run: {container: c}}\n"),
    ])
    .await;
    let d = dir.display();
    assert_eq!(
        error,
        format!(
            "The task 't1' is defined in multiple files: '{d}/batect.yml', '{d}/1.yml' and \
             '{d}/2.yml'"
        )
    );
}

#[tokio::test]
async fn a_config_variable_defined_in_three_files_names_all_three() {
    let (error, dir) = duplicate_definition_error(&[
        (
            "batect.yml",
            "project_name: demo\ninclude: [1.yml, 2.yml]\nconfig_variables:\n  v: {}\n",
        ),
        ("1.yml", "config_variables:\n  v: {}\n"),
        ("2.yml", "config_variables:\n  v: {}\n"),
    ])
    .await;
    let d = dir.display();
    assert_eq!(
        error,
        format!(
            "The config variable 'v' is defined in multiple files: '{d}/batect.yml', '{d}/1.yml' \
             and '{d}/2.yml'"
        )
    );
}

#[tokio::test]
async fn a_duplicate_task_is_reported_before_a_duplicate_container() {
    let (error, _) = duplicate_definition_error(&[
        (
            "batect.yml",
            "project_name: demo\ninclude: [1.yml]\ncontainers:\n  c1: {image: alpine}\ntasks:\n  t1: {run: {container: c1}}\n",
        ),
        (
            "1.yml",
            "containers:\n  c1: {image: alpine}\ntasks:\n  t1: {run: {container: c1}}\n",
        ),
    ])
    .await;
    assert!(
        error.starts_with("The task 't1' is defined in multiple files"),
        "{error}"
    );
}

#[tokio::test]
async fn of_several_duplicate_tasks_the_first_declared_is_reported() {
    let tasks: String = (1..=8)
        .map(|n| format!("  t{n}: {{run: {{container: c}}}}\n"))
        .collect();
    let root = format!(
        "project_name: demo\ninclude: [1.yml]\ncontainers:\n  c: {{image: alpine}}\ntasks:\n{tasks}"
    );
    let included = format!("tasks:\n{tasks}");
    for _ in 0..8 {
        let (error, _) =
            duplicate_definition_error(&[("batect.yml", &root), ("1.yml", &included)]).await;
        assert!(
            error.starts_with("The task 't1' is defined in multiple files"),
            "{error}"
        );
    }
}

/// One project, written as a `batect.yml` and as a `ratect.toml`, each loaded
/// through its own binary's loader — for #382's tests, which show both
/// formats read `\` the same way by sharing their expected values.
struct Twin {
    yaml: &'static str,
    toml: &'static str,
}

impl Twin {
    async fn load_each(&self) -> [(&'static str, Result<LoadedProject>); 2] {
        let dir = unique_temp_dir();
        std::fs::write(dir.join("batect.yml"), self.yaml).unwrap();
        std::fs::write(dir.join("ratect.toml"), self.toml).unwrap();
        let yaml = load_project(&dir.join("batect.yml"), &LoadOutput::default()).await;
        let toml = load_project_native(
            &dir.join("ratect.toml"),
            running_0_12(),
            &LoadOutput::default(),
        )
        .await;
        std::fs::remove_dir_all(&dir).unwrap();
        [("batect.yml", yaml), ("ratect.toml", toml)]
    }
}

/// #382: a trailing `\` escapes nothing, so the file is refused when it
/// loads — in either format, located in the file and quoting the value,
/// though no task uses that container.
#[tokio::test]
async fn a_trailing_backslash_in_an_expression_fails_the_load() {
    let twin = Twin {
        yaml: "project_name: demo\ncontainers:\n  unused:\n    image: alpine:3.18\n    \
               environment:\n      X: 'a\\'\n",
        toml: "project_name = \"demo\"\n\n[containers.unused]\nimage = \"alpine:3.18\"\n\
               environment = { X = 'a\\' }\n",
    };
    for (format, loaded) in twin.load_each().await {
        let error = format!(
            "{:#}",
            loaded.err().unwrap_or_else(|| panic!("{format} loaded"))
        );
        let line = if format == "batect.yml" { 6 } else { 5 };
        assert!(error.contains(&format!("line {line}")), "{format}: {error}");
        assert!(
            error.contains(r"invalid expression 'a\'"),
            "{format}: {error}"
        );
        assert!(
            error
                .contains("'\\' at column 2 must be immediately followed by a character to escape"),
            "{format}: {error}"
        );
        if format == "batect.yml" {
            assert!(error.contains("containers.unused.environment.X"), "{error}");
        }
    }
}

/// #385: a malformed expression fails the load while the file is read, so
/// it is located like any other mistake in the file — line and column in
/// either format, and the YAML path too — and names the problem, though no
/// task uses its container. A second expression field, a long-form volume's
/// `local`, is checked the same way.
#[tokio::test]
async fn a_malformed_expression_fails_the_load_located_in_its_file() {
    let twin = Twin {
        yaml: "project_name: demo\ncontainers:\n  unused:\n    image: alpine:3.18\n    \
               environment:\n      X: '${X:default}'\n",
        toml: "project_name = \"demo\"\n\n[containers.unused]\nimage = \"alpine:3.18\"\n\
               environment = { X = '${X:default}' }\n",
    };
    for (format, loaded) in twin.load_each().await {
        let error = format!(
            "{:#}",
            loaded.err().unwrap_or_else(|| panic!("{format} loaded"))
        );
        let line = if format == "batect.yml" { 6 } else { 5 };
        assert!(error.contains(&format!("line {line}")), "{format}: {error}");
        assert!(
            error.contains("':' at column 4 must be immediately followed by '-'"),
            "{format}: {error}"
        );
        assert!(error.contains("'${X:default}'"), "{format}: {error}");
        if format == "batect.yml" {
            assert!(error.contains("containers.unused.environment.X"), "{error}");
        }
    }

    let twin = Twin {
        yaml: "project_name: demo\ncontainers:\n  unused:\n    image: alpine:3.18\n    \
               volumes:\n      - local: 'a < b'\n        container: /x\n",
        toml: "project_name = \"demo\"\n\n[containers.unused]\nimage = \"alpine:3.18\"\n\
               volumes = [{ local = 'a < b', container = '/x' }]\n",
    };
    for (format, loaded) in twin.load_each().await {
        let error = format!(
            "{:#}",
            loaded.err().unwrap_or_else(|| panic!("{format} loaded"))
        );
        let line = if format == "batect.yml" { 6 } else { 5 };
        assert!(error.contains(&format!("line {line}")), "{format}: {error}");
        assert!(
            error.contains("'<' at column 3 does not contain a variable name"),
            "{format}: {error}"
        );
    }
}

/// #385: only a field that is an expression in its own file is checked.
/// A YAML file's `image` and compact volume entry are literals, as in
/// Batect, so a stray `$` in either loads — including in a YAML file a
/// native project includes. In a `ratect.toml` both are expressions, so the
/// same values fail.
#[tokio::test]
async fn a_malformed_value_in_a_literal_field_loads() {
    let yaml = "containers:\n  app:\n    image: 'img$'\n    volumes:\n      - 'a$:/x'\n";
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        format!("project_name: demo\n{yaml}"),
    )
    .unwrap();
    std::fs::write(dir.join("included.yml"), yaml).unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = ['included.yml']\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("image.toml"),
        "project_name = \"demo\"\n\n[containers.app]\nimage = 'img:${'\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("volume.toml"),
        "project_name = \"demo\"\n\n[containers.app]\nimage = 'img'\nvolumes = ['a$:/x']\n",
    )
    .unwrap();
    let compat = load_project(&dir.join("batect.yml"), &LoadOutput::default()).await;
    let native = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await;
    let image = load_project_native(
        &dir.join("image.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await;
    let volume = load_project_native(
        &dir.join("volume.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await;
    std::fs::remove_dir_all(&dir).unwrap();

    for (format, loaded) in [("batect.yml", compat), ("included .yml", native)] {
        let project = loaded.unwrap_or_else(|error| panic!("{format}: {error:#}"));
        let app = &project.config.containers["app"];
        assert_eq!(app.image.as_deref(), Some("img$"), "{format}");
        let volume = expect_local(&app.volumes.as_ref().unwrap()[0]);
        assert_eq!(volume.local, "a$", "{format}");
    }
    let error = format!("{:#}", image.expect_err("image.toml loaded"));
    assert!(error.contains("line 4"), "{error}");
    assert!(
        error.contains("'{' at column 6 must be followed by a closing '}'"),
        "{error}"
    );
    let error = format!("{:#}", volume.expect_err("volume.toml loaded"));
    assert!(error.contains("line 5"), "{error}");
    assert!(
        error.contains("'$' at column 2 must be followed by a variable name"),
        "{error}"
    );
}

/// #383/#384: names follow Batect's rules when a file is evaluated, in
/// either format — a braced config variable may hold a `-`, and an unbraced
/// one ends at a `.`, so `<foo.bar` is `foo` then `.bar`, in an environment
/// value and a compact volume alike, and an unbraced
/// `<batect.project_directory` reads an undeclared `batect`.
#[tokio::test]
async fn variable_names_follow_batects_rules_in_either_format() {
    let twin = Twin {
        yaml: "project_name: demo\nconfig_variables:\n  my-var:\n    default: dashed\n  \
               foo:\n    default: hello\ncontainers:\n  app:\n    image: alpine:3.18\n    \
               environment:\n      A: '<{my-var}'\n      B: '<foo.bar'\n    \
               volumes:\n      - local: '<foo.bar'\n        container: /x\n  \
               built-in:\n    image: alpine:3.18\n    \
               environment:\n      P: '<batect.project_directory'\n",
        toml: "project_name = \"demo\"\n\n[config_variables.my-var]\ndefault = \"dashed\"\n\n\
               [config_variables.foo]\ndefault = \"hello\"\n\n[containers.app]\n\
               image = \"alpine:3.18\"\nenvironment = { A = '<{my-var}', B = '<foo.bar' }\n\
               volumes = ['<foo.bar:/x']\n\n[containers.built-in]\nimage = \"alpine:3.18\"\n\
               environment = { P = '<batect.project_directory' }\n",
    };
    for (format, loaded) in twin.load_each().await {
        let project = loaded.unwrap_or_else(|error| panic!("{format}: {error:#}"));
        let evaluated = project
            .evaluate(["app"], [], &HashMap::new(), no_host_env)
            .unwrap_or_else(|error| panic!("{format}: {error:#}"));
        let app = &evaluated.containers["app"];
        let environment = app.environment.as_ref().unwrap();
        assert_eq!(environment["A"], "dashed", "{format}");
        assert_eq!(environment["B"], "hello.bar", "{format}");
        let volume = expect_local(&app.volumes.as_ref().unwrap()[0]);
        assert!(
            volume.local.ends_with("/hello.bar"),
            "{format}: {}",
            volume.local
        );

        let error = project
            .evaluate(["built-in"], [], &HashMap::new(), no_host_env)
            .err()
            .unwrap_or_else(|| panic!("{format}: the built-in resolved unbraced"));
        assert!(
            format!("{error:#}").contains("Config variable 'batect' is not declared"),
            "{format}: {error:#}"
        );
    }
}

/// #382: an escaped `$` is literal — in either format it loads with its
/// variable unset, and evaluates to the `$` and name without the `\`. A
/// second expression field, `build_args`, reads `\` the same way.
#[tokio::test]
async fn a_backslash_escapes_in_every_expression_field_of_either_format() {
    let twin = Twin {
        yaml: "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    \
               environment:\n      X: '\\$RATECT_382_UNSET'\n  \
               built:\n    build_directory: .\n    build_args:\n      A: 'a\\b'\n",
        toml: "project_name = \"demo\"\n\n[containers.app]\nimage = \"alpine:3.18\"\n\
               environment = { X = '\\$RATECT_382_UNSET' }\n\n\
               [containers.built]\nbuild_directory = \".\"\nbuild_args = { A = 'a\\b' }\n",
    };
    for (format, loaded) in twin.load_each().await {
        let evaluated = loaded
            .unwrap_or_else(|error| panic!("{format}: {error:#}"))
            .evaluate(["app", "built"], [], &HashMap::new(), no_host_env)
            .unwrap_or_else(|error| panic!("{format}: {error:#}"));
        let app = &evaluated.containers["app"];
        assert_eq!(
            app.environment.as_ref().unwrap()["X"],
            "$RATECT_382_UNSET",
            "{format}"
        );
        let built = &evaluated.containers["built"];
        assert_eq!(built.build_args.as_ref().unwrap()["A"], "ab", "{format}");
    }
}

/// #382: Batect never reads `image` as an expression, so a `batect.yml`'s is
/// used exactly as written, `\` and all; a `ratect.toml`'s is an expression,
/// so its `\` escapes as in any other field.
#[tokio::test]
async fn a_backslash_in_image_is_literal_in_batect_format_and_escapes_in_native() {
    let twin = Twin {
        yaml: "project_name: demo\ncontainers:\n  app:\n    image: 'repo/img:a\\b'\n",
        toml: "project_name = \"demo\"\n\n[containers.app]\nimage = 'repo/img:a\\b'\n",
    };
    let [(_, yaml), (_, toml)] = twin.load_each().await;
    let image = |loaded: Result<LoadedProject>| {
        loaded
            .unwrap()
            .evaluate(["app"], [], &HashMap::new(), no_host_env)
            .unwrap()
            .containers["app"]
            .image
            .clone()
    };
    assert_eq!(image(yaml).as_deref(), Some(r"repo/img:a\b"));
    assert_eq!(image(toml).as_deref(), Some("repo/img:ab"));
}

/// The value travels with the file that wrote it: a native container
/// inheriting a YAML-declared parent's `image` keeps it as written.
#[tokio::test]
async fn an_inherited_batect_format_image_stays_literal() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("extra.yml"),
        "containers:\n  base:\n    image: 'repo/img:a\\b'\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [{ path = \"extra.yml\" }]\n\n\
         [containers.child]\nextends = \"base\"\n",
    )
    .unwrap();
    let project = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let evaluated = project
        .evaluate(["child"], [], &HashMap::new(), no_host_env)
        .unwrap();
    assert_eq!(
        evaluated.containers["child"].image.as_deref(),
        Some(r"repo/img:a\b")
    );
}

/// #382: a task's own expression fields are checked at load too, located
/// in the file, though nothing runs it.
#[tokio::test]
async fn a_trailing_backslash_in_a_task_environment_fails_the_load() {
    let twin = Twin {
        yaml: "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n\
               tasks:\n  t:\n    run:\n      container: app\n      \
               environment:\n        X: 'a\\'\n",
        toml: "project_name = \"demo\"\n\n[containers.app]\nimage = \"alpine:3.18\"\n\n\
               [tasks.t.run]\ncontainer = \"app\"\nenvironment = { X = 'a\\' }\n",
    };
    for (format, loaded) in twin.load_each().await {
        let error = format!(
            "{:#}",
            loaded.err().unwrap_or_else(|| panic!("{format} loaded"))
        );
        let line = if format == "batect.yml" { 10 } else { 8 };
        assert!(error.contains(&format!("line {line}")), "{format}: {error}");
        assert!(
            error.contains(r"invalid expression 'a\'"),
            "{format}: {error}"
        );
        if format == "batect.yml" {
            assert!(error.contains("tasks.t.run.environment.X"), "{error}");
        }
    }
}

/// What `written_for::check_yaml_root` judges a YAML root by: every TOML
/// file the load read, in the order it read them — none for a project of
/// YAML alone.
#[tokio::test]
async fn a_loaded_project_lists_the_toml_files_it_read() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ninclude:\n  - extra.toml\n  - more.yml\n  - last.toml\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("extra.toml"),
        "[containers.a]\nimage = \"alpine:3.18\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("more.yml"),
        "containers:\n  b:\n    image: alpine:3.18\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("last.toml"),
        "[containers.c]\nimage = \"alpine:3.18\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("alone.yml"), "project_name: demo\n").unwrap();
    let with_toml = load_project_native(
        &dir.join("batect.yml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap();
    let yaml_alone = load_project_native(
        &dir.join("alone.yml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let [first, second] = with_toml.toml_files() else {
        panic!("{:?}", with_toml.toml_files());
    };
    assert!(first.ends_with("extra.toml\""), "{first}");
    assert!(second.ends_with("last.toml\""), "{second}");
    assert!(yaml_alone.toml_files().is_empty());
}

/// Batect's own `TaskMapSpec` invalid names (#392).
const INVALID_TASK_NAMES: &[&str] = &[
    "", ".", "-", "_", ":", ".a", "-a", "_a", ":a", "a.", "a-", "a_", "a:", "a!a", "a\\a",
];

/// Batect's `TaskMap` message, verbatim.
fn invalid_task_name_message(name: &str) -> String {
    format!(
        "Invalid task name '{name}'. Task names must contain only letters, digits, colons, \
         dashes, periods and underscores, and must start and end with a letter or digit."
    )
}

/// A project declaring one task, `name`, as a `batect.yml` and a `ratect.toml`.
/// Single-quoted in both, so a `\` is literal.
fn task_named(name: &str) -> (String, String) {
    (
        format!(
            "project_name: demo\ncontainers:\n  c:\n    image: alpine\ntasks:\n  '{name}':\n    \
             run:\n      container: c\n"
        ),
        format!(
            "project_name = \"demo\"\n\n[containers.c]\nimage = \"alpine\"\n\n\
             [tasks.'{name}']\nrun = {{ container = \"c\" }}\n"
        ),
    )
}

/// #392: a task name Batect refuses is refused in either format, with
/// Batect's message.
#[tokio::test]
async fn a_task_name_batect_refuses_fails_the_load_in_either_format() {
    for name in INVALID_TASK_NAMES {
        let (yaml, toml) = task_named(name);
        let expected = invalid_task_name_message(name);
        for (format, loaded) in [
            ("batect.yml", load_compat_yaml(&yaml).await),
            ("ratect.toml", load_native_toml(&toml).await),
        ] {
            let error = format!(
                "{:#}",
                loaded
                    .err()
                    .unwrap_or_else(|| panic!("{format}: '{name}' loaded"))
            );
            assert!(error.contains(&expected), "{format}: {error}");
        }
    }
}

/// Batect's own `ConfigVariableMapSpec` invalid names (#392), the reserved
/// `batect` prefix among them — which is also what refuses declaring the
/// built-in `batect.project_directory`.
const INVALID_CONFIG_VARIABLE_NAMES: &[&str] = &[
    "",
    ".",
    "-",
    "1",
    "_",
    "batect",
    "batecta",
    "batect.blah",
    "BATECT",
    "BATECTa",
    "BATECT.blah",
    ".a",
    "-a",
    "1a",
    "_a",
    "a\\a",
    "batect.project_directory",
];

/// Batect's `ConfigVariableMap` message, verbatim.
fn invalid_config_variable_name_message(name: &str) -> String {
    format!(
        "Invalid config variable name '{name}'. Config variable names must start with a \
         letter, contain only letters, digits, dashes, periods and underscores, and must \
         not start with 'batect'."
    )
}

/// A project declaring one config variable, `name`, as a `batect.yml` and a
/// `ratect.toml`.
fn config_variable_named(name: &str) -> (String, String) {
    (
        format!("project_name: demo\nconfig_variables:\n  '{name}': {{}}\n"),
        format!("project_name = \"demo\"\n\n[config_variables.'{name}']\n"),
    )
}

/// #392: a config variable name Batect refuses is refused in either format,
/// with Batect's message.
#[tokio::test]
async fn a_config_variable_name_batect_refuses_fails_the_load_in_either_format() {
    for name in INVALID_CONFIG_VARIABLE_NAMES {
        let (yaml, toml) = config_variable_named(name);
        let expected = invalid_config_variable_name_message(name);
        for (format, loaded) in [
            ("batect.yml", load_compat_yaml(&yaml).await),
            ("ratect.toml", load_native_toml(&toml).await),
        ] {
            let error = format!(
                "{:#}",
                loaded
                    .err()
                    .unwrap_or_else(|| panic!("{format}: '{name}' loaded"))
            );
            assert!(error.contains(&expected), "{format}: {error}");
        }
    }
}

/// #392: the names Batect's two specs accept still load, in either format.
#[tokio::test]
async fn task_and_config_variable_names_batect_accepts_still_load() {
    for name in ["a", "A", "1", "a.a", "a-a", "a1", "1a", "a_a", "a:a"] {
        let (yaml, toml) = task_named(name);
        load_compat_yaml(&yaml)
            .await
            .unwrap_or_else(|e| panic!("batect.yml: task '{name}': {e:#}"));
        load_native_toml(&toml)
            .await
            .unwrap_or_else(|e| panic!("ratect.toml: task '{name}': {e:#}"));
    }
    for name in ["a", "A", "a.a", "a-a", "a1", "a_a"] {
        let (yaml, toml) = config_variable_named(name);
        load_compat_yaml(&yaml)
            .await
            .unwrap_or_else(|e| panic!("batect.yml: config variable '{name}': {e:#}"));
        load_native_toml(&toml)
            .await
            .unwrap_or_else(|e| panic!("ratect.toml: config variable '{name}': {e:#}"));
    }
}

/// #392: a name is checked in an included file too, in either format.
#[tokio::test]
async fn a_name_batect_refuses_in_an_included_file_fails_the_load() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ninclude: [1.yml]\n",
    )
    .unwrap();
    std::fs::write(dir.join("1.yml"), "config_variables:\n  1a: {}\n").unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [\"1.toml\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("1.toml"), "[tasks.'a!a']\n").unwrap();
    let yaml = load_project(&dir.join("batect.yml"), &LoadOutput::default()).await;
    let toml = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await;
    std::fs::remove_dir_all(&dir).ok();

    let yaml = format!("{:#}", yaml.expect_err("batect.yml loaded"));
    assert!(
        yaml.contains("1.yml") && yaml.contains("Invalid config variable name '1a'."),
        "{yaml}"
    );
    let toml = format!("{:#}", toml.expect_err("ratect.toml loaded"));
    assert!(
        toml.contains("1.toml") && toml.contains("Invalid task name 'a!a'."),
        "{toml}"
    );
}

/// #392: a refused name in a `batect.yml` is located like any other parse
/// error. As for an unknown field (#415), the line and column are the
/// entry's value's — line 5, column 5 here, where Batect gives the key's,
/// line 4, column 3 — and the path names the key.
#[test]
fn a_refused_name_in_a_batect_yml_is_located_at_its_entrys_value() {
    let message = yaml_config_file_error(
        "project_name: demo\n\
         tasks:\n\
         \x20 ok: {}\n\
         \x20 'a*':\n\
         \x20   description: x\n",
    );
    assert!(
        message.contains("line 5, column 5")
            && message.contains("tasks.a*: Invalid task name 'a*'."),
        "{message}"
    );
}

/// #392: in a `ratect.toml`, `toml` locates a refused name at the key itself.
#[test]
fn a_refused_name_in_a_ratect_toml_is_located_at_its_key() {
    let message = toml::from_str::<ConfigFile>(
        "project_name = \"demo\"\n\n[tasks.ok]\n\n[config_variables.batect_x]\n",
    )
    .unwrap_err()
    .to_string();
    assert!(
        message.contains("line 5, column 19")
            && message.contains("Invalid config variable name 'batect_x'."),
        "{message}"
    );
}

/// #392: a native project's included `.yml` is checked too, and located as
/// any YAML file's name is: at the entry's value.
#[tokio::test]
async fn a_refused_name_in_a_native_projects_yaml_include_is_located_at_its_value() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [\"extra.yml\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("extra.yml"),
        "tasks:\n  'a*':\n    description: x\n",
    )
    .unwrap();
    let error = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await;
    std::fs::remove_dir_all(&dir).ok();

    let error = format!("{:#}", error.expect_err("ratect.toml loaded"));
    assert!(
        error.contains("extra.yml")
            && error.contains("line 3, column 5")
            && error.contains("tasks.a*: Invalid task name 'a*'."),
        "{error}"
    );
}

// A file inside a Git include is named in a load error by its bundle — the
// path within the repository, plus the remote and ref — never by the
// `~/.ratect/incl` clone-cache path Ratect actually read (#419). A test
// mirroring a Batect spec carries that rule's ID from #419's rule list —
// `CL…` for `ConfigurationLoaderSpec`, `IRS…` for `IncludeResolverSpec`.

const BUNDLE_REMOTE: &str = "https://example.com/bundle.git";
const BUNDLE_REF: &str = "v1.0.0";

/// `rel` as a load error names a file inside the test bundle.
fn in_bundle(rel: &str) -> String {
    format!("'{rel}' from the bundle '{BUNDLE_REMOTE}' at '{BUNDLE_REF}'")
}

/// A root `batect.yml` whose only include is the test bundle's `path`.
fn root_including_bundle_path(path: &str, rest: &str) -> String {
    format!(
        "project_name: demo\ninclude:\n  - type: git\n    repo: {BUNDLE_REMOTE}\n    \
         ref: {BUNDLE_REF}\n    path: {path}\n{rest}"
    )
}

/// Loads `root` over a fake bundle holding `bundle`, and returns the whole
/// error chain plus the project directory — after asserting the chain
/// names nothing under the clone-cache root.
async fn bundle_load_error(root: &str, bundle: &[(&str, &str)]) -> (String, PathBuf) {
    let dir = unique_temp_dir();
    std::fs::write(dir.join("batect.yml"), root).unwrap();
    let files = bundle
        .iter()
        .map(|(path, body)| (path.to_string(), body.to_string()))
        .collect();
    let git = FakeGitClient::new().with_files(BUNDLE_REMOTE, BUNDLE_REF, files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);
    let error = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
        .await
        .expect_err("the project should fail to load");
    std::fs::remove_dir_all(&dir).ok();
    std::fs::remove_dir_all(&cache_root).ok();
    let error = format!("{error:#}");
    assert!(
        !error.contains(&cache_root.display().to_string()),
        "a load error must not name the clone cache: {error}"
    );
    (error, dir)
}

// CL5-1
#[tokio::test]
async fn a_git_include_path_missing_from_the_bundle_is_named_as_written() {
    let (error, _) = bundle_load_error(
        &root_including_bundle_path("something.yml", ""),
        &[("other.yml", "{}\n")],
    )
    .await;
    assert_eq!(
        error,
        format!(
            "Included file 'something.yml' ({}) does not exist.",
            in_bundle("something.yml")
        )
    );
}

// CL5-2
#[tokio::test]
async fn a_missing_file_included_by_a_bundle_file_is_named_within_the_bundle() {
    let (error, _) = bundle_load_error(
        &root_including_bundle_path("1.yml", ""),
        &[("1.yml", "include:\n  - 2.yml\n")],
    )
    .await;
    assert_eq!(
        error,
        format!(
            "Included file '2.yml' ({}) does not exist.",
            in_bundle("2.yml")
        )
    );
}

// CL5-3
#[tokio::test]
async fn a_missing_include_reached_through_dot_dot_keeps_the_path_as_written() {
    let (error, _) = bundle_load_error(
        &root_including_bundle_path("things/1.yml", ""),
        &[("things/1.yml", "include:\n  - ../2.yml\n")],
    )
    .await;
    assert_eq!(
        error,
        format!(
            "Included file '../2.yml' ({}) does not exist.",
            in_bundle("2.yml")
        )
    );
}

#[tokio::test]
async fn an_include_of_a_directory_inside_a_bundle_is_named_within_the_bundle() {
    let (error, _) = bundle_load_error(
        &root_including_bundle_path("1.yml", ""),
        &[
            ("1.yml", "include:\n  - things\n"),
            ("things/2.yml", "{}\n"),
        ],
    )
    .await;
    assert_eq!(
        error,
        format!(
            "Included file 'things' ({}) is not a file.",
            in_bundle("things")
        )
    );
}

// CL4-14, CL4-15, CL4-16 and CL4-17
#[tokio::test]
async fn a_bundle_file_that_fails_to_parse_is_named_within_the_bundle() {
    for (path, bundle, named) in [
        ("1.yml", vec![("1.yml", "blah: 1\n")], "1.yml"),
        (
            "1.yml",
            vec![("1.yml", "include:\n  - 2.yml\n"), ("2.yml", "blah: 1\n")],
            "2.yml",
        ),
        (
            "1.yml",
            vec![
                ("1.yml", "include:\n  - thing/2.yml\n"),
                ("thing/2.yml", "blah: 1\n"),
            ],
            "thing/2.yml",
        ),
        (
            "things/1.yml",
            vec![
                ("things/1.yml", "include:\n  - ../otherthings/2.yml\n"),
                ("otherthings/2.yml", "blah: 1\n"),
            ],
            "otherthings/2.yml",
        ),
    ] {
        let (error, _) = bundle_load_error(&root_including_bundle_path(path, ""), &bundle).await;
        assert!(
            error.starts_with(&format!(
                "Failed to parse config file {}: ",
                in_bundle(named)
            )),
            "{error}"
        );
    }
}

// CL4-18 and CL4-19
#[tokio::test]
async fn a_bundle_file_declaring_project_name_is_named_within_the_bundle() {
    for (bundle, named) in [
        (vec![("1.yml", "project_name: other\n")], "1.yml"),
        (
            vec![
                ("1.yml", "include:\n  - 2.yml\n"),
                ("2.yml", "project_name: other\n"),
            ],
            "2.yml",
        ),
    ] {
        let (error, _) = bundle_load_error(&root_including_bundle_path("1.yml", ""), &bundle).await;
        assert_eq!(
            error,
            format!(
                "Included file {} declares 'project_name', but only the root configuration file \
                 can do so.",
                in_bundle(named)
            )
        );
    }
}

#[tokio::test]
async fn a_bundle_file_forbidding_telemetry_is_named_within_the_bundle() {
    for (bundle, named) in [
        (vec![("1.yml", "forbid_telemetry: true\n")], "1.yml"),
        (
            vec![
                ("1.yml", "include:\n  - 2.yml\n"),
                ("2.yml", "forbid_telemetry: true\n"),
            ],
            "2.yml",
        ),
    ] {
        let (error, _) = bundle_load_error(&root_including_bundle_path("1.yml", ""), &bundle).await;
        assert_eq!(
            error,
            format!(
                "Included file {} sets 'forbid_telemetry' to true, but only the root \
                 configuration file can forbid telemetry.",
                in_bundle(named)
            )
        );
    }
}

#[tokio::test]
async fn an_empty_bundle_file_is_named_within_the_bundle() {
    let (error, _) =
        bundle_load_error(&root_including_bundle_path("1.yml", ""), &[("1.yml", "")]).await;
    assert_eq!(
        error,
        format!(
            "Configuration file {} contains no configuration.",
            in_bundle("1.yml")
        )
    );
}

// CL5-4, CL5-5 and CL5-6
#[tokio::test]
async fn a_name_defined_in_the_root_and_a_bundle_file_names_the_bundle_file_within_it() {
    for (kind, root, bundle_file) in [
        (
            "container 'c1'",
            "containers:\n  c1: {image: alpine}\n",
            "containers:\n  c1: {image: alpine}\n",
        ),
        (
            "task 't1'",
            "containers:\n  c: {image: alpine}\ntasks:\n  t1: {run: {container: c}}\n",
            "tasks:\n  t1: {run: {container: c}}\n",
        ),
        (
            "config variable 'v'",
            "config_variables:\n  v: {}\n",
            "config_variables:\n  v: {}\n",
        ),
    ] {
        let (error, dir) = bundle_load_error(
            &root_including_bundle_path("1.yml", root),
            &[("1.yml", bundle_file)],
        )
        .await;
        assert_eq!(
            error,
            format!(
                "The {kind} is defined in multiple files: '{}/batect.yml' and {}",
                dir.display(),
                in_bundle("1.yml")
            )
        );
    }
}

// CL4-3
#[tokio::test]
async fn a_container_defined_in_two_local_files_names_both() {
    let (error, dir) = duplicate_definition_error(&[
        (
            "batect.yml",
            "project_name: demo\ninclude: [1.yml]\ncontainers:\n  c1: {image: alpine}\n",
        ),
        ("1.yml", "containers:\n  c1: {image: alpine}\n"),
    ])
    .await;
    let d = dir.display();
    assert_eq!(
        error,
        format!(
            "The container 'c1' is defined in multiple files: '{d}/batect.yml' and '{d}/1.yml'"
        )
    );
}

// CL4-5
#[tokio::test]
async fn a_config_variable_defined_in_two_local_files_names_both() {
    let (error, dir) = duplicate_definition_error(&[
        (
            "batect.yml",
            "project_name: demo\ninclude: [1.yml]\nconfig_variables:\n  v: {}\n",
        ),
        ("1.yml", "config_variables:\n  v: {}\n"),
    ])
    .await;
    let d = dir.display();
    assert_eq!(
        error,
        format!(
            "The config variable 'v' is defined in multiple files: '{d}/batect.yml' and \
             '{d}/1.yml'"
        )
    );
}

#[tokio::test]
async fn an_include_escaping_the_bundle_is_named_relative_to_it() {
    let (error, _) = bundle_load_error(
        &root_including_bundle_path("1.yml", ""),
        &[("1.yml", "include:\n  - ../../x.yml\n")],
    )
    .await;
    assert_eq!(
        error,
        format!(
            "Included file {} escapes the Git repository it was included from — includes \
             reached through a Git include must resolve within that repository.",
            in_bundle("../../x.yml")
        )
    );
}

// IRS-5
#[tokio::test]
async fn a_git_include_path_in_a_subdirectory_loads() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        root_including_bundle_path(
            "sub/inner.yml",
            "containers:\n  build-env: {image: alpine}\n",
        ),
    )
    .unwrap();
    let files = HashMap::from([(
        "sub/inner.yml".to_string(),
        "tasks:\n  inner-task: {run: {container: build-env}}\n".to_string(),
    )]);
    let git = FakeGitClient::new().with_files(BUNDLE_REMOTE, BUNDLE_REF, files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).ok();
    assert!(loaded.unwrap().config.tasks.contains_key("inner-task"));
}

// IRS-1
#[tokio::test]
async fn a_project_using_only_file_includes_never_consults_git() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ninclude: [1.yml]\ncontainers:\n  c: {image: alpine}\n",
    )
    .unwrap();
    std::fs::write(dir.join("1.yml"), "tasks:\n  t: {run: {container: c}}\n").unwrap();
    let git = FakeGitClient::new();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git.clone(), 1000);

    let loaded = Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache).await;
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).ok();
    assert!(loaded.unwrap().config.tasks.contains_key("t"));
    assert_eq!(git.clone_count(), 0);
}

/// The native-field rejection already named a Git-included container's
/// file by its bundle; it shares the load errors' describer now, so the two
/// cannot drift apart. Refused while the bundle file is parsed (ratect#216),
/// so a malformed value is refused as the field too, and still named within
/// its bundle (ratect#215).
#[tokio::test]
async fn a_native_only_field_in_a_bundle_file_names_it_within_the_bundle() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        root_including_bundle_path("sig.yml", ""),
    )
    .unwrap();
    let files = HashMap::from([(
        "sig.yml".to_string(),
        "containers:\n  app:\n    image: alpine\n    stop_grace_period: bogus\n".to_string(),
    )]);
    let git = FakeGitClient::new().with_files(BUNDLE_REMOTE, BUNDLE_REF, files);
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let error = format!(
        "{:#}",
        Config::load_from_file_with_git_cache(&dir.join("batect.yml"), &git_cache)
            .await
            .expect_err("refused")
    );
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&cache_root).ok();
    assert!(
        error.contains("The container 'app' uses 'stop_grace_period'"),
        "{error}"
    );
    assert!(
        error.contains(&format!(
            "It is declared in {}, and a container declared in a Batect-format (YAML) file \
             follows Batect's rules wherever it is included.",
            in_bundle("sig.yml")
        )),
        "{error}"
    );
    assert!(!error.contains("To use it"), "{error}");
    assert!(
        !error.contains(&cache_root.display().to_string()),
        "{error}"
    );
}

/// The same describer reaches `ratect_version`'s refusal, a sibling of the
/// `project_name` check the issue names.
#[tokio::test]
async fn a_bundle_file_declaring_ratect_version_is_named_within_the_bundle() {
    let (error, _) = bundle_load_error(
        &root_including_bundle_path("1.yml", ""),
        &[("1.yml", "ratect_version: 0.12.0\n")],
    )
    .await;
    assert_eq!(
        error,
        format!(
            "{} declares 'ratect_version', which only a native ratect.toml can do: a \
             Batect-format (YAML) file keeps Batect's own fields.",
            in_bundle("1.yml")
        )
    );
}

/// Batect's own `ImageNameValidatorSpec` invalid names, plus the two that
/// would silently change what a `<project>-<container>` tag means (#290).
const INVALID_IMAGE_NAME_COMPONENTS: &[&str] = &[
    "", "A", ".a", "a.", "a..a", "_a", "a_", "a___a", "-a", "a-", "a#b", "a!b", "a:b", "org/app",
];

/// The rule both of Batect's image-name messages end with.
const IMAGE_NAME_RULE: &str = "must contain only lowercase letters, digits, dashes (-), single \
     consecutive periods (.) or one or two consecutive underscores (_), and must not start or \
     end with dashes, periods or underscores.";

/// A project whose one container, `name`, is pull-only, as a `batect.yml`
/// and a `ratect.toml`.
fn container_named(name: &str) -> (String, String) {
    (
        format!("project_name: demo\ncontainers:\n  '{name}':\n    image: alpine\n"),
        format!("project_name = \"demo\"\n\n[containers.'{name}']\nimage = \"alpine\"\n"),
    )
}

/// #290: a container name that isn't an image-name component is refused in
/// either format, with Batect's message — a pull-only container's too.
#[tokio::test]
async fn a_container_name_that_isnt_an_image_name_component_fails_the_load_in_either_format() {
    for name in INVALID_IMAGE_NAME_COMPONENTS {
        let (yaml, toml) = container_named(name);
        let expected = format!(
            "Invalid container name '{name}'. Container names must be valid Docker \
             references: they {IMAGE_NAME_RULE}"
        );
        for (format, loaded) in [
            ("batect.yml", load_compat_yaml(&yaml).await),
            ("ratect.toml", load_native_toml(&toml).await),
        ] {
            let error = format!(
                "{:#}",
                loaded
                    .err()
                    .unwrap_or_else(|| panic!("{format}: '{name}' loaded"))
            );
            assert!(error.contains(&expected), "{format}: {error}");
        }
    }
}

/// #290: a `project_name` that isn't an image-name component is refused in
/// either format, with Batect's message.
#[tokio::test]
async fn a_project_name_that_isnt_an_image_name_component_fails_the_load_in_either_format() {
    for name in INVALID_IMAGE_NAME_COMPONENTS {
        let expected = format!(
            "Invalid project name '{name}'. The project name must be a valid Docker \
             reference: it {IMAGE_NAME_RULE}"
        );
        for (format, loaded) in [
            (
                "batect.yml",
                load_compat_yaml(&format!("project_name: '{name}'\n")).await,
            ),
            (
                "ratect.toml",
                load_native_toml(&format!("project_name = '{name}'\n")).await,
            ),
        ] {
            let error = format!(
                "{:#}",
                loaded
                    .err()
                    .unwrap_or_else(|| panic!("{format}: '{name}' loaded"))
            );
            assert!(error.contains(&expected), "{format}: {error}");
        }
    }
}

/// #290: the names Batect's `ImageNameValidatorSpec` accepts load as a
/// `project_name` and as a container name, in either format.
#[tokio::test]
async fn project_and_container_names_that_are_image_name_components_load() {
    for name in [
        "a", "aa", "1", "a1", "a.b", "a_b", "a__b", "a-b", "a--b", "a---b",
    ] {
        let (yaml, toml) = container_named(name);
        load_compat_yaml(&yaml.replacen("demo", name, 1))
            .await
            .unwrap_or_else(|e| panic!("batect.yml: '{name}': {e:#}"));
        load_native_toml(&toml.replacen("demo", name, 1))
            .await
            .unwrap_or_else(|e| panic!("ratect.toml: '{name}': {e:#}"));
    }
}

/// #290: a container name is checked in an included file too, in either
/// format.
#[tokio::test]
async fn a_container_name_that_isnt_an_image_name_component_in_an_included_file_fails_the_load() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ninclude: [1.yml]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("1.yml"),
        "containers:\n  Bad_Name:\n    image: alpine\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [\"1.toml\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("1.toml"),
        "[containers.'a:b']\nimage = \"alpine\"\n",
    )
    .unwrap();
    let yaml = load_project(&dir.join("batect.yml"), &LoadOutput::default()).await;
    let toml = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await;
    std::fs::remove_dir_all(&dir).ok();

    let yaml = format!("{:#}", yaml.expect_err("batect.yml loaded"));
    assert!(
        yaml.contains("1.yml") && yaml.contains("Invalid container name 'Bad_Name'."),
        "{yaml}"
    );
    let toml = format!("{:#}", toml.expect_err("ratect.toml loaded"));
    assert!(
        toml.contains("1.toml") && toml.contains("Invalid container name 'a:b'."),
        "{toml}"
    );
}

/// #290: a refused name in a `batect.yml` is located like any other parse
/// error. A container name, like a task name (#392), is located at its
/// entry's value — line 5, column 5 here, where Batect gives the key's,
/// line 4, column 3 — and a `project_name` at its value, as in Batect.
#[test]
fn a_refused_project_or_container_name_in_a_batect_yml_is_located_at_its_value() {
    let container = yaml_config_file_error(
        "project_name: demo\n\
         containers:\n\
         \x20 ok: {}\n\
         \x20 Bad:\n\
         \x20   image: alpine\n",
    );
    assert!(
        container.contains("line 5, column 5")
            && container.contains("containers.Bad: Invalid container name 'Bad'."),
        "{container}"
    );
    let project = yaml_config_file_error("containers: {}\nproject_name: My_Proj!\n");
    assert!(
        project.contains("line 2, column 15")
            && project.contains("project_name: Invalid project name 'My_Proj!'."),
        "{project}"
    );
}

/// #290: in a `ratect.toml`, `toml` locates a refused container name at its
/// key, and a refused `project_name` at its value.
#[test]
fn a_refused_project_or_container_name_in_a_ratect_toml_is_located() {
    let container = toml::from_str::<ConfigFile>(
        "project_name = \"demo\"\n\n[containers.ok]\n\n[containers.Bad]\n",
    )
    .unwrap_err()
    .to_string();
    assert!(
        container.contains("line 5, column 13")
            && container.contains("Invalid container name 'Bad'."),
        "{container}"
    );
    let project = toml::from_str::<ConfigFile>("\nproject_name = \"Demo\"\n")
        .unwrap_err()
        .to_string();
    assert!(
        project.contains("line 2, column 16") && project.contains("Invalid project name 'Demo'."),
        "{project}"
    );
}

/// #290: a null `project_name` is still left out, not refused as a name —
/// an included file's loads, as in Batect, and a root file's is inferred
/// (#395).
#[tokio::test]
async fn a_null_project_name_is_left_out_rather_than_checked() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ninclude: [1.yml]\n",
    )
    .unwrap();
    std::fs::write(dir.join("1.yml"), "project_name:\n").unwrap();
    let included = load_project(&dir.join("batect.yml"), &LoadOutput::default()).await;
    std::fs::remove_dir_all(&dir).ok();
    included.unwrap_or_else(|e| panic!("a null project_name in an include: {e:#}"));

    let root = load_project_in("myproj", "project_name: ~\n")
        .await
        .unwrap_or_else(|e| panic!("a null root project_name: {e:#}"));
    assert_eq!(root.config.project_name, "myproj");
}

/// Loads `yaml` as the `batect.yml` of a fresh directory named `dir_name`,
/// through [`load_project`].
async fn load_project_in(dir_name: &str, yaml: &str) -> Result<LoadedProject> {
    let scratch = unique_temp_dir();
    let dir = scratch.join(dir_name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("batect.yml"), yaml).unwrap();
    let result = load_project(&dir.join("batect.yml"), &LoadOutput::default()).await;
    std::fs::remove_dir_all(&scratch).ok();
    result
}

const NAMELESS_PROJECT: &str = "\
containers:
  app:
    image: alpine:3.18
tasks:
  t:
    run:
      container: app
";

/// #395: a `batect.yml` with no `project_name` is named after the directory
/// holding it, as Batect names it.
#[tokio::test]
async fn a_nameless_batect_yml_is_named_after_its_directory() {
    let project = load_project_in("myproj", NAMELESS_PROJECT)
        .await
        .unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(project.config.project_name, "myproj");
    assert!(project.config.tasks.contains_key("t"));
    assert!(project.config.containers.contains_key("app"));
}

/// #395: lowercased, as Batect lowercases it.
#[tokio::test]
async fn an_inferred_project_name_is_lowercased() {
    let project = load_project_in("PROject", NAMELESS_PROJECT)
        .await
        .unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(project.config.project_name, "project");
}

/// #395: the immediate parent names it, not an ancestor.
#[tokio::test]
async fn an_inferred_project_name_is_the_immediate_parents() {
    let project = load_project_in("code/project", NAMELESS_PROJECT)
        .await
        .unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(project.config.project_name, "project");
}

/// #395: inferred from the cleaned path, so a `.` or `..` in the path given
/// names the real directory rather than itself.
#[tokio::test]
async fn an_inferred_project_name_comes_from_the_cleaned_path() {
    let scratch = unique_temp_dir();
    let dir = scratch.join("myproj");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("batect.yml"), NAMELESS_PROJECT).unwrap();
    let dotted = load_project(
        &dir.join("sub").join("..").join(".").join("batect.yml"),
        &LoadOutput::default(),
    )
    .await;
    std::fs::remove_dir_all(&scratch).ok();
    let project = dotted.unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(project.config.project_name, "myproj");
}

/// #395: an inferred name that isn't an image-name component fails the
/// load, naming the name and the file and saying to set `project_name`.
#[tokio::test]
async fn an_invalid_inferred_project_name_fails_the_load() {
    let error = format!(
        "{:#}",
        load_project_in("-project", NAMELESS_PROJECT)
            .await
            .expect_err("an invalid inferred name loaded")
    );
    assert!(
        error.contains("The inferred project name '-project'")
            && error.contains("-project/batect.yml\"")
            && error.contains(IMAGE_NAME_RULE)
            && error.contains("Set 'project_name'"),
        "{error}"
    );
}

/// #395: a root file directly in the filesystem root has no directory name
/// to infer one from.
#[test]
fn no_project_name_is_inferred_for_a_file_in_the_filesystem_root() {
    let error = format!(
        "{:#}",
        infer_project_name(Path::new("/batect.yml"))
            .expect_err("a name was inferred in the filesystem root")
    );
    assert!(
        error.contains("\"/batect.yml\"")
            && error.contains("in the root directory")
            && error.contains("cannot be inferred"),
        "{error}"
    );
}

/// #395: an explicit `project_name` wins over the directory's name, including
/// when the root includes another file.
#[tokio::test]
async fn an_explicit_project_name_wins_over_the_directory_name() {
    let scratch = unique_temp_dir();
    let dir = scratch.join("myproj");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: declared\ninclude: [extra.yml]\n",
    )
    .unwrap();
    std::fs::write(dir.join("extra.yml"), NAMELESS_PROJECT).unwrap();
    let loaded = load_project(&dir.join("batect.yml"), &LoadOutput::default()).await;
    std::fs::remove_dir_all(&scratch).ok();
    assert_eq!(
        loaded
            .unwrap_or_else(|e| panic!("{e:#}"))
            .config
            .project_name,
        "declared"
    );
}

/// #395: `ratect.toml` still requires `project_name`; nothing is inferred.
#[tokio::test]
async fn a_nameless_ratect_toml_is_still_an_error() {
    let error = format!(
        "{:#}",
        load_native_toml("[containers.app]\nimage = \"alpine:3.18\"\n")
            .await
            .expect_err("a nameless ratect.toml loaded")
    );
    assert!(
        error.contains("missing the required 'project_name' field"),
        "{error}"
    );
}

/// #395: an empty or comment-only root `batect.yml` is still refused, as
/// Batect refuses it, rather than loading as an empty project named after
/// its directory. A document that sets nothing still loads.
#[tokio::test]
async fn a_root_batect_yml_with_no_document_is_refused() {
    for text in ["", "\n  \n", "# nothing here\n", "---\n", "~\n"] {
        let error = format!(
            "{:#}",
            load_project_in("myproj", text)
                .await
                .expect_err(&format!("{text:?} loaded"))
        );
        assert!(
            error.contains("batect.yml") && error.contains("contains no configuration"),
            "{text:?}: {error}"
        );
    }
    let project = load_project_in("myproj", "{}\n")
        .await
        .unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(project.config.project_name, "myproj");
}

/// Batect's CL1-9: a root file holding only a `project_name` loads, with no
/// containers and no tasks.
#[tokio::test]
async fn a_root_with_only_a_project_name_loads_empty() {
    let project = load_compat_yaml("project_name: p\n")
        .await
        .unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(project.config.project_name, "p");
    assert!(project.config.containers.is_empty());
    assert!(project.config.tasks.is_empty());
}

/// #290: a `Config` that never went through `ConfigFile` — built in code,
/// or deserialized directly — still can't put a shell-unsafe name into an
/// external check's `sh -c` script: the check refuses it where the name is
/// used, as its companion is generated.
#[test]
fn an_externally_checked_container_name_is_checked_without_the_parser() {
    let mut config = parse(
        r#"
project_name: demo
containers:
  api$(id):
    image: my-org/api:1.0.0
    external_health_check:
      type: tcp
      port: 8080
tasks: {}
"#,
    );

    let message = format!(
        "{:#}",
        expand_external_health_checks(&mut config).unwrap_err()
    );

    assert!(
        message.contains("Invalid container name 'api$(id)'."),
        "{message}"
    );
}

/// #377: a container's `command` that cannot be split into argv fails the
/// load, as Batect's does, rather than the run that reaches it — even on a
/// container no task uses.
#[tokio::test]
async fn an_unparseable_container_command_fails_the_load() {
    let message = format!(
        "{:#}",
        load_project_in(
            "p",
            r#"
containers:
  unused:
    image: alpine:3.18
    command: "'"
  app:
    image: alpine:3.18
tasks:
  t:
    run:
      container: app
"#,
        )
        .await
        .unwrap_err()
    );

    assert!(
        message.contains("Container 'unused'")
            && message.contains("has an invalid 'command'")
            && message.contains("Command `'` is invalid: it contains an unbalanced single quote"),
        "{message}"
    );
}

/// #377: likewise a container's `entrypoint`.
#[tokio::test]
async fn an_unparseable_container_entrypoint_fails_the_load() {
    let message = format!(
        "{:#}",
        load_project_in(
            "p",
            r#"
containers:
  app:
    image: alpine:3.18
    entrypoint: 'echo "x'
tasks:
  t:
    run:
      container: app
"#,
        )
        .await
        .unwrap_err()
    );

    assert!(
        message.contains("Container 'app'")
            && message.contains("has an invalid 'entrypoint'")
            && message
                .contains("Command `echo \"x` is invalid: it contains an unbalanced double quote"),
        "{message}"
    );
}

/// #377: likewise a setup command, which used to fail only once its
/// container had started and become healthy.
#[tokio::test]
async fn an_unparseable_setup_command_fails_the_load() {
    let message = format!(
        "{:#}",
        load_project_in(
            "p",
            r#"
containers:
  app:
    image: alpine:3.18
    setup_commands:
      - command: echo hi
      - command: 'a\'
tasks:
  t:
    run:
      container: app
"#,
        )
        .await
        .unwrap_err()
    );

    assert!(
        message.contains("Container 'app'")
            && message.contains("has an invalid setup command")
            && message.contains("Command `a\\` is invalid: it ends with a backslash"),
        "{message}"
    );
}

/// #377: likewise a task's `run.command` and `run.entrypoint`, which used to
/// fail only after the task's dependencies had started.
#[tokio::test]
async fn an_unparseable_task_command_or_entrypoint_fails_the_load() {
    for (field, value, cause) in [
        (
            "command",
            r#""'""#,
            "Command `'` is invalid: it contains an unbalanced single quote",
        ),
        (
            "entrypoint",
            r#""echo 'x""#,
            "Command `echo 'x` is invalid: it contains an unbalanced single quote",
        ),
    ] {
        let message = format!(
            "{:#}",
            load_project_in(
                "p",
                &format!(
                    "
containers:
  app:
    image: alpine:3.18
tasks:
  the-task:
    run:
      container: app
      {field}: {value}
"
                ),
            )
            .await
            .unwrap_err()
        );

        assert!(
            message.contains(&format!("Task 'the-task' has an invalid 'run.{field}'"))
                && message.contains(cause),
            "{message}"
        );
    }
}

/// #377: an included file's commands are checked too, as Batect decodes
/// every file it loads.
#[tokio::test]
async fn an_unparseable_command_in_an_included_file_fails_the_load() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: p\ninclude: [more.yml]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("more.yml"),
        "containers:\n  extra:\n    image: alpine:3.18\n    command: \"'\"\n",
    )
    .unwrap();
    let result = load_project(&dir.join("batect.yml"), &LoadOutput::default()).await;
    std::fs::remove_dir_all(&dir).ok();

    let message = format!("{:#}", result.unwrap_err());
    assert!(
        message.contains("Container 'extra'") && message.contains("has an invalid 'command'"),
        "{message}"
    );
}

/// #377: the native loader shares the check.
#[tokio::test]
async fn an_unparseable_command_fails_a_native_load() {
    let message = format!(
        "{:#}",
        load_native_toml(
            r#"
project_name = "p"

[containers.app]
image = "alpine:3.18"

[tasks.t]
run = { container = "app", command = "echo 'x" }
"#,
        )
        .await
        .unwrap_err()
    );

    assert!(
        message.contains("Task 't' has an invalid 'run.command'")
            && message.contains("Command `echo 'x` is invalid"),
        "{message}"
    );
}

/// #377: the command a native `external_health_check` generates for its
/// companion is one the tokenizer accepts, so a project using either kind
/// still loads and its companion can still be created.
#[tokio::test]
async fn a_generated_external_health_check_command_tokenizes() {
    let project = load_native_toml(
        r#"
project_name = "p"

[containers.api]
image = "my-org/api:1.0.0"
[containers.api.external_health_check]
type = "http"
port = 8080
path = "/healthz"

[containers.db]
image = "postgres:16"
[containers.db.external_health_check]
type = "tcp"
port = 5432

[containers.app]
image = "alpine:3.18"
dependencies = ["api", "db"]

[tasks.t]
run = { container = "app" }
"#,
    )
    .await
    .unwrap_or_else(|e| panic!("{e:#}"));

    for checked in ["api", "db"] {
        let command = project.config.containers[&external_health_check_container_name(checked)]
            .command
            .clone()
            .unwrap();
        let argv =
            crate::docker::tokenize_command_line(&command).unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(argv[0], "-c", "{argv:?}");
        assert_eq!(argv.len(), 2, "{argv:?}");
    }
}

/// #417 (Batect's TSF-15): a `customise` entry with nothing in it loads, as
/// a customisation that overrides nothing.
#[tokio::test]
async fn an_empty_customise_entry_loads_as_a_customisation_of_nothing() {
    let project = load_project_in(
        "p",
        "
containers:
  app:
    image: alpine:3.18
  db:
    image: postgres:16
tasks:
  t:
    run:
      container: app
    dependencies: [db]
    customise:
      db: {}
",
    )
    .await
    .unwrap_or_else(|e| panic!("{e:#}"));

    let customisation = &project.config.tasks["t"].customise.as_ref().unwrap()["db"];
    assert!(customisation.environment.is_none());
    assert!(customisation.ports.is_none());
    assert!(customisation.working_directory.is_none());
}

// --- A bundle's written-for version (decisions/0020) ---

/// The version these tests run as: the release the first rows landed in.
fn running_0_12() -> crate::written_for::Version {
    "0.12.0".parse().unwrap()
}

/// The version the bundle tests run as, and the one a file they mean to be
/// current declares: the newest row's in the real table, so every row applies
/// to an unmarked bundle, and a bundle written for this version is covered by
/// all of them. Derived from the table, so a new row changes only the tests
/// about that row (ratect#837).
fn latest() -> crate::written_for::Version {
    crate::written_for::BREAKING_CHANGES
        .iter()
        .map(|row| row.version.parse::<crate::written_for::Version>().unwrap())
        .max_by_key(|version| (version.major, version.minor, version.patch))
        .expect("the table has rows")
}

/// The release line after [`latest`]'s: what a file written for a newer
/// Ratect than this one declares.
fn future() -> crate::written_for::Version {
    let latest = latest();
    crate::written_for::Version {
        minor: latest.minor + 1,
        patch: 0,
        ..latest
    }
}

/// A native project whose root includes one bundle, `files` committed at
/// `v1`. `entry` is written verbatim onto the root's include entry, after its
/// `repo` and `ref` — a `path`, a `reviewed_ratect_version`, or nothing.
fn native_project_including_a_bundle(files: &[(&str, &str)], entry: &str) -> (PathBuf, PathBuf) {
    let bundle = git_bundle_repo(files);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\nratect_version = \"{}\"\n\n[[include]]\ntype = \"git\"\n\
             repo = \"{}\"\nref = \"v1\"\n{entry}",
            latest(),
            bundle.display()
        ),
    )
    .unwrap();
    (bundle, project)
}

/// Loads `project` as `ratect` does, with the bundle check, as `running`.
async fn load_bundled(
    project: &Path,
    running: crate::written_for::Version,
) -> Result<LoadedConfig> {
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let result = Config::load_from_file_native_written_for(
        &project.join("ratect.toml"),
        &git_cache,
        running,
    )
    .await;
    std::fs::remove_dir_all(&cache_root).ok();
    result
}

const BUNDLE_TASK: &str = "[tasks.bundled.run]\ncontainer = \"c\"\n";

/// An unmarked bundle with no acknowledgement is refused once any row
/// applies, and the refusal says which bundle, from where, and both ways out.
/// The root's own `ratect_version` being current doesn't cover it.
#[tokio::test]
async fn an_unmarked_bundle_is_refused_whatever_the_root_declares() {
    let (bundle, project) =
        native_project_including_a_bundle(&[("ratect-bundle.toml", BUNDLE_TASK)], "");

    let error = load_bundled(&project, latest())
        .await
        .expect_err("an unmarked bundle predates every row");
    let error = format!("{error:#}");
    for expected in [
        &format!("'{}'", bundle.display()),
        "'v1'",
        "'ratect-bundle.toml'",
        &format!("{:?}", project.join("ratect.toml")),
        "doesn't set 'ratect_version'",
        "ratect 0.12.0: ",
        "raise its 'ratect_version'",
        &format!("set 'reviewed_ratect_version' to {}", latest()),
    ] {
        assert!(error.contains(expected), "missing {expected:?} in: {error}");
    }
    assert!(
        !error.contains("ratect_version ="),
        "names fields, never syntax: {error}"
    );

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// decisions/0022: a bundle's refusal is assessed against the bundle's own
/// files, and a project's against the files it owns. The root declares a Git
/// include and the bundle doesn't, so the bundle row is found for one and not
/// the other — and the trial load, with the written-for checks set aside,
/// loads both.
#[tokio::test]
async fn a_refusals_detectors_read_only_the_files_its_version_covers() {
    let (bundle, project) = native_project_including_a_bundle(
        &[(
            "ratect-bundle.toml",
            &format!("[containers.c]\nimage = \"alpine:3.18\"\n\n{BUNDLE_TASK}"),
        )],
        "",
    );
    let refusal = load_bundled(&project, latest())
        .await
        .expect_err("an unmarked bundle predates every row")
        .downcast::<crate::written_for::Refusal>()
        .expect("a bundle's refusal is a `Refusal`");

    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let root = project.join("ratect.toml");
    let trial = load_project_impl(
        &root,
        ConfigFormat::Native,
        Config::load_from_file_native_with_git_cache(&root, &git_cache)
            .await
            .unwrap(),
    )
    .unwrap();

    let bundle_row = |refusal: &crate::written_for::Refusal| {
        refusal
            .assess(Ok(&trial))
            .rows()
            .into_iter()
            .find(|(line, _)| line.contains("a Git bundle is refused"))
            .map(|(_, outcome)| outcome.cloned())
            .expect("the bundle row applies")
    };
    assert_eq!(
        bundle_row(&refusal),
        Some(crate::written_for::Outcome::NoneFound)
    );
    // The same root, unmarked: refused itself, before the load.
    let unmarked = std::fs::read_to_string(&root)
        .unwrap()
        .replace(&format!("ratect_version = \"{}\"\n", latest()), "");
    std::fs::write(&root, unmarked).unwrap();
    let project_refusal = crate::written_for::check(&root, latest())
        .expect_err("an unmarked root predates every row")
        .downcast::<crate::written_for::Refusal>()
        .unwrap();
    assert_eq!(
        bundle_row(&project_refusal),
        Some(crate::written_for::Outcome::Found(vec![
            crate::written_for::Hit {
                field: "include".to_string(),
                file: format!("{:?}", absolute_path(&root).unwrap()),
            }
        ]))
    );

    std::fs::remove_dir_all(&cache_root).ok();
    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// The trial load of `root`, as `ratect` runs it for a refusal, with Git
/// includes cloned under `cache_root`.
async fn trial_load(root: &Path, cache_root: &Path) -> LoadedProject {
    let git_cache = GitIncludeCache::for_test(cache_root.to_path_buf(), SystemGitClient, 1000);
    load_project_impl(
        root,
        ConfigFormat::Native,
        Config::load_from_file_native_with_git_cache(root, &git_cache)
            .await
            .unwrap(),
    )
    .unwrap()
}

/// The bundle row's outcome in `refusal`, assessed against `trial`.
fn bundle_row_outcome(
    refusal: &crate::written_for::Refusal,
    trial: &LoadedProject,
) -> crate::written_for::Outcome {
    refusal
        .assess(Ok(trial))
        .rows()
        .into_iter()
        .find(|(line, _)| line.contains("a Git bundle is refused"))
        .and_then(|(_, outcome)| outcome.cloned())
        .expect("the bundle row applies")
}

/// A detector reads only TOML, so a YAML file in a refusal's scope — here
/// an owned include declaring the Git include — leaves finding nothing "not
/// known", never "none found".
#[tokio::test]
async fn a_yaml_file_in_scope_leaves_a_detected_row_unknown() {
    let bundle = git_bundle_repo(&[(
        "ratect-bundle.toml",
        &format!(
            "ratect_version = \"{}\"\n\n[containers.c]\nimage = \"alpine:3.18\"\n",
            latest()
        ),
    )]);
    let project = unique_temp_dir();
    let root = project.join("ratect.toml");
    std::fs::write(
        &root,
        "project_name = \"demo\"\ninclude = [\"other.yml\"]\n",
    )
    .unwrap();
    std::fs::write(
        project.join("other.yml"),
        format!(
            "include:\n  - type: git\n    repo: {}\n    ref: v1\n",
            bundle.display()
        ),
    )
    .unwrap();
    let refusal = crate::written_for::check(&root, latest())
        .expect_err("an unmarked root predates every row")
        .downcast::<crate::written_for::Refusal>()
        .unwrap();
    let cache_root = unique_temp_dir();
    let trial = trial_load(&root, &cache_root).await;

    assert_eq!(
        bundle_row_outcome(&refusal, &trial),
        crate::written_for::Outcome::Unknown
    );

    std::fs::remove_dir_all(&cache_root).ok();
    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// The detectors reading expressions see what the trial load read: a use in
/// a local include is found, naming the include and the field.
#[tokio::test]
async fn a_detector_finds_a_use_in_a_local_include() {
    let project = unique_temp_dir();
    let root = project.join("ratect.toml");
    std::fs::write(
        &root,
        "project_name = \"demo\"\ninclude = [\"extra.toml\"]\n",
    )
    .unwrap();
    let extra = project.join("extra.toml");
    std::fs::write(
        &extra,
        "[config_variables.foo]\ndefault = \"f\"\n\n\
         [containers.app]\nimage = \"alpine:3.18\"\n\n\
         [containers.app.environment]\nBACKSLASH = 'a\\b'\nREFERENCE = '<foo.txt'\n",
    )
    .unwrap();
    let refusal = crate::written_for::check(&root, latest())
        .expect_err("an unmarked root predates every row")
        .downcast::<crate::written_for::Refusal>()
        .unwrap();
    let cache_root = unique_temp_dir();
    let trial = trial_load(&root, &cache_root).await;
    let assessed = refusal.assess(Ok(&trial));
    let outcome = |row: &str| {
        assessed
            .rows()
            .into_iter()
            .find(|(line, _)| line.contains(row))
            .and_then(|(_, outcome)| outcome.cloned())
            .expect("the row applies")
    };
    let found = |field: &str| {
        crate::written_for::Outcome::Found(vec![crate::written_for::Hit {
            field: field.to_string(),
            file: format!("{:?}", absolute_path(&extra).unwrap()),
        }])
    };

    assert_eq!(
        outcome("a '\\' in an expression"),
        found("containers.app.environment.BACKSLASH")
    );
    assert_eq!(
        outcome("every '$' or '<'"),
        found("containers.app.environment.REFERENCE")
    );

    std::fs::remove_dir_all(&cache_root).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// A YAML root refused for a bundle's TOML file has no TOML file of its own
/// in scope, but the root itself is one — so its bundle row isn't "none
/// found" either.
#[tokio::test]
async fn a_yaml_roots_refusal_never_finds_nothing_for_want_of_toml() {
    let bundle = git_bundle_repo(&[(
        "ratect-bundle.toml",
        &format!(
            "ratect_version = \"{}\"\n\n[containers.c]\nimage = \"alpine:3.18\"\n",
            latest()
        ),
    )]);
    let project = unique_temp_dir();
    let root = project.join("batect.yml");
    std::fs::write(
        &root,
        format!(
            "project_name: demo\ninclude:\n  - type: git\n    repo: {}\n    ref: v1\n",
            bundle.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let trial = trial_load(&root, &cache_root).await;
    let refusal = crate::written_for::check_yaml_root(&root, trial.toml_files(), latest())
        .expect_err("a YAML root including a TOML file predates every row")
        .downcast::<crate::written_for::Refusal>()
        .unwrap();

    assert_eq!(
        bundle_row_outcome(&refusal, &trial),
        crate::written_for::Outcome::Unknown
    );

    std::fs::remove_dir_all(&cache_root).ok();
    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// The error a load gave, as `ratect` prints it.
async fn bundled_refusal(project: &Path) -> String {
    format!(
        "{:#}",
        load_bundled(project, latest())
            .await
            .expect_err("the bundle should be refused")
    )
}

/// Either side can cover a bundle: its author by declaring a version, or the
/// include's author by acknowledging one — and the later of the two counts,
/// whichever side it is on.
#[tokio::test]
async fn a_bundle_loads_once_its_version_or_its_review_covers_every_row() {
    let declares = format!("ratect_version = \"{}\"\n", latest());
    let reviewed = format!("reviewed_ratect_version = \"{}\"\n", latest());
    for (bundle_declares, entry) in [
        (declares.as_str(), ""),
        ("", reviewed.as_str()),
        ("ratect_version = \"0.11.0\"\n", reviewed.as_str()),
        (declares.as_str(), "reviewed_ratect_version = \"0.11.0\"\n"),
    ] {
        let (bundle, project) = native_project_including_a_bundle(
            &[(
                "ratect-bundle.toml",
                &format!("{bundle_declares}{BUNDLE_TASK}"),
            )],
            entry,
        );

        let config = load_bundled(&project, latest())
            .await
            .unwrap_or_else(|error| panic!("{bundle_declares:?} {entry:?}: {error:#}"));
        assert!(config.config.tasks.contains_key("bundled"));

        std::fs::remove_dir_all(&bundle).ok();
        std::fs::remove_dir_all(&project).ok();
    }
}

/// Neither side reaching the newest row is still refused, saying what each
/// side claimed.
#[tokio::test]
async fn a_bundle_written_and_reviewed_before_a_row_is_refused() {
    let (bundle, project) = native_project_including_a_bundle(
        &[(
            "ratect-bundle.toml",
            &format!("ratect_version = \"0.11.0\"\n{BUNDLE_TASK}"),
        )],
        "reviewed_ratect_version = \"0.11.0\"\n",
    );

    let error = bundled_refusal(&project).await;
    assert!(
        error.contains(
            "was written for ratect 0.11.0, and its include was reviewed for ratect 0.11.0"
        ),
        "got: {error}"
    );

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// A bundle written for a newer Ratect is refused for that, before its
/// fields are parsed — not for the field this binary doesn't know.
#[tokio::test]
async fn a_bundle_from_the_future_is_refused_before_it_is_parsed() {
    let newer = future();
    let (bundle, project) = native_project_including_a_bundle(
        &[(
            "ratect-bundle.toml",
            &format!("ratect_version = \"{newer}\"\nfield_from_the_future = true\n{BUNDLE_TASK}"),
        )],
        "",
    );

    let error = bundled_refusal(&project).await;
    for expected in [
        &format!(
            "its 'ratect_version' is {newer}, so it needs ratect {}.{} or later",
            newer.major, newer.minor
        ),
        "Upgrade ratect, or set the include's 'ref'",
    ] {
        assert!(error.contains(expected), "missing {expected:?} in: {error}");
    }
    assert!(!error.contains("field_from_the_future"), "got: {error}");

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// A review against rules this binary doesn't have can't be checked — and
/// accepting one would let a typo silence every row.
#[tokio::test]
async fn a_review_from_the_future_is_refused() {
    let (bundle, project) = native_project_including_a_bundle(
        &[("ratect-bundle.toml", BUNDLE_TASK)],
        &format!("reviewed_ratect_version = \"{}\"\n", future()),
    );

    let error = bundled_refusal(&project).await;
    assert!(
        error.contains(&format!(
            "the include's 'reviewed_ratect_version' is {}, newer than this ratect",
            future()
        )),
        "got: {error}"
    );

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

#[tokio::test]
async fn a_review_that_is_not_a_version_is_refused() {
    let (bundle, project) = native_project_including_a_bundle(
        &[("ratect-bundle.toml", BUNDLE_TASK)],
        "reviewed_ratect_version = \"latest\"\n",
    );

    let error = bundled_refusal(&project).await;
    assert!(
        error.contains("Invalid 'reviewed_ratect_version' on the Git include of"),
        "got: {error}"
    );

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// Only the file a Git include names may declare a version: anywhere further
/// down, what it covers would be ambiguous, and a YAML file keeps Batect's
/// fields.
#[tokio::test]
async fn ratect_version_is_refused_in_a_bundle_file_no_git_include_names() {
    let (bundle, project) = native_project_including_a_bundle(
        &[
            (
                "ratect-bundle.toml",
                &format!(
                    "ratect_version = \"{}\"\ninclude = [\"more.toml\"]\n",
                    latest()
                ),
            ),
            (
                "more.toml",
                &format!("ratect_version = \"{}\"\n{BUNDLE_TASK}", latest()),
            ),
        ],
        "",
    );

    let error = bundled_refusal(&project).await;
    assert!(
        error.contains(
            "Included file 'more.toml' from the bundle '{}' at 'v1' declares 'ratect_version'"
                .replace("{}", &bundle.display().to_string())
                .as_str()
        ),
        "got: {error}"
    );

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

#[tokio::test]
async fn ratect_version_is_refused_in_a_yaml_bundle_entry_file() {
    let (bundle, project) = native_project_including_a_bundle(
        &[(
            "batect-bundle.yml",
            "ratect_version: 0.13.0\ntasks:\n  bundled:\n    run:\n      container: c\n",
        )],
        "",
    );

    let error = bundled_refusal(&project).await;
    assert!(
        error.contains("declares 'ratect_version', which only a native ratect.toml can do"),
        "got: {error}"
    );

    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

#[tokio::test]
async fn ratect_version_is_still_refused_in_an_owned_included_file() {
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        "project_name = \"demo\"\ninclude = [\"more.toml\"]\n",
    )
    .unwrap();
    std::fs::write(project.join("more.toml"), "ratect_version = \"0.13.0\"\n").unwrap();

    let error = bundled_refusal(&project).await;
    assert!(
        error.contains("more.toml' declares 'ratect_version', but only the root"),
        "got: {error}"
    );

    std::fs::remove_dir_all(&project).ok();
}

/// A nested bundle is its own bundle, covered by neither its parent's
/// version nor the root's — but its parent's entry for it can acknowledge it.
#[tokio::test]
async fn a_nested_bundle_is_covered_by_its_parents_entry_for_it() {
    let reviewed = format!("reviewed_ratect_version = \"{}\"\n", latest());
    for (acknowledgement, loads) in [("", false), (reviewed.as_str(), true)] {
        let inner = git_bundle_repo(&[("ratect-bundle.toml", BUNDLE_TASK)]);
        let (outer, project) = native_project_including_a_bundle(
            &[(
                "ratect-bundle.toml",
                &format!(
                    "ratect_version = \"{}\"\n\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\n\
                     ref = \"v1\"\n{acknowledgement}",
                    latest(),
                    inner.display()
                ),
            )],
            "allow_nested_git_includes = true\n",
        );

        let result = load_bundled(&project, latest()).await;
        if loads {
            result.unwrap();
        } else {
            let error = format!("{:#}", result.unwrap_err());
            assert!(
                error.contains(&format!(
                    "Refusing to load 'ratect-bundle.toml' from the bundle '{}' at 'v1', included \
                     by 'ratect-bundle.toml' from the bundle '{}' at 'v1'",
                    inner.display(),
                    outer.display()
                )),
                "got: {error}"
            );
        }

        std::fs::remove_dir_all(&inner).ok();
        std::fs::remove_dir_all(&outer).ok();
        std::fs::remove_dir_all(&project).ok();
    }
}

/// A `.yml` can't set the acknowledgement (decisions/0021), so a refusal of
/// a bundle its include reaches says how to get that include into TOML first
/// rather than pointing at an edit the next load would refuse. For a `.yml`
/// root that is converting the project: a YAML root reaching any TOML file is
/// refused, so moving the include alone would be refused next.
#[tokio::test]
async fn a_refusal_for_an_include_in_a_yaml_file_says_how_to_reach_toml_first() {
    let bundle = git_bundle_repo(&[("ratect-bundle.toml", BUNDLE_TASK)]);
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\nratect_version = \"{}\"\n\
             include = [{{ path = \"shared.yml\" }}]\n",
            latest()
        ),
    )
    .unwrap();
    std::fs::write(
        project.join("shared.yml"),
        format!(
            "include:\n  - type: git\n    repo: {}\n    ref: v1\n",
            bundle.display()
        ),
    )
    .unwrap();

    let error = bundled_refusal(&project).await;
    assert!(
        error.contains(&format!(
            "set 'reviewed_ratect_version' to {} on its include in {:?}, which a \
             Batect-format (YAML) file can't set: first, move that Git include into a TOML file.",
            latest(),
            project.join("shared.yml")
        )),
        "got: {error}"
    );

    std::fs::remove_dir_all(&project).ok();

    let project = unique_temp_dir();
    std::fs::write(
        project.join("batect.yml"),
        format!(
            "project_name: demo\ninclude:\n  - type: git\n    repo: {}\n    ref: v1\n",
            bundle.display()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), SystemGitClient, 1000);
    let error = format!(
        "{:#}",
        Config::load_from_file_native_written_for(
            &project.join("batect.yml"),
            &git_cache,
            latest()
        )
        .await
        .expect_err("the bundle should be refused")
    );
    assert!(
        error.contains("first, convert the project to TOML (ratect config convert)."),
        "got: {error}"
    );

    std::fs::remove_dir_all(&cache_root).ok();
    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// Every entry reaching a bundle is judged on its own, so an acknowledgement
/// on one doesn't excuse another — whichever of them loads the bundle.
#[tokio::test]
async fn every_entry_reaching_a_bundle_must_cover_it() {
    for acknowledged_first in [true, false] {
        let bundle = git_bundle_repo(&[("ratect-bundle.toml", BUNDLE_TASK)]);
        let entry = |reviewed: bool| {
            format!(
                "\n[[include]]\ntype = \"git\"\nrepo = \"{}\"\nref = \"v1\"\n{}",
                bundle.display(),
                if reviewed {
                    format!("reviewed_ratect_version = \"{}\"\n", latest())
                } else {
                    String::new()
                }
            )
        };
        let project = unique_temp_dir();
        std::fs::write(
            project.join("ratect.toml"),
            format!(
                "project_name = \"demo\"\n\n[[include]]\npath = \"other.toml\"\n{}",
                entry(acknowledged_first)
            ),
        )
        .unwrap();
        std::fs::write(project.join("other.toml"), entry(!acknowledged_first)).unwrap();
        let unacknowledging = if acknowledged_first {
            format!("{:?}", project.join("other.toml"))
        } else {
            format!("{:?}", project.join("ratect.toml"))
        };

        let error = bundled_refusal(&project).await;
        assert!(
            error.contains(&format!("included by {unacknowledging}:")),
            "acknowledged first: {acknowledged_first}; got: {error}"
        );

        std::fs::remove_dir_all(&bundle).ok();
        std::fs::remove_dir_all(&project).ok();
    }
}

/// A YAML entry file follows the YAML-root rule: Batect's meaning while the
/// bundle is YAML throughout, unmarked once it reaches a TOML file.
#[tokio::test]
async fn a_yaml_bundle_is_judged_only_once_it_reaches_a_toml_file() {
    const YAML_TASK: &str = "tasks:\n  bundled:\n    run:\n      container: c\n";
    let yaml_only = [
        ("batect-bundle.yml", "include:\n  - more.yml\n"),
        ("more.yml", YAML_TASK),
    ];
    let reaching_toml = [
        ("batect-bundle.yml", "include:\n  - more.yml\n"),
        ("more.yml", "include:\n  - last.toml\n"),
        ("last.toml", BUNDLE_TASK),
    ];
    let (bundle, project) = native_project_including_a_bundle(&yaml_only, "");
    load_bundled(&project, latest()).await.unwrap();
    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();

    let (bundle, project) = native_project_including_a_bundle(&reaching_toml, "");
    let error = bundled_refusal(&project).await;
    for expected in [
        &format!(
            "has a Batect-format (YAML) entry file, which can't set 'ratect_version', and \
             includes 'last.toml' from the bundle '{}' at 'v1'",
            bundle.display()
        ),
        "give it a TOML entry file",
    ] {
        assert!(error.contains(expected), "missing {expected:?} in: {error}");
    }
    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();

    let (bundle, project) = native_project_including_a_bundle(
        &reaching_toml,
        &format!("reviewed_ratect_version = \"{}\"\n", latest()),
    );
    load_bundled(&project, latest()).await.unwrap();
    std::fs::remove_dir_all(&bundle).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// A local include is the project owner's own, so there is nothing to review.
#[test]
fn reviewed_ratect_version_is_refused_on_a_local_include() {
    let error = toml::from_str::<ConfigFile>(
        "[[include]]\npath = \"more.toml\"\nreviewed_ratect_version = \"0.13.0\"\n",
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("'reviewed_ratect_version' is only valid on a Git include"),
        "got: {error}"
    );
}

/// Native-only: a `batect.yml` gains no field, and `ratect-compat` runs no
/// bundle check — refused before anything is cloned.
#[tokio::test]
async fn ratect_compat_refuses_reviewed_ratect_version() {
    let project = unique_temp_dir();
    std::fs::write(
        project.join("batect.yml"),
        "project_name: demo\ninclude:\n  - type: git\n    repo: https://example.com/never-cloned.git\n    \
         ref: v1\n    reviewed_ratect_version: 0.13.0\n",
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git = FakeGitClient::new();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git.clone(), 1000);

    let error = Config::load_from_file_with_git_cache(&project.join("batect.yml"), &git_cache)
        .await
        .unwrap_err();
    assert!(
        format!("{error:#}").contains(
            "sets 'reviewed_ratect_version', which is a ratect-native field not supported in \
             Batect-compatible configuration"
        ),
        "got: {error:#}"
    );

    std::fs::remove_dir_all(&cache_root).ok();
    std::fs::remove_dir_all(&project).ok();
}

/// #751: a refusal naming a bundle's include hides its remote's credentials.
#[tokio::test]
async fn an_invalid_review_names_the_include_without_its_credentials() {
    const REMOTE: &str = "https://u:s3cret@example.com/bundle.git";
    let project = unique_temp_dir();
    std::fs::write(
        project.join("ratect.toml"),
        format!(
            "project_name = \"demo\"\nratect_version = \"{}\"\n\n[[include]]\ntype = \"git\"\n\
             repo = \"{REMOTE}\"\nref = \"v1\"\nreviewed_ratect_version = \"latest\"\n",
            latest()
        ),
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git = FakeGitClient::new().with_files(
        REMOTE,
        "v1",
        HashMap::from([("ratect-bundle.toml".to_string(), BUNDLE_TASK.to_string())]),
    );
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

    let error = format!(
        "{:#}",
        Config::load_from_file_native_written_for(
            &project.join("ratect.toml"),
            &git_cache,
            latest()
        )
        .await
        .unwrap_err()
    );

    assert!(!error.contains("s3cret"), "{error}");
    assert!(
        error.contains(
            "Invalid 'reviewed_ratect_version' on the Git include of \
             'https://***@example.com/bundle.git' at 'v1' in"
        ),
        "{error}"
    );
    std::fs::remove_dir_all(&project).ok();
    std::fs::remove_dir_all(&cache_root).ok();
}

/// #756: an include entry logged whole hides its remote's credentials, as
/// every other holder of a remote does; what serialises is the remote in full.
#[test]
fn a_git_include_entry_debugs_without_its_credentials_and_serialises_in_full() {
    let entry: IncludeEntry =
        crate::yaml::from_str("type: git\nrepo: https://u:s3cret@host/b.git\nref: v1\n").unwrap();

    let debugged = format!("{entry:?}");
    assert!(!debugged.contains("s3cret"), "{debugged}");
    assert!(debugged.contains("https://***@host/b.git"), "{debugged}");
    assert_eq!(
        serde_json::to_value(&entry).unwrap()["repo"],
        "https://u:s3cret@host/b.git"
    );
}

// ---- #770: a value a load refusal quotes is escaped, line breaks included ----

/// A value holding a line break, followed by what a forged error line would
/// say.
const FORGED: &str = "\nError: forged";

/// `message` quotes [`FORGED`] escaped, and nowhere breaks a line with it.
fn assert_quotes_forged_escaped(case: &str, message: &str) {
    assert!(
        message.contains("\\nError: forged"),
        "{case}: the value is quoted escaped: {message}"
    );
    assert!(
        !message.contains(FORGED),
        "{case}: no line break from the value: {message}"
    );
}

/// #770: every refusal of a `batect.yml` value that quotes the value as
/// written — `noyalib`'s own and the YAML path it gives included — escapes
/// its line break.
#[tokio::test]
async fn a_batect_yml_refusal_quotes_a_line_break_in_the_value_escaped() {
    let app = |entry: &str| {
        format!(
            "project_name: demo\ncontainers:\n  app:\n    image: alpine\n{entry}\
             tasks:\n  t:\n    run:\n      container: app\n"
        )
    };
    let cases = [
        (
            "container name",
            "project_name: demo\ncontainers:\n  \"app\\nError: forged\":\n    image: alpine\n"
                .to_string(),
        ),
        (
            "task name",
            "project_name: demo\ntasks:\n  \"t\\nError: forged\":\n    prerequisites: []\n"
                .to_string(),
        ),
        (
            "config variable name",
            "project_name: demo\nconfig_variables:\n  \"v\\nError: forged\": {}\n".to_string(),
        ),
        (
            "project name",
            "project_name: \"demo\\nError: forged\"\n".to_string(),
        ),
        ("unknown field", app("    \"x\\nError: forged\": 1\n")),
        ("ports", app("    ports: [\"1:2\\nError: forged\"]\n")),
        ("volumes", app("    volumes: [\"a:b:c:d\\nError: forged\"]\n")),
        ("devices", app("    devices: [\"a:b:c:d\\nError: forged\"]\n")),
        (
            "volume type",
            app("    volumes:\n      - type: \"x\\nError: forged\"\n        container: /c\n"),
        ),
        (
            "cache name",
            app("    volumes:\n      - type: cache\n        name: \"a\\nError: forged\"\n        container: /c\n"),
        ),
        (
            "cache container path",
            app("    run_as_current_user:\n      enabled: true\n      home_directory: /home/u\n    volumes:\n      - type: cache\n        name: a\n        container: \"c\\nError: forged\"\n"),
        ),
        (
            "duration",
            app("    health_check:\n      interval: \"1x\\nError: forged\"\n"),
        ),
        ("shm_size", app("    shm_size: \"1x\\nError: forged\"\n")),
        (
            "dependency",
            app("    dependencies: [\"x\\nError: forged\"]\n"),
        ),
        (
            "image expression",
            app("").replace("image: alpine", "image: \"$X\\nError: forged\""),
        ),
        (
            "customised container",
            app("").replace(
                "      container: app\n",
                "      container: app\n    customise:\n      \"x\\nError: forged\": {}\n",
            ),
        ),
        (
            "include path",
            "project_name: demo\ninclude: [\"x\\nError: forged.yml\"]\n".to_string(),
        ),
    ];
    for (case, yaml) in cases {
        let error = format!(
            "{:#}",
            load_compat_yaml(&yaml)
                .await
                .err()
                .unwrap_or_else(|| panic!("{case}: loaded"))
        );
        assert_quotes_forged_escaped(case, &error);
    }
}

/// #770: the same for a `ratect.toml`, where `toml`'s own message can quote
/// the value too — while the source snippet it prints above the message
/// keeps its lines.
#[tokio::test]
async fn a_ratect_toml_refusal_quotes_a_line_break_in_the_value_escaped() {
    let app = |entry: &str| {
        format!(
            "project_name = \"demo\"\n\n[containers.app]\nimage = \"alpine\"\n{entry}\n\
             [containers.db]\nimage = \"postgres\"\n"
        )
    };
    let cases = [
        ("unknown field", app("\"x\\nError: forged\" = 1"), true),
        ("ports", app("ports = [\"1:2\\nError: forged\"]"), true),
        (
            "network_mode value",
            app("network_mode = \"x\\nError: forged\""),
            true,
        ),
        (
            "network_mode target",
            app("network_mode = \"container:x\\nError: forged\""),
            false,
        ),
        ("extends", app("extends = \"x\\nError: forged\""), false),
        ("dns", app("dns = [\"x\\nError: forged\"]"), false),
        (
            "external health check type",
            app("external_health_check = { type = \"x\\nError: forged\", port = 1 }"),
            true,
        ),
        (
            "external health check path",
            app("external_health_check = { type = \"http\", port = 1, path = \"/x\\nError: forged\" }"),
            false,
        ),
        (
            "run_in",
            app("setup_commands = [{ command = \"true\", run_in = \"x\\nError: forged\" }]"),
            false,
        ),
    ];
    for (case, toml, parse_error) in cases {
        let error = format!(
            "{:#}",
            load_native_toml(&toml)
                .await
                .err()
                .unwrap_or_else(|| panic!("{case}: loaded"))
        );
        assert_quotes_forged_escaped(case, &error);
        if parse_error {
            assert!(
                error.contains("TOML parse error at line") && error.contains("\n  |\n"),
                "{case}: the snippet keeps its lines: {error}"
            );
        }
    }
}

/// #770: an environment or build arg key is quoted escaped in the field a
/// failed evaluation names, as its value is.
#[tokio::test]
async fn a_key_whose_value_cannot_be_evaluated_is_quoted_escaped() {
    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("batect.yml"),
        "project_name: demo\ncontainers:\n  app:\n    image: alpine:3.18\n    \
         environment:\n      \"A\\nError: forged\": $RATECT_770_UNSET\n",
    )
    .unwrap();
    let project = load_project(&dir.join("batect.yml"), &LoadOutput::default())
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let err = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap_err();

    assert_quotes_forged_escaped("environment key", &format!("{err:#}"));
}

/// #770: a `toml` error with no snippet — one `toml::from_str` gives no
/// spanless example of, so built directly — is escaped too, its own line
/// break kept.
#[test]
fn a_toml_error_without_a_snippet_is_escaped_keeping_its_layout() {
    let error = <toml::de::Error as serde::de::Error>::custom("x\nError: forged");

    assert_eq!(
        escaped_toml_error(&error).to_string(),
        "x\\nError: forged\n"
    );
}

/// `user`, `group` and `groups` take a name or an id, written as a string or
/// a bare integer, and hand the runtime the same text either way (#234,
/// decisions/0011).
#[tokio::test]
async fn user_group_and_groups_parse_as_strings_and_bare_integers() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.named]
image = "alpine:3.18"
user = "app"
group = "staff"
groups = ["docker", 999]

[containers.numeric]
image = "alpine:3.18"
user = 1000
group = 20

[containers.quoted]
image = "alpine:3.18"
user = "1000"
group = "20"
"#,
    )
    .await
    .unwrap();

    let text = |value: &Option<NameOrId>| value.as_ref().map(|v| v.as_str().to_string());
    let named = &project.config.containers["named"];
    assert_eq!(text(&named.user).as_deref(), Some("app"));
    assert_eq!(text(&named.group).as_deref(), Some("staff"));
    assert_eq!(
        named
            .groups
            .iter()
            .flatten()
            .map(NameOrId::as_str)
            .collect::<Vec<_>>(),
        ["docker", "999"]
    );
    let numeric = &project.config.containers["numeric"];
    let quoted = &project.config.containers["quoted"];
    assert_eq!(text(&numeric.user).as_deref(), Some("1000"));
    assert_eq!(text(&numeric.group).as_deref(), Some("20"));
    assert_eq!(numeric.user, quoted.user);
    assert_eq!(numeric.group, quoted.group);
}

/// A negative number is no id, and nothing a name could be written as.
#[tokio::test]
async fn a_negative_user_is_refused() {
    let error = load_native_toml(
        "project_name = \"demo\"\n[containers.app]\nimage = \"alpine\"\nuser = -1\n",
    )
    .await
    .expect_err("a negative id should be refused");
    assert!(format!("{error:#}").contains("user"), "got: {error:#}");
}

/// Passwd and group files use `:` as their field separator, so no name holds
/// one, and an empty value tells the runtime nothing. Refused rather than
/// handed over: Docker reads `""` as the image's own user, and either of
/// these in `user` would bring back the `user[:group]` packing the separate
/// fields exist to avoid, including `":20"`, a group with no user.
#[tokio::test]
async fn a_value_that_cannot_be_a_name_or_id_is_refused_naming_the_container_and_field() {
    for (field, declaration) in [
        ("user", r#"user = """#),
        ("user", r#"user = "1000:20""#),
        ("user", r#"user = ":20""#),
        ("group", "user = \"app\"\ngroup = \"\""),
        ("group", "user = \"app\"\ngroup = \"a:b\""),
        ("groups", r#"groups = ["docker", ""]"#),
        ("groups", r#"groups = ["a:b"]"#),
    ] {
        let error = load_native_toml(&format!(
            "project_name = \"demo\"\n[containers.app]\nimage = \"alpine\"\n{declaration}\n"
        ))
        .await
        .err()
        .unwrap_or_else(|| panic!("{declaration} should be refused"));
        let error = format!("{error:#}");
        assert!(
            error.contains("'app'") && error.contains(&format!("'{field}'")),
            "{declaration}: {error}"
        );
    }
}

/// `group` says which primary group `user` runs with, so without one it says
/// nothing the runtime could be told.
#[tokio::test]
async fn group_without_user_is_refused_naming_the_container_and_field() {
    let error = load_native_toml(
        r#"
project_name = "demo"

[containers.app]
image = "alpine:3.18"
group = "staff"
"#,
    )
    .await
    .expect_err("group without user should be refused");
    let error = format!("{error:#}");
    assert!(
        error.contains("'app'") && error.contains("'group'") && error.contains("'user'"),
        "got: {error}"
    );
}

/// The rule is about what a container ends up with: `extends` can supply the
/// `user` that makes a child's `group` legal.
#[tokio::test]
async fn group_without_user_is_judged_on_the_container_extends_resolves() {
    let error = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"

[containers.child]
extends = "base"
group = "staff"
"#,
    )
    .await
    .expect_err("a group with no user, declared or inherited, should be refused");
    assert!(format!("{error:#}").contains("'child'"), "got: {error:#}");

    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"
user = "app"

[containers.child]
extends = "base"
group = "staff"
groups = ["docker"]
"#,
    )
    .await
    .expect("a group whose user is inherited is legal");
    let child = &project.config.containers["child"];
    assert_eq!(child.user.as_ref().map(NameOrId::as_str), Some("app"));
    assert_eq!(child.group.as_ref().map(NameOrId::as_str), Some("staff"));
}

/// A base is judged as the container it is, even if a child would complete
/// it: a config that breaks the rule fails at load, whichever containers a
/// task runs. The way out is moving `user` into the base.
#[tokio::test]
async fn a_base_with_group_but_no_user_is_refused_even_if_its_child_adds_one() {
    let error = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
group = "staff"

[containers.child]
extends = "base"
image = "alpine:3.18"
user = "app"
"#,
    )
    .await
    .expect_err("the base has a group and no user");
    assert!(format!("{error:#}").contains("'base'"), "got: {error:#}");
}

/// `group` inherits separately from `user`, like any other field: a child
/// overriding only `user` keeps its parent's `group`.
#[tokio::test]
async fn a_child_overriding_user_keeps_its_parents_group() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.base]
image = "alpine:3.18"
user = "app"
group = "staff"

[containers.child]
extends = "base"
user = "root"
"#,
    )
    .await
    .unwrap();
    let child = &project.config.containers["child"];
    assert_eq!(child.user.as_ref().map(NameOrId::as_str), Some("root"));
    assert_eq!(child.group.as_ref().map(NameOrId::as_str), Some("staff"));
}

/// `groups` needs no `user`: they add to whichever user the container runs as.
#[tokio::test]
async fn groups_without_user_are_fine() {
    let project = load_native_toml(
        r#"
project_name = "demo"

[containers.app]
image = "alpine:3.18"
groups = ["docker"]
"#,
    )
    .await
    .unwrap();
    assert_eq!(project.config.containers["app"].user, None);
}

/// A disabled `run_as_current_user` inherited from a YAML parent names no
/// user, so it leaves a child free to name one.
#[tokio::test]
async fn user_beside_an_inherited_disabled_run_as_current_user_loads() {
    let project = load_native_extending_yaml(
        "    run_as_current_user:\n      enabled: false\n",
        "user = \"app\"",
    )
    .await
    .expect("only one of these names a user");
    assert!(project.config.containers["app"].user.is_some());
}

/// `user` and friends are native-only (#234): a `batect.yml` using one is
/// refused, naming the field, under the compat binary's own loader too.
#[tokio::test]
async fn user_group_and_groups_are_rejected_in_compat_mode() {
    for (field, declaration) in [
        ("user", "    user: app\n"),
        ("user", "    user: 1000\n"),
        ("group", "    group: staff\n"),
        ("groups", "    groups:\n      - docker\n"),
    ] {
        let dir = unique_temp_dir();
        let path = dir.join("batect.yml");
        std::fs::write(
            &path,
            format!(
                "project_name: demo\ncontainers:\n  app:\n    image: alpine\n{declaration}tasks: {{}}\n"
            ),
        )
        .unwrap();
        let err = load_project(&path, &LoadOutput::default())
            .await
            .unwrap_err();
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            format!("{err:#}").contains(&format!("uses '{field}'")),
            "expected a compat rejection of '{field}', got: {err:#}"
        );
    }
}

/// A native-only field in a `.yml` is refused with the way out that file has
/// (decisions/0021). Everything a YAML root includes is YAML too, so only
/// converting the project gets any of its files to TOML.
#[tokio::test]
async fn a_native_field_in_a_yaml_root_or_its_include_says_to_convert_the_project() {
    const CONTAINER: &str = "containers:\n  app:\n    image: alpine\n    user: app\n";
    let dir = unique_temp_dir();
    let root = dir.join("batect.yml");
    std::fs::write(&root, format!("project_name: demo\n{CONTAINER}")).unwrap();
    let in_root = load_project_native(&root, running_0_12(), &LoadOutput::default()).await;
    std::fs::write(dir.join("frag.yml"), CONTAINER).unwrap();
    std::fs::write(&root, "project_name: demo\ninclude:\n  - frag.yml\n").unwrap();
    let in_include = load_project_native(&root, running_0_12(), &LoadOutput::default()).await;
    std::fs::remove_dir_all(&dir).ok();

    for result in [in_root, in_include] {
        let error = format!("{:#}", result.expect_err("refused"));
        assert!(
            error.ends_with("To use it, convert the project to TOML (ratect config convert)."),
            "{error}"
        );
    }
}

/// `ratect-compat` has no `config convert` verb and can't read TOML, so it
/// gives no way out at all rather than one it can't follow.
#[tokio::test]
async fn a_native_field_under_ratect_compat_gives_no_way_out() {
    let dir = unique_temp_dir();
    let root = dir.join("batect.yml");
    std::fs::write(
        &root,
        "project_name: demo\ncontainers:\n  app:\n    image: alpine\n    user: app\n",
    )
    .unwrap();
    let error = load_project(&root, &LoadOutput::default())
        .await
        .expect_err("refused");
    std::fs::remove_dir_all(&dir).ok();
    let error = format!("{error:#}");
    assert!(error.contains("uses 'user'"), "{error}");
    assert!(!error.contains("To use it"), "{error}");
    assert!(!error.contains("config convert"), "{error}");
}

/// A bundle's way out depends on what reaches it: a YAML root refuses TOML,
/// so its author moving to TOML doesn't get the project there on its own.
#[tokio::test]
async fn a_native_field_in_a_bundle_says_what_its_author_and_this_project_must_do() {
    for (root_file, root, way_out) in [
        (
            "ratect.toml",
            format!(
                "project_name = \"demo\"\n[[include]]\ntype = \"git\"\nrepo = \"{BUNDLE_REMOTE}\"\n\
                 ref = \"{BUNDLE_REF}\"\npath = \"sig.yml\"\n"
            ),
            "To use it, the bundle's author has to move that container into a TOML file.",
        ),
        (
            "batect.yml",
            root_including_bundle_path("sig.yml", ""),
            "To use it, the bundle's author has to move that container into a TOML file, and \
             this project has to convert to TOML (ratect config convert).",
        ),
    ] {
        let dir = unique_temp_dir();
        let path = dir.join(root_file);
        std::fs::write(&path, root).unwrap();
        let files = HashMap::from([(
            "sig.yml".to_string(),
            "containers:\n  app:\n    image: alpine\n    user: app\n".to_string(),
        )]);
        let git = FakeGitClient::new().with_files(BUNDLE_REMOTE, BUNDLE_REF, files);
        let cache_root = unique_temp_dir();
        let git_cache = GitIncludeCache::for_test(cache_root.clone(), git, 1000);

        let error = format!(
            "{:#}",
            Config::load_from_file_native_with_git_cache(&path, &git_cache)
                .await
                .expect_err("refused")
        );
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&cache_root).ok();
        assert!(error.ends_with(way_out), "{root_file}: {error}");
    }
}

/// The same way out for a Git include entry in a local `.yml` of a YAML root:
/// moving it into a TOML file is what that root refuses.
#[tokio::test]
async fn a_native_field_on_a_git_include_in_a_yaml_roots_include_says_to_convert_the_project() {
    let dir = unique_temp_dir();
    let root = dir.join("batect.yml");
    std::fs::write(&root, "project_name: demo\ninclude:\n  - frag.yml\n").unwrap();
    std::fs::write(
        dir.join("frag.yml"),
        "include:\n  - type: git\n    repo: /nonexistent/never-cloned\n    ref: v1\n    \
         allow_nested_git_includes: true\n",
    )
    .unwrap();
    let cache_root = unique_temp_dir();
    let git_cache = GitIncludeCache::for_test(cache_root.clone(), FakeGitClient::new(), 1000);
    let error = format!(
        "{:#}",
        Config::load_from_file_native_with_git_cache(&root, &git_cache)
            .await
            .expect_err("a .yml can't set a native-only field")
    );
    std::fs::remove_dir_all(&dir).ok();
    std::fs::remove_dir_all(&cache_root).ok();
    assert!(
        error.contains("To set it, convert the project to TOML (ratect config convert)."),
        "{error}"
    );
}

/// A TOML root can include TOML, so the container alone has to move.
#[tokio::test]
async fn a_native_field_in_a_yaml_include_of_a_toml_root_says_to_move_the_container() {
    let (_, result) = load_native_including(
        "frag.yml",
        "containers:\n  app:\n    image: alpine\n    groups:\n      - docker\n",
    )
    .await;
    let error = format!("{:#}", result.expect_err("refused"));
    assert!(
        error.ends_with("To use it, move that container into a TOML file."),
        "{error}"
    );
}

/// `identity` declares a home, and `home` is what the runtime path reads
/// (#235, decisions/0011).
#[tokio::test]
async fn identity_parses_in_a_toml_file() {
    let project = load_native_toml(
        "project_name = \"demo\"\n[containers.app]\nimage = \"alpine\"\n\
         identity = { home = \"/home/me\" }\ngroups = [\"docker\"]\n",
    )
    .await
    .unwrap();

    let identity = project.config.containers["app"].identity.as_ref().unwrap();
    assert_eq!(identity.home, "/home/me");
}

/// A home is what `identity` declares, so one with no home says nothing, and
/// an unknown field in it is as wrong as anywhere else.
#[tokio::test]
async fn identity_needs_a_home_and_nothing_else() {
    for (declaration, expected) in [
        ("identity = {}", "home"),
        ("identity = { home = \"/h\", shell = \"sh\" }", "shell"),
    ] {
        let error = load_native_toml(&format!(
            "project_name = \"demo\"\n[containers.app]\nimage = \"alpine\"\n{declaration}\n"
        ))
        .await
        .expect_err(declaration);
        assert!(format!("{error:#}").contains(expected), "got: {error:#}");
    }
}

/// Each additional user is read with its own name, uid and gid (#107), and
/// `identity` without any has none.
#[tokio::test]
async fn identity_additional_users_parse_in_a_toml_file() {
    let project = load_native_toml(
        "project_name = \"demo\"\n[containers.app]\nimage = \"alpine\"\n\
         identity = { home = \"/home/me\", additional_users = [\
         { name = \"svc\", uid = 1500, gid = 1600 }, { name = \"_tool.a-1\", uid = 1501, gid = 1601 }\
         ] }\n[containers.plain]\nimage = \"alpine\"\nidentity = { home = \"/home/me\" }\n",
    )
    .await
    .unwrap();

    let identity = project.config.containers["app"].identity.as_ref().unwrap();
    let users: Vec<(&str, u32, u32)> = identity
        .additional_users
        .iter()
        .map(|user| (user.name.as_str(), user.uid, user.gid))
        .collect();
    assert_eq!(users, [("svc", 1500, 1600), ("_tool.a-1", 1501, 1601)]);
    let plain = project.config.containers["plain"].identity.as_ref();
    assert!(plain.unwrap().additional_users.is_empty());
}

/// `identity` is one field to `extends`: a child gets the parent's additional users
/// with it, and its own `identity` replaces the list rather than adding to it.
#[tokio::test]
async fn additional_users_follow_identity_through_extends() {
    let project = load_native_toml(
        "project_name = \"demo\"\n[containers.base]\nimage = \"alpine\"\n\
         identity = { home = \"/h\", additional_users = [{ name = \"svc\", uid = 1, gid = 1 }] }\n\
         [containers.inherits]\nextends = \"base\"\n\
         [containers.replaces]\nextends = \"base\"\nidentity = { home = \"/h\" }\n",
    )
    .await
    .unwrap();

    let identity = |name: &str| project.config.containers[name].identity.as_ref().unwrap();
    assert_eq!(identity("inherits").additional_users[0].name, "svc");
    assert!(identity("replaces").additional_users.is_empty());
}

/// Name, uid and gid are all required: nothing here allocates an id, and an
/// unknown field is as wrong as anywhere else.
#[tokio::test]
async fn an_additional_user_needs_a_name_a_uid_and_a_gid_and_nothing_else() {
    for (user, expected) in [
        ("{ uid = 1, gid = 1 }", "name"),
        ("{ name = \"a\", gid = 1 }", "uid"),
        ("{ name = \"a\", uid = 1 }", "gid"),
        ("{ name = \"a\", uid = 1, gid = 1, home = \"/h\" }", "home"),
        ("{ name = \"a\", uid = -1, gid = 1 }", "uid"),
    ] {
        let error = load_native_toml(&format!(
            "project_name = \"demo\"\n[containers.app]\nimage = \"alpine\"\n\
             identity = {{ home = \"/h\", additional_users = [{user}] }}\n"
        ))
        .await
        .expect_err(user);
        assert!(format!("{error:#}").contains(expected), "got: {error:#}");
    }
}

/// What can be judged from the file alone is refused at load, naming the
/// container and the values. The name goes into a `:`-separated file line, so
/// it is held to the characters a user name is made of, and all-digit text is
/// always a uid to the runtime.
#[tokio::test]
async fn a_bad_additional_user_fails_at_load_naming_the_container_and_the_values() {
    let user = |name: &str, uid: u32, gid: u32| {
        format!("{{ name = \"{name}\", uid = {uid}, gid = {gid} }}")
    };
    for (users, expected) in [
        (vec![user("svc", 0, 1)], "'svc' has uid 0"),
        (vec![user("svc", 1, 0)], "'svc' has gid 0"),
        (
            vec![user("a", 1500, 1), user("b", 1500, 2)],
            "'a' and 'b' both have uid 1500",
        ),
        (
            vec![user("a", 1, 1600), user("b", 2, 1600)],
            "'a' and 'b' both have gid 1600",
        ),
        (
            vec![user("svc", 1, 1), user("svc", 2, 2)],
            "more than one additional user named 'svc'",
        ),
        (vec![user("", 1, 1)], "''"),
        (vec![user("a:b", 1, 1)], "'a:b'"),
        (vec![user("a b", 1, 1)], "'a b'"),
        (vec![user("a\\nroot", 1, 1)], "'a\\nroot'"),
        (vec![user("1500", 1, 1)], "'1500'"),
        (vec![user("-a", 1, 1)], "'-a'"),
    ] {
        let error = load_native_toml(&format!(
            "project_name = \"demo\"\n[containers.app]\nimage = \"alpine\"\n\
             identity = {{ home = \"/h\", additional_users = [{}] }}\n",
            users.join(", ")
        ))
        .await
        .expect_err(&users.join(", "));
        let message = format!("{error:#}");
        assert!(message.contains("'app'"), "got: {message}");
        assert!(message.contains(expected), "{expected} in: {message}");
    }
}

/// `run_as_current_user.home_directory`'s shape, named as `identity.home`, at
/// load for a literal.
#[tokio::test]
async fn a_bad_literal_identity_home_fails_at_load_naming_the_container_and_field() {
    for (home, expected) in [
        ("relative", "is not an absolute path"),
        ("/home/a:b", "contains a ':' or a control character"),
        ("/home/a\\nroot", "contains a ':' or a control character"),
        ("/", "has no directory name to create"),
        ("/missing/../me", "contains a '..'"),
    ] {
        let error = load_native_toml(&format!(
            "project_name = \"demo\"\n[containers.app]\nimage = \"alpine\"\n\
             identity = {{ home = \"{home}\" }}\n"
        ))
        .await
        .expect_err(home);
        let error = format!("{error:#}");
        assert!(error.contains("Container 'app'"), "{error}");
        assert!(error.contains("'identity.home'"), "{error}");
        assert!(error.contains(expected), "{error}");
    }
}

/// An expression can't be judged until it has a value (decisions/0014): it
/// loads, then fails at evaluation, naming the field and the expression.
#[tokio::test]
async fn an_expression_identity_home_is_judged_when_evaluated() {
    let project = load_native_toml(
        "project_name = \"demo\"\n[config_variables.home]\ndefault = \"relative\"\n\
         [containers.app]\nimage = \"alpine\"\nidentity = { home = \"<home\" }\n",
    )
    .await
    .unwrap();

    let error = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap_err();
    let error = format!("{error:#}");
    assert!(error.contains("'identity.home'"), "{error}");
    assert!(error.contains("is not an absolute path"), "{error}");
}

/// A `..` is judged on an evaluated value as on a literal, and only for
/// `identity`: `run_as_current_user.home_directory` is Batect's and keeps its
/// own rules.
#[tokio::test]
async fn a_dotted_identity_home_is_refused_when_evaluated_and_only_there() {
    load_compat_yaml(&yaml_with_run_as_current_user(
        "{enabled: true, home_directory: /link/../me}",
    ))
    .await
    .unwrap();

    let project = load_native_toml(
        "project_name = \"demo\"\n[config_variables.home]\ndefault = \"/link/../me\"\n\
         [containers.app]\nimage = \"alpine\"\nidentity = { home = \"<home\" }\n",
    )
    .await
    .unwrap();

    let error = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap_err();
    let error = format!("{error:#}");
    assert!(error.contains("'identity.home'"), "{error}");
    assert!(error.contains("contains a '..'"), "{error}");
}

/// An expression evaluates to the value the container is given.
#[tokio::test]
async fn an_expression_identity_home_evaluates() {
    let project = load_native_toml(
        "project_name = \"demo\"\n[config_variables.home]\ndefault = \"/home/me\"\n\
         [containers.app]\nimage = \"alpine\"\nidentity = { home = \"<home\" }\n",
    )
    .await
    .unwrap();

    let evaluated = project
        .evaluate(["app"], [], &HashMap::new(), no_host_env)
        .unwrap();
    assert_eq!(
        evaluated.containers["app"].identity.as_ref().unwrap().home,
        "/home/me"
    );
}

/// A `.yml` can't set a native-only field, whichever binary reads it.
#[tokio::test]
async fn identity_is_rejected_in_compat_mode() {
    let dir = unique_temp_dir();
    let path = dir.join("batect.yml");
    std::fs::write(
        &path,
        "project_name: demo\ncontainers:\n  app:\n    image: alpine\n    identity:\n      \
         home: /home/me\ntasks: {}\n",
    )
    .unwrap();
    let err = load_project(&path, &LoadOutput::default())
        .await
        .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();
    assert!(format!("{err:#}").contains("uses 'identity'"), "{err:#}");
}

/// Each refused pair, written on one container and with `extends` supplying
/// each side, since it is the resolved container that has them.
#[tokio::test]
async fn identity_refuses_what_it_cannot_sit_beside_however_it_got_there() {
    const IDENTITY: &str = "identity = { home = \"/home/me\" }";
    for (other, expected) in [
        ("user = \"app\"", "'user'"),
        ("user = \"app\"\ngroup = \"staff\"", "'user'"),
        ("group = \"staff\"", "'group'"),
        (
            "volumes = [{ type = \"cache\", name = \"c\", container = \"relative\" }]",
            "relative",
        ),
    ] {
        for (parent, child) in [
            (format!("{IDENTITY}\n{other}"), String::new()),
            (IDENTITY.to_string(), other.to_string()),
            (other.to_string(), IDENTITY.to_string()),
        ] {
            let error = load_native_toml(&format!(
                "project_name = \"demo\"\n[containers.base]\nimage = \"alpine\"\n{parent}\n\
                 [containers.app]\nextends = \"base\"\n{child}\n"
            ))
            .await
            .expect_err(other);
            let error = format!("{error:#}");
            assert!(error.contains("'identity'"), "{error}");
            assert!(error.contains(expected), "{error}");
        }
    }
}

/// Only those pairs: `groups` adds to whichever user the container runs as,
/// and an absolute cache is fine.
#[tokio::test]
async fn identity_beside_groups_or_an_absolute_cache_loads() {
    for other in [
        "groups = [\"docker\", 999]",
        "volumes = [{ type = \"cache\", name = \"c\", container = \"/absolute\" }]",
    ] {
        load_native_toml(&format!(
            "project_name = \"demo\"\n[containers.app]\nimage = \"alpine\"\n\
             identity = {{ home = \"/home/me\" }}\n{other}\n"
        ))
        .await
        .unwrap_or_else(|error| panic!("{other}: {error:#}"));
    }
}

/// A child inherits its parent's `identity` whole, and its own replaces it.
#[tokio::test]
async fn identity_is_inherited_through_extends() {
    let project = load_native_toml(
        "project_name = \"demo\"\n[containers.base]\nimage = \"alpine\"\n\
         identity = { home = \"/home/base\" }\n\
         [containers.inherits]\nextends = \"base\"\n\
         [containers.replaces]\nextends = \"base\"\nidentity = { home = \"/home/own\" }\n",
    )
    .await
    .unwrap();

    let home = |name: &str| {
        project.config.containers[name]
            .identity
            .as_ref()
            .unwrap()
            .home
            .clone()
    };
    assert_eq!(home("inherits"), "/home/base");
    assert_eq!(home("replaces"), "/home/own");
}

/// With no home a leading `~` is refused naming the path, and any other path is
/// untouched (#846).
#[test]
fn with_no_home_a_leading_tilde_is_refused_naming_the_path() {
    let _no_home = crate::user::without_home();
    let error = expand_home_directory("~/x").unwrap_err().to_string();
    assert!(
        error.starts_with("'~' in path '~/x' needs a home directory"),
        "{error}"
    );
    assert_eq!(expand_home_directory("a/~").unwrap(), None);
}

/// A native-only field in a `.yml` is refused for being there, before its
/// value is read (ratect#216): a malformed value would otherwise fail on the
/// value, and the reader fixes the value only to be told the field doesn't
/// belong in the file at all.
#[tokio::test]
async fn a_malformed_native_field_in_a_batect_yml_is_refused_as_the_field() {
    for (field, declaration, value_error) in [
        (
            "stop_grace_period",
            "    stop_grace_period: bogus\n",
            "duration",
        ),
        ("ulimits", "    ulimits: nope\n", "sequence"),
    ] {
        let error = load_compat_yaml(&format!(
            "project_name: demo\ncontainers:\n  app:\n    image: alpine\n{declaration}"
        ))
        .await
        .err()
        .unwrap_or_else(|| panic!("'{field}' is native-only"));
        let error = format!("{error:#}");
        assert!(
            error.contains(&format!(
                "The container 'app' uses '{field}', which is a ratect-native field not \
                 supported in Batect-compatible configuration. It is declared in "
            )),
            "{error}"
        );
        assert!(!error.contains(value_error), "{error}");
        assert!(!error.contains("To use it"), "{error}");
    }
}

/// The same under `ratect`, from a `.yml` a `ratect.toml` includes — with the
/// way out that file has.
#[tokio::test]
async fn a_malformed_native_field_in_a_yaml_include_of_a_toml_root_is_refused_as_the_field() {
    let (path, result) = load_native_including(
        "frag.yml",
        "containers:\n  app:\n    image: alpine\n    stop_grace_period: bogus\n",
    )
    .await;
    let error = format!("{:#}", result.expect_err("refused"));
    assert!(
        error.contains("The container 'app' uses 'stop_grace_period'"),
        "{error}"
    );
    assert!(error.contains(&format!("{path:?}")), "{error}");
    assert!(!error.contains("duration"), "{error}");
    assert!(
        error.ends_with("To use it, move that container into a TOML file."),
        "{error}"
    );
}

/// Presence, not value: Batect refuses a key it doesn't know whatever it is
/// set to, so a `run_to_completion` turned off is as unloadable there as one
/// turned on — under either binary.
#[tokio::test]
async fn run_to_completion_false_is_refused_in_a_yml() {
    const CONTAINER: &str =
        "containers:\n  app:\n    image: alpine\n    run_to_completion: false\n";
    let compat = load_compat_yaml(&format!("project_name: demo\n{CONTAINER}")).await;
    let (_, native) = load_native_including("frag.yml", CONTAINER).await;
    for result in [compat, native] {
        let error = format!("{:#}", result.expect_err("refused"));
        assert!(error.contains("uses 'run_to_completion'"), "{error}");
    }
}

/// The scan reads only a container's own fields and its volume and
/// setup-command entries: `labels`, `environment` and `build_args` are the
/// user's own names, so one spelled like a native field is no such field.
#[tokio::test]
async fn a_free_form_key_named_like_a_native_field_still_loads() {
    let keys = ["extends", "scope", "run_in", "identity", "user"];
    let entries = |indent: &str| {
        keys.iter()
            .map(|key| format!("{indent}{key}: x\n"))
            .collect::<String>()
    };
    let yaml = format!(
        "project_name: demo\ncontainers:\n  app:\n    image: alpine\n    labels:\n{labels}    \
         environment:\n{environment}  built:\n    build_directory: .\n    build_args:\n\
         {build_args}tasks: {{}}\n",
        labels = entries("      "),
        environment = entries("      "),
        build_args = entries("      "),
    );
    let project = load_compat_yaml(&yaml)
        .await
        .expect("a free-form key is not a field");
    assert!(project.config.containers.contains_key("built"));
}

/// Of several offenders, the first the file declares is reported — not the
/// first in some fixed list of fields — which is what the reader meets
/// first reading down the file (decisions/0014).
#[tokio::test]
async fn of_several_native_fields_the_first_declared_is_reported() {
    let error = load_compat_yaml(
        "project_name: demo\ncontainers:\n  first:\n    image: alpine\n    network_mode: host\n  \
         second:\n    image: alpine\n    extends: first\n",
    )
    .await
    .expect_err("refused");
    let error = format!("{error:#}");
    assert!(
        error.contains("The container 'first' uses 'network_mode'"),
        "{error}"
    );
}

/// A merge key copies its mapping's entries into the container before the
/// scan reads it, so a native field supplied through one is refused too.
#[tokio::test]
async fn a_native_field_supplied_through_a_merge_key_is_refused() {
    let error = load_compat_yaml(
        "project_name: demo\n.base: &base\n  stop_signal: SIGINT\ncontainers:\n  app:\n    \
         <<: *base\n    image: alpine\n",
    )
    .await
    .expect_err("refused");
    assert!(
        format!("{error:#}").contains("The container 'app' uses 'stop_signal'"),
        "{error:#}"
    );
}

/// A `ratect.toml` whose `services` section is `services`, with containers
/// `api` and `db` and a task using neither.
fn toml_with_services(services: &str) -> String {
    format!(
        r#"
project_name = "shop"

[containers.api]
image = "alpine:3.18"

[containers.db]
image = "alpine:3.18"

[tasks.t]
run = {{ container = "api" }}

{services}
"#
    )
}

#[tokio::test]
async fn a_service_group_loads_with_its_defaults() {
    let project = load_native_toml(&toml_with_services(
        "[services.stack]\ncontainers = [\"api\", \"db\"]\n",
    ))
    .await
    .unwrap();

    assert_eq!(
        project.config.services["stack"],
        ServiceGroup {
            containers: vec!["api".to_string(), "db".to_string()],
            exit_condition: ExitCondition::AllStopped,
            exit_code_from: ExitCodeRule::FirstNonZero,
        }
    );
}

#[tokio::test]
async fn a_service_group_reads_each_exit_condition_and_exit_code_rule() {
    for (written, condition, rule) in [
        (
            "exit_condition = \"any_stopped\"\nexit_code_from = \"first_to_exit\"",
            ExitCondition::AnyStopped,
            ExitCodeRule::FirstToExit,
        ),
        (
            "exit_condition = \"all_stopped\"\nexit_code_from = { container = \"db\" }",
            ExitCondition::AllStopped,
            ExitCodeRule::Container("db".to_string()),
        ),
        (
            "exit_code_from = \"first_non_zero\"",
            ExitCondition::AllStopped,
            ExitCodeRule::FirstNonZero,
        ),
    ] {
        let project = load_native_toml(&toml_with_services(&format!(
            "[services.stack]\ncontainers = [\"api\", \"db\"]\n{written}\n"
        )))
        .await
        .unwrap();

        let group = &project.config.services["stack"];
        assert_eq!(
            (group.exit_condition, &group.exit_code_from),
            (condition, &rule)
        );
    }
}

#[tokio::test]
async fn a_service_group_is_refused_for_each_bad_membership() {
    for (written, expected) in [
        (
            "containers = []",
            "The service group 'stack' has no containers.",
        ),
        (
            "containers = [\"api\", \"cache\"]",
            "The container 'cache' referenced by service group 'stack' does not exist.",
        ),
        (
            "containers = [\"api\", \"api\"]",
            "The service group 'stack' lists the container 'api' more than once.",
        ),
        (
            "containers = [\"api\"]\nexit_code_from = { container = \"db\" }",
            "The service group 'stack' takes its exit code from the container 'db', which is \
             not one of its containers.",
        ),
    ] {
        let error = load_native_toml(&toml_with_services(&format!(
            "[services.stack]\n{written}\n"
        )))
        .await
        .unwrap_err();

        assert_eq!(format!("{error:#}"), expected, "for {written}");
    }
}

#[tokio::test]
async fn a_service_group_name_has_the_container_name_rule() {
    let error = load_native_toml(&toml_with_services(
        "[services.Stack]\ncontainers = [\"api\"]\n",
    ))
    .await
    .unwrap_err();

    assert!(
        format!("{error:#}").contains(
            "Invalid service group name 'Stack'. Service group names must contain only \
             lowercase letters"
        ),
        "{error:#}"
    );
}

#[tokio::test]
async fn services_are_refused_in_a_batect_format_file() {
    let error = load_compat_yaml(
        "project_name: shop\ncontainers:\n  api:\n    image: alpine:3.18\n\
         tasks:\n  t:\n    run:\n      container: api\n\
         services:\n  stack:\n    containers: [api]\n",
    )
    .await
    .unwrap_err();

    assert!(
        format!("{error:#}").contains(
            "declares 'services', which only a native ratect.toml can do: a Batect-format \
             (YAML) file keeps Batect's own fields."
        ),
        "{error:#}"
    );

    let (fragment, result) = load_native_including(
        "more.yml",
        "containers:\n  app:\n    image: alpine:3.18\nservices:\n  stack:\n    containers: [app]\n",
    )
    .await;
    let error = format!("{:#}", result.unwrap_err());
    assert!(
        error.contains("declares 'services', which only a native ratect.toml can do")
            && error.contains(&fragment.display().to_string()),
        "{error}"
    );
}

#[tokio::test]
async fn service_groups_merge_across_toml_files_and_refuse_a_duplicate() {
    let (_, result) = load_native_including(
        "more.toml",
        "[containers.app]\nimage = \"alpine:3.18\"\n\n\
         [services.stack]\ncontainers = [\"app\"]\n",
    )
    .await;
    assert_eq!(result.unwrap().config.services["stack"].containers, ["app"]);

    let dir = unique_temp_dir();
    std::fs::write(
        dir.join("more.toml"),
        "[services.stack]\ncontainers = [\"api\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ratect.toml"),
        "project_name = \"shop\"\ninclude = [{ path = \"more.toml\" }]\n\n\
         [containers.api]\nimage = \"alpine:3.18\"\n\n\
         [tasks.t]\nrun = { container = \"api\" }\n\n\
         [services.stack]\ncontainers = [\"api\"]\n",
    )
    .unwrap();
    let error = load_project_native(
        &dir.join("ratect.toml"),
        running_0_12(),
        &LoadOutput::default(),
    )
    .await
    .unwrap_err();
    std::fs::remove_dir_all(&dir).ok();

    assert!(
        format!("{error:#}").contains("The service group 'stack' is defined in multiple files"),
        "{error:#}"
    );
}
