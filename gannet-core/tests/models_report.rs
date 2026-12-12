use gannet_core::models_report::{ModelRows, models_report};
use serde_json::Value;

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("fixtures/models_report/", $name, ".json"))
    };
}

const ROWS: ModelRows<'static> = ModelRows {
    seeds: fixture!("get_seeds"),
    snapshots: fixture!("get_snapshots"),
    models: fixture!("get_models"),
    sources: fixture!("get_sources"),
    exposures: fixture!("get_exposures"),
    models_runs: fixture!("get_models_runs"),
    test_coverage: fixture!("get_dbt_models_test_coverage"),
    depends_on: fixture!("get_nodes_depends_on_nodes"),
};

#[test]
fn gives_what_is_expected() {
    let mut report = serde_json::to_value(models_report(ROWS).unwrap()).unwrap();
    let edges = report["lineage"]["edges"].as_array_mut().unwrap();
    edges.sort_by_key(Value::to_string);
    let mut expected: Value = serde_json::from_str(fixture!("expected")).unwrap();
    let edges = expected["lineage"]["edges"].as_array_mut().unwrap();
    edges.sort_by_key(Value::to_string);

    for (id, table) in expected["models"].as_object().unwrap() {
        assert_eq!(&report["models"][id], table, "{id}");
    }
    for part in ["models", "coverages", "model_runs", "model_runs_totals", "lineage"] {
        assert_eq!(report[part], expected[part], "{part}");
    }
    assert_eq!(report, expected);
}
