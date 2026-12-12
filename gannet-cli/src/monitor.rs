use std::error::Error;

use chrono::{Local, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use gannet_core::alerts::{Body, Settings, health_check, plan, slack};
use serde_json::{Value, json};

use crate::bot::{Bot, Place, Reply};
use crate::dbt::Dbt;
use crate::tracking::Tracking;
use crate::webhook::Webhook;

const BATCH_IDS: usize = 50;
const BATCH_LENGTH: usize = 12_000;

pub struct Options {
    pub webhook: Option<String>,
    pub token: Option<String>,
    pub channel: Option<String>,
    pub days_back: u32,
    pub timezone: Option<String>,
    pub test: bool,
    pub settings: Settings,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            webhook: None,
            token: None,
            channel: None,
            days_back: 1,
            timezone: None,
            test: false,
            settings: Settings::default(),
        }
    }
}

pub struct Ready {
    pub(crate) slack: Slack,
    pub(crate) zone: Option<Tz>,
}

pub(crate) enum Slack {
    Webhook(Webhook),
    Bot { bot: Box<Bot>, channel: String },
}

impl Slack {
    fn send(&mut self, channel: Option<&str>, body: &Body) -> Result<(), String> {
        self.send_in(channel, body, None).map(drop)
    }

    pub(crate) fn send_in(
        &mut self,
        channel: Option<&str>,
        body: &Body,
        reply: Option<Reply>,
    ) -> Result<Option<Place>, String> {
        match self {
            Slack::Webhook(webhook) => webhook.post(&slack::format(body, &mut |_| None)).map(|()| None),
            Slack::Bot { bot, channel: usual } => {
                let channel = reply.as_ref().map_or_else(|| channel.unwrap_or(usual), |reply| &reply.to.channel);
                bot.send_in(channel, body, reply).map(Some)
            }
        }
    }
}

fn slack_of(options: &Options) -> Result<Slack, String> {
    let given = |value: &Option<String>| value.clone().filter(|text| !text.is_empty());
    match (given(&options.token), given(&options.webhook)) {
        (Some(token), _) => Ok(Slack::Bot {
            bot: Box::new(Bot::new(&token)),
            channel: given(&options.channel).ok_or("A Slack token needs a channel: --slack-channel-name.")?,
        }),
        (None, Some(address)) => Ok(Slack::Webhook(Webhook::new(&address)?)),
        (None, None) => {
            Err("Slack is not set up: give --slack-webhook, or --slack-token and --slack-channel-name.".into())
        }
    }
}

pub fn check(options: &Options) -> Result<Ready, String> {
    let slack = slack_of(options)?;
    let zone = match &options.timezone {
        Some(name) => Some(
            name.parse()
                .map_err(|_| format!("{name} is not a time zone, like Europe/London"))?,
        ),
        None => iana_time_zone::get_timezone().ok().and_then(|name| name.parse().ok()),
    };
    Ok(Ready { slack, zone })
}

pub(crate) fn time_text(zone: Option<Tz>, utc: NaiveDateTime, named: bool) -> String {
    let format = if named {
        "%Y-%m-%d %H:%M:%S %Z"
    } else {
        "%Y-%m-%d %H:%M:%S"
    };
    match zone {
        Some(zone) => zone.from_utc_datetime(&utc).format(format).to_string(),
        None => Local.from_utc_datetime(&utc).format(format).to_string(),
    }
}

pub fn run(
    dbt: &Dbt,
    options: Options,
    mut ready: Ready,
    tracking: &mut Tracking,
) -> Result<(), Box<dyn Error>> {
    eprintln!("Collecting new alerts...");
    let days_back = json!({ "days_back": options.days_back });
    dbt.run_models("gannet_cli.alerts.alerts_v2", &days_back)?;
    let rows = dbt.run_operation("gannet_cli.alert_rows", &days_back)?;
    tracking.dbt_said(&rows);
    let pending = rows
        .get("pending_alerts")
        .ok_or("dbt ran, but its output holds no alerts")?;
    let last_sent = rows.get("last_sent_times").map_or("{}", String::as_str);

    let zone = ready.zone;
    let time = move |utc, named| time_text(zone, utc, named);
    let found = plan(pending, last_sent, &options.settings, Utc::now().naive_utc(), &time)?;
    mark(dbt, "update_skipped_alerts", &found.skip, None)?;

    let (mut sent, mut failed) = (Vec::new(), 0);
    for message in &found.send {
        match ready.slack.send(message.channel.as_deref(), &message.body) {
            Ok(()) => sent.extend(message.ids.iter().cloned()),
            Err(error) => {
                eprintln!("Could not send the alert {}: {error}", message.ids.join(", "));
                failed += 1;
            }
        }
    }
    let now = Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    mark(dbt, "update_sent_alerts", &sent, Some(&now))?;

    if options.test && found.send.is_empty() {
        let now = Local::now().format("%Y-%m-%d %H:%M").to_string();
        ready.slack.send(None, &health_check(&now))?;
        println!("Sent a test message.");
    }
    println!(
        "Alerts sent: {}. Skipped as repeats or still quiet: {}.",
        sent.len(),
        found.skip.len()
    );
    tracking.count("alert_count", found.send.iter().map(|message| message.ids.len()).sum::<usize>());
    tracking.count("sent_alert_count", sent.len());
    tracking.count("success", failed == 0);
    match failed {
        0 => Ok(()),
        _ => Err(format!("{failed} messages could not be sent: they will be tried again next time").into()),
    }
}

fn mark(dbt: &Dbt, model: &str, ids: &[String], sent_at: Option<&str>) -> Result<(), Box<dyn Error>> {
    for batch in batches(ids) {
        let mut vars = json!({ "alert_ids": batch });
        if let Some(sent_at) = sent_at {
            vars["sent_at"] = Value::from(sent_at);
        }
        dbt.run_models(&format!("gannet_cli.update_alerts.{model}"), &vars)?;
    }
    Ok(())
}

fn batches(ids: &[String]) -> Vec<&[String]> {
    let mut batches = Vec::new();
    let (mut start, mut length) = (0, 0);
    for (index, id) in ids.iter().enumerate() {
        if index > start && (index - start == BATCH_IDS || length + id.len() > BATCH_LENGTH) {
            batches.push(&ids[start..index]);
            (start, length) = (index, 0);
        }
        length += id.len();
    }
    if start < ids.len() {
        batches.push(&ids[start..]);
    }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::stand_in::serve;
    use chrono::NaiveDate;

    #[test]
    fn marks_ids_in_batches() {
        let ids: Vec<String> = (0..120).map(|n| n.to_string()).collect();
        let sizes: Vec<usize> = batches(&ids).iter().map(|batch| batch.len()).collect();
        assert_eq!(sizes, [50, 50, 20]);
        assert_eq!(batches(&vec!["x".repeat(7_000); 3]).len(), 3);
        assert!(batches(&[]).is_empty());
    }

    #[test]
    fn writes_times_in_the_zone_asked_for() {
        let noon = NaiveDate::from_ymd_opt(2026, 12, 8)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let cairo = "Africa/Cairo".parse().ok();
        assert_eq!(time_text(cairo, noon, true), "2026-12-08 14:00:00 EET");
        assert_eq!(time_text(cairo, noon, false), "2026-12-08 14:00:00");
        let options = Options {
            webhook: Some("https://example.com/hook".into()),
            timezone: Some("Mars/Olympus".into()),
            ..Options::default()
        };
        assert!(check(&options).is_err());
        assert!(check(&Options::default()).is_err(), "no webhook");
    }

    #[test]
    fn sends_a_token_s_message_where_the_project_says() {
        let ok = ("200 OK", r#"{"ok":true}"#);
        let (api, server) = serve(vec![ok, ok]);
        let mut slack = Slack::Bot {
            bot: Box::new(Bot::at(&api, "SECRET")),
            channel: "usual".into(),
        };
        slack.send(None, &health_check("now")).unwrap();
        slack.send(Some("finance"), &health_check("now")).unwrap();
        let requests = server.join().unwrap();
        assert!(requests[0].contains(r#""channel":"usual""#));
        assert!(requests[1].contains(r#""channel":"finance""#));
    }

    #[test]
    fn a_token_wins_over_a_webhook_and_needs_a_channel() {
        let mut options = Options {
            webhook: Some("https://example.com/hook".into()),
            token: Some("xoxb-made-up".into()),
            ..Options::default()
        };
        assert!(slack_of(&options).is_err(), "no channel");
        options.channel = Some("data".into());
        assert!(matches!(slack_of(&options), Ok(Slack::Bot { .. })));
        options.token = Some(String::new());
        assert!(matches!(slack_of(&options), Ok(Slack::Webhook(_))));
    }
}
