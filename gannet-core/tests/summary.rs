use gannet_core::summary::{SummaryOptions, summary};
use serde_json::{Value, json};

#[test]
fn says_what_is_expected() {
    let cases: Value = serde_json::from_str(include_str!("fixtures/summary/cases.json")).unwrap();
    for case in cases.as_array().unwrap() {
        let options = &case["options"];
        let text = |key: &str| options[key].as_str().map(str::to_owned);
        let run = match case["run"].as_str() {
            Some(id) => json!([{ "invocation_id": id }]),
            None => json!([]),
        };
        let got = summary(
            &case["rows"].to_string(),
            &run.to_string(),
            &SummaryOptions {
                days_back: options["days_back"].as_u64().map_or(7, |days| days as u32),
                env: text("env").unwrap_or_else(|| "dev".into()),
                project_name: text("project_name"),
                selector: text("selector"),
                include_description: options["include_description"] == json!(true),
                report_url: text("report_url"),
            },
        )
        .unwrap();
        assert_eq!(got, case["expected"], "{}", case["name"]);
    }
}
