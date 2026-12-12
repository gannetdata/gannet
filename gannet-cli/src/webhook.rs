use serde_json::Value;

use crate::http::{Pace, agent, patiently};

pub struct Webhook {
    address: String,
    agent: ureq::Agent,
    pace: Pace,
}

impl Webhook {
    pub fn new(address: &str) -> Result<Self, String> {
        if !address.starts_with("https://") && !address.starts_with("http://") {
            return Err("the Slack webhook must be an address that starts with https://".into());
        }
        Ok(Webhook {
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
        let mut answer =
            answer.map_err(|error| format!("could not reach Slack: {}", self.hidden(&error.to_string())))?;
        let status = answer.status().as_u16();
        if status == 200 {
            return Ok(());
        }
        let reason = answer.body_mut().read_to_string().unwrap_or_default();
        let reason: String = self.hidden(&reason).chars().take(200).collect();
        Err(format!("Slack answered {status} {reason}"))
    }

    fn hidden(&self, text: &str) -> String {
        text.replace(&self.address, "<webhook>")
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
        let mut webhook = Webhook::new(&format!("{at}/services/SECRET")).unwrap();
        webhook.post(&json!({ "blocks": [] })).unwrap();
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[1].ends_with(r#"{"blocks":[]}"#));
    }

    #[test]
    fn says_why_without_the_address() {
        let (at, server) = serve(vec![("404 Not Found", "no")]);
        let address = format!("{at}/services/SECRET");
        let mut webhook = Webhook::new(&address).unwrap();
        let error = webhook.post(&json!({})).unwrap_err();
        server.join().unwrap();
        assert_eq!(error, "Slack answered 404 no");
        assert!(!webhook.hidden(&format!("bad url {address}")).contains("SECRET"));
        assert!(Webhook::new("hooks.slack.com/x").is_err());
    }
}
