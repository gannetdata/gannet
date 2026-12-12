use serde_json::{Value, json};

use crate::invocations::invocations;
use crate::rows::{BadRows, Row, dict, number, optional, read_rows, required};

const SECTION_LENGTH: usize = 3000;
const HEADER_LENGTH: usize = 150;
const ATTACHED_BLOCKS: usize = 50;
const PREVIEW_BLOCKS: usize = 5;

pub struct SummaryOptions {
    pub days_back: u32,
    pub env: String,
    pub project_name: Option<String>,
    pub selector: Option<String>,
    pub include_description: bool,
    pub report_url: Option<String>,
}

struct Found {
    table: Option<String>,
    column: Option<String>,
    test_name: String,
    sub_type: String,
    status: String,
    failures: Option<i64>,
    description: Option<String>,
    invocation_id: Option<String>,
    latest: bool,
}

fn read(mut row: Row) -> Result<Found, BadRows> {
    let row = &mut row;
    let dbt_test = required(row, "test_type")? == "dbt_test";
    let failures = number(row, "failures")?.map(|count| count as i64);
    let meta = dict(row, "meta")?;
    let description = meta.get("description").and_then(Value::as_str);
    Ok(Found {
        table: optional(row, "table_name")?.filter(|name| !name.is_empty()),
        column: optional(row, "column_name")?.filter(|name| !name.is_empty()),
        test_name: required(row, "test_name")?,
        sub_type: required(row, "test_sub_type")?,
        status: required(row, "status")?,
        failures: failures.filter(|&count| dbt_test && count != 0),
        description: description.filter(|text| !text.is_empty()).map(str::to_owned),
        invocation_id: optional(row, "invocation_id")?,
        latest: number(row, "invocations_rank_index")? == Some(1.0),
    })
}

pub fn summary(test_results: &str, test_invocation: &str, options: &SummaryOptions) -> Result<Value, BadRows> {
    let run = invocations(test_invocation)?.into_iter().next().unwrap_or_default();
    let mut results = Vec::new();
    for row in read_rows(test_results)? {
        let result = read(row)?;
        let shown = match run.id() {
            Some(id) => result.invocation_id.as_deref() == Some(id),
            None => result.latest,
        };
        if shown {
            results.push(result);
        }
    }

    let project = options.project_name.as_deref().filter(|name| !name.is_empty());
    let context = match project {
        Some(project) => format!("- {project} ({})", options.env),
        None => format!("({})", options.env),
    };
    let title = header(format!(":mag: Monitoring summary {context}"));

    let days = options.days_back;
    let plural = if days > 1 { "s" } else { "" };
    let selector = options.selector.as_ref().map(|text| format!(", {text}"));
    let filtered = format!(
        "_This summary was generated with the following filters - timeframe: {days} day{plural} back{}_",
        selector.unwrap_or_default()
    );
    let count = |status: &str| results.iter().filter(|result| result.status == status).count();
    let fields: Vec<Value> = [
        (":white_check_mark: Passed", "pass"),
        (":small_red_triangle: Failed", "fail"),
        (":exclamation: Errors", "error"),
        (":warning: Warning", "warn"),
        (":fast_forward: Skipped", "skipped"),
    ]
    .iter()
    .map(|(label, status)| markdown(format!("{label}: {}", count(status))))
    .collect();

    let url = options.report_url.as_deref().filter(|url| !url.is_empty());
    let mut attached = vec![section(filtered)];
    if let Some(url) = url {
        attached.push(section(format!("<{url}|View full report> :arrow_upper_right:")));
    }
    attached.push(json!({ "type": "section", "fields": fields }));
    attached.resize(PREVIEW_BLOCKS, section("\t".into()));

    let mut details = Vec::new();
    for (heading, status) in [
        (":small_red_triangle: *Failed tests*", "fail"),
        (":warning: *Warning*", "warn"),
        (":exclamation: *Error*", "error"),
        (":fast_forward: *Skipped*", "skipped"),
    ] {
        let of_status: Vec<&Found> = results.iter().filter(|result| result.status == status).collect();
        if !of_status.is_empty() {
            details.push(section(heading.into()));
            details.push(divider());
            for result in of_status {
                details.extend(detail(result, options.include_description));
            }
        }
    }
    if details.len() <= ATTACHED_BLOCKS - PREVIEW_BLOCKS {
        attached.extend(details);
    } else {
        let (look, end) = match url {
            Some(url) => (format!("<{url}|visit the report>"), "._"),
            None => ("check out the attached report".into(), "_ :point_down:"),
        };
        attached.push(section(format!(
            "_The amount of results exceeded Slack’s limitation. Please {look} to see result’s details{end}"
        )));
    }
    Ok(json!({ "blocks": [title, divider()], "attachments": [{ "blocks": attached }] }))
}

fn detail(result: &Found, include_description: bool) -> Vec<Value> {
    let mut asset = result.table.as_deref().unwrap_or_default().to_lowercase();
    if let Some(column) = &result.column {
        asset = format!("{asset} ({})", column.to_lowercase());
    }
    let mut text = match asset.is_empty() {
        true => String::new(),
        false => format!("*{asset}* | "),
    };
    text.push_str(&result.test_name);
    if result.sub_type != "generic" {
        text = format!("{text} - {}", result.sub_type);
    }
    if let Some(count) = result.failures {
        let plural = if count > 1 { "s" } else { "" };
        text = format!("{text} ({count} result{plural})");
    }
    let mut blocks = vec![section(text)];
    if let Some(description) = result.description.as_ref().filter(|_| include_description) {
        let element = markdown(format!("_Description:_ {description}"));
        blocks.push(json!({ "type": "context", "elements": [element] }));
    }
    blocks
}

fn markdown(text: String) -> Value {
    let length = text.chars().count();
    let text = match length < SECTION_LENGTH {
        true => text,
        false => {
            let start: String = text.chars().take(SECTION_LENGTH - 6).collect();
            let end: String = text.chars().skip(length - 3).collect();
            format!("{start}...{end}")
        }
    };
    json!({ "type": "mrkdwn", "text": text })
}

fn section(text: String) -> Value {
    json!({ "type": "section", "text": markdown(text) })
}

fn divider() -> Value {
    json!({ "type": "divider" })
}

fn header(text: String) -> Value {
    let text = match text.chars().count() > HEADER_LENGTH {
        true => text.chars().take(HEADER_LENGTH - 3).chain("...".chars()).collect(),
        false => text,
    };
    json!({ "type": "header", "text": { "type": "plain_text", "text": text } })
}
