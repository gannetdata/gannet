use std::error::Error;
use std::path::Path;
use std::time::Instant;
use std::{env, fs};

use chrono::{FixedOffset, Local, NaiveDateTime, Offset, SecondsFormat, TimeZone, Utc};
use gannet_core::models_report::ModelRows;
use gannet_core::report::{About, Env, Rows, report};

fn local_offset(utc: NaiveDateTime) -> FixedOffset {
    Local.offset_from_utc_datetime(&utc).fix()
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let (folder, output, creation_time) = match args.as_slice() {
        [folder, output] => (folder, output, Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false)),
        [folder, output, time] => (folder, output, time.clone()),
        _ => return Err("usage: report <rows folder> <output file> [creation time]".into()),
    };
    let read = |name: &str| fs::read_to_string(Path::new(folder).join(format!("{name}.json")));

    let mut times = Vec::new();
    let mut text = String::new();
    for _ in 0..5 {
        let start = Instant::now();
        let rows = Rows {
            test_results: &read("get_test_results")?,
            tests: &read("get_tests")?,
            singular_tests: &read("get_singular_tests")?,
            source_freshness: &read("get_source_freshness_results")?,
            tables: ModelRows {
                seeds: &read("get_seeds")?,
                snapshots: &read("get_snapshots")?,
                models: &read("get_models")?,
                sources: &read("get_sources")?,
                exposures: &read("get_exposures")?,
                models_runs: &read("get_models_runs")?,
                test_coverage: &read("get_dbt_models_test_coverage")?,
                depends_on: &read("get_nodes_depends_on_nodes")?,
            },
            invocations: &read("get_models_latest_invocations_data")?,
            resources_invocation: &read("get_models_latest_invocation")?,
            test_invocation: "[]",
        };
        let about = About {
            creation_time: creation_time.clone(),
            days_back: 7,
            env: Env {
                project_name: Some("example".into()),
                env: Some("dev".into()),
                warehouse_type: Some("duckdb".into()),
            },
            disable_samples: false,
        };
        text = serde_json::to_string(&report(rows, about, local_offset)?)?;
        times.push(start.elapsed().as_secs_f64());
    }
    fs::write(output, &text)?;
    times.sort_by(f64::total_cmp);
    println!("Rust: {} bytes, median {:.3} s", text.len(), times[2]);
    Ok(())
}
