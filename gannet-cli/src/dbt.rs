use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf, absolute};
use std::process::Command;
use std::{env, fs};

use serde_json::Value;

macro_rules! files {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../dbt_project/", $path)))),*]
    };
}

const HELPER_PROJECT: &[(&str, &str)] = files![
    "dbt_project.yml",
    "macros/adapter_unique_id.sql",
    "models/alerts/alerts_v2.sql",
    "models/update_alerts/update_sent_alerts.sql",
    "models/update_alerts/update_skipped_alerts.sql",
    "macros/alert_rows.sql",
    "macros/alerts/fetchers/get_alerts.sql",
    "macros/alerts/manage/update_sent_alerts.sql",
    "macros/alerts/manage/update_skipped_alerts.sql",
    "macros/alerts/population/model_alerts.sql",
    "macros/alerts/population/populate_alerts_table.sql",
    "macros/alerts/population/source_freshness_alerts.sql",
    "macros/alerts/population/test_alerts.sql",
    "macros/alerts/population/utils/empty_alert_tables.sql",
    "macros/alerts/population/utils/generate_alert_object.sql",
    "macros/get_alerts_time_limit.sql",
    "macros/materializations/nothing.sql",
    "macros/base_queries/current_tests_run_results_query.sql",
    "macros/can_upload_source_freshness.sql",
    "macros/column_lineage_rows.sql",
    "macros/get_columns.sql",
    "macros/get_dbt_models_test_coverage.sql",
    "macros/get_exposures.sql",
    "macros/get_latest_invocation.sql",
    "macros/get_models.sql",
    "macros/get_models_latest_invocation.sql",
    "macros/get_models_latest_invocations_data.sql",
    "macros/get_models_runs.sql",
    "macros/get_nodes_depends_on_nodes.sql",
    "macros/get_result_rows_agate.sql",
    "macros/get_seeds.sql",
    "macros/get_singular_tests.sql",
    "macros/get_snapshots.sql",
    "macros/get_source_freshness_results.sql",
    "macros/get_sources.sql",
    "macros/get_test_last_invocation.sql",
    "macros/get_test_results.sql",
    "macros/get_test_rows_sample.sql",
    "macros/get_tests.sql",
    "macros/overrides/ref.sql",
    "macros/report_rows.sql",
    "macros/source_freshness_batch.sql",
    "macros/test_conn.sql",
    "macros/upload_column_lineage.sql",
    "macros/upload_source_freshness.sql",
    "macros/utils/gn_quote_identifier.sql",
    "macros/utils/normalized_source_freshness_status.sql",
];

const DBT_UTILS: &str = r#"  - package: dbt-labs/dbt_utils
    version: [">=0.8.0", "<0.9.0"]
"#;
/// The Gannet dbt package downloaded when no folder is given: the release this program works with.
const DOWNLOADED: &str = r#"  - git: "https://github.com/gannetdata/dbt-gannet.git"
    revision: v0.1.0
"#;
const NOT_COPIED: &[&str] = &[
    "integration_tests",
    ".github",
    ".git",
    "dbt_packages",
    "target",
    "logs",
];
const START: &str = "--GANNET-ROWS-START--";
const END: &str = "--GANNET-ROWS-END--";

pub struct Dbt {
    program: String,
    work_dir: PathBuf,
    profiles_dir: Option<PathBuf>,
    target: Option<String>,
}

impl Dbt {
    pub fn new(
        program: String,
        work_dir: &Path,
        profiles_dir: Option<&Path>,
        target: Option<String>,
    ) -> Result<Self, Box<dyn Error>> {
        Ok(Dbt {
            program,
            work_dir: absolute(work_dir)?,
            profiles_dir: profiles_dir.map(absolute).transpose()?,
            target,
        })
    }

    /// Sets up the work folder: Gannet's own dbt project, with the Gannet package from `package` or
    /// downloaded.
    pub fn prepare(&self, package: Option<&Path>) -> Result<(), Box<dyn Error>> {
        let package = package.map(absolute).transpose()?;
        if let Some(folder) = package.as_deref().filter(|folder| !folder.join("dbt_project.yml").is_file()) {
            return Err(format!("{} is not a dbt package", folder.display()).into());
        }
        let ours = fs::read_to_string(self.work_dir.join("dbt_project.yml"));
        if ours.is_ok_and(|text| !text.contains("name: \"gannet_cli\"")) {
            return Err(format!(
                "{} holds another dbt project: give an empty --work-dir",
                self.work_dir.display()
            )
            .into());
        }
        for (path, text) in HELPER_PROJECT {
            let path = self.work_dir.join(path);
            fs::create_dir_all(path.parent().unwrap_or(&self.work_dir))?;
            fs::write(path, text)?;
        }
        match package {
            Some(package) => self.use_folder(&package),
            None => self.download(),
        }
    }

    fn use_folder(&self, package: &Path) -> Result<(), Box<dyn Error>> {
        let list = self.work_dir.join("packages.yml");
        let packages = self.work_dir.join("dbt_packages");
        let ready = packages.join("dbt_utils").is_dir()
            && fs::read_to_string(&list).is_ok_and(|old| old.ends_with(DBT_UTILS));
        if !ready {
            fs::write(&list, format!("packages:\n{DBT_UTILS}"))?;
            eprintln!("Installing dbt_utils (first run only)...");
            self.run(&["deps"])?;
        }
        let installed = packages.join("gannet");
        if installed.exists() {
            fs::remove_dir_all(&installed)?;
        }
        copy(package, &installed, NOT_COPIED)?;
        fs::write(&list, packages_yml(package))?;
        self.forget_lock()?;
        Ok(())
    }

    fn download(&self) -> Result<(), Box<dyn Error>> {
        let list = self.work_dir.join("packages.yml");
        let packages = self.work_dir.join("dbt_packages");
        let installed = packages.join("gannet");
        let wanted = format!("packages:\n{DOWNLOADED}{DBT_UTILS}");
        let ready = installed.join("dbt_project.yml").is_file()
            && packages.join("dbt_utils").is_dir()
            && fs::read_to_string(&list).is_ok_and(|old| old == wanted);
        if ready {
            return Ok(());
        }
        if installed.exists() {
            fs::remove_dir_all(&installed)?;
        }
        self.forget_lock()?;
        fs::write(&list, wanted)?;
        eprintln!("Downloading the Gannet dbt package (first run only)...");
        self.run(&["deps"]).map_err(|error| {
            // So that the next run tries again.
            let _ = fs::remove_file(&list);
            format!("{error}\nDownloading the Gannet dbt package needs git and the network. Or give --package.")
        })?;
        Ok(())
    }

    fn forget_lock(&self) -> std::io::Result<()> {
        let lock = self.work_dir.join("package-lock.yml");
        if lock.exists() {
            fs::remove_file(lock)?;
        }
        Ok(())
    }

    pub fn write_helper(&self, path: &str, text: &str) -> std::io::Result<()> {
        fs::write(self.work_dir.join(path), text)
    }

    pub fn run_models(&self, select: &str, vars: &Value) -> Result<(), Box<dyn Error>> {
        let vars = vars.to_string();
        let mut command = vec!["run", "--select", select, "--vars", &vars];
        if let Some(target) = &self.target {
            command.extend(["--target", target]);
        }
        self.run(&command)?;
        Ok(())
    }

    pub fn run_operation(
        &self,
        name: &str,
        args: &Value,
    ) -> Result<HashMap<String, String>, Box<dyn Error>> {
        let args = args.to_string();
        let mut command = vec!["run-operation", name, "--args", &args];
        if let Some(target) = &self.target {
            command.extend(["--target", target]);
        }
        Ok(rows(&self.run(&command)?))
    }

    pub fn report_rows(&self, args: &Value) -> Result<HashMap<String, String>, Box<dyn Error>> {
        let rows = self.run_operation("gannet_cli.report_rows", args)?;
        if !rows.contains_key("target_type") {
            return Err("dbt ran, but its output holds no rows".into());
        }
        Ok(rows)
    }

    pub fn run_in_project(&self, project_dir: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
        let program = Path::new(&self.program);
        let program = match program.components().count() {
            1 => program.to_path_buf(),
            _ => absolute(program)?,
        };
        let project_dir = absolute(project_dir)?;
        let mut command = Command::new(program);
        command.current_dir(&project_dir);
        self.finish(command, args, &project_dir, "your_project")
    }

    pub fn forget_project_output(&self) -> std::io::Result<()> {
        let written = self.work_dir.join("your_project");
        if written.exists() {
            fs::remove_dir_all(written)?;
        }
        Ok(())
    }

    fn run(&self, args: &[&str]) -> Result<String, Box<dyn Error>> {
        self.finish(Command::new(&self.program), args, &self.work_dir, "")
    }

    fn finish(
        &self,
        mut command: Command,
        args: &[&str],
        project_dir: &Path,
        written_to: &str,
    ) -> Result<String, Box<dyn Error>> {
        let written_to = self.work_dir.join(written_to);
        command
            .args(["--log-format", "json"])
            .args(args)
            .arg("--project-dir")
            .arg(project_dir)
            .env("DBT_TARGET_PATH", written_to.join("target"))
            .env("DBT_LOG_PATH", written_to.join("logs"));
        if let Some(folder) = &self.profiles_dir {
            command.arg("--profiles-dir").arg(folder);
        }
        if env::var_os("DBT_SEND_ANONYMOUS_USAGE_STATS").is_none() {
            command.env("DBT_SEND_ANONYMOUS_USAGE_STATS", "False");
        }
        let done = command
            .output()
            .map_err(|error| format!("cannot start {}: {error}", self.program))?;
        let output = String::from_utf8_lossy(&done.stdout).into_owned();
        if !done.status.success() {
            let errors = errors(&output, &String::from_utf8_lossy(&done.stderr));
            return Err(format!("dbt {} failed\n{errors}", args[0]).into());
        }
        Ok(output)
    }
}

fn packages_yml(package: &Path) -> String {
    let package = package
        .to_string_lossy()
        .replace('\\', "/")
        .replace('\'', "''");
    format!("packages:\n  - local: '{package}'\n{DBT_UTILS}")
}

fn copy(from: &Path, to: &Path, left_out: &[&str]) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if !entry.path().is_dir() {
            fs::copy(entry.path(), to.join(name))?;
        } else if !left_out.iter().any(|skipped| name == *skipped) {
            copy(&entry.path(), &to.join(name), &[])?;
        }
    }
    Ok(())
}

fn log_line(line: &str) -> (String, bool) {
    let Ok(log) = serde_json::from_str::<Value>(line) else {
        return (line.to_owned(), false);
    };
    let message = log["info"]["msg"].as_str().or(log["data"]["msg"].as_str());
    let level = log["info"]["level"].as_str().or(log["level"].as_str());
    (
        message.unwrap_or_default().to_owned(),
        level == Some("error"),
    )
}

fn rows(output: &str) -> HashMap<String, String> {
    let mut rows = HashMap::new();
    for line in output.lines().filter(|line| line.contains(START)) {
        let (message, _) = log_line(line);
        let Some((_, rest)) = message.split_once(START) else {
            continue;
        };
        let Some((name, rest)) = rest.split_once("--") else {
            continue;
        };
        if let Some(end) = rest.rfind(END) {
            rows.insert(name.to_owned(), rest[..end].to_owned());
        }
    }
    rows
}

fn errors(output: &str, stderr: &str) -> String {
    let errors: Vec<String> = output
        .lines()
        .map(log_line)
        .filter(|(message, error)| *error && !message.is_empty())
        .map(|(message, _)| message)
        .collect();
    if !errors.is_empty() {
        return errors.join("\n");
    }
    let all: Vec<&str> = output.lines().chain(stderr.lines()).collect();
    all[all.len().saturating_sub(20)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_rows_from_either_dbts_log() {
        let line = |log: Value| log.to_string();
        let output = [
            line(json!({"info": {"msg": "Running", "level": "info"}})),
            line(json!({"info": {"msg": format!("Gannet: {START}get_seeds--[{{\"a\":\"x--y\"}}]{END}")}})),
            line(json!({"data": {"msg": format!("Gannet: {START}target_type--\"duckdb\"{END}")}})),
            format!("12:00:00  Gannet: {START}get_tests--[]{END}"),
        ]
        .join("\n");
        let rows = rows(&output);
        assert_eq!(rows["get_seeds"], r#"[{"a":"x--y"}]"#);
        assert_eq!(rows["target_type"], "\"duckdb\"");
        assert_eq!(rows["get_tests"], "[]");
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn copies_a_package_without_what_is_only_for_its_own_tests() {
        let root = env::temp_dir().join(format!("gannet-copy-{}", std::process::id()));
        let (from, to) = (root.join("from"), root.join("to"));
        for file in [
            "dbt_project.yml",
            "macros/logs/a.sql",
            "logs/dbt.log",
            "integration_tests/b.sql",
        ] {
            let path = from.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        copy(&from, &to, NOT_COPIED).unwrap();
        assert!(to.join("dbt_project.yml").is_file() && to.join("macros/logs/a.sql").is_file());
        assert!(!to.join("logs").exists() && !to.join("integration_tests").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shows_dbts_errors() {
        let output = json!({"info": {"msg": "no such table", "level": "error"}}).to_string();
        assert_eq!(errors(&output, ""), "no such table");
        assert_eq!(errors("plain", "broken"), "plain\nbroken");
    }

    #[test]
    fn carries_every_file_of_the_helper_project() {
        fn walk(folder: &Path, found: &mut Vec<String>, root: &Path) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, found, root);
                } else if path.extension().is_some_and(|kind| kind == "sql") {
                    let name = path.strip_prefix(root).unwrap();
                    found.push(name.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("dbt_project");
        let mut found = Vec::new();
        walk(&root.join("macros"), &mut found, &root);
        walk(&root.join("models"), &mut found, &root);
        let carried: Vec<&str> = HELPER_PROJECT.iter().map(|(path, _)| *path).collect();
        for path in found {
            assert!(carried.contains(&path.as_str()), "{path} is not carried");
        }
    }
}
