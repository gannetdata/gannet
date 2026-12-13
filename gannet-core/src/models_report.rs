use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use serde_json::{Value, json};

use crate::rows::{
    BadRows, Row, bad, list, median, number, optional, quote_non_finite, read_rows, required, take, truthy,
};
use crate::rows::{as_text, dict, flag};
use crate::test_report::Totals;
use crate::times::full_iso;

type Keyed<T> = BTreeMap<String, T>;

#[derive(Debug, Clone, Copy)]
pub struct ModelRows<'a> {
    pub seeds: &'a str,
    pub snapshots: &'a str,
    pub models: &'a str,
    pub sources: &'a str,
    pub exposures: &'a str,
    pub models_runs: &'a str,
    pub test_coverage: &'a str,
    pub depends_on: &'a str,
}

#[derive(Debug, Serialize)]
pub struct ModelsReport {
    pub models: Row,
    pub coverages: Keyed<Coverage>,
    pub model_runs: Vec<ModelRuns>,
    pub model_runs_totals: Keyed<Totals>,
    pub lineage: Lineage,
}

#[derive(Debug, Serialize)]
pub struct Coverage {
    table_tests: i64,
    column_tests: i64,
}

#[derive(Debug, Serialize)]
pub struct ModelRuns {
    pub(crate) unique_id: String,
    schema: Option<String>,
    name: String,
    status: String,
    last_exec_time: f64,
    median_exec_time: f64,
    compiled_code: Option<String>,
    /// What dbt said when the last run failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    last_generated_at: String,
    exec_time_change_rate: f64,
    pub(crate) totals: RunTotals,
    runs: Vec<ModelRun>,
}

#[derive(Debug, Serialize)]
pub struct RunTotals {
    pub(crate) errors: u64,
    pub(crate) success: u64,
}

#[derive(Debug, Serialize)]
pub struct ModelRun {
    id: String,
    time_utc: String,
    status: String,
    full_refresh: Option<bool>,
    materialization: Option<String>,
    execution_time: f64,
}

#[derive(Debug, Serialize)]
pub struct Lineage {
    nodes: Vec<LineageNode>,
    edges: Vec<(String, String)>,
}

#[derive(Debug, Serialize)]
pub struct LineageNode {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    sub_type: Option<&'static str>,
}

pub fn models_report(rows: ModelRows) -> Result<ModelsReport, BadRows> {
    let seeds = artifacts(rows.seeds, Kind::Seed)?;
    let snapshots = artifacts(rows.snapshots, Kind::Snapshot)?;
    let models = artifacts(rows.models, Kind::Model)?;
    let sources = artifacts(rows.sources, Kind::Source)?;

    let exposures = artifacts(rows.exposures, Kind::Exposure)?;
    let table_ids: HashSet<&str> = [&seeds, &snapshots, &models, &sources]
        .into_iter()
        .flatten()
        .map(|(id, _)| id.as_str())
        .collect();
    let by_id: Keyed<&Row> = exposures.iter().map(|(id, row)| (id.clone(), row)).collect();
    let shown: HashSet<String> = by_id
        .keys()
        .filter(|id| table_ids.is_empty() || reaches(id, &by_id, &table_ids, &mut HashSet::new()))
        .cloned()
        .collect();

    let exposures = exposures.into_iter().filter(|(id, _)| shown.contains(id));
    let tables: Row = models
        .into_iter()
        .chain(sources)
        .chain(exposures)
        .chain(seeds)
        .chain(snapshots)
        .map(|(id, row)| (id, Value::Object(row)))
        .collect();

    let (model_runs, model_runs_totals) = model_runs(rows.models_runs)?;
    Ok(ModelsReport {
        coverages: coverages(rows.test_coverage)?,
        lineage: lineage(rows.depends_on, &tables)?,
        models: tables,
        model_runs,
        model_runs_totals,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Seed,
    Snapshot,
    Model,
    Source,
    Exposure,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Seed => "seed",
            Kind::Snapshot => "snapshot",
            Kind::Model => "model",
            Kind::Source => "source",
            Kind::Exposure => "exposure",
        }
    }

    fn text_fields(self) -> &'static [(&'static str, bool)] {
        match self {
            Kind::Seed => &[("database_name", false), ("schema_name", true), ("table_name", true)],
            Kind::Snapshot => &[
                ("database_name", false),
                ("schema_name", true),
                ("depends_on_macros", true),
                ("depends_on_nodes", true),
                ("path", true),
                ("patch_path", false),
                ("generated_at", true),
                ("unique_key", false),
                ("incremental_strategy", false),
                ("table_name", true),
            ],
            Kind::Model => &[
                ("database_name", false),
                ("schema_name", true),
                ("table_name", true),
                ("patch_path", false),
            ],
            Kind::Source => &[
                ("source_name", false),
                ("database_name", false),
                ("schema_name", true),
                ("table_name", true),
            ],
            Kind::Exposure => &[("label", false), ("url", false), ("type", false), ("maturity", false)],
        }
    }
}

fn artifacts(json: &str, kind: Kind) -> Result<Vec<(String, Row)>, BadRows> {
    read_rows(json)?.into_iter().map(|row| artifact(row, kind)).collect()
}

fn artifact(mut row: Row, kind: Kind) -> Result<(String, Row), BadRows> {
    let row = &mut row;
    let mut out = Row::new();
    let name = optional(row, "name")?;
    let unique_id = required(row, "unique_id")?;
    let package = optional(row, "package_name")?;
    if !row.contains_key("full_path") {
        return Err(bad("full_path"));
    }
    let full_path = optional(row, "full_path")?.unwrap_or_default().replace('\\', "/");
    let meta = dict(row, "meta")?;

    out.insert("unique_id".into(), unique_id.clone().into());
    out.insert("owners".into(), list(row, "owners")?.into());
    out.insert("tags".into(), list(row, "tags")?.into());
    out.insert("description".into(), optional(row, "description")?.into());
    out.insert("materialization".into(), optional(row, "materialization")?.into());
    for &(field, must) in kind.text_fields() {
        let value = if must {
            Some(required(row, field)?)
        } else {
            optional(row, field)?
        };
        out.insert(field.into(), value.into());
    }
    let text = |out: &Row, key: &str| out.get(key).and_then(Value::as_str).map(str::to_owned);

    let fqn = if kind == Kind::Exposure {
        out.insert("depends_on_nodes".into(), list(row, "depends_on_nodes")?.into());
        out.insert("owner".into(), exposure_owner(take(row, "owner"))?);
        out.insert("raw_queries".into(), raw_queries(take(row, "raw_queries"))?);
        let name = [text(&out, "label"), name.clone()]
            .into_iter()
            .flatten()
            .find(|name| !name.is_empty())
            .unwrap_or_else(|| "N/A".into());
        match meta.get("path").filter(|path| truthy(path)) {
            Some(path) => format!("{}/{name}", as_text(path.clone()).ok_or_else(|| bad("meta.path"))?),
            None => name,
        }
    } else {
        let table = text(&out, "table_name").unwrap_or_default();
        match (text(&out, "database_name"), text(&out, "schema_name")) {
            (Some(database), Some(schema)) => format!("{database}.{schema}.{table}"),
            _ => table,
        }
        .to_lowercase()
    };

    let platform = meta
        .get("platform")
        .filter(|platform| kind == Kind::Exposure && truthy(platform));
    let path = match platform {
        Some(platform) => {
            let platform = platform.as_str().ok_or_else(|| bad("meta.platform"))?;
            format!("{platform}/{fqn}")
        }
        None => {
            let mut parts = vec![
                package.clone().ok_or_else(|| bad("package_name"))?,
                format!("{}s", kind.name()),
            ];
            parts.extend(full_path.split('/').skip(1).map(str::to_owned));
            parts.join("/")
        }
    };

    out.insert("model_name".into(), name.clone().ok_or_else(|| bad("name"))?.into());
    out.insert("name".into(), name.into());
    out.insert("package_name".into(), package.into());
    out.insert("full_path".into(), full_path.into());
    out.insert("meta".into(), Value::Object(meta));
    out.insert("fqn".into(), fqn.into());
    out.insert("normalized_full_path".into(), path.into());
    out.insert("artifact_type".into(), kind.name().into());
    Ok((unique_id, out))
}

fn exposure_owner(owner: Value) -> Result<Value, BadRows> {
    match owner {
        Value::Null => Ok(Value::Null),
        Value::String(name) => Ok(json!({ "name": name, "email": null })),
        Value::Object(mut owner) => Ok(json!({
            "name": optional(&mut owner, "name")?,
            "email": optional(&mut owner, "email")?,
        })),
        _ => Err(bad("owner")),
    }
}

fn raw_queries(queries: Value) -> Result<Value, BadRows> {
    if !truthy(&queries) {
        return Ok(Value::Null);
    }
    let text = queries.as_str().ok_or_else(|| bad("raw_queries"))?;
    let queries: Option<Vec<String>> = serde_json::from_str(text).map_err(|_| bad("raw_queries"))?;
    Ok(queries.into())
}

fn reaches<'a>(id: &str, exposures: &'a Keyed<&Row>, tables: &HashSet<&str>, visited: &mut HashSet<&'a str>) -> bool {
    let depends_on = exposures.get(id).and_then(|exposure| exposure.get("depends_on_nodes"));
    for dep in depends_on
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if visited.contains(dep) {
            continue;
        }
        if tables.contains(dep) {
            return true;
        }
        if let Some((dep, _)) = exposures.get_key_value(dep) {
            visited.insert(dep);
            let found = reaches(dep, exposures, tables, visited);
            visited.remove(dep.as_str());
            if found {
                return true;
            }
        }
    }
    false
}

struct RunRow {
    invocation_id: String,
    name: String,
    schema: Option<String>,
    status: String,
    execution_time: f64,
    compiled_code: Option<String>,
    message: Option<String>,
    full_refresh: Option<bool>,
    materialization: Option<String>,
    generated_at: String,
}

fn model_runs(json: &str) -> Result<(Vec<ModelRuns>, Keyed<Totals>), BadRows> {
    let mut models: Vec<(String, Vec<RunRow>)> = Vec::new();
    let mut index = HashMap::new();
    for mut row in read_rows(json)? {
        let row = &mut row;
        let id = required(row, "unique_id")?;
        let run = RunRow {
            invocation_id: required(row, "invocation_id")?,
            name: required(row, "name")?,
            schema: optional(row, "schema")?,
            status: required(row, "status")?,
            execution_time: number(row, "execution_time")?.ok_or_else(|| bad("execution_time"))?,
            compiled_code: optional(row, "compiled_code")?,
            message: optional(row, "message")?,
            full_refresh: flag(row, "full_refresh")?,
            materialization: optional(row, "materialization")?,
            generated_at: full_iso(&required(row, "generated_at")?),
        };
        let at = *index.entry(id.clone()).or_insert_with(|| {
            models.push((id, Vec::new()));
            models.len() - 1
        });
        models[at].1.push(run);
    }

    let mut all_runs = Vec::new();
    let mut all_totals = Keyed::new();
    for (unique_id, rows) in models {
        let errors = rows
            .iter()
            .filter(|run| matches!(run.status.as_str(), "error" | "fail"))
            .count() as u64;
        let success = rows.iter().filter(|run| run.status == "success").count() as u64;
        let median = median(
            rows.iter()
                .filter(|run| run.status.to_lowercase() == "success")
                .map(|run| run.execution_time)
                .collect(),
        );
        let Some(last) = rows.iter().max_by(|a, b| a.generated_at.cmp(&b.generated_at)) else {
            continue;
        };
        let change = if median != 0.0 {
            (last.execution_time / median - 1.0) * 100.0
        } else {
            0.0
        };
        all_totals.insert(
            unique_id.clone(),
            Totals {
                errors,
                warnings: 0,
                passed: success,
                failures: 0,
            },
        );
        all_runs.push(ModelRuns {
            unique_id,
            schema: last.schema.clone(),
            name: last.name.clone(),
            status: last.status.clone(),
            last_exec_time: last.execution_time,
            median_exec_time: median,
            compiled_code: last.compiled_code.clone(),
            message: matches!(last.status.as_str(), "error" | "fail")
                .then(|| last.message.clone())
                .flatten(),
            last_generated_at: last.generated_at.clone(),
            exec_time_change_rate: change,
            totals: RunTotals { errors, success },
            runs: rows
                .iter()
                .map(|run| ModelRun {
                    id: run.invocation_id.clone(),
                    time_utc: full_iso(&run.generated_at),
                    status: run.status.clone(),
                    full_refresh: run.full_refresh,
                    materialization: run.materialization.clone(),
                    execution_time: run.execution_time,
                })
                .collect(),
        });
    }
    Ok((all_runs, all_totals))
}

fn coverages(json: &str) -> Result<Keyed<Coverage>, BadRows> {
    let mut coverages = Keyed::new();
    for mut row in read_rows(json)? {
        let row = &mut row;
        let mut count = |key: &str| -> Result<i64, BadRows> {
            if !row.contains_key(key) {
                return Ok(0);
            }
            Ok(number(row, key)?.ok_or_else(|| bad(key))? as i64)
        };
        let coverage = Coverage {
            table_tests: count("table_tests")?,
            column_tests: count("column_tests")?,
        };
        if let Some(model) = optional(row, "model_unique_id")? {
            coverages.insert(model, coverage);
        }
    }
    Ok(coverages)
}

struct Dependencies {
    unique_id: String,
    kind: String,
    materialization: Option<String>,
    depends_on: Vec<String>,
}

fn lineage(json: &str, tables: &Row) -> Result<Lineage, BadRows> {
    let mut rows = Vec::new();
    for mut row in read_rows(json)? {
        let row = &mut row;
        let depends_on = take(row, "depends_on_nodes");
        let depends_on: Vec<Option<String>> = match depends_on.as_str() {
            Some(text) if !text.is_empty() => serde_json::from_str(&quote_non_finite(text))?,
            _ if truthy(&depends_on) => return Err(bad("depends_on_nodes")),
            _ => Vec::new(),
        };
        rows.push(Dependencies {
            unique_id: required(row, "unique_id")?,
            kind: required(row, "type")?,
            materialization: optional(row, "materialization")?,
            depends_on: depends_on.into_iter().flatten().collect(),
        });
    }
    let by_id: HashMap<&str, &Dependencies> = rows.iter().map(|row| (row.unique_id.as_str(), row)).collect();

    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut seen = HashSet::new();
    for row in rows.iter().filter(|row| !is_ephemeral(row)) {
        if !["snapshot", "seed", "model", "source", "exposure"].contains(&row.kind.as_str()) {
            return Err(bad("type"));
        }
        if !tables.contains_key(&row.unique_id) {
            continue;
        }
        let mut depends_on = Vec::new();
        through_ephemeral(row, &by_id, &mut HashSet::new(), &mut depends_on);
        for dep in depends_on.into_iter().filter(|dep| !dep.is_empty()) {
            if seen.insert((row.unique_id.as_str(), dep)) {
                edges.push((row.unique_id.clone(), dep.to_owned()));
            }
        }
        nodes.push(LineageNode {
            id: row.unique_id.clone(),
            kind: row.kind.clone(),
            sub_type: match row.materialization.as_deref() {
                Some("view") => Some("view"),
                Some("table" | "incremental") => Some("table"),
                _ => None,
            },
        });
    }
    Ok(Lineage { nodes, edges })
}

fn is_ephemeral(row: &Dependencies) -> bool {
    row.materialization.as_deref() == Some("ephemeral")
}

fn through_ephemeral<'a>(
    row: &'a Dependencies,
    by_id: &HashMap<&str, &'a Dependencies>,
    passed: &mut HashSet<&'a str>,
    found: &mut Vec<&'a str>,
) {
    for dep in &row.depends_on {
        match by_id.get(dep.as_str()) {
            Some(node) if is_ephemeral(node) => {
                if passed.insert(dep) {
                    through_ephemeral(node, by_id, passed, found);
                }
            }
            _ => found.push(dep),
        }
    }
}
