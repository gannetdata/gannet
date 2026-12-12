use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};

use crate::rows::{BadRows, Row, dict, number, optional, read_rows, required, round_2};
use crate::test_report::Totals;
use crate::times::{LocalOffset, full_iso, local_iso, utc_time};

type Keyed<T> = BTreeMap<String, T>;

#[derive(Debug, Clone, Serialize)]
pub struct Metadata {
    test_unique_id: String,
    database_name: Option<String>,
    schema_name: String,
    table_name: Option<String>,
    column_name: Option<String>,
    test_name: String,
    latest_run_time: String,
    pub(crate) latest_run_status: String,
    model_unique_id: String,
    test_type: String,
    test_sub_type: String,
    description: Option<String>,
    configuration: Value,
    gannet_unique_id: String,
    test_tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    status: String,
    error_message: Option<String>,
    max_loaded_at_time_ago_in_s: Option<f64>,
    max_loaded_at: Option<String>,
    detected_at: String,
}

#[derive(Debug, Serialize)]
pub struct FreshnessResult {
    pub(crate) metadata: Metadata,
    test_results: Outcome,
}

#[derive(Debug, Serialize)]
pub struct FreshnessRun {
    metadata: Metadata,
    pub(crate) test_runs: Invocations,
    test_results: Outcome,
}

#[derive(Debug, Clone, Serialize)]
pub struct Invocations {
    fail_rate: f64,
    totals: Totals,
    pub(crate) invocations: Vec<Invocation>,
    description: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Invocation {
    id: String,
    time_utc: String,
    pub(crate) status: String,
}

struct FreshnessRow {
    unique_id: String,
    invocation_id: String,
    latest: bool,
    metadata: Metadata,
    outcome: Outcome,
}

pub(crate) struct Freshness {
    pub(crate) results: Keyed<Vec<FreshnessResult>>,
    pub(crate) runs: Keyed<Vec<FreshnessRun>>,
}

pub(crate) fn freshness(json: &str, local: LocalOffset) -> Result<Freshness, BadRows> {
    let rows = read_rows(json)?
        .into_iter()
        .map(|row| read(row, local))
        .collect::<Result<Vec<_>, _>>()?;

    let mut runs_of: Keyed<Vec<Invocation>> = Keyed::new();
    for row in &rows {
        let invocation = Invocation {
            id: row.invocation_id.clone(),
            time_utc: full_iso(&row.outcome.detected_at),
            status: row.outcome.status.clone(),
        };
        let runs = runs_of.entry(row.unique_id.clone()).or_default();
        match runs.iter_mut().find(|run| run.id == invocation.id) {
            Some(run) => *run = invocation,
            None => runs.push(invocation),
        }
    }
    let invocations: Keyed<Invocations> = runs_of.into_iter().map(|(id, runs)| (id, summarize(runs))).collect();

    let mut results: Keyed<Vec<FreshnessResult>> = Keyed::new();
    let mut runs: Keyed<Vec<FreshnessRun>> = Keyed::new();
    for row in rows.into_iter().filter(|row| row.latest) {
        results.entry(row.unique_id.clone()).or_default().push(FreshnessResult {
            metadata: row.metadata.clone(),
            test_results: row.outcome.clone(),
        });
        let test_runs = invocations[&row.unique_id].clone();
        runs.entry(row.unique_id).or_default().push(FreshnessRun {
            metadata: row.metadata,
            test_runs,
            test_results: row.outcome,
        });
    }
    Ok(Freshness { results, runs })
}

fn summarize(invocations: Vec<Invocation>) -> Invocations {
    let mut totals = Totals::default();
    invocations.iter().for_each(|run| totals.add(&run.status));
    let fail_rate = (totals.errors + totals.failures) as f64 / invocations.len() as f64;
    let or_no = |count: u64| if count == 0 { "no".to_owned() } else { count.to_string() };
    let description = format!(
        "There were {} failures, {} errors and {} warnings on the last {} source freshness runs.",
        or_no(totals.failures),
        or_no(totals.errors),
        or_no(totals.warnings),
        invocations.len(),
    );
    Invocations {
        fail_rate: round_2(fail_rate),
        totals,
        invocations,
        description,
    }
}

fn read(mut row: Row, local: LocalOffset) -> Result<FreshnessRow, BadRows> {
    let row = &mut row;
    let unique_id = required(row, "unique_id")?;
    let status = required(row, "status")?;
    let generated_at = full_iso(&required(row, "generated_at")?);
    let max_loaded_at = optional(row, "max_loaded_at")?
        .filter(|time| !time.is_empty())
        .map(|time| full_iso(&time));
    let test_type = required(row, "test_type")?;

    let mut limit = |key: &str| -> Result<Value, BadRows> {
        if !row.contains_key(key) {
            return Ok(Value::Null);
        }
        Ok(Value::Object(dict(row, key)?))
    };
    let error_after = limit("error_after")?;
    let warn_after = limit("warn_after")?;

    let metadata = Metadata {
        test_unique_id: unique_id.clone(),
        database_name: optional(row, "database_name")?,
        schema_name: required(row, "schema_name")?,
        table_name: Some(required(row, "table_name")?),
        column_name: None,
        test_name: test_type.clone(),
        latest_run_time: local_iso(utc_time(&generated_at)?, local),
        latest_run_status: status.clone(),
        model_unique_id: unique_id.clone(),
        test_type,
        test_sub_type: required(row, "test_sub_type")?,
        description: optional(row, "freshness_description")?,
        configuration: json!({
            "error_after": error_after,
            "warn_after": warn_after,
            "filter": optional(row, "filter")?,
            "loaded_at_field": optional(row, "loaded_at_field")?,
        }),
        gannet_unique_id: unique_id.clone(),
        test_tags: Vec::new(),
    };
    let outcome = Outcome {
        status,
        error_message: optional(row, "error")?,
        max_loaded_at_time_ago_in_s: number(row, "max_loaded_at_time_ago_in_s")?,
        max_loaded_at,
        detected_at: generated_at,
    };
    Ok(FreshnessRow {
        invocation_id: required(row, "invocation_id")?,
        latest: number(row, "invocations_rank_index")? == Some(1.0),
        unique_id,
        metadata,
        outcome,
    })
}
