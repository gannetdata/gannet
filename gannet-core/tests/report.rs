use chrono::FixedOffset;
use gannet_core::models_report::ModelRows;
use gannet_core::report::{About, Env, Rows, report};
use serde_json::Value;

macro_rules! fixture {
    ($path:literal) => {
        include_str!(concat!("fixtures/", $path, ".json"))
    };
}

const ROWS: Rows<'static> = Rows {
    test_results: fixture!("test_report/get_test_results"),
    tests: fixture!("test_report/get_tests"),
    singular_tests: fixture!("report/get_singular_tests"),
    source_freshness: fixture!("report/get_source_freshness_results"),
    tables: ModelRows {
        seeds: fixture!("models_report/get_seeds"),
        snapshots: fixture!("models_report/get_snapshots"),
        models: fixture!("models_report/get_models"),
        sources: fixture!("models_report/get_sources"),
        exposures: fixture!("models_report/get_exposures"),
        models_runs: fixture!("models_report/get_models_runs"),
        test_coverage: fixture!("models_report/get_dbt_models_test_coverage"),
        depends_on: fixture!("models_report/get_nodes_depends_on_nodes"),
    },
    invocations: fixture!("report/get_models_latest_invocations_data"),
    resources_invocation: fixture!("report/get_models_latest_invocation"),
    test_invocation: "[]",
};

fn sort(list: &mut Value) {
    list.as_array_mut().unwrap().sort_by_key(Value::to_string);
}

fn unordered(report: &mut Value) {
    for test in report["tests"].as_object_mut().unwrap().values_mut() {
        sort(&mut test["tags"]);
    }
    sort(&mut report["lineage"]["edges"]);
    for group in report["filters"].as_object_mut().unwrap().values_mut() {
        for filter in group.as_array_mut().unwrap() {
            sort(&mut filter["model_unique_ids"]);
        }
    }
}

fn compare(rows: Rows, disable_samples: bool, expected: &str) {
    let about = About {
        creation_time: "2026-12-08T10:00:00+00:00".into(),
        days_back: 7,
        env: Env {
            project_name: Some("shop".into()),
            env: Some("dev".into()),
            warehouse_type: Some("duckdb".into()),
        },
        disable_samples,
    };
    let two_hours_ahead = FixedOffset::east_opt(2 * 3600).unwrap();
    let built = report(rows, about, |_| two_hours_ahead).unwrap();
    let mut built = serde_json::to_value(built).unwrap();
    let mut expected: Value = serde_json::from_str(expected).unwrap();
    unordered(&mut built);
    unordered(&mut expected);

    for (section, value) in expected.as_object().unwrap() {
        assert_eq!(&built[section], value, "{section}");
    }
    assert_eq!(built, expected);
}

#[test]
fn gives_what_is_expected() {
    compare(ROWS, false, fixture!("report/expected"));
}

#[test]
fn gives_one_chosen_run_and_no_sample_rows() {
    let rows = Rows {
        test_invocation: fixture!("report/get_test_last_invocation"),
        ..ROWS
    };
    compare(rows, true, fixture!("report/expected_chosen"));
}
