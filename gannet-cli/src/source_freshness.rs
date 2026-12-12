use std::error::Error;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{env, fs};

use serde_json::{Map, Value, json};

use crate::dbt::Dbt;

const BATCH_LIMIT: usize = 12_000;

pub fn upload(dbt: &Dbt, project_dir: &Path, rows_per_insert: usize) -> Result<(), Box<dyn Error>> {
    let file = target_path(project_dir, env::var_os("DBT_TARGET_PATH")).join("sources.json");
    let text = fs::read_to_string(&file).map_err(|error| {
        format!(
            "Could not read {}: {error}. Run `dbt source freshness` before this command.",
            file.display()
        )
    })?;
    let (invocation_id, results) = read(&text)?;

    let batches = batches(&results, rows_per_insert);
    for (index, batch) in batches.iter().enumerate() {
        eprintln!("Uploading source freshness results ({}/{})...", index + 1, batches.len());
        let args = json!({ "results": batch, "invocation_id": invocation_id, "check": index == 0 });
        let logged = dbt.run_operation("gannet_cli.source_freshness_batch", &args)?;
        if index == 0 && logged.get("can_upload_source_freshness").map(String::as_str) != Some("true") {
            return Err(format!(
                "Source freshness for invocation id {invocation_id} were already uploaded."
            )
            .into());
        }
    }
    println!("Uploaded source freshness results successfully.");
    Ok(())
}

fn target_path(project_dir: &Path, from_environment: Option<OsString>) -> PathBuf {
    if let Some(path) = from_environment.filter(|path| !path.is_empty()) {
        return path.into();
    }
    let project = fs::read_to_string(project_dir.join("dbt_project.yml")).unwrap_or_default();
    project_dir.join(configured_target(&project).unwrap_or("target"))
}

fn configured_target(project: &str) -> Option<&str> {
    let value = project.lines().find_map(|line| line.strip_prefix("target-path:"))?.trim();
    let value = match value.chars().next()? {
        quote @ ('"' | '\'') => value[1..].split(quote).next()?,
        _ => value.split(" #").next()?.trim_end(),
    };
    Some(value).filter(|value| !value.is_empty())
}

fn read(text: &str) -> Result<(String, Vec<Value>), String> {
    let file: Value =
        serde_json::from_str(text).map_err(|error| format!("sources.json is not JSON: {error}"))?;
    let invocation_id = file["metadata"]["invocation_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("No invocation id found in sources.json.")?;
    let results = file["results"].as_array().ok_or("sources.json has no results.")?;

    let pick = |from: &Value, names: &[&str]| -> Map<String, Value> {
        let found = names.iter().filter_map(|name| Some((name.to_string(), from.get(name)?.clone())));
        found.collect()
    };
    let results = results
        .iter()
        .map(|result| {
            let mut kept = pick(
                result,
                &[
                    "unique_id",
                    "status",
                    "error",
                    "max_loaded_at",
                    "snapshotted_at",
                    "max_loaded_at_time_ago_in_s",
                    "criteria",
                ],
            );
            if let Some(timing) = result["timing"].as_array() {
                let steps = timing.iter().map(|step| pick(step, &["name", "started_at", "completed_at"]));
                kept.insert("timing".into(), steps.map(Value::Object).collect());
            }
            kept.insert("metadata".into(), json!({ "invocation_id": invocation_id }));
            Value::Object(kept)
        })
        .collect();
    Ok((invocation_id.into(), results))
}

fn batches(results: &[Value], rows: usize) -> Vec<String> {
    let mut batches: Vec<Vec<String>> = vec![Vec::new()];
    let mut length = 0;
    for result in results {
        let text = result.to_string();
        let last = batches.last().map_or(0, Vec::len);
        if last > 0 && (last >= rows.max(1) || length + text.len() > BATCH_LIMIT) {
            batches.push(Vec::new());
            length = 0;
        }
        length += text.len();
        if let Some(batch) = batches.last_mut() {
            batch.push(text);
        }
    }
    batches.into_iter().map(|batch| format!("[{}]", batch.join(","))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_target_folder() {
        assert_eq!(configured_target("name: x\ntarget-path: \"out\" # mine\n"), Some("out"));
        assert_eq!(configured_target("target-path: build/dbt # mine"), Some("build/dbt"));
        assert_eq!(configured_target("models:\n  target-path: no\n"), None);
        let given = target_path(Path::new("project"), Some("elsewhere".into()));
        assert_eq!(given, PathBuf::from("elsewhere"));
        assert_eq!(target_path(Path::new("nowhere"), None), Path::new("nowhere").join("target"));
    }

    #[test]
    fn sends_only_what_the_insert_reads() {
        let (id, results) = read(
            r#"{"metadata": {"invocation_id": "run-1", "env": {"SECRET": "x"}},
                "results": [{"unique_id": "source.a", "status": "pass", "adapter_response": {"big": 1},
                             "thread_id": "t", "timing": [{"name": "execute", "started_at": "s", "extra": 1}]}]}"#,
        )
        .unwrap();
        assert_eq!(id, "run-1");
        assert_eq!(
            results,
            [json!({"unique_id": "source.a", "status": "pass", "metadata": {"invocation_id": "run-1"},
                    "timing": [{"name": "execute", "started_at": "s"}]})]
        );
        assert!(read(r#"{"metadata": {}, "results": []}"#).is_err());
    }

    #[test]
    fn batches_by_number_and_by_length() {
        let results: Vec<Value> = (0..5).map(|n| json!({ "n": n })).collect();
        assert_eq!(batches(&results, 2), [r#"[{"n":0},{"n":1}]"#, r#"[{"n":2},{"n":3}]"#, r#"[{"n":4}]"#]);
        let long = vec![json!({ "error": "x".repeat(7_000) }); 3];
        assert_eq!(batches(&long, 25).len(), 3);
        assert_eq!(batches(&[], 25), ["[]"]);
    }
}
