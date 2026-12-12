use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gannet_core::alerts::{Body, slack};
use serde_json::{Value, json};

use crate::http::{Answer, Pace, agent, patiently};

const SLACK: &str = "https://slack.com/api";
const UPLOAD_TIME: Duration = Duration::from_secs(300);

#[derive(Debug, Clone)]
pub struct Place {
    pub channel: String,
    pub time: String,
}

pub struct Reply<'a> {
    pub to: &'a Place,
    pub in_channel: bool,
}

pub struct Bot {
    api: String,
    token: String,
    agent: ureq::Agent,
    pace: Pace,
    emails: HashMap<String, Option<String>>,
    handles: Option<HashMap<String, String>>,
    groups: Option<HashMap<String, String>>,
    unknown: HashSet<String>,
}

impl Bot {
    pub fn new(token: &str) -> Self {
        Self::at(SLACK, token)
    }

    pub(crate) fn at(api: &str, token: &str) -> Self {
        Bot {
            api: api.to_owned(),
            token: token.to_owned(),
            agent: agent(),
            pace: Pace::default(),
            emails: HashMap::new(),
            handles: None,
            groups: None,
            unknown: HashSet::new(),
        }
    }

    pub fn send_in(&mut self, channel: &str, body: &Body, reply: Option<Reply>) -> Result<Place, String> {
        let mut message = slack::format(body, &mut |name| self.user_id(name));
        if let Some(reply) = reply {
            message["thread_ts"] = json!(reply.to.time);
            if reply.in_channel {
                message["reply_broadcast"] = json!(true);
            }
        }
        self.post_message(channel, message)
    }

    pub fn post_message(&mut self, channel: &str, mut message: Value) -> Result<Place, String> {
        message["channel"] = json!(channel);
        message["unfurl_links"] = json!(false);
        let mut sent = self.post("chat.postMessage", &message);
        if sent.as_ref().is_err_and(|error| error == "not_in_channel") {
            self.join(channel)?;
            sent = self.post("chat.postMessage", &message);
        }
        let place = |answer: Value| Place {
            channel: answer["channel"].as_str().unwrap_or(channel).to_owned(),
            time: answer["ts"].as_str().unwrap_or_default().to_owned(),
        };
        sent.map(place).map_err(|error| match error.as_str() {
            "channel_not_found" => {
                format!("Channel {channel} was not found by the Gannet app. Please add the app to the channel.")
            }
            "is_archived" => format!(
                "Channel {channel} is archived. Please unarchive the channel or remove it from the alert settings."
            ),
            error => format!("Failed to send a message to channel - {channel} ({error})"),
        })
    }

    pub fn upload(&mut self, channel_id: &str, name: &str, content: &[u8]) -> Result<(), String> {
        let failed = |error: String| match error.as_str() {
            "missing_scope" => "Failed to send the file: give the Slack app files:write, and reinstall it".into(),
            _ => format!("Failed to send the file to Slack ({error})"),
        };
        let length = content.len().to_string();
        let query = [("filename", name), ("length", length.as_str())];
        let place = self.get("files.getUploadURLExternal", &query).map_err(failed)?;
        let (Some(address), Some(id)) = (place["upload_url"].as_str(), place["file_id"].as_str()) else {
            return Err(failed("Slack gave no place for it".into()));
        };
        let answer = patiently(|| {
            let request = self
                .agent
                .post(address)
                .header("Content-Type", "application/octet-stream");
            request.config().timeout_global(Some(UPLOAD_TIME)).build().send(content)
        });
        let answer = answer.map_err(|error| failed(error.to_string().replace(address, "<upload address>")))?;
        if answer.status().as_u16() != 200 {
            return Err(failed(format!("Slack answered {}", answer.status().as_u16())));
        }
        let file = json!({ "files": [{ "id": id, "title": name }], "channel_id": channel_id });
        self.post("files.completeUploadExternal", &file).map_err(failed)?;
        Ok(())
    }

    fn join(&mut self, channel: &str) -> Result<(), String> {
        eprintln!("The app is not in the channel {channel}. Trying to join it.");
        let failed = |error: String| format!("Failed to join channel {channel} ({error})");
        let is_id = channel.len() > 8
            && channel.starts_with('C')
            && channel.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        let id = match is_id {
            true => channel.to_owned(),
            false => self.public_channel(channel).map_err(failed)?.ok_or_else(|| {
                format!(
                    "Channel {channel} is not a public channel the Gannet app can join. Please add the app to the channel."
                )
            })?,
        };
        self.post("conversations.join", &json!({ "channel": id }))
            .map_err(failed)?;
        Ok(())
    }

    fn public_channel(&self, name: &str) -> Result<Option<String>, String> {
        let mut found = None;
        let query = [
            ("types", "public_channel"),
            ("exclude_archived", "true"),
            ("limit", "1000"),
        ];
        self.pages("conversations.list", &query, |page| {
            let channels = page["channels"].as_array().into_iter().flatten();
            let channel = channels.into_iter().find(|channel| channel["name"] == name);
            found = channel.and_then(|channel| channel["id"].as_str()).map(str::to_owned);
            found.is_some()
        })?;
        Ok(found)
    }

    fn user_id(&mut self, name: &str) -> Option<String> {
        match name.strip_prefix('@') {
            Some(handle) => self.by_handle(handle),
            None if name.contains('@') => self.by_email(name),
            None => self.by_handle(name),
        }
    }

    fn by_email(&mut self, email: &str) -> Option<String> {
        if let Some(known) = self.emails.get(email) {
            return known.clone();
        }
        let found = match self.get("users.lookupByEmail", &[("email", email)]) {
            Ok(answer) => answer["user"]["id"].as_str().map(str::to_owned),
            Err(error) => {
                if error != "users_not_found" {
                    eprintln!("Could not look up a Slack user by email: {error}");
                }
                None
            }
        };
        self.emails.insert(email.to_owned(), found.clone());
        found
    }

    fn by_handle(&mut self, handle: &str) -> Option<String> {
        let key = handle.to_lowercase();
        if self.handles.is_none() {
            self.handles = Some(self.user_handles());
        }
        let mut found = self.handles.as_ref()?.get(&key).cloned();
        if found.is_none() {
            if self.groups.is_none() {
                self.groups = Some(self.group_handles());
            }
            found = self.groups.as_ref()?.get(&key).cloned();
        }
        if found.is_none() && self.unknown.insert(key) {
            eprintln!("No Slack user or group is called \"{handle}\": the name is written as it is.");
        }
        found
    }

    fn user_handles(&self) -> HashMap<String, String> {
        let (mut members, mut guests) = (Vec::new(), Vec::new());
        let listed = self.pages("users.list", &[("limit", "200")], |page| {
            for user in page["members"].as_array().into_iter().flatten() {
                if user["deleted"] == true || user["is_bot"] == true {
                    continue;
                }
                match user["is_restricted"] == true || user["is_ultra_restricted"] == true {
                    true => guests.push(user.clone()),
                    false => members.push(user.clone()),
                }
            }
            false
        });
        if let Err(error) = listed {
            eprintln!("Could not list Slack users: {error}");
        }
        let (mut emails, mut names) = (HashMap::new(), HashMap::new());
        for user in members.iter().chain(&guests) {
            let Some(id) = user["id"].as_str() else {
                continue;
            };
            let profile = |key: &str| user["profile"][key].as_str().filter(|text| !text.is_empty());
            if let Some(email) = profile("email") {
                let first = email.split('@').next().unwrap_or(email).to_lowercase();
                emails.entry(first).or_insert_with(|| id.to_owned());
            }
            if let Some(name) = profile("display_name") {
                names.entry(name.to_lowercase()).or_insert_with(|| id.to_owned());
            }
        }
        if emails.is_empty() && !(members.is_empty() && guests.is_empty()) {
            eprintln!(
                "No Slack user emails are visible, so @<email prefix> mentions can't be found. \
                 Give the Slack app the users:read.email scope."
            );
        }
        names.extend(emails);
        names
    }

    fn group_handles(&self) -> HashMap<String, String> {
        let mut groups = HashMap::new();
        match self.get("usergroups.list", &[]) {
            Ok(answer) => {
                for group in answer["usergroups"].as_array().into_iter().flatten() {
                    let handle = group["handle"].as_str().filter(|handle| !handle.is_empty());
                    if let (Some(handle), Some(id)) = (handle, group["id"].as_str()) {
                        groups.entry(handle.to_lowercase()).or_insert_with(|| id.to_owned());
                    }
                }
            }
            Err(error) => eprintln!("Could not list Slack user groups: {error}"),
        }
        groups
    }

    fn pages(&self, method: &str, query: &[(&str, &str)], mut each: impl FnMut(&Value) -> bool) -> Result<(), String> {
        let mut cursor = String::new();
        loop {
            let mut query = query.to_vec();
            if !cursor.is_empty() {
                query.push(("cursor", &cursor));
            }
            let page = self.get(method, &query)?;
            let next = page["response_metadata"]["next_cursor"].as_str().unwrap_or_default();
            if each(&page) || next.is_empty() || next == cursor {
                return Ok(());
            }
            cursor = next.to_owned();
        }
    }

    fn get(&self, method: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        let address = format!("{}/{method}", self.api);
        let authorization = format!("Bearer {}", self.token);
        self.read(patiently(|| {
            let request = self.agent.get(&address).header("Authorization", &authorization);
            request.query_pairs(query.iter().copied()).call()
        }))
    }

    fn post(&mut self, method: &str, message: &Value) -> Result<Value, String> {
        let address = format!("{}/{method}", self.api);
        let authorization = format!("Bearer {}", self.token);
        let body = message.to_string();
        let answer = patiently(|| {
            self.pace.wait();
            self.agent
                .post(&address)
                .header("Authorization", &authorization)
                .header("Content-Type", "application/json; charset=utf-8")
                .send(body.as_str())
        });
        self.read(answer)
    }

    fn read(&self, answer: Result<Answer, ureq::Error>) -> Result<Value, String> {
        let hidden = |text: &str| text.replace(&self.token, "<token>");
        let mut answer = answer.map_err(|error| format!("could not reach Slack: {}", hidden(&error.to_string())))?;
        let status = answer.status().as_u16();
        let text = answer.body_mut().read_to_string().unwrap_or_default();
        let body: Value = serde_json::from_str(&text).map_err(|_| format!("Slack answered {status}, not in JSON"))?;
        match (body["ok"] == true, body["error"].as_str()) {
            (true, _) => Ok(body),
            (false, Some(error)) => Err(hidden(error)),
            (false, None) => Err(format!("Slack answered {status}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::stand_in::serve;
    use gannet_core::alerts::health_check;

    const OK: (&str, &str) = ("200 OK", r#"{"ok":true}"#);

    fn first_line(request: &str) -> &str {
        request.lines().next().unwrap_or_default()
    }

    #[test]
    fn joins_a_public_channel_it_is_not_in() {
        let (api, server) = serve(vec![
            ("200 OK", r#"{"ok":false,"error":"not_in_channel"}"#),
            (
                "200 OK",
                r#"{"ok":true,"channels":[{"name":"other","id":"C1"}],"response_metadata":{"next_cursor":"2"}}"#,
            ),
            ("200 OK", r#"{"ok":true,"channels":[{"name":"data","id":"C2"}]}"#),
            OK,
            OK,
        ]);
        let mut bot = Bot::at(&api, "SECRET");
        bot.send_in("data", &health_check("now"), None).unwrap();
        let requests = server.join().unwrap();
        let lines: Vec<&str> = requests.iter().map(|request| first_line(request)).collect();
        assert!(lines[0].starts_with("POST /chat.postMessage "), "{lines:?}");
        assert!(lines[2].contains("cursor=2"), "{lines:?}");
        assert!(requests[3].ends_with(r#"{"channel":"C2"}"#), "{}", requests[3]);
        assert!(requests[4].contains(r#""channel":"data""#));
        assert!(requests[4].to_lowercase().contains("authorization: bearer secret"));
    }

    #[test]
    fn uploads_a_file_in_three_steps() {
        let (files, receiver) = serve(vec![("200 OK", "OK")]);
        let place = format!(r#"{{"ok":true,"upload_url":"{files}/up/SECRET","file_id":"F1"}}"#);
        let (api, server) = serve(vec![("200 OK", Box::leak(place.into_boxed_str())), OK]);
        Bot::at(&api, "SECRET")
            .upload("C9", "report.html", b"<html></html>")
            .unwrap();
        let calls = server.join().unwrap();
        let file = receiver.join().unwrap().remove(0);
        assert!(
            first_line(&calls[0]).contains("filename=report.html&length=13"),
            "{}",
            calls[0]
        );
        assert!(file.ends_with("<html></html>"));
        assert!(
            !file.to_lowercase().contains("authorization"),
            "the token stays with Slack's API"
        );
        assert!(
            calls[1].contains(r#""channel_id":"C9""#) && calls[1].contains(r#""id":"F1""#),
            "{}",
            calls[1]
        );
    }

    #[test]
    fn says_why_a_message_was_not_sent() {
        let (api, server) = serve(vec![("200 OK", r#"{"ok":false,"error":"is_archived"}"#)]);
        let error = Bot::at(&api, "SECRET").send_in("old", &health_check("now"), None).unwrap_err();
        server.join().unwrap();
        assert!(error.starts_with("Channel old is archived."), "{error}");

        let (api, server) = serve(vec![
            ("200 OK", r#"{"ok":false,"error":"not_in_channel"}"#),
            ("200 OK", r#"{"ok":true,"channels":[]}"#),
        ]);
        let error = Bot::at(&api, "SECRET")
            .send_in("hidden", &health_check("now"), None)
            .unwrap_err();
        server.join().unwrap();
        assert!(error.contains("is not a public channel"), "{error}");
    }

    #[test]
    fn finds_people_and_groups() {
        let users = r#"{"ok":true,"members":[
            {"id":"U1","profile":{"email":"guest@x.io","display_name":"Sam"},"is_restricted":true},
            {"id":"U2","profile":{"email":"Sam@x.io","display_name":"sammy"}},
            {"id":"U3","profile":{"display_name":"gone"},"deleted":true}]}"#;
        let (api, server) = serve(vec![
            ("200 OK", users),
            ("200 OK", r#"{"ok":true,"usergroups":[{"handle":"On-Call","id":"S1"}]}"#),
            ("200 OK", r#"{"ok":true,"user":{"id":"U9"}}"#),
            ("200 OK", r#"{"ok":false,"error":"users_not_found"}"#),
        ]);
        let mut bot = Bot::at(&api, "SECRET");
        let mut found = |name: &str| bot.user_id(name);
        assert_eq!(found("@SAM").as_deref(), Some("U2"), "a member's email wins");
        assert_eq!(found("sammy").as_deref(), Some("U2"));
        assert_eq!(found("@on-call").as_deref(), Some("S1"));
        assert_eq!(found("@gone"), None);
        assert_eq!(found("ada@x.io").as_deref(), Some("U9"));
        assert_eq!(found("ada@x.io").as_deref(), Some("U9"), "asked once");
        assert_eq!(found("no@x.io"), None);
        let requests = server.join().unwrap();
        assert!(first_line(&requests[2]).contains("email=ada%40x.io"), "{}", requests[2]);
    }
}
