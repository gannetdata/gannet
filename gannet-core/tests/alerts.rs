use chrono::NaiveDate;
use gannet_core::alerts::{Filters, Settings, google_chat, plan, slack};
use serde_json::{Value, json};

fn settings(options: &Value) -> Settings {
    let words = |key: &str| -> Vec<String> {
        let list = options[key].as_array().cloned().unwrap_or_default();
        list.iter().filter_map(Value::as_str).map(str::to_owned).collect()
    };
    let default = Settings::default();
    Settings {
        env: options["env"].as_str().map(str::to_owned),
        suppression_interval: options["suppression_interval"].as_f64().unwrap_or(0.0),
        override_config: options["override_config"] == json!(true),
        group_by_table: options["group_by"] == json!("table"),
        group_threshold: options["group_threshold"]
            .as_u64()
            .map_or(default.group_threshold, |n| n as usize),
        disable_samples: options["disable_samples"] == json!(true),
        sample_columns: options["sample_columns"]
            .as_u64()
            .map_or(default.sample_columns, |n| n as usize),
        filters: Filters::from_options(&words("filters"), &words("excludes")).unwrap(),
    }
}

#[test]
fn does_what_is_expected() {
    let cases: Value = serde_json::from_str(include_str!("fixtures/alerts/cases.json")).unwrap();
    let now = NaiveDate::from_ymd_opt(2026, 3, 2)
        .unwrap()
        .and_hms_opt(11, 0, 0)
        .unwrap();
    let utc = |at: chrono::NaiveDateTime, zone: bool| {
        let zone = if zone { " UTC" } else { "" };
        format!("{}{zone}", at.format("%Y-%m-%d %H:%M:%S"))
    };
    for case in cases.as_array().unwrap() {
        let name = &case["name"];
        let got = plan(
            &case["pending"].to_string(),
            &case["last_sent"].to_string(),
            &settings(&case["options"]),
            now,
            &utc,
        )
        .unwrap();
        assert_eq!(json!(got.skip), case["expected"]["skip"], "{name}: skipped");

        let expected = case["expected"]["messages"].as_array().unwrap();
        let ids: Vec<_> = got.send.iter().map(|message| json!(message.ids)).collect();
        let expected_ids: Vec<_> = expected.iter().map(|message| message["ids"].clone()).collect();
        assert_eq!(ids, expected_ids, "{name}: messages");

        let mentions = &case["options"]["mentions"];
        for (message, expected) in got.send.iter().zip(expected) {
            let channel = message.channel.as_deref().unwrap_or("data-alerts");
            assert_eq!(channel, expected["channel"], "{name}: {:?}", message.ids);
            let body = slack::format(&message.body, &mut |who| mentions[who].as_str().map(str::to_owned));
            assert_eq!(body, expected["body"], "{name}: {:?}", message.ids);
            let card = google_chat::format(&message.body);
            let widgets = card["cardsV2"][0]["card"]["sections"][0]["widgets"].as_array().unwrap();
            assert!(!widgets.is_empty() && widgets.len() <= 100, "{name}: {:?}", message.ids);
            assert!(card.to_string().len() <= 32_000, "{name}: {:?}", message.ids);
        }
    }
}
