use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};

use crate::rows::{BadRows, Row, bad, flag, optional, read_rows, required, take, truthy};
use crate::times::full_iso;

#[derive(Debug, Default, Serialize)]
pub struct Invocation {
    invocation_id: Option<String>,
    detected_at: Option<String>,
    command: Option<String>,
    selected: Option<String>,
    full_refresh: Option<bool>,
    job_url: Option<String>,
    job_name: Option<String>,
    job_id: Option<String>,
    job_run_id: Option<String>,
    job_run_url: Option<String>,
    orchestrator: Option<String>,
}

impl Invocation {
    pub(crate) fn id(&self) -> Option<&str> {
        self.invocation_id.as_deref().filter(|id| !id.is_empty())
    }
}

pub(crate) fn invocations(json: &str) -> Result<Vec<Invocation>, BadRows> {
    read_rows(json)?.into_iter().map(read).collect()
}

fn read(mut row: Row) -> Result<Invocation, BadRows> {
    let row = &mut row;
    let detected_at = match row.contains_key("detected_at") {
        true => Some(full_iso(&required(row, "detected_at")?)),
        false => None,
    };
    let selected = match row.contains_key("selected") {
        true => Some(selected(take(row, "selected"))?),
        false => None,
    };
    Ok(Invocation {
        invocation_id: optional(row, "invocation_id")?,
        detected_at,
        command: optional(row, "command")?,
        selected,
        full_refresh: flag(row, "full_refresh")?,
        job_url: optional(row, "job_url")?,
        job_name: optional(row, "job_name")?,
        job_id: optional(row, "job_id")?,
        job_run_id: optional(row, "job_run_id")?,
        job_run_url: optional(row, "job_run_url")?,
        orchestrator: optional(row, "orchestrator")?,
    })
}

fn selected(value: Value) -> Result<String, BadRows> {
    let list = match value {
        Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::Null),
        value => value,
    };
    if !truthy(&list) {
        return Ok(String::new());
    }
    let words: Option<Vec<&str>> = list
        .as_array()
        .and_then(|list| list.iter().map(Value::as_str).collect());
    Ok(words.ok_or_else(|| bad("selected"))?.join(" "))
}

pub(crate) fn latest_by_resource(json: &str) -> Result<Row, BadRows> {
    let mut latest = Row::new();
    for mut row in read_rows(json)? {
        let id = required(&mut row, "unique_id")?;
        if !row.contains_key("invocation_id") {
            return Err(bad("invocation_id"));
        }
        latest.insert(id, take(&mut row, "invocation_id"));
    }
    Ok(latest)
}

pub(crate) fn by_job(invocations: &[Invocation]) -> BTreeMap<String, Vec<Value>> {
    let mut jobs = BTreeMap::new();
    for invocation in invocations {
        let name = invocation.job_name.as_deref().filter(|name| !name.is_empty());
        if let Some(job) = name.or(invocation.job_id.as_deref()) {
            jobs.entry(job.to_owned())
                .or_insert_with(Vec::new)
                .push(json!(invocation.invocation_id));
        }
    }
    jobs
}
