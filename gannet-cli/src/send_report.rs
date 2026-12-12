use std::error::Error;
use std::fs;
use std::path::Path;

use gannet_core::BadRows;
use serde_json::Value;

use crate::bot::Bot;
use crate::buckets::Buckets;

#[derive(Debug)]
pub struct Options {
    pub token: Option<String>,
    pub channel: Option<String>,
    pub attach: bool,
    pub include_description: bool,
    pub buckets: Buckets,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            token: None,
            channel: None,
            attach: true,
            include_description: false,
            buckets: Buckets::default(),
        }
    }
}

pub struct Ready {
    slack: Option<(Bot, String)>,
    buckets: Buckets,
    attach: bool,
}

pub fn check(options: &Options, has_page: bool) -> Result<Ready, String> {
    let given = |value: &Option<String>| value.clone().filter(|text| !text.is_empty());
    let (token, channel) = (given(&options.token), given(&options.channel));
    let half = token.is_some() != channel.is_some();
    let slack = token.zip(channel).map(|(token, channel)| (Bot::new(&token), channel));
    let buckets = options.buckets.clone();
    if slack.is_none() && !buckets.any() {
        return Err(
            "send-report needs somewhere to send it: --slack-token (or GANNET_SLACK_TOKEN) and \
                    --slack-channel-name, or --s3-bucket-name, --gcs-bucket-name or --azure-container-name."
                .into(),
        );
    }
    buckets.check()?;
    if buckets.any() && !has_page {
        return Err("This build has no report page to upload.".into());
    }
    if slack.is_some() && options.attach && !has_page {
        return Err("This build has no report page to attach: add --disable html_attachment.".into());
    }
    if slack.is_none() && half {
        eprintln!("Slack needs both a token and --slack-channel-name, so nothing is posted there.");
    }
    Ok(Ready {
        slack,
        buckets,
        attach: options.attach,
    })
}

pub fn send(
    ready: Ready,
    page: &Path,
    summary: impl FnOnce(Option<&str>) -> Result<Value, BadRows>,
) -> Result<(), Box<dyn Error>> {
    let link = match ready.buckets.any() {
        true => ready.buckets.upload(page)?,
        false => None,
    };
    if let Some(link) = &link {
        println!("The report: {link}");
    }
    let Some((mut bot, channel)) = ready.slack else {
        return Ok(());
    };
    let channel = bot.post_message(&channel, summary(link.as_deref())?)?.channel;
    println!("Sent the summary of test results to Slack.");
    if ready.attach && link.is_none() {
        let content = fs::read(page).map_err(|error| format!("cannot read {}: {error}", page.display()))?;
        let name = page
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("gannet_report.html");
        bot.upload(&channel, name, &content)?;
        println!("Sent the report to Slack.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_slack_or_a_bucket() {
        let mut options = Options {
            token: Some("xoxb-made-up".into()),
            ..Options::default()
        };
        assert!(check(&options, true).is_err(), "no channel and no bucket");
        options.channel = Some("data".into());
        assert!(check(&options, true).is_ok());
        assert!(check(&options, false).is_err(), "no page to attach");
        options.attach = false;
        assert!(check(&options, false).is_ok());

        let mut options = Options::default();
        options.buckets.set("--s3-bucket-name", "reports").unwrap();
        assert!(check(&options, true).is_ok(), "a bucket alone will do");
        assert!(check(&options, false).is_err(), "no page to upload");
    }
}
