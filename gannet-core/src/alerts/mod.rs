mod builder;
mod data;
mod filters;
mod text;
pub mod google_chat;
pub mod slack;

use std::collections::{HashMap, HashSet};

use chrono::NaiveDateTime;
use serde_json::Value;

pub use builder::{Body, error_messages, health_check};
pub use filters::Filters;

use crate::rows::{BadRows, Row, quote_non_finite, read_rows};
use crate::times::to_utc;
use data::{Alert, Kind};

pub type TimeText<'a> = &'a dyn Fn(NaiveDateTime, bool) -> String;

pub struct Settings {
    pub env: Option<String>,
    pub suppression_interval: f64,
    pub override_config: bool,
    pub group_by_table: bool,
    pub group_threshold: usize,
    pub disable_samples: bool,
    pub sample_columns: usize,
    pub filters: Filters,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            env: None,
            suppression_interval: 0.0,
            override_config: false,
            group_by_table: false,
            group_threshold: 100,
            disable_samples: false,
            sample_columns: 4,
            filters: Filters::default(),
        }
    }
}

pub struct Message {
    pub ids: Vec<String>,
    pub channel: Option<String>,
    pub body: Body,
}

pub struct Plan {
    pub skip: Vec<String>,
    pub send: Vec<Message>,
}

pub fn plan(
    pending: &str,
    last_sent: &str,
    settings: &Settings,
    now: NaiveDateTime,
    time: TimeText,
) -> Result<Plan, BadRows> {
    let mut alerts = Vec::new();
    for row in read_rows(pending)? {
        let alert = data::read(row, now)?;
        if settings.filters.matches(&alert) {
            alerts.push(alert);
        }
    }
    let last_sent: HashMap<String, Value> = serde_json::from_str(&quote_non_finite(last_sent))?;

    let mut latest: HashMap<&str, &Alert> = HashMap::new();
    for alert in &alerts {
        let newest = latest.entry(&alert.class_id).or_insert(alert);
        if alert.row_time > newest.row_time {
            *newest = alert;
        }
    }
    let latest: HashSet<String> = latest.values().map(|alert| alert.id.clone()).collect();

    let (mut skip, mut send) = (Vec::new(), Vec::new());
    for alert in alerts {
        let sent = last_sent.get(&alert.class_id).and_then(Value::as_str).and_then(to_utc);
        let quiet = sent.is_some_and(|sent| {
            let hours = (now - sent).num_milliseconds() as f64 / 3_600_000.0;
            hours <= alert.suppression_interval(settings)
        });
        if quiet || !latest.contains(&alert.id) {
            skip.push(alert.id);
        } else {
            send.push(alert);
        }
    }
    Ok(Plan {
        skip,
        send: messages(send, settings, time),
    })
}

pub fn live(rows: &str, settings: &Settings, now: NaiveDateTime, time: TimeText) -> Result<Vec<Message>, BadRows> {
    let mut channels: Vec<(Option<String>, Vec<Alert>)> = Vec::new();
    for row in read_rows(rows)? {
        let alert = data::read(row, now)?;
        if !settings.filters.matches(&alert) {
            continue;
        }
        let channel = channel(&alert.meta, settings);
        match channels.iter_mut().find(|(name, _)| *name == channel) {
            Some((_, alerts)) => alerts.push(alert),
            None => channels.push((channel, vec![alert])),
        }
    }
    let message = |(channel, alerts): (Option<String>, Vec<Alert>)| Message {
        ids: alerts.iter().map(|alert| alert.id.clone()).collect(),
        channel,
        body: match alerts.as_slice() {
            [one] => builder::single(one, settings, time),
            several => builder::all_together(several, settings),
        },
    };
    Ok(channels.into_iter().map(message).collect())
}

fn messages(alerts: Vec<Alert>, settings: &Settings, time: TimeText) -> Vec<Message> {
    if alerts.is_empty() {
        return Vec::new();
    }
    let ids = |alerts: &[Alert]| alerts.iter().map(|alert| alert.id.clone()).collect();
    if alerts.len() >= settings.group_threshold {
        return vec![Message {
            ids: ids(&alerts),
            channel: None,
            body: builder::all_together(&alerts, settings),
        }];
    }
    let mut dated: Vec<(NaiveDateTime, Message)> = Vec::new();
    let mut tables: Vec<(Option<String>, Vec<Alert>)> = Vec::new();
    for alert in alerts {
        if alert.groups_by_table(settings) {
            match tables.iter_mut().find(|(id, _)| *id == alert.model_unique_id) {
                Some((_, table)) => table.push(alert),
                None => tables.push((alert.model_unique_id.clone(), vec![alert])),
            }
        } else {
            let message = Message {
                ids: vec![alert.id.clone()],
                channel: channel(&alert.meta, settings),
                body: builder::single(&alert, settings, time),
            };
            dated.push((alert.detected_at, message));
        }
    }
    for (model, table) in tables {
        let first = table.iter().map(|alert| alert.detected_at).min();
        let message = Message {
            ids: ids(&table),
            channel: table_meta(&table).and_then(|meta| channel(meta, settings)),
            body: builder::by_table(model.as_deref(), &table, settings),
        };
        dated.push((first.unwrap_or(NaiveDateTime::MAX), message));
    }
    dated.sort_by_key(|(detected_at, _)| *detected_at);
    dated.into_iter().map(|(_, message)| message).collect()
}

fn channel(meta: &Row, settings: &Settings) -> Option<String> {
    let own = meta.get("channel").and_then(Value::as_str);
    own.filter(|name| !settings.override_config && !name.is_empty())
        .map(str::to_owned)
}

fn table_meta(table: &[Alert]) -> Option<&Row> {
    let with_meta = || table.iter().filter(|alert| !alert.meta.is_empty());
    with_meta()
        .find(|alert| matches!(alert.kind, Kind::Model(_)))
        .or_else(|| with_meta().next_back())
        .map(|alert| &alert.meta)
}
