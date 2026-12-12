use std::error::Error;

use chrono::{Local, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use gannet_core::alerts::{Body, Settings, google_chat, health_check, plan, slack};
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
    pub google_chat: Option<String>,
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
            google_chat: None,
            days_back: 1,
            timezone: None,
            test: false,
            settings: Settings::default(),
        }
    }
}

pub struct Ready {
    pub(crate) chat: Destination,
    pub(crate) zone: Option<Tz>,
}

/// Where the alerts go.
pub(crate) enum Destination {
    SlackWebhook(Webhook),
    SlackBot { bot: Box<Bot>, channel: String },
    GoogleChat(Webhook),
}

impl Destination {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Destination::SlackWebhook(_) | Destination::SlackBot { .. } => "Slack",
            Destination::GoogleChat(_) => "Google Chat",
        }
    }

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
            Destination::SlackWebhook(webhook) => webhook.post(&slack::format(body, &mut |_| None)).map(|()| None),
            Destination::GoogleChat(webhook) => webhook.post(&google_chat::format(body)).map(|()| None),
            Destination::SlackBot { bot, channel: usual } => {
                let channel = reply.as_ref().map_or_else(|| channel.unwrap_or(usual), |reply| &reply.to.channel);
                bot.send_in(channel, body, reply).map(Some)
            }
        }
    }
}

fn destination_of(options: &Options) -> Result<Destination, String> {
    let given = |value: &Option<String>| value.clone().filter(|text| !text.is_empty());
    let (token, webhook) = (given(&options.token), given(&options.webhook));
    if let Some(address) = given(&options.google_chat) {
        if token.is_some() || webhook.is_some() {
            return Err("Both Slack and Google Chat are set up: give only one, to know where to send.".into());
        }
        return Ok(Destination::GoogleChat(Webhook::new("Google Chat", &address)?));
    }
    match (token, webhook) {
        (Some(token), _) => Ok(Destination::SlackBot {
            bot: Box::new(Bot::new(&token)),
            channel: given(&options.channel).ok_or("A Slack token needs a channel: --slack-channel-name.")?,
        }),
        (None, Some(address)) => Ok(Destination::SlackWebhook(Webhook::new("Slack", &address)?)),
        (None, None) => Err("Nowhere to send alerts: give --slack-webhook, --google-chat-webhook, or \
                             --slack-token and --slack-channel-name."
            .into()),
    }
}

pub fn check(options: &Options) -> Result<Ready, String> {
    let chat = destination_of(options)?;
    let zone = match &options.timezone {
        Some(name) => Some(
            name.parse()
                .map_err(|_| format!("{name} is not a time zone, like Europe/London"))?,
        ),
        None => iana_time_zone::get_timezone().ok().and_then(|name| name.parse().ok()),
    };
    Ok(Ready { chat, zone })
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
        match ready.chat.send(message.channel.as_deref(), &message.body) {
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
        ready.chat.send(None, &health_check(&now))?;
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
        let mut slack = Destination::SlackBot {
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
    fn sends_a_card_to_google_chat() {
        let (at, server) = serve(vec![("200 OK", "{}")]);
        let address = format!("{at}/v1/spaces/A/messages?key=k&token=t");
        let options = Options { google_chat: Some(address), ..Options::default() };
        let mut chat = destination_of(&options).unwrap();
        assert_eq!(chat.name(), "Google Chat");
        chat.send(Some("finance"), &health_check("now")).unwrap();
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("POST /v1/spaces/A/messages?key=k&token=t "), "{}", requests[0]);
        assert!(requests[0].contains(r#""cardsV2""#) && requests[0].contains("Gannet monitor ran successfully"));
    }

    #[test]
    fn google_chat_and_slack_are_not_both_taken() {
        let options = Options {
            webhook: Some("https://example.com/hook".into()),
            google_chat: Some("https://example.com/chat".into()),
            ..Options::default()
        };
        assert!(destination_of(&options).is_err());
    }

    #[test]
    fn a_token_wins_over_a_webhook_and_needs_a_channel() {
        let mut options = Options {
            webhook: Some("https://example.com/hook".into()),
            token: Some("xoxb-made-up".into()),
            ..Options::default()
        };
        assert!(destination_of(&options).is_err(), "no channel");
        options.channel = Some("data".into());
        assert!(matches!(destination_of(&options), Ok(Destination::SlackBot { .. })));
        options.token = Some(String::new());
        assert!(matches!(destination_of(&options), Ok(Destination::SlackWebhook(_))));
    }
}
