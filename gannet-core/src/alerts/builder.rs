use std::collections::BTreeSet;

use serde_json::Value;

use super::data::{Alert, Kind, Source, Test};
use super::text::{capitalize, duration, json, repr};
use super::{Settings, TimeText};

const SAMPLE_ROWS: usize = 25;

pub(super) enum Inline {
    Text(String),
    Bold(String),
    Italic(String),
    Icon(&'static str),
    Code(String),
    Link {
        text: String,
        url: String,
    },
    Mention(String),
    Line(Line),
}

pub(super) struct Line {
    pub inlines: Vec<Inline>,
    pub sep: &'static str,
}

pub(super) struct Fact {
    pub title: String,
    pub value: Line,
    pub primary: bool,
}

pub(super) enum Block {
    Header(String),
    Code(String),
    Divider,
    Lines(Vec<Line>),
    Facts(Vec<Fact>),
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<Value>>,
    },
}

#[derive(Clone, Copy)]
pub(super) enum Color {
    Red,
    Yellow,
}

pub struct Body {
    pub(super) blocks: Vec<Block>,
    pub(super) color: Option<Color>,
}

mod icon {
    pub const RED_TRIANGLE: &str = "🔺";
    pub const X: &str = "❌";
    pub const WARNING: &str = "⚠️";
    pub const EXCLAMATION: &str = "❗";
    pub const MAGNIFYING_GLASS: &str = "🔎";
    pub const HAMMER_AND_WRENCH: &str = "🛠️";
    pub const INFO: &str = "ℹ️";
    pub const LINK: &str = "🔗";
}

fn line(inlines: Vec<Inline>) -> Line {
    Line { inlines, sep: " " }
}

fn plain(text: impl Into<String>) -> Line {
    line(vec![Inline::Text(text.into())])
}

fn heading(text: &str) -> Block {
    Block::Lines(vec![line(vec![Inline::Bold(text.into())])])
}

fn icon_heading(icon: &'static str, text: &str) -> Block {
    Block::Lines(vec![line(vec![Inline::Icon(icon), Inline::Bold(text.into())])])
}

fn fact(title: &str, value: Line, primary: bool) -> Fact {
    Fact {
        title: title.into(),
        value,
        primary,
    }
}

fn names(names: &[String]) -> Line {
    Line {
        inlines: names.iter().cloned().map(Inline::Mention).collect(),
        sep: ", ",
    }
}

fn summary(entries: Vec<(Option<&'static str>, &str, String)>) -> Line {
    let mut inlines = Vec::new();
    for (icon, title, value) in entries {
        if value.is_empty() {
            continue;
        }
        if !inlines.is_empty() {
            inlines.push(Inline::Text("|".into()));
        }
        inlines.extend(icon.map(Inline::Icon));
        inlines.push(Inline::Bold(title.into()));
        inlines.push(Inline::Text(value));
    }
    line(inlines)
}

fn status_name(status: &str) -> String {
    match status {
        "fail" => "Failure".into(),
        "warn" => "Warning".into(),
        "error" => "Error".into(),
        "runtime error" => "Runtime Error".into(),
        other => capitalize(other),
    }
}

fn status_color(status: &str) -> Option<Color> {
    match status {
        "fail" | "error" | "runtime error" => Some(Color::Red),
        "warn" => Some(Color::Yellow),
        _ => None,
    }
}

fn finished(mut blocks: Vec<Block>, status: &str) -> Body {
    if matches!(blocks.last(), Some(Block::Divider)) {
        blocks.pop();
    }
    Body {
        blocks,
        color: status_color(status),
    }
}

pub fn health_check(now: &str) -> Body {
    let text = "Gannet monitor ran successfully";
    Body {
        blocks: vec![
            Block::Header(text.into()),
            Block::Lines(vec![plain(format!("{text} on {now}"))]),
        ],
        color: None,
    }
}

pub fn error_messages(errors: &[(String, String)]) -> Body {
    const SHOWN: usize = 10;
    let mut blocks = vec![Block::Header("Error messages".into())];
    for (name, message) in errors.iter().take(SHOWN) {
        blocks.push(heading(name));
        blocks.push(Block::Code(message.trim().to_owned()));
    }
    if errors.len() > SHOWN {
        let more = format!("{} more are in dbt's own output.", errors.len() - SHOWN);
        blocks.push(Block::Lines(vec![line(vec![Inline::Italic(more)])]));
    }
    finished(blocks, "error")
}

pub(super) fn single(alert: &Alert, settings: &Settings, time: TimeText) -> Body {
    let schema_change = matches!(&alert.kind, Kind::Test(test) if test.test_type == "schema_change");
    let title = match schema_change {
        true => alert.summary(),
        false => format!("{}: {}", status_name(&alert.status), alert.summary()),
    };
    let mut blocks = vec![Block::Header(title), subtitle(alert, settings, time), Block::Divider];
    let details = match &alert.kind {
        Kind::Test(test) => Details {
            table: alert.table_full_name(),
            column: test.column_name.clone(),
            description: alert.test_description(test),
            ..Details::default()
        },
        Kind::Model(model) => Details {
            path: model.original_path.clone(),
            ..Details::default()
        },
        Kind::Source(source) => Details {
            path: source.path.clone(),
            description: source.description.clone(),
            ..Details::default()
        },
    };
    let details = Details {
        tags: alert.tags.clone(),
        owners: alert.owners.clone(),
        subscribers: alert.subscribers.clone(),
        ..details
    };
    let details = details.blocks(|field| alert.shows(field));
    if !details.is_empty() {
        blocks.extend(details);
        blocks.push(Block::Divider);
    }
    match &alert.kind {
        Kind::Test(test) => test_result(&mut blocks, alert, test, settings),
        Kind::Model(model) => {
            if let Some(message) = model.message.as_deref().filter(|text| !text.is_empty()) {
                result_message(&mut blocks, alert, message);
            }
            if model.materialization.as_deref() != Some("snapshot") {
                let kind = model.materialization.clone().filter(|kind| !kind.is_empty());
                let mut facts: Vec<Fact> = kind
                    .map(|kind| fact("Materialization", plain(kind), false))
                    .into_iter()
                    .collect();
                let full_refresh = if model.full_refresh { "Yes" } else { "No" };
                facts.push(fact("Full Refresh", plain(full_refresh), false));
                blocks.push(Block::Facts(facts));
            }
        }
        Kind::Source(source) => source_result(&mut blocks, alert, source, time),
    }
    finished(blocks, &alert.status)
}

fn subtitle(alert: &Alert, settings: &Settings, time: TimeText) -> Block {
    let mut entries = vec![
        (None, alert.label(), alert.concise_name()),
        (None, "Env:", settings.env.clone().unwrap_or_default()),
        (None, "Status:", alert.status.clone()),
        (None, "Time:", time(alert.detected_at, true).trim().to_owned()),
    ];
    let orchestrator = alert.orchestrator.as_deref().unwrap_or("orchestrator");
    let mut link = alert.job_run_url.as_ref().map(|url| {
        [
            Inline::Icon(icon::LINK),
            Inline::Link {
                text: format!("View in {orchestrator}"),
                url: url.clone(),
            },
        ]
    });
    let mut lines = Vec::new();
    if let Some(job) = &alert.job_name {
        let job = format!("{job} (via {orchestrator})");
        match link.take() {
            Some(link) => {
                let mut inlines = vec![Inline::Bold("Job:".into()), Inline::Text(format!("{job} | "))];
                inlines.extend(link);
                lines.push(line(inlines));
            }
            None => entries.push((None, "Job:", job)),
        }
    }
    let interval = alert.suppression_interval(settings);
    if interval != 0.0 {
        entries.push((None, "Suppression interval:", interval.to_string()));
    }
    lines.push(summary(entries));
    if let Some(link) = link {
        lines.push(line(link.into()));
    }
    Block::Lines(lines)
}

#[derive(Default)]
struct Details {
    table: String,
    column: Option<String>,
    tags: Vec<String>,
    owners: Vec<String>,
    subscribers: Vec<String>,
    description: Option<String>,
    path: Option<String>,
}

impl Details {
    fn blocks(self, shows: impl Fn(&str) -> bool) -> Vec<Block> {
        let description = self.description.filter(|text| !text.is_empty());
        let path = self.path.filter(|text| !text.is_empty());
        if self.table.is_empty()
            && self.column.is_none()
            && self.tags.is_empty()
            && self.owners.is_empty()
            && self.subscribers.is_empty()
            && description.is_none()
            && path.is_none()
        {
            return Vec::new();
        }
        let or_none = |list: &[String], text: Line, none: &str| match list.is_empty() {
            true => line(vec![Inline::Italic(none.into())]),
            false => text,
        };
        let mut facts = Vec::new();
        if !self.table.is_empty() && shows("table") {
            facts.push(fact("Table", plain(self.table), true));
        }
        if let Some(column) = self.column
            && shows("column")
        {
            facts.push(fact("Column", plain(column), false));
        }
        if shows("tags") {
            let tags = or_none(&self.tags, plain(self.tags.join(", ")), "No tags");
            facts.push(fact("Tags", tags, false));
        }
        if shows("owners") {
            let owners = or_none(&self.owners, names(&self.owners), "No owners");
            facts.push(fact("Owners", owners, false));
        }
        if shows("subscribers") {
            let subscribers = or_none(&self.subscribers, names(&self.subscribers), "No subscribers");
            facts.push(fact("Subscribers", subscribers, false));
        }
        if let Some(description) = description
            && shows("description")
        {
            facts.push(fact("Description", plain(description), true));
        }
        if let Some(path) = path {
            facts.push(fact("Path", line(vec![Inline::Code(path)]), true));
        }
        vec![icon_heading(icon::INFO, "Details"), Block::Facts(facts)]
    }
}

fn result_message(blocks: &mut Vec<Block>, alert: &Alert, message: &str) {
    if alert.shows("result_message") {
        blocks.push(heading("Result Message"));
        blocks.push(Block::Code(message.trim().to_owned()));
    }
}

fn test_result(blocks: &mut Vec<Block>, alert: &Alert, test: &Test, settings: &Settings) {
    if let Some(message) = &test.results_description {
        result_message(blocks, alert, &capitalize(message));
    }
    let anomaly = test.test_type == "anomaly_detection";
    let value = (anomaly && !test.other.is_empty()).then_some(&test.other);
    let rows: &[Value] = match anomaly || settings.disable_samples {
        true => &[],
        false => &test.rows_sample,
    };
    if (value.is_some() || !rows.is_empty()) && alert.shows("test_results_sample") {
        blocks.push(icon_heading(icon::MAGNIFYING_GLASS, "Test Results Sample"));
        match value {
            Some(value) => blocks.push(Block::Lines(vec![line(vec![
                Inline::Bold("Anomalous Value:".into()),
                Inline::Text(repr(&Value::Object(value.clone()))),
            ])])),
            None => sample(blocks, rows, settings.sample_columns),
        }
    }
    let query = test
        .results_query
        .as_deref()
        .map(str::trim)
        .filter(|query| !query.is_empty());
    if let Some(query) = query
        && alert.shows("test_query")
    {
        blocks.push(heading("Test Results Query"));
        blocks.push(Block::Code(query.to_owned()));
    }
    if !test.params.is_empty() && alert.shows("test_parameters") {
        blocks.push(icon_heading(icon::HAMMER_AND_WRENCH, "Test Parameters"));
        blocks.push(Block::Code(json(&Value::Object(test.params.clone()))));
    }
}

fn sample(blocks: &mut Vec<Block>, rows: &[Value], columns: usize) {
    let first = rows.first().and_then(Value::as_object);
    let Some(first) = first.filter(|first| first.len() <= columns) else {
        blocks.push(Block::Code(json(&Value::Array(rows.to_vec()))));
        return;
    };
    let headers: Vec<String> = first.keys().cloned().collect();
    let shown = rows.len().min(SAMPLE_ROWS);
    let cells = rows[..shown]
        .iter()
        .map(|row| {
            headers
                .iter()
                .map(|name| row.get(name).cloned().unwrap_or(Value::Null))
                .collect()
        })
        .collect();
    blocks.push(Block::Table { headers, rows: cells });
    if rows.len() > shown {
        let note = format!(
            "Showing {shown} of {} rows ({} omitted to keep the alert size manageable).",
            rows.len(),
            rows.len() - shown
        );
        blocks.push(Block::Lines(vec![line(vec![Inline::Italic(note)])]));
    }
}

fn source_result(blocks: &mut Vec<Block>, alert: &Alert, source: &Source, time: TimeText) {
    result_message(blocks, alert, &source.result_message(alert.detected_at, time));
    let elapsed = match source.seconds_ago {
        Some(seconds) if seconds != 0 => duration(seconds),
        _ => "N/A".into(),
    };
    let mut facts = vec![fact("Time Elapsed", plain(elapsed), false)];
    for (title, at) in [
        ("Last Record At", source.max_loaded_at),
        ("Sampled At", source.snapshotted_at),
    ] {
        facts.extend(at.map(|at| fact(title, plain(time(at, false)), false)));
    }
    blocks.push(Block::Facts(facts));

    let configured = [
        ("Error after", &source.error_after),
        ("Warn after", &source.warn_after),
        ("Filter", &source.filter),
    ];
    let facts: Vec<Fact> = configured
        .into_iter()
        .filter_map(|(title, value)| Some(fact(title, plain(value.clone()?), false)))
        .collect();
    if !facts.is_empty() {
        blocks.push(Block::Facts(facts));
    }
}

struct Group<'a> {
    model_errors: Vec<&'a Alert>,
    failures: Vec<&'a Alert>,
    warnings: Vec<&'a Alert>,
    errors: Vec<&'a Alert>,
}

impl<'a> Group<'a> {
    fn new(alerts: &'a [Alert]) -> Self {
        let mut group = Group {
            model_errors: Vec::new(),
            failures: Vec::new(),
            warnings: Vec::new(),
            errors: Vec::new(),
        };
        for alert in alerts {
            let list = match (&alert.kind, alert.status.as_str()) {
                (Kind::Model(_), _) => &mut group.model_errors,
                (_, "error") => &mut group.errors,
                (_, "warn") => &mut group.warnings,
                _ => &mut group.failures,
            };
            list.push(alert);
        }
        group
    }

    fn status(&self) -> &'static str {
        if !self.model_errors.is_empty() || !self.errors.is_empty() {
            "error"
        } else if !self.failures.is_empty() {
            "failure"
        } else {
            "warn"
        }
    }

    fn blocks(title: &str, env: &Option<String>, group: &Group, details: Vec<Block>) -> Body {
        let status = group.status();
        let count = |list: &[&Alert]| match list.len() {
            0 => String::new(),
            count => count.to_string(),
        };
        let kinds = [
            (icon::X, "Model Errors:", &group.model_errors),
            (icon::RED_TRIANGLE, "Test Failures:", &group.failures),
            (icon::WARNING, "Test Warnings:", &group.warnings),
            (icon::EXCLAMATION, "Test Errors:", &group.errors),
        ];
        let mut counters: Vec<_> = kinds
            .iter()
            .map(|(icon, title, list)| (Some(*icon), *title, count(list)))
            .collect();
        counters.push((None, "Env:", env.clone().unwrap_or_default()));

        let mut blocks = vec![
            Block::Header(format!("{}: {title}", status_name(status))),
            Block::Lines(vec![summary(counters)]),
            Block::Divider,
        ];
        if !details.is_empty() {
            blocks.extend(details);
            blocks.push(Block::Divider);
        }
        let start = blocks.len();
        for (icon, title, alerts) in kinds {
            if !alerts.is_empty() {
                if blocks.len() > start && !matches!(blocks.last(), Some(Block::Divider)) {
                    blocks.push(Block::Divider);
                }
                blocks.push(heading(title.trim_end_matches(':')));
                let bullets = alerts.iter().map(|alert| bullet(icon, alert)).collect();
                blocks.push(Block::Lines(bullets));
            }
        }
        finished(blocks, status)
    }
}

fn bullet(icon: &'static str, alert: &Alert) -> Line {
    let mut inlines = vec![Inline::Bold(alert.summary())];
    if !alert.owners.is_empty() {
        inlines.push(Inline::Text("-".into()));
        inlines.push(Inline::Text("Owners:".into()));
        inlines.push(Inline::Line(names(&alert.owners)));
    }
    Line {
        inlines: vec![
            Inline::Icon(icon),
            Inline::Text(" ".into()),
            Inline::Line(line(inlines)),
        ],
        sep: "",
    }
}

pub(super) fn all_together(alerts: &[Alert], settings: &Settings) -> Body {
    let title = format!("{} issues detected", alerts.len());
    Group::blocks(&title, &settings.env, &Group::new(alerts), Vec::new())
}

pub(super) fn by_table(model: Option<&str>, alerts: &[Alert], settings: &Settings) -> Body {
    let title = match model.and_then(|id| id.splitn(3, '.').last()) {
        Some(model) => format!("{model}: {} issues detected", alerts.len()),
        None => format!("{} Issues detected", alerts.len()),
    };
    let all = |list: fn(&Alert) -> &Vec<String>| {
        let names: BTreeSet<&String> = alerts.iter().flat_map(list).collect();
        names.into_iter().cloned().collect()
    };
    let details = Details {
        tags: all(|alert| &alert.tags),
        owners: all(|alert| &alert.owners),
        subscribers: all(|alert| &alert.subscribers),
        ..Details::default()
    };
    Group::blocks(&title, &settings.env, &Group::new(alerts), details.blocks(|_| true))
}
