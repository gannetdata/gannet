//! Anonymous usage statistics, sent to PostHog: which command ran and how it ended, with a random ID for
//! this computer and a hash of the warehouse's address. On unless GANNET_SEND_ANONYMOUS_USAGE_STATS=False or
//! DO_NOT_TRACK=1. No SQL, rows, error texts, passwords or folder names.

use std::collections::HashMap;
use std::path::Path;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use std::{env, fs, mem};

use aws_lc_rs::{digest, rand};
use chrono::{SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use crate::http;

/// The PostHog project's public key: it can add events and read nothing.
const API_KEY: &str = "phc_kzCUKfXyfv8ewRZ7JNuevXMCahPvsyXgHcREZrSmqTrd";
const HOST: &str = "https://us.i.posthog.com";
/// The longest a command waits for an event to leave, when PostHog cannot be reached.
const WAIT: Duration = Duration::from_secs(3);

const NOTICE: &str = "gannet sends anonymous usage statistics (no SQL, rows or passwords). \
To turn them off, set GANNET_SEND_ANONYMOUS_USAGE_STATS=False.";

pub struct Tracking {
    host: String,
    /// None when the statistics are off: nothing is sent and the report's page gets no key.
    user_id: Option<String>,
    module: &'static str,
    command: &'static str,
    /// Sent with every event.
    properties: Map<String, Value>,
    /// What the command did, sent when it ends.
    execution: Map<String, Value>,
    warehouse: Option<String>,
    sending: Vec<JoinHandle<()>>,
}

impl Tracking {
    pub fn new() -> Self {
        // The tests of this program send nothing.
        if cfg!(test) || turned_off(|name| env::var(name).ok()) {
            return Self::with(HOST, None);
        }
        let home = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME"));
        let folder = home.map(|home| Path::new(&home).join(".gannet"));
        Self::with(HOST, Some(user_id(folder.as_deref())))
    }

    fn with(host: &str, user_id: Option<String>) -> Self {
        let mut tracking = Tracking {
            host: host.into(),
            user_id,
            module: "",
            command: "",
            properties: Map::new(),
            execution: Map::new(),
            warehouse: None,
            sending: Vec::new(),
        };
        if tracking.user_id.is_some() {
            tracking.set("run_id", new_id());
            tracking.set("env", surroundings());
        }
        tracking
    }

    pub fn set(&mut self, name: &str, value: impl Into<Value>) {
        self.properties.insert(name.into(), value.into());
    }

    pub fn count(&mut self, name: &str, value: impl Into<Value>) {
        self.execution.insert(name.into(), value.into());
    }

    /// What a dbt call said about the project and its warehouse. What it did not say is left out.
    pub fn dbt_said(&mut self, rows: &HashMap<String, String>) {
        let read = |name: &str| rows.get(name).and_then(|text| serde_json::from_str::<Value>(text).ok());
        if let Some(latest) = read("get_latest_invocation") {
            for (name, column) in [
                ("target_name", "target_name"),
                ("dbt_orchestrator", "orchestrator"),
                ("dbt_version", "dbt_version"),
                ("dbt_pkg_version", "gannet_version"),
            ] {
                if let Some(value) = latest[0].get(column) {
                    self.set(name, value.clone());
                }
            }
        }
        if let Some(address) = read("warehouse_id").as_ref().and_then(Value::as_str) {
            let id = sha256(address);
            let group = json!({ "id": id, "type": read("target_type") });
            self.send(
                "$groupidentify",
                json!({ "$group_type": "warehouse", "$group_key": id, "$group_set": group }),
            );
            self.warehouse = Some(id);
        }
    }

    pub fn start(&mut self, module: &'static str, command: &'static str, settings: Value, has_project_dir: bool) {
        (self.module, self.command) = (module, command);
        self.send(
            "cli-start",
            json!({
                "cli_properties": settings,
                "module_name": module,
                "command": command,
                "has_project_dir": has_project_dir,
            }),
        );
    }

    pub fn end(&mut self) {
        let counted = mem::take(&mut self.execution);
        let properties = json!({
            "execution_properties": { "data_monitoring_properties": counted },
            "module_name": self.module,
            "command": self.command,
        });
        self.send("cli-end", properties);
        self.finish();
    }

    pub fn failed(&mut self, error: &str) {
        let properties = json!({
            "module_name": self.module,
            "command": self.command,
            "exception_type": kind(error),
        });
        self.send("cli-exception", properties);
        self.finish();
    }

    pub fn help(&mut self) {
        self.send("cli-help", json!({}));
        self.finish();
    }

    /// What the report's page needs to send its own statistics: None when they are off.
    pub fn page(&self) -> Option<Value> {
        self.user_id.as_ref().map(|id| {
            json!({
                "posthog_api_key": API_KEY,
                "report_generator_anonymous_user_id": id,
                "anonymous_warehouse_id": self.warehouse,
            })
        })
    }

    fn send(&mut self, event: &str, own: Value) {
        let Some(user_id) = &self.user_id else { return };
        let mut properties = self.properties.clone();
        if let Value::Object(own) = own {
            properties.extend(own);
        }
        properties.insert("$lib".into(), "gannet".into());
        if let Some(id) = &self.warehouse {
            properties.insert("$groups".into(), json!({ "warehouse": id }));
        }
        let body = json!({
            "api_key": API_KEY,
            "event": event,
            "distinct_id": user_id,
            "properties": properties,
            "timestamp": Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        })
        .to_string();
        let address = format!("{}/i/v0/e/", self.host);
        self.sending.push(thread::spawn(move || {
            // Statistics never get in the way of a command: the answer, or none, is not looked at.
            let _ = http::agent_within(WAIT)
                .post(&address)
                .header("Content-Type", "application/json")
                .send(body.as_str());
        }));
    }

    fn finish(&mut self) {
        for thread in self.sending.drain(..) {
            let _ = thread.join();
        }
    }
}

fn turned_off(read: impl Fn(&str) -> Option<String>) -> bool {
    let said = |name: &str| read(name).map(|value| value.trim().to_lowercase());
    let ours = said("GANNET_SEND_ANONYMOUS_USAGE_STATS");
    let anyones = said("DO_NOT_TRACK");
    matches!(ours.as_deref(), Some("false" | "0" | "no" | "off"))
        || anyones.is_some_and(|value| !matches!(value.as_str(), "" | "false" | "0" | "no" | "off"))
}

/// This computer's random ID, kept in `.gannet/.user_id` in the home folder.
fn user_id(folder: Option<&Path>) -> String {
    let file = folder.map(|folder| folder.join(".user_id"));
    if let Some(kept) = file.as_ref().and_then(|file| fs::read_to_string(file).ok())
        && !kept.trim().is_empty()
    {
        return kept.trim().to_owned();
    }
    let id = new_id();
    if let (Some(folder), Some(file)) = (folder, &file)
        && fs::create_dir_all(folder).is_ok()
        && fs::write(file, &id).is_ok()
    {
        eprintln!("{NOTICE}");
    }
    id
}

fn new_id() -> String {
    let mut bytes = [0u8; 16];
    let _ = rand::fill(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let text = hex(&bytes);
    format!("{}-{}-{}-{}-{}", &text[..8], &text[8..12], &text[12..16], &text[16..20], &text[20..])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256(text: &str) -> String {
    hex(digest::digest(&digest::SHA256, text.as_bytes()).as_ref())
}

fn surroundings() -> Value {
    let os = match env::consts::OS {
        "windows" => "Windows",
        "macos" => "Darwin",
        "linux" => "Linux",
        other => other,
    };
    let in_docker = Path::new("/.dockerenv").exists()
        || fs::read_to_string("/proc/self/cgroup").is_ok_and(|text| text.contains("docker"));
    let set = |name: &str| env::var_os(name).is_some();
    json!({
        "os": os,
        "is_docker": in_docker,
        "is_airflow": set("AIRFLOW_CONFIG") || set("AIRFLOW_HOME"),
        "is_github_actions": set("GITHUB_ACTIONS"),
        "gannet_version": env!("CARGO_PKG_VERSION"),
    })
}

/// The kind of an error, never its text, which can hold names of tables and folders.
fn kind(error: &str) -> &'static str {
    if error.starts_with("dbt ") {
        "DbtError"
    } else if error.starts_with("cannot start") {
        "CannotStartDbt"
    } else if error.starts_with("cannot write") {
        "CannotWrite"
    } else {
        "Error"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::stand_in::serve;

    fn body(request: &str) -> Value {
        serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
    }

    #[test]
    fn sends_a_commands_start_and_end() {
        let (at, server) = serve(vec![("200 OK", ""), ("200 OK", "")]);
        let mut tracking = Tracking::with(&at, Some("made-up-id".into()));
        tracking.start("monitor-report", "report", json!({ "days_back": 7 }), false);
        tracking.count("test_result_count", 3);
        tracking.end();
        let mut events: Vec<Value> = server.join().unwrap().iter().map(|request| body(request)).collect();
        events.sort_by_key(|event| event["event"].as_str() != Some("cli-start"));
        assert_eq!(events[0]["event"], "cli-start");
        assert_eq!(events[0]["distinct_id"], "made-up-id");
        assert_eq!(events[0]["properties"]["cli_properties"]["days_back"], 7);
        let end = &events[1]["properties"]["execution_properties"]["data_monitoring_properties"];
        assert_eq!((events[1]["event"].as_str(), &end["test_result_count"]), (Some("cli-end"), &json!(3)));
    }

    #[test]
    fn the_warehouse_leaves_only_as_a_hash() {
        let (at, server) = serve(vec![("200 OK", "")]);
        let mut tracking = Tracking::with(&at, Some("made-up-id".into()));
        let rows = HashMap::from([("warehouse_id".into(), r#""db.made-up.example""#.into())]);
        tracking.dbt_said(&rows);
        tracking.finish();
        let sent = server.join().unwrap().remove(0);
        assert!(sent.contains("$groupidentify") && !sent.contains("made-up.example"));
        assert_eq!(tracking.page().unwrap()["anonymous_warehouse_id"], sha256("db.made-up.example"));
    }

    #[test]
    fn sends_nothing_when_off() {
        let mut tracking = Tracking::with("http://127.0.0.1:1", None);
        tracking.start("debug", "debug", json!({}), false);
        tracking.end();
        assert!(tracking.sending.is_empty() && tracking.page().is_none());
        assert!(Tracking::new().page().is_none(), "the tests send nothing");
    }

    #[test]
    fn each_way_of_turning_it_off() {
        let set = |name: &'static str, value: &'static str| move |asked: &str| (asked == name).then(|| value.to_string());
        assert!(turned_off(set("GANNET_SEND_ANONYMOUS_USAGE_STATS", "False")));
        assert!(turned_off(set("DO_NOT_TRACK", "1")));
        assert!(!turned_off(set("DO_NOT_TRACK", "0")));
        assert!(!turned_off(set("GANNET_SEND_ANONYMOUS_USAGE_STATS", "True")));
        assert!(!turned_off(|_| None));
    }

    #[test]
    fn keeps_the_same_id() {
        let folder = env::temp_dir().join(format!("gannet-id-{}", std::process::id()));
        let first = user_id(Some(&folder));
        assert_eq!(first.len(), 36);
        assert_eq!(user_id(Some(&folder)), first);
        fs::remove_dir_all(folder).unwrap();
    }
}
