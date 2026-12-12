use chrono::FixedOffset;
use gannet_core::test_report::{Shown, test_report};
use serde_json::Value;

const RESULTS: &str = include_str!("fixtures/test_report/get_test_results.json");
const TESTS: &str = include_str!("fixtures/test_report/get_tests.json");
const EXPECTED: &str = include_str!("fixtures/test_report/expected.json");

#[test]
fn gives_what_is_expected() {
    let two_hours_ahead = FixedOffset::east_opt(2 * 3600).unwrap();
    let report = test_report(RESULTS, TESTS, Shown::default(), |_| two_hours_ahead).unwrap();
    let mut report = serde_json::to_value(report).unwrap();
    for test in report["tests"].as_object_mut().unwrap().values_mut() {
        let tags = test["tags"].as_array_mut().unwrap();
        tags.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    }
    let expected: Value = serde_json::from_str(EXPECTED).unwrap();

    for (part, keyed) in expected.as_object().unwrap() {
        let keyed = keyed.as_object().unwrap();
        assert_eq!(
            report[part].as_object().unwrap().len(),
            keyed.len(),
            "number of keys in {part}"
        );
        for (key, value) in keyed {
            assert_eq!(&report[part][key], value, "{part}.{key}");
        }
    }
    assert_eq!(report, expected);
}

#[test]
fn says_what_is_wrong_with_bad_rows() {
    let utc = |_| FixedOffset::east_opt(0).unwrap();
    let error = test_report(r#"[{"test_unique_id": "t"}]"#, "[]", Shown::default(), utc);
    assert!(error.unwrap_err().to_string().contains("gannet_unique_id"));
}
