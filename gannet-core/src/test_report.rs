use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{FixedOffset, NaiveDateTime};
use serde::Serialize;
use serde_json::{Value, json};

pub use crate::rows::BadRows;
use crate::rows::round_2;
use crate::rows::{Row, as_text, dict, list, median, number, optional, read_rows, required, take, truthy};
use crate::times::{LocalOffset, full_iso, iso, local_iso, utc_time};

type Keyed<T> = BTreeMap<String, T>;

#[derive(Debug, Serialize)]
pub struct TestReport {
    pub tests: Keyed<Test>,
    pub test_results: Keyed<Vec<TestResult>>,
    pub test_results_totals: Keyed<Totals>,
    pub test_runs: Keyed<Vec<TestRun>>,
    pub test_runs_totals: Keyed<Totals>,
}

#[derive(Debug, Serialize)]
pub struct Test {
    unique_id: String,
    model_unique_id: Option<String>,
    table_unique_id: String,
    database_name: Option<String>,
    schema_name: String,
    table_name: Option<String>,
    column_name: Option<String>,
    name: String,
    display_name: String,
    original_path: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    test_type: Option<String>,
    test_sub_type: Option<String>,
    test_params: Row,
    description: Option<String>,
    configuration: Value,
    tags: Vec<String>,
    normalized_full_path: Option<String>,
    created_at: Option<String>,
    latest_run_time: Option<String>,
    latest_run_time_utc: Option<String>,
    latest_run_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    test_namespace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quality_dimension: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Metadata {
    test_unique_id: String,
    gannet_unique_id: String,
    database_name: Option<String>,
    schema_name: String,
    table_name: Option<String>,
    column_name: Option<String>,
    test_name: String,
    test_display_name: String,
    original_path: String,
    latest_run_time: String,
    latest_run_time_utc: String,
    latest_run_status: String,
    model_unique_id: Option<String>,
    table_unique_id: String,
    test_type: String,
    test_sub_type: String,
    test_query: Option<String>,
    test_params: Row,
    test_created_at: Option<String>,
    description: Option<String>,
    result: ResultText,
    configuration: Value,
    test_tags: Vec<String>,
    normalized_full_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResultText {
    result_description: Option<String>,
    result_query: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestResult {
    metadata: Metadata,
    test_results: Outcome,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Outcome {
    Dbt {
        display_name: String,
        results_sample: Option<Vec<Value>>,
        error_message: Option<String>,
        failed_rows_count: i64,
    },
    Package {
        display_name: String,
        metrics: Option<Value>,
        result_description: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct TestRun {
    metadata: Metadata,
    test_runs: Option<Invocations>,
    median_exec_time: f64,
    last_exec_time: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Invocations {
    fail_rate: f64,
    totals: Totals,
    invocations: Vec<Invocation>,
    description: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Invocation {
    affected_rows: Option<i64>,
    time_utc: String,
    id: String,
    status: String,
    execution_time: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Totals {
    pub(crate) errors: u64,
    pub(crate) warnings: u64,
    pub(crate) passed: u64,
    pub(crate) failures: u64,
}

impl Totals {
    pub(crate) fn add(&mut self, status: &str) {
        match status {
            "error" => self.errors += 1,
            "warn" => self.warnings += 1,
            "fail" => self.failures += 1,
            "pass" => self.passed += 1,
            _ => {}
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Shown<'a> {
    pub invocation: Option<&'a str>,
    pub disable_samples: bool,
}

pub fn test_report(
    test_results_json: &str,
    tests_json: &str,
    shown: Shown,
    local_offset: impl Fn(NaiveDateTime) -> FixedOffset,
) -> Result<TestReport, BadRows> {
    let local: LocalOffset = &local_offset;
    let rows = read_rows(test_results_json)?
        .into_iter()
        .map(ResultRow::read)
        .collect::<Result<Vec<_>, _>>()?;
    let tests = read_rows(tests_json)?
        .into_iter()
        .map(|row| read_test(row, local))
        .map(|test| test.map(|test| (test.unique_id.clone(), test)))
        .collect::<Result<_, _>>()?;

    let test_runs = test_runs(&rows, local)?;
    let test_results = test_results(rows, shown, local)?;

    let test_results_totals = test_results
        .iter()
        .map(|(key, results)| {
            let mut totals = Totals::default();
            results
                .iter()
                .for_each(|result| totals.add(&result.metadata.latest_run_status));
            (key.clone(), totals)
        })
        .collect();
    let test_runs_totals = test_runs
        .iter()
        .filter(|(_, runs)| runs.iter().any(|run| run.test_runs.is_some()))
        .map(|(key, runs)| {
            let mut totals = Totals::default();
            runs.iter()
                .filter_map(|run| run.test_runs.as_ref())
                .flat_map(|runs| &runs.invocations)
                .for_each(|invocation| totals.add(&invocation.status));
            (key.clone(), totals)
        })
        .collect();

    Ok(TestReport {
        tests,
        test_results,
        test_results_totals,
        test_runs,
        test_runs_totals,
    })
}

struct ResultRow {
    invocation_id: Option<String>,
    test_execution_id: Option<String>,
    model_unique_id: Option<String>,
    test_unique_id: String,
    gannet_unique_id: String,
    detected_at: String,
    database_name: Option<String>,
    schema_name: String,
    table_name: Option<String>,
    column_name: Option<String>,
    test_type: String,
    test_sub_type: String,
    results_description: Option<String>,
    test_description: Option<String>,
    original_path: String,
    package_name: Option<String>,
    test_tags: Vec<String>,
    meta: Row,
    results_query: Option<String>,
    test_name: String,
    test_params: Row,
    status: String,
    test_created_at: Option<String>,
    latest: bool,
    sample_data: Value,
    execution_time: Option<f64>,
}

impl ResultRow {
    fn read(mut row: Row) -> Result<ResultRow, BadRows> {
        let row = &mut row;
        Ok(ResultRow {
            invocation_id: optional(row, "invocation_id")?,
            test_execution_id: optional(row, "test_execution_id")?,
            model_unique_id: optional(row, "model_unique_id")?,
            test_unique_id: required(row, "test_unique_id")?,
            gannet_unique_id: required(row, "gannet_unique_id")?,
            detected_at: full_iso(&required(row, "detected_at")?),
            database_name: optional(row, "database_name")?,
            schema_name: required(row, "schema_name")?,
            table_name: optional(row, "table_name")?,
            column_name: optional(row, "column_name")?,
            test_type: required(row, "test_type")?,
            test_sub_type: required(row, "test_sub_type")?,
            results_description: optional(row, "test_results_description")?
                .filter(|text| !text.is_empty())
                .map(|text| text.trim().to_owned()),
            test_description: optional(row, "test_description")?,
            original_path: required(row, "original_path")?,
            package_name: optional(row, "package_name")?,
            test_tags: list(row, "test_tags")?,
            meta: dict(row, "meta")?,
            results_query: optional(row, "test_results_query")?,
            test_name: required(row, "test_name")?,
            test_params: dict(row, "test_params")?,
            status: required(row, "status")?,
            test_created_at: optional(row, "test_created_at")?,
            latest: number(row, "invocations_rank_index")? == Some(1.0),
            sample_data: take(row, "sample_data"),
            execution_time: number(row, "execution_time")?,
        })
    }

    fn metadata(&self, local: LocalOffset) -> Result<Metadata, BadRows> {
        let detected = utc_time(&self.detected_at)?;
        let test_query = self
            .results_query
            .as_deref()
            .filter(|query| !query.is_empty())
            .map(|query| query.trim().to_owned());
        let description = match &self.test_description {
            Some(description) if !description.is_empty() => Some(description.clone()),
            _ => meta_description(&self.meta)?,
        };
        Ok(Metadata {
            test_unique_id: self.test_unique_id.clone(),
            gannet_unique_id: self.gannet_unique_id.clone(),
            database_name: self.database_name.clone(),
            schema_name: self.schema_name.clone(),
            table_name: self.table_name.clone(),
            column_name: self.column_name.clone(),
            test_name: self.test_name.clone(),
            test_display_name: display_name(&self.test_name),
            original_path: self.original_path.clone(),
            latest_run_time: local_iso(detected, local),
            latest_run_time_utc: iso(detected, 0),
            latest_run_status: self.status.clone(),
            model_unique_id: self.model_unique_id.clone(),
            table_unique_id: table_full_name(&self.database_name, &self.schema_name, &self.table_name),
            test_type: self.test_type.clone(),
            test_sub_type: self.test_sub_type.clone(),
            result: ResultText {
                result_description: self.results_description.clone(),
                result_query: test_query.clone(),
            },
            test_query,
            test_params: self.test_params.clone(),
            test_created_at: self.test_created_at.clone(),
            description,
            configuration: configuration(Some(&self.test_type), &self.test_name, &self.test_params)?,
            test_tags: self.test_tags.clone(),
            normalized_full_path: normalized_full_path(&self.package_name, Some(&self.original_path)),
        })
    }

    fn outcome(&self, sample: Value, disable_samples: bool) -> Result<Option<Outcome>, BadRows> {
        let bad_sample = || BadRows(format!("sample_data of {}", self.test_unique_id));
        if self.test_type == "dbt_test" {
            let results_sample = match sample {
                Value::Null => None,
                Value::Array(rows) => Some(rows),
                _ => return Err(bad_sample()),
            };
            let results_sample = results_sample.filter(|_| !disable_samples);
            return Ok(Some(Outcome::Dbt {
                display_name: self.test_name.clone(),
                results_sample,
                error_message: self.results_description.clone(),
                failed_rows_count: failed_rows_count(&self.status, self.results_description.as_deref()),
            }));
        }
        let display_name = display_name(&self.test_sub_type);
        Ok(match self.test_type.as_str() {
            "anomaly_detection" => {
                let mut metrics = match sample {
                    Value::Null => None,
                    metrics @ (Value::Array(_) | Value::Object(_)) => Some(metrics),
                    _ => return Err(bad_sample()),
                };
                if self.test_sub_type != "dimension"
                    && let Some(Value::Array(points)) = &mut metrics
                {
                    points.sort_by(|a, b| end_time(a).cmp(&end_time(b)));
                }
                Some(Outcome::Package {
                    display_name,
                    metrics,
                    result_description: self.results_description.clone(),
                })
            }
            "schema_change" => Some(Outcome::Package {
                display_name: display_name.to_lowercase(),
                metrics: None,
                result_description: self.results_description.clone(),
            }),
            _ => None,
        })
    }
}

fn end_time(point: &Value) -> Option<&str> {
    point.get("end_time").and_then(Value::as_str)
}

fn add<T: Clone>(keyed: &mut Keyed<Vec<T>>, row: &ResultRow, item: T) {
    if let Some(model) = row.model_unique_id.as_ref().filter(|model| !model.is_empty()) {
        keyed.entry(model.clone()).or_default().push(item.clone());
    }
    if row.test_sub_type == "singular" {
        keyed.entry(row.test_unique_id.clone()).or_default().push(item);
    }
}

fn test_results(
    rows: Vec<ResultRow>,
    shown: Shown,
    local: LocalOffset,
) -> Result<Keyed<Vec<TestResult>>, BadRows> {
    let mut keyed = Keyed::new();
    let chosen = |row: &ResultRow| match shown.invocation {
        Some(id) => row.invocation_id.as_deref() == Some(id),
        None => row.latest,
    };
    for mut row in rows.into_iter().filter(chosen) {
        let metadata = row.metadata(local)?;
        let sample = std::mem::take(&mut row.sample_data);
        if let Some(test_results) = row.outcome(sample, shown.disable_samples)? {
            add(&mut keyed, &row, TestResult { metadata, test_results });
        }
    }
    Ok(keyed)
}

fn test_runs(rows: &[ResultRow], local: LocalOffset) -> Result<Keyed<Vec<TestRun>>, BadRows> {
    let invocations = invocations(rows);
    let mut keyed = Keyed::new();
    for row in rows.iter().filter(|row| row.latest) {
        let runs = invocations.get(row.gannet_unique_id.as_str());
        let times = runs
            .into_iter()
            .flat_map(|runs| &runs.invocations)
            .filter(|invocation| invocation.status.to_lowercase() != "error")
            .filter_map(|invocation| invocation.execution_time)
            .collect();
        let run = TestRun {
            metadata: row.metadata(local)?,
            test_runs: runs.cloned(),
            median_exec_time: median(times),
            last_exec_time: row.execution_time,
        };
        add(&mut keyed, row, run);
    }
    Ok(keyed)
}

fn invocations(rows: &[ResultRow]) -> HashMap<&str, Invocations> {
    let mut seen = HashSet::new();
    let mut grouped: HashMap<&str, Vec<Invocation>> = HashMap::new();
    for row in rows {
        let id = row.invocation_id.as_deref().filter(|id| !id.is_empty());
        let Some(id) = id.or(row.test_execution_id.as_deref()) else {
            continue;
        };
        let test = row.gannet_unique_id.as_str();
        if seen.insert((test, id)) {
            grouped.entry(test).or_default().push(Invocation {
                affected_rows: affected_rows(row.results_description.as_deref().unwrap_or("")),
                time_utc: full_iso(&row.detected_at),
                id: id.to_owned(),
                status: row.status.clone(),
                execution_time: row.execution_time,
            });
        }
    }
    grouped
        .into_iter()
        .map(|(test, invocations)| {
            let mut totals = Totals::default();
            invocations.iter().for_each(|invocation| totals.add(&invocation.status));
            let fail_rate = (totals.errors + totals.failures) as f64 / invocations.len() as f64;
            let or_no = |count: u64| if count == 0 { "no".to_owned() } else { count.to_string() };
            let description = format!(
                "There were {} failures, {} errors and {} warnings on the last {} test runs.",
                or_no(totals.failures),
                or_no(totals.errors),
                or_no(totals.warnings),
                totals.errors + totals.warnings + totals.passed + totals.failures,
            );
            let runs = Invocations {
                fail_rate: round_2(fail_rate),
                totals,
                invocations,
                description,
            };
            (test, runs)
        })
        .collect()
}

fn read_test(mut row: Row, local: LocalOffset) -> Result<Test, BadRows> {
    let row = &mut row;
    let name = required(row, "name")?;
    let database_name = optional(row, "database_name")?;
    let schema_name = required(row, "schema_name")?;
    let table_name = optional(row, "table_name")?;
    let original_path = optional(row, "original_path")?;
    let test_type = optional(row, "test_type")?;
    let test_params = dict(row, "test_params")?;
    let latest_run = match optional(row, "latest_run_time")?.filter(|time| !time.is_empty()) {
        Some(time) => Some(utc_time(&time)?),
        None => None,
    };
    let mut tags = list(row, "tags")?;
    tags.extend(list(row, "model_tags")?);
    let mut seen = HashSet::new();
    tags.retain(|tag| seen.insert(tag.clone()));

    Ok(Test {
        unique_id: required(row, "unique_id")?,
        model_unique_id: optional(row, "model_unique_id")?,
        table_unique_id: table_full_name(&database_name, &schema_name, &table_name),
        column_name: optional(row, "column_name")?,
        display_name: display_name(&name),
        kind: required(row, "type")?,
        test_sub_type: optional(row, "test_sub_type")?,
        description: meta_description(&dict(row, "meta")?)?,
        configuration: configuration(test_type.as_deref(), &name, &test_params)?,
        tags,
        normalized_full_path: normalized_full_path(&optional(row, "package_name")?, original_path.as_deref()),
        created_at: optional(row, "created_at")?.filter(|time| !time.is_empty()),
        latest_run_time: latest_run.map(|time| local_iso(time, local)),
        latest_run_time_utc: latest_run.map(|time| iso(time, 0)),
        latest_run_status: optional(row, "latest_run_status")?.filter(|status| !status.is_empty()),
        test_namespace: optional(row, "test_namespace")?.filter(|name| !name.is_empty()),
        quality_dimension: optional(row, "quality_dimension")?.filter(|name| !name.is_empty()),
        database_name,
        schema_name,
        table_name,
        name,
        original_path,
        test_type,
        test_params,
    })
}

fn table_full_name(database: &Option<String>, schema: &str, table: &Option<String>) -> String {
    let Some(table) = table.as_deref().filter(|table| !table.is_empty()) else {
        return String::new();
    };
    [database.as_deref().unwrap_or(""), schema, table]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(".")
        .to_lowercase()
}

fn display_name(name: &str) -> String {
    let mut title = String::with_capacity(name.len());
    let mut in_word = false;
    for letter in name.chars().map(|c| if c == '_' { ' ' } else { c }) {
        let cased = letter.is_lowercase() || letter.is_uppercase();
        match (cased, in_word) {
            (true, true) => title.extend(letter.to_lowercase()),
            (true, false) => title.extend(letter.to_uppercase()),
            (false, _) => title.push(letter),
        }
        in_word = cased;
    }
    title
}

fn configuration(test_type: Option<&str>, name: &str, params: &Row) -> Result<Value, BadRows> {
    let Some(test_type) = test_type else {
        return Ok(json!({}));
    };
    if test_type == "dbt_test" {
        return Ok(json!({ "test_name": name, "test_params": params }));
    }
    let given = |key: &str| params.get(key).filter(|value| truthy(value));
    let bucket = given("time_bucket").and_then(Value::as_object);
    let part = |key: &str| bucket.and_then(|bucket| bucket.get(key)).filter(|value| truthy(value));
    let count = part("count").cloned().unwrap_or(json!(1));
    let plural = match count.as_f64() {
        Some(count) if count > 1.0 => "s",
        Some(_) => "",
        None => return Err(BadRows(format!("time_bucket count of {name}"))),
    };
    let period = part("period").and_then(Value::as_str).unwrap_or("day");
    Ok(json!({
        "test_name": name,
        "timestamp_column": params.get("timestamp_column"),
        "testing_timeframe": format!("{count} {period}{plural}"),
        "anomaly_threshold": given("sensitivity").or(params.get("anomaly_sensitivity")),
    }))
}

fn normalized_full_path(package: &Option<String>, path: Option<&str>) -> Option<String> {
    let path = path.filter(|path| !path.is_empty())?;
    Some(match package.as_deref().filter(|package| !package.is_empty()) {
        Some(package) => format!("{package}/{path}"),
        None => path.to_owned(),
    })
}

fn meta_description(meta: &Row) -> Result<Option<String>, BadRows> {
    match meta.get("description") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => as_text(value.clone())
            .map(Some)
            .ok_or_else(|| BadRows("meta.description is not text".into())),
    }
}

fn affected_rows(description: &str) -> Option<i64> {
    let mut rest = description.strip_prefix("Got")?.chars();
    if !rest.next()?.is_whitespace() {
        return None;
    }
    let rest = rest.as_str();
    let (number, tail) = rest.split_at(rest.find(|c: char| !c.is_ascii_digit())?);
    let mut tail = tail.chars();
    if !tail.next()?.is_whitespace() || !tail.as_str().starts_with("result") {
        return None;
    }
    number.parse().ok()
}

fn failed_rows_count(status: &str, description: Option<&str>) -> i64 {
    let first_number = description.filter(|_| status != "pass").and_then(|text| {
        let digits = &text[text.find(|c: char| c.is_ascii_digit())?..];
        let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
        digits[..end].parse().ok()
    });
    first_number.unwrap_or(-1)
}
