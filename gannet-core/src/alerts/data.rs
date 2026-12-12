use std::collections::BTreeSet;

use chrono::NaiveDateTime;
use serde_json::Value;

use super::text::title;
use super::{Settings, TimeText};
use crate::rows::{BadRows, Row, bad, dict, flag, optional, quote_non_finite, required, take, truthy};
use crate::times::to_utc;

pub(super) struct Alert {
    pub id: String,
    pub class_id: String,
    pub row_time: NaiveDateTime,
    pub detected_at: NaiveDateTime,
    pub status: String,
    pub model_unique_id: Option<String>,
    pub database_name: Option<String>,
    pub schema_name: Option<String>,
    pub tags: Vec<String>,
    pub owners: Vec<String>,
    pub subscribers: Vec<String>,
    pub meta: Row,
    pub job_name: Option<String>,
    pub orchestrator: Option<String>,
    pub job_run_url: Option<String>,
    pub kind: Kind,
}

pub(super) enum Kind {
    Test(Box<Test>),
    Model(Model),
    Source(Box<Source>),
}

pub(super) struct Test {
    pub table_name: Option<String>,
    pub column_name: Option<String>,
    pub test_type: String,
    pub sub_type: String,
    pub test_name: String,
    pub short_name: Option<String>,
    pub description: Option<String>,
    pub results_description: Option<String>,
    pub results_query: Option<String>,
    pub rows_sample: Vec<Value>,
    pub other: Row,
    pub params: Row,
}

pub(super) struct Model {
    pub alias: String,
    pub original_path: Option<String>,
    pub materialization: Option<String>,
    pub message: Option<String>,
    pub full_refresh: bool,
}

pub(super) struct Source {
    pub source_name: Option<String>,
    pub identifier: Option<String>,
    pub original_status: Option<String>,
    pub path: Option<String>,
    pub error: Option<String>,
    pub error_after: Option<String>,
    pub warn_after: Option<String>,
    pub filter: Option<String>,
    pub description: Option<String>,
    pub snapshotted_at: Option<NaiveDateTime>,
    pub max_loaded_at: Option<NaiveDateTime>,
    pub seconds_ago: Option<i64>,
}

pub(super) fn read(mut row: Row, now: NaiveDateTime) -> Result<Alert, BadRows> {
    let kind = required(&mut row, "type")?;
    let row_time = time(&mut row, "detected_at")?.unwrap_or(now);
    let id = required(&mut row, "id")?;
    let class_id = required(&mut row, "alert_class_id")?;
    let mut data: Row = match take(&mut row, "data") {
        Value::Object(data) => data,
        Value::String(text) => serde_json::from_str(&quote_non_finite(&text))?,
        _ => return Err(bad("data")),
    };

    let model_meta = flattened(dict(&mut data, "model_meta")?);
    let test_meta = match kind.as_str() {
        "test" => flattened(dict(&mut data, "test_meta")?),
        _ => Row::new(),
    };
    let metas = [&model_meta, &test_meta];
    let mut owners = names(&take(&mut data, "owners"));
    owners.extend(meta_names(&metas, "owner"));
    let subscribers = meta_names(&metas, "subscribers");
    let tags = names(&take(&mut data, "tags"));
    let detected_at = time(&mut data, "detected_at")?.unwrap_or(row_time);
    let status = required(&mut data, "status")?;
    let model_unique_id = optional(&mut data, "model_unique_id")?;
    let database_name = optional(&mut data, "database_name")?;
    let schema_name = optional(&mut data, "schema_name")?;
    let job_name = text(&mut data, "job_name")?;
    let orchestrator = text(&mut data, "orchestrator")?;
    let job_run_url = text(&mut data, "job_run_url")?;
    let mut meta = model_meta;
    meta.extend(test_meta);

    let kind = match kind.as_str() {
        "test" => Kind::Test(Box::new(test(&mut data)?)),
        "model" => Kind::Model(Model {
            alias: required(&mut data, "alias")?,
            original_path: optional(&mut data, "original_path")?,
            materialization: optional(&mut data, "materialization")?,
            message: optional(&mut data, "message")?,
            full_refresh: flag(&mut data, "full_refresh")?.unwrap_or(false),
        }),
        "source_freshness" => Kind::Source(Box::new(source(&mut data)?)),
        _ => return Err(bad("type")),
    };
    Ok(Alert {
        id,
        class_id,
        row_time,
        detected_at,
        status,
        model_unique_id,
        database_name,
        schema_name,
        tags: tags.into_iter().collect(),
        owners: owners.into_iter().collect(),
        subscribers: subscribers.into_iter().collect(),
        meta,
        job_name,
        orchestrator,
        job_run_url,
        kind,
    })
}

fn test(data: &mut Row) -> Result<Test, BadRows> {
    let rows_sample = match take(data, "test_rows_sample") {
        Value::Array(rows) => rows,
        Value::String(text) => serde_json::from_str(&quote_non_finite(&text)).unwrap_or_default(),
        _ => Vec::new(),
    };
    let other = match take(data, "other") {
        Value::Object(map) => map,
        Value::String(text) => serde_json::from_str(&quote_non_finite(&text)).unwrap_or_default(),
        _ => Row::new(),
    };
    Ok(Test {
        table_name: optional(data, "table_name")?,
        column_name: text(data, "column_name")?,
        test_type: required(data, "test_type")?,
        sub_type: required(data, "test_sub_type")?,
        test_name: required(data, "test_name")?,
        short_name: text(data, "test_short_name")?,
        description: text(data, "test_description")?,
        results_description: text(data, "test_results_description")?,
        results_query: text(data, "test_results_query")?,
        rows_sample,
        other,
        params: dict(data, "test_params")?,
    })
}

fn source(data: &mut Row) -> Result<Source, BadRows> {
    let seconds_ago = match take(data, "max_loaded_at_time_ago_in_s") {
        Value::Number(number) => number.as_f64().map(|seconds| seconds as i64),
        _ => None,
    };
    Ok(Source {
        source_name: optional(data, "source_name")?,
        identifier: optional(data, "identifier")?,
        original_status: optional(data, "original_status")?,
        path: text(data, "path")?,
        error: text(data, "error")?,
        error_after: text(data, "error_after")?,
        warn_after: text(data, "warn_after")?,
        filter: text(data, "filter")?,
        description: text(data, "freshness_description")?,
        snapshotted_at: time(data, "snapshotted_at")?,
        max_loaded_at: time(data, "max_loaded_at")?,
        seconds_ago,
    })
}

fn text(row: &mut Row, key: &str) -> Result<Option<String>, BadRows> {
    Ok(optional(row, key)?.filter(|text| !text.is_empty()))
}

fn time(row: &mut Row, key: &str) -> Result<Option<NaiveDateTime>, BadRows> {
    match text(row, key)? {
        Some(text) => to_utc(&text).map(Some).ok_or_else(|| bad(key)),
        None => Ok(None),
    }
}

fn flattened(mut meta: Row) -> Row {
    if let Some(Value::Object(config)) = meta.remove("alerts_config") {
        meta.extend(config);
    }
    meta
}

fn names(value: &Value) -> BTreeSet<String> {
    let from_text = |text: &str| -> Vec<String> {
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            Ok(Value::Null) | Err(_) => text.split(',').map(|name| name.trim().to_owned()).collect(),
            Ok(_) => Vec::new(),
        }
    };
    match value {
        Value::String(text) if !text.is_empty() => from_text(text).into_iter().collect(),
        Value::Array(items) => items.iter().filter_map(Value::as_str).flat_map(from_text).collect(),
        _ => BTreeSet::new(),
    }
}

fn meta_names(metas: &[&Row], key: &str) -> BTreeSet<String> {
    let found = metas
        .iter()
        .filter_map(|meta| meta.get(key))
        .flat_map(|value| match value {
            Value::Array(items) => items.clone(),
            value => vec![value.clone()],
        });
    names(&Value::Array(found.collect()))
}

impl Alert {
    pub fn resource_type(&self) -> &'static str {
        match self.kind {
            Kind::Test(_) => "test",
            Kind::Model(_) => "model",
            Kind::Source(_) => "source_freshness",
        }
    }

    pub fn label(&self) -> &'static str {
        match &self.kind {
            Kind::Test(_) => "Test:",
            Kind::Model(model) if model.materialization.as_deref() == Some("snapshot") => "Snapshot:",
            Kind::Model(_) => "Model:",
            Kind::Source(_) => "Source:",
        }
    }

    pub fn concise_name(&self) -> String {
        match &self.kind {
            Kind::Test(test) => {
                let name = test.short_name.as_ref().unwrap_or(&test.test_name);
                let sub_type = title(&test.sub_type);
                match sub_type.to_lowercase().as_str() {
                    "generic" | "dimension" | "singular" => name.clone(),
                    _ => format!("{name} - {sub_type}"),
                }
            }
            Kind::Model(model) => model.alias.clone(),
            Kind::Source(source) => format!(
                "{}.{}",
                source.source_name.as_deref().unwrap_or("None"),
                source.identifier.as_deref().unwrap_or("None")
            ),
        }
    }

    pub fn summary(&self) -> String {
        match &self.kind {
            Kind::Test(test) => {
                let mut asset = self.table_full_name();
                if let Some(column) = &test.column_name {
                    asset = format!("{asset}.{column}");
                }
                if test.test_type == "schema_change" {
                    let change = title(&test.sub_type);
                    if asset.is_empty() {
                        change
                    } else {
                        format!("{change} on {asset}")
                    }
                } else if asset.is_empty() {
                    format!("\"{}\" test failed", self.concise_name())
                } else {
                    format!("\"{}\" test failed on {asset}", self.concise_name())
                }
            }
            Kind::Model(model) => match model.materialization.as_deref().filter(|kind| !kind.is_empty()) {
                Some(kind) => format!("dbt failed to build {kind} \"{}\"", model.alias),
                None => format!("dbt failed to build \"{}\"", model.alias),
            },
            Kind::Source(source) => {
                let name = dotted([&self.database_name, &self.schema_name, &source.identifier]);
                if source.is_runtime_error() {
                    format!("Failed to calculate the source freshness of \"{name}\"")
                } else {
                    format!("Freshness exceeded the acceptable times on source \"{name}\"")
                }
            }
        }
    }

    pub fn table_full_name(&self) -> String {
        let table = match &self.kind {
            Kind::Test(test) => &test.table_name,
            _ => &None,
        };
        dotted([&self.database_name, &self.schema_name, table]).to_lowercase()
    }

    pub fn suppression_interval(&self, settings: &Settings) -> f64 {
        let own = self
            .meta
            .get("alert_suppression_interval")
            .and_then(|value| match value {
                Value::Number(number) => number.as_f64(),
                Value::String(text) => text.trim().parse().ok(),
                _ => None,
            });
        match own {
            Some(own) if !settings.override_config => own,
            _ => settings.suppression_interval,
        }
    }

    pub fn groups_by_table(&self, settings: &Settings) -> bool {
        match self.meta.get("slack_group_alerts_by").filter(|value| truthy(value)) {
            Some(own) => own.as_str() == Some("table"),
            None => settings.group_by_table,
        }
    }

    pub fn test_description(&self, test: &Test) -> Option<String> {
        let own = self
            .meta
            .get("description")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty());
        own.map(str::to_owned).or_else(|| test.description.clone())
    }

    pub fn shows(&self, field: &str) -> bool {
        match self.meta.get("alert_fields") {
            Some(Value::Array(fields)) if !fields.is_empty() => fields.iter().any(|name| name.as_str() == Some(field)),
            _ => true,
        }
    }
}

impl Source {
    pub fn is_runtime_error(&self) -> bool {
        self.original_status
            .as_deref()
            .is_some_and(|status| status.eq_ignore_ascii_case("runtime error"))
    }

    pub fn result_message(&self, detected_at: NaiveDateTime, time: TimeText) -> String {
        if self.is_runtime_error() {
            let error = self.error.as_deref().unwrap_or("None");
            return format!("Failed to calculate the source freshness\n```{error}```");
        }
        if let Some(error) = &self.error {
            return error.clone();
        }
        let loaded = self.max_loaded_at.map_or_else(|| "None".into(), |at| time(at, true));
        format!(
            "When the test ran at {}, the most recent record found in the table was {} earlier ({loaded}).",
            time(detected_at, true),
            super::text::time_ago(self.seconds_ago.unwrap_or(0)),
        )
    }
}

fn dotted(parts: [&Option<String>; 3]) -> String {
    let there: Vec<&str> = parts
        .iter()
        .filter_map(|part| part.as_deref())
        .filter(|part| !part.is_empty())
        .collect();
    there.join(".")
}
