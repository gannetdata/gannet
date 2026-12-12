use serde_json::Value;

use crate::http::{Pace, agent, patiently};

/// An incoming webhook, of Slack or of Google Chat.
pub struct Webhook {
    service: &'static str,
    address: String,
    agent: ureq::Agent,
    pace: Pace,
}

impl Webhook {
    pub fn new(service: &'static str, address: &str) -> Result<Self, String> {
        if !address.starts_with("https://") && !address.starts_with("http://") {
            return Err(format!("the {service} webhook must be an address that starts with https://"));
        }
        Ok(Webhook {
            service,
            address: address.to_owned(),
            agent: agent(),
            pace: Pace::default(),
        })
    }

    pub fn post(&mut self, message: &Value) -> Result<(), String> {
        let body = message.to_string();
        let answer = patiently(|| {
            self.pace.wait();
            self.agent
                .post(&self.address)
                .header("Content-Type", "application/json; charset=utf-8")
                .send(body.as_str())
        });
        let service = self.service;
        let mut answer =
            answer.map_err(|error| format!("could not reach {service}: {}", self.hidden(&error.to_string())))?;
        let status = answer.status().as_u16();
        if status == 200 {
            return Ok(());
        }
        let reason = answer.body_mut().read_to_string().unwrap_or_default();
        let reason: String = self.hidden(&reason).chars().take(400).collect();
        Err(format!("{service} answered {status} {reason}"))
    }

    fn hidden(&self, text: &str) -> String {
        let mut text = text.replace(&self.address, "<webhook>");
        // Google's key and token are in the query: hide them even where only a part of the address is shown.
        let query = self.address.split_once('?').map_or("", |(_, query)| query);
        for (_, value) in query.split('&').filter_map(|pair| pair.split_once('=')) {
            if value.len() > 8 {
                text = text.replace(value, "<secret>");
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::stand_in::serve;
    use serde_json::json;

    #[test]
    fn tries_again_when_told_to_slow_down() {
        let (at, server) = serve(vec![("429 Too Many Requests\r\nRetry-After: 0", ""), ("200 OK", "ok")]);
        let mut webhook = Webhook::new("Slack", &format!("{at}/services/SECRET")).unwrap();
        webhook.post(&json!({ "blocks": [] })).unwrap();
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[1].ends_with(r#"{"blocks":[]}"#));
    }

    #[test]
    fn says_why_without_the_address() {
        let (at, server) = serve(vec![("404 Not Found", "no")]);
        let address = format!("{at}/services/SECRET");
        let mut webhook = Webhook::new("Slack", &address).unwrap();
        let error = webhook.post(&json!({})).unwrap_err();
        server.join().unwrap();
        assert_eq!(error, "Slack answered 404 no");
        assert!(!webhook.hidden(&format!("bad url {address}")).contains("SECRET"));
        assert!(Webhook::new("Slack", "hooks.slack.com/x").is_err());
    }

    #[test]
    fn hides_googles_key_and_token_on_their_own() {
        let address = "https://chat.googleapis.com/v1/spaces/A/messages?key=MADE-UP-KEY&token=MADE-UP-TOKEN";
        let webhook = Webhook::new("Google Chat", address).unwrap();
        let said = webhook.hidden("no such token: MADE-UP-TOKEN (key MADE-UP-KEY)");
        assert_eq!(said, "no such token: <secret> (key <secret>)");
        assert_eq!(webhook.hidden(address), "<webhook>");
    }
}
