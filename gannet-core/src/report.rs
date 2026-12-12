use std::collections::{BTreeMap, HashSet};

use chrono::{FixedOffset, NaiveDateTime};
use serde::Serialize;
use serde_json::Value;

use crate::freshness::{Freshness, FreshnessResult, FreshnessRun, freshness};
use crate::groups::{Asset, groups, singular_tests};
use crate::invocations::{Invocation, by_job, invocations, latest_by_resource};
use crate::models_report::{Coverage, Lineage, ModelRows, ModelRuns, models_report};
use crate::rows::{BadRows, Row};
use crate::test_report::{Shown, Test, TestResult, TestRun, Totals, test_report};
use crate::times::LocalOffset;

type Keyed<T> = BTreeMap<String, T>;

#[derive(Debug, Clone, Copy)]
pub struct Rows<'a> {
    pub test_results: &'a str,
    pub tests: &'a str,
    pub singular_tests: &'a str,
    pub source_freshness: &'a str,
    pub tables: ModelRows<'a>,
    pub invocations: &'a str,
    pub resources_invocation: &'a str,
    pub test_invocation: &'a str,
}

#[derive(Debug, Clone)]
pub struct About {
    pub creation_time: String,
    pub days_back: u32,
    pub env: Env,
    pub disable_samples: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Env {
    pub project_name: Option<String>,
    pub env: Option<String>,
    pub warehouse_type: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Entry<A, B> {
    Test(A),
    Freshness(B),
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub creation_time: String,
    pub days_back: u32,
    pub models: Row,
    pub groups: Value,
    pub invocation: Invocation,
    pub tests: Keyed<Test>,
    pub test_results: Keyed<Vec<Entry<TestResult, FreshnessResult>>>,
    pub test_results_totals: Keyed<Totals>,
    pub test_runs: Keyed<Vec<Entry<TestRun, FreshnessRun>>>,
    pub test_runs_totals: Keyed<Totals>,
    pub coverages: Keyed<Coverage>,
    pub model_runs: Vec<ModelRuns>,
    pub model_runs_totals: Keyed<Totals>,
    pub filters: Filters,
    pub lineage: Lineage,
    pub invocations: Vec<Invocation>,
    pub resources_latest_invocation: Row,
    pub invocations_job_identification: Keyed<Vec<Value>>,
    pub env: Env,
    pub tracking: Option<Value>,
}

#[derive(Debug, Serialize)]
pub struct Filters {
    test_results: Vec<Filter>,
    test_runs: Vec<Filter>,
    model_runs: Vec<Filter>,
}

#[derive(Debug, Serialize)]
pub struct Filter {
    name: &'static str,
    display_name: &'static str,
    model_unique_ids: Vec<String>,
}

pub fn report(
    rows: Rows,
    about: About,
    local_offset: impl Fn(NaiveDateTime) -> FixedOffset,
) -> Result<Report, BadRows> {
    let local: LocalOffset = &local_offset;
    let invocation = invocations(rows.test_invocation)?
        .into_iter()
        .next()
        .unwrap_or_default();
    let shown = Shown {
        invocation: invocation.id(),
        disable_samples: about.disable_samples,
    };
    let tests = test_report(rows.test_results, rows.tests, shown, local)?;
    let Freshness {
        results: freshness_results,
        runs: freshness_runs,
    } = freshness(rows.source_freshness, local)?;
    let tables = models_report(rows.tables)?;

    let mut results_totals = tests.test_results_totals;
    for (key, results) in &freshness_results {
        let totals = results_totals.entry(key.clone()).or_default();
        results
            .iter()
            .for_each(|result| totals.add(&result.metadata.latest_run_status));
    }
    let mut runs_totals = tests.test_runs_totals;
    for (key, runs) in &freshness_runs {
        let totals = runs_totals.entry(key.clone()).or_default();
        let invocations = runs.iter().flat_map(|run| &run.test_runs.invocations);
        invocations.for_each(|invocation| totals.add(&invocation.status));
    }

    let mut assets: Vec<Asset> = tables
        .models
        .iter()
        .map(|(id, entry)| Asset::table(id, entry))
        .collect();
    assets.extend(singular_tests(rows.singular_tests)?);

    let table_ids: Vec<&String> = tables
        .models
        .iter()
        .filter(|(_, entry)| entry.get("artifact_type").and_then(Value::as_str) != Some("exposure"))
        .map(|(id, _)| id)
        .collect();
    let filters = Filters {
        test_results: test_filters(&results_totals, &table_ids),
        test_runs: test_filters(&runs_totals, &table_ids),
        model_runs: model_run_filters(&tables.model_runs),
    };

    let invocations = invocations(rows.invocations)?;
    Ok(Report {
        creation_time: about.creation_time,
        days_back: about.days_back,
        groups: groups(&assets),
        invocation,
        tests: tests.tests,
        test_results: side_by_side(tests.test_results, freshness_results),
        test_results_totals: results_totals,
        test_runs: side_by_side(tests.test_runs, freshness_runs),
        test_runs_totals: runs_totals,
        models: tables.models,
        coverages: tables.coverages,
        model_runs: tables.model_runs,
        model_runs_totals: tables.model_runs_totals,
        filters,
        lineage: tables.lineage,
        invocations_job_identification: by_job(&invocations),
        invocations,
        resources_latest_invocation: latest_by_resource(rows.resources_invocation)?,
        env: about.env,
        tracking: None,
    })
}

fn side_by_side<A, B>(tests: Keyed<Vec<A>>, freshness: Keyed<Vec<B>>) -> Keyed<Vec<Entry<A, B>>> {
    let mut both: Keyed<Vec<Entry<A, B>>> = Keyed::new();
    for (key, entries) in tests {
        both.entry(key)
            .or_default()
            .extend(entries.into_iter().map(Entry::Test));
    }
    for (key, entries) in freshness {
        both.entry(key)
            .or_default()
            .extend(entries.into_iter().map(Entry::Freshness));
    }
    both
}

fn filters(names: &[(&'static str, &'static str)], ids: Vec<Vec<String>>) -> Vec<Filter> {
    names
        .iter()
        .zip(ids)
        .filter(|(_, ids)| !ids.is_empty())
        .map(|(&(name, display_name), mut ids)| {
            let mut seen = HashSet::new();
            ids.retain(|id| seen.insert(id.clone()));
            Filter {
                name,
                display_name,
                model_unique_ids: ids,
            }
        })
        .collect()
}

fn test_filters(totals: &Keyed<Totals>, tables: &[&String]) -> Vec<Filter> {
    let having = |wanted: fn(&Totals) -> bool| -> Vec<String> {
        totals
            .iter()
            .filter(|(_, total)| wanted(total))
            .map(|(key, _)| key.clone())
            .collect()
    };
    let untested = tables
        .iter()
        .filter(|id| !totals.contains_key(**id))
        .map(|id| (*id).clone());
    let mut no_tests: Vec<String> = untested.collect();
    no_tests.extend(having(|t| {
        t.failures == 0 && t.warnings == 0 && t.errors == 0 && t.passed == 0
    }));
    filters(
        &[
            ("failures", "Failures"),
            ("warnings", "Warnings"),
            ("errors", "Errors"),
            ("passed", "Passed"),
            ("no_test", "No Tests"),
        ],
        vec![
            having(|t| t.failures > 0),
            having(|t| t.warnings > 0),
            having(|t| t.errors > 0),
            having(|t| t.passed > 0),
            no_tests,
        ],
    )
}

fn model_run_filters(runs: &[ModelRuns]) -> Vec<Filter> {
    let having = |wanted: fn(&ModelRuns) -> bool| -> Vec<String> {
        runs.iter()
            .filter(|run| wanted(run))
            .map(|run| run.unique_id.clone())
            .collect()
    };
    filters(
        &[
            ("success", "Successful Runs"),
            ("errors", "Failed Runs"),
            ("no_runs", "No Runs"),
        ],
        vec![
            having(|run| run.totals.success > 0),
            having(|run| run.totals.errors > 0),
            having(|run| run.totals.success == 0 && run.totals.errors == 0),
        ],
    )
}
