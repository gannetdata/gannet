use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf, absolute};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{self, sleep};
use std::time::{Duration, Instant, SystemTime};
use std::{env, mem, process};

use chrono::{DateTime, Local, Utc};
use gannet_core::alerts::{Settings, error_messages, live};
use serde_json::{Map, Value, json};

use crate::bot::{Place, Reply};
use crate::monitor::{Destination, Ready, time_text};

const GATHER: Duration = Duration::from_secs(3);
const WEBHOOK_LATER: Duration = Duration::from_secs(300);
const OFTEN: Duration = Duration::from_millis(200);
/// The addresses and tokens dbt has no need to see.
const SECRETS: [&str; 3] = ["GANNET_SLACK_TOKEN", "GANNET_SLACK_WEBHOOK", "GANNET_GOOGLE_CHAT_WEBHOOK"];

type LateErrors = Vec<(Option<String>, Vec<(String, String)>)>;

#[derive(Debug, PartialEq)]
struct Failure {
    unique_id: String,
    status: &'static str,
    failing_rows: Option<u64>,
    at: String,
}

#[derive(Debug, PartialEq)]
enum Event {
    Failed(Failure),
    Error { unique_id: String, message: String },
}

pub fn run(command: &[String], ready: Ready, settings: Settings, work_dir: &Path) -> Result<u8, Box<dyn Error>> {
    let (dbt, args) = split(command).ok_or("Give the dbt command after --, such as: gannet listen -- dbt build")?;
    for name in ["--log-format", "--otel-file-name"] {
        if value(args, &[name]).is_some() {
            return Err(format!("Leave {name} out of the dbt command: gannet listen sets it, to follow dbt.").into());
        }
    }
    let v1 = is_v1(dbt)?;
    let work = absolute(work_dir)?.join("listen").join(process::id().to_string());
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    fs::create_dir_all(&work)?;
    let telemetry = work.join("telemetry.jsonl");

    let mut start = Command::new(&command[0]);
    start.args(&command[1..]);
    for secret in SECRETS {
        start.env_remove(secret);
    }
    if v1 {
        start.env("DBT_LOG_FORMAT", "json").env("DBT_LOG_FORMAT_FILE", "text").stdout(Stdio::piped());
    } else {
        start.env("DBT_OTEL_FILE_NAME", &telemetry);
    }
    let project = Project {
        dbt: dbt.to_vec(),
        args: args.to_vec(),
        started: SystemTime::now(),
        work: work.clone(),
    };
    let full_refresh = args.iter().any(|arg| arg == "--full-refresh" || arg == "-f");
    let name = ready.chat.name();
    let teller = Teller::new(ready, settings, project, full_refresh);
    let (events, received) = channel();
    let mut child = start.spawn().map_err(|error| format!("cannot start {}: {error}", command[0]))?;
    let teller = thread::spawn(move || teller.listen(received));
    let read = match child.stdout.take() {
        Some(output) => read_log(output, &events),
        None => follow(&mut child, &telemetry, &events),
    };
    let status = child.wait()?;
    drop(events);
    let teller = teller.join().map_err(|_| "gannet listen stopped unexpectedly")?;
    let _ = fs::remove_dir_all(&work);

    match (read?, teller.sent, teller.failed) {
        (false, ..) => eprintln!("gannet listen: could not read dbt's results, so nothing was sent."),
        (_, 0, 0) => eprintln!("gannet listen: nothing to tell {name}."),
        (_, sent, 0) => eprintln!("gannet listen: sent {sent} failures and warnings to {name}."),
        (_, sent, failed) => {
            eprintln!("gannet listen: sent {sent} failures and warnings to {name}; {failed} could not be sent.")
        }
    }
    Ok(status.code().and_then(|code| u8::try_from(code).ok()).unwrap_or(1))
}

fn split(command: &[String]) -> Option<(&[String], &[String])> {
    let is_dbt = |word: &String| {
        let name = Path::new(word).file_stem().and_then(|name| name.to_str()).unwrap_or_default();
        name.eq_ignore_ascii_case("dbt") || name.eq_ignore_ascii_case("dbtf")
    };
    let at = command.iter().position(is_dbt)?;
    Some(command.split_at(at + 1))
}

fn value<'a>(args: &'a [String], names: &[&str]) -> Option<&'a str> {
    args.iter().enumerate().find_map(|(index, arg)| {
        names.iter().find_map(|name| match arg.strip_prefix(name)? {
            "" => args.get(index + 1).map(String::as_str),
            rest => rest.strip_prefix('='),
        })
    })
}

fn is_v1(dbt: &[String]) -> Result<bool, String> {
    let done = Command::new(&dbt[0])
        .args(&dbt[1..])
        .arg("--version")
        .output()
        .map_err(|error| format!("cannot start {}: {error}", dbt[0]))?;
    let said = [done.stdout, done.stderr].concat();
    let said = String::from_utf8_lossy(&said);
    Ok(said.contains("installed: 1.") || said.contains("installed version: 1."))
}

struct Project {
    dbt: Vec<String>,
    args: Vec<String>,
    started: SystemTime,
    work: PathBuf,
}

impl Project {
    fn manifest(&self) -> Result<Value, String> {
        let given = |name: &str, variable: &str| {
            let option = value(&self.args, &[name]).map(PathBuf::from);
            option.or_else(|| env::var_os(variable).map(PathBuf::from))
        };
        let project = given("--project-dir", "DBT_PROJECT_DIR").unwrap_or_else(|| ".".into());
        let target = given("--target-path", "DBT_TARGET_PATH").unwrap_or_else(|| "target".into());
        let own = project.join(target).join("manifest.json");
        let written = fs::metadata(&own).and_then(|file| file.modified());
        match written.is_ok_and(|at| at >= self.started) {
            true => read_json(&own),
            false => self.parse(),
        }
    }

    fn parse(&self) -> Result<Value, String> {
        let mut command = Command::new(&self.dbt[0]);
        command.args(&self.dbt[1..]).arg("parse");
        let same: [&[&str]; 5] = [&["--project-dir"], &["--profiles-dir"], &["--profile"], &["--target", "-t"], &["--vars"]];
        for names in same {
            if let Some(given) = value(&self.args, names) {
                command.args([names[0], given]);
            }
        }
        for secret in SECRETS {
            command.env_remove(secret);
        }
        let done = command
            .env("DBT_TARGET_PATH", self.work.join("target"))
            .env("DBT_LOG_PATH", self.work.join("logs"))
            .env_remove("DBT_OTEL_FILE_NAME")
            .output()
            .map_err(|error| error.to_string())?;
        if !done.status.success() {
            return Err("dbt parse failed".into());
        }
        read_json(&self.work.join("target").join("manifest.json"))
    }
}

fn read_json(file: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", file.display()))
}

fn from_telemetry(record: &Value) -> Option<Event> {
    let attributes = &record["attributes"];
    let unique_id = attributes["unique_id"].as_str()?.to_owned();
    let kind = record["event_type"].as_str()?.rsplit('.').next()?;
    match (record["record_type"].as_str()?, kind) {
        ("LogRecord", "LogMessage") if record["severity_text"] == "ERROR" => Some(Event::Error {
            unique_id,
            message: record["body"].as_str()?.to_owned(),
        }),
        ("SpanEnd", "NodeEvaluated") => {
            let ends = |value: &Value, word: &str| value.as_str().is_some_and(|text| text.ends_with(word));
            let test = &attributes["node_test_detail"];
            let status = if ends(&attributes["node_outcome"], "_ERROR") {
                "error"
            } else if ends(&test["test_outcome"], "_FAILED") {
                "fail"
            } else if ends(&test["test_outcome"], "_WARNED") {
                "warn"
            } else {
                return None;
            };
            let number = |value: &Value| value.as_u64().or_else(|| value.as_str()?.parse().ok());
            let at = number(&record["end_time_unix_nano"]).and_then(|nanos| i64::try_from(nanos).ok());
            let at = at.map_or_else(Utc::now, DateTime::from_timestamp_nanos);
            Some(Event::Failed(Failure {
                unique_id,
                status,
                failing_rows: number(&test["failing_rows"]),
                at: at.format("%Y-%m-%d %H:%M:%S").to_string(),
            }))
        }
        _ => None,
    }
}

fn from_log(line: &Value) -> Option<Event> {
    let name = line["info"]["name"].as_str()?;
    let node = &line["data"]["node_info"];
    let unique_id = node["unique_id"].as_str()?.to_owned();
    if name == "RunResultError" {
        let message = line["data"]["msg"].as_str()?.trim().to_owned();
        return Some(Event::Error { unique_id, message });
    }
    if !(name.starts_with("Log") && name.ends_with("Result")) {
        return None;
    }
    let status = match node["node_status"].as_str()? {
        "fail" => "fail",
        "warn" => "warn",
        "error" | "runtime error" => "error",
        _ => return None,
    };
    let at = node["node_finished_at"].as_str().filter(|at| !at.is_empty());
    Some(Event::Failed(Failure {
        unique_id,
        status,
        failing_rows: line["data"]["num_failures"].as_u64().filter(|rows| *rows > 0),
        at: at.or_else(|| line["info"]["ts"].as_str())?.to_owned(),
    }))
}

fn follow(child: &mut Child, file: &Path, events: &Sender<Event>) -> io::Result<bool> {
    let (mut read, mut line) = (0u64, Vec::new());
    loop {
        let ended = child.try_wait()?.is_some();
        if let Ok(mut opened) = File::open(file) {
            opened.seek(SeekFrom::Start(read))?;
            let mut lines = BufReader::new(opened);
            loop {
                line.clear();
                lines.read_until(b'\n', &mut line)?;
                if !line.ends_with(b"\n") {
                    break;
                }
                read += line.len() as u64;
                if let Some(event) = serde_json::from_slice(&line).ok().as_ref().and_then(from_telemetry) {
                    let _ = events.send(event);
                }
            }
        }
        if ended {
            return Ok(read > 0);
        }
        sleep(OFTEN);
    }
}

fn read_log(output: impl Read, events: &Sender<Event>) -> io::Result<bool> {
    let mut any = false;
    for line in BufReader::new(output).split(b'\n') {
        let line = line?;
        let line = String::from_utf8_lossy(&line);
        let line = line.trim_end_matches('\r');
        let log: Option<Value> = serde_json::from_str(line).ok();
        match log.as_ref().and_then(|log| Some((log, log["info"]["msg"].as_str()?))) {
            Some((log, message)) => {
                any = true;
                if log["info"]["level"] != "debug" {
                    println!("{}  {message}", Local::now().format("%H:%M:%S"));
                }
                if let Some(event) = from_log(log) {
                    let _ = events.send(event);
                }
            }
            None => println!("{line}"),
        }
    }
    Ok(any)
}

fn row(manifest: &Value, failure: &Failure, error: Option<&str>, full_refresh: bool) -> Option<Value> {
    let id = failure.unique_id.as_str();
    let kind = match id.split('.').next()? {
        "test" => "test",
        "model" | "snapshot" | "seed" => "model",
        _ => return None,
    };
    let find = |id: &str| manifest["nodes"].get(id).or_else(|| manifest["sources"].get(id));
    let nothing = json!({});
    let node = find(id).unwrap_or(&nothing);
    let name = node["name"].as_str().unwrap_or_else(|| name_in(id));
    let meta = |node: &Value| {
        let mut meta = node["meta"].as_object().cloned().unwrap_or_default();
        meta.extend(node["config"]["meta"].as_object().cloned().unwrap_or_else(Map::new));
        Value::Object(meta)
    };
    let tags = |node: &Value| node["tags"].as_array().cloned().unwrap_or_default();

    let mut data = if kind == "test" {
        let attached = node["attached_node"].as_str().filter(|id| !id.is_empty());
        let parent_id = attached.or_else(|| match node["depends_on"]["nodes"].as_array().map(Vec::as_slice) {
            Some([only]) => only.as_str(),
            _ => None,
        });
        let parent = parent_id.and_then(find).unwrap_or(&nothing);
        let table = ["identifier", "alias", "name"].iter().find_map(|key| parent[*key].as_str());
        let kwargs = &node["test_metadata"]["kwargs"];
        let failing = failure.failing_rows.map(|rows| match rows {
            1 => "1 failing row".to_owned(),
            rows => format!("{rows} failing rows"),
        });
        let both = [tags(parent), tags(node)].concat();
        json!({
            "model_meta": meta(parent),
            "test_meta": meta(node),
            "tags": both,
            "model_unique_id": parent_id,
            "database_name": parent["database"],
            "schema_name": parent["schema"],
            "table_name": table,
            "column_name": node["column_name"].as_str().or_else(|| kwargs["column_name"].as_str()),
            "test_type": "dbt_test",
            "test_sub_type": if node["test_metadata"].is_object() { "generic" } else { "singular" },
            "test_name": name,
            "test_short_name": node["test_metadata"]["name"],
            "test_description": node["description"],
            "test_results_description": error.map(str::to_owned).or(failing),
            "test_params": kwargs,
        })
    } else {
        json!({
            "model_meta": meta(node),
            "tags": tags(node),
            "model_unique_id": id,
            "database_name": node["database"],
            "schema_name": node["schema"],
            "alias": node["alias"].as_str().unwrap_or(name),
            "original_path": node["original_file_path"],
            "materialization": node["config"]["materialized"],
            "message": error,
            "full_refresh": full_refresh,
        })
    };
    data["detected_at"] = json!(failure.at);
    data["status"] = json!(failure.status);
    Some(json!({ "type": kind, "id": id, "alert_class_id": id, "detected_at": failure.at, "data": data }))
}

fn name_in(unique_id: &str) -> &str {
    unique_id.split('.').nth(2).unwrap_or(unique_id)
}

struct Teller {
    ready: Ready,
    settings: Settings,
    project: Project,
    full_refresh: bool,
    gather: Duration,
    webhook_later: Duration,
    manifest: Option<Value>,
    errors: HashMap<String, String>,
    waiting: Vec<Failure>,
    seen: HashSet<String>,
    threads: HashMap<Option<String>, Place>,
    owed: Vec<(String, Option<String>)>,
    sent: usize,
    failed: usize,
}

impl Teller {
    fn new(ready: Ready, settings: Settings, project: Project, full_refresh: bool) -> Self {
        Teller {
            ready,
            settings,
            project,
            full_refresh,
            gather: GATHER,
            webhook_later: WEBHOOK_LATER,
            manifest: None,
            errors: HashMap::new(),
            waiting: Vec::new(),
            seen: HashSet::new(),
            threads: HashMap::new(),
            owed: Vec::new(),
            sent: 0,
            failed: 0,
        }
    }

    fn listen(mut self, events: Receiver<Event>) -> Self {
        let mut due: Option<Instant> = None;
        loop {
            let event = match due {
                Some(due) => events.recv_timeout(due.saturating_duration_since(Instant::now())),
                None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let over = matches!(event, Err(RecvTimeoutError::Disconnected));
            match event {
                Ok(Event::Failed(failure)) if self.seen.insert(failure.unique_id.clone()) => self.waiting.push(failure),
                Ok(Event::Error { unique_id, message }) => {
                    self.errors.entry(unique_id).or_insert(message);
                }
                _ => {}
            }
            if due.is_none() && !self.waiting.is_empty() {
                // A webhook's messages cannot be threaded here, so the later ones are sent together.
                let webhook = matches!(self.ready.chat, Destination::SlackWebhook(_) | Destination::GoogleChat(_));
                let later = webhook && self.sent + self.failed > 0;
                due = Some(Instant::now() + if later { self.webhook_later } else { self.gather });
            }
            if over || due.is_some_and(|due| Instant::now() >= due) {
                self.send();
                due = None;
            }
            if over {
                break;
            }
        }
        self.send_late_errors();
        self
    }

    fn send(&mut self) {
        let failures = mem::take(&mut self.waiting);
        if failures.is_empty() {
            return;
        }
        let project = &self.project;
        let manifest = self.manifest.get_or_insert_with(|| {
            project.manifest().unwrap_or_else(|error| {
                eprintln!("gannet listen: could not read the project ({error}), so messages say less.");
                json!({})
            })
        });
        let rows: Vec<Value> = failures
            .iter()
            .filter_map(|failure| {
                let error = self.errors.get(&failure.unique_id).map(String::as_str);
                row(manifest, failure, error, self.full_refresh)
            })
            .collect();
        let zone = self.ready.zone;
        let time = move |utc, named| time_text(zone, utc, named);
        let rows = Value::Array(rows).to_string();
        let messages = match live(&rows, &self.settings, Utc::now().naive_utc(), &time) {
            Ok(messages) => messages,
            Err(error) => {
                eprintln!("gannet listen: could not write the message: {error}");
                self.failed += failures.len();
                return;
            }
        };
        for message in messages {
            let thread = self.threads.get(&message.channel).cloned();
            let reply = thread.as_ref().map(|to| Reply { to, in_channel: true });
            match self.ready.chat.send_in(message.channel.as_deref(), &message.body, reply) {
                Ok(place) => {
                    if let Some(place) = place {
                        self.threads.entry(message.channel.clone()).or_insert(place);
                    }
                    self.sent += message.ids.len();
                    let errored = |id: &&String| failures.iter().any(|f| f.unique_id == **id && f.status == "error");
                    let alone = message.ids.len() == 1;
                    let unshown = |id: &&String| !(alone && self.errors.contains_key(*id));
                    let owed = message.ids.iter().filter(errored).filter(unshown);
                    self.owed.extend(owed.map(|id| (id.clone(), message.channel.clone())));
                }
                Err(error) => {
                    eprintln!("gannet listen: could not send to {}: {error}", self.ready.chat.name());
                    self.failed += message.ids.len();
                }
            }
        }
    }

    fn send_late_errors(&mut self) {
        let mut channels = LateErrors::new();
        for (id, channel) in mem::take(&mut self.owed) {
            let Some(message) = self.errors.get(&id) else {
                continue;
            };
            let error = (name_in(&id).to_owned(), message.clone());
            match channels.iter_mut().find(|(name, _)| *name == channel) {
                Some((_, errors)) => errors.push(error),
                None => channels.push((channel, vec![error])),
            }
        }
        for (channel, errors) in channels {
            let thread = self.threads.get(&channel).cloned();
            let reply = thread.as_ref().map(|to| Reply { to, in_channel: false });
            let sent = self.ready.chat.send_in(channel.as_deref(), &error_messages(&errors), reply);
            if let Err(error) = sent {
                eprintln!("gannet listen: could not send to {}: {error}", self.ready.chat.name());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::Bot;
    use crate::http::stand_in::serve;
    use crate::webhook::Webhook;

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    fn failed(unique_id: &str, status: &'static str) -> Event {
        Event::Failed(Failure {
            unique_id: unique_id.into(),
            status,
            failing_rows: (status != "error").then_some(2),
            at: "2026-12-09 10:00:00".into(),
        })
    }

    #[test]
    fn finds_dbt_and_its_options() {
        let command = words("uv run dbt build --target=prod --target-path out -s a");
        let (dbt, args) = split(&command).unwrap();
        assert_eq!(dbt, words("uv run dbt"));
        assert_eq!(value(args, &["--target", "-t"]), Some("prod"));
        assert_eq!(value(args, &["--target-path"]), Some("out"));
        assert_eq!(value(args, &["--profile"]), None);
        assert_eq!(value(&words("--profiles-dir x"), &["--profile"]), None);
        let path = if cfg!(windows) { r"C:\tools\dbt.exe test" } else { "/usr/local/bin/dbt test" };
        assert!(split(&words(path)).is_some());
        assert!(split(&words("make test")).is_none());
    }

    #[test]
    fn reads_dbt_v2s_records() {
        let node = |outcome: &str, detail: Value| {
            json!({"record_type": "SpanEnd", "event_type": "v1.public.events.fusion.node.NodeEvaluated",
                   "end_time_unix_nano": "1796768415272312400",
                   "attributes": {"unique_id": "test.shop.t.1", "node_outcome": outcome, "node_test_detail": detail}})
        };
        let failing = json!({"failing_rows": 1, "test_outcome": "TEST_OUTCOME_FAILED"});
        let Some(Event::Failed(found)) = from_telemetry(&node("NODE_OUTCOME_SUCCESS", failing)) else {
            panic!("a failed test");
        };
        assert_eq!((found.status, found.failing_rows), ("fail", Some(1)));
        assert_eq!(found.at, "2026-12-08 22:20:15");
        let warned = json!({"failing_rows": 1, "test_outcome": "TEST_OUTCOME_WARNED"});
        assert!(matches!(from_telemetry(&node("NODE_OUTCOME_SUCCESS", warned)), Some(Event::Failed(f)) if f.status == "warn"));
        assert!(matches!(from_telemetry(&node("NODE_OUTCOME_ERROR", Value::Null)), Some(Event::Failed(f)) if f.status == "error"));
        assert_eq!(from_telemetry(&node("NODE_OUTCOME_SUCCESS", json!({}))), None, "passed");
        assert_eq!(from_telemetry(&node("NODE_OUTCOME_SKIPPED", Value::Null)), None);

        let log = json!({"record_type": "LogRecord", "event_type": "v1.public.events.fusion.log.LogMessage",
                         "severity_text": "ERROR", "body": "Binder Error", "attributes": {"unique_id": "model.shop.m"}});
        let error = Event::Error { unique_id: "model.shop.m".into(), message: "Binder Error".into() };
        assert_eq!(from_telemetry(&log), Some(error));
    }

    #[test]
    fn reads_dbt_v1s_log_lines() {
        let line = |name: &str, status: &str| {
            json!({"info": {"name": name, "ts": "2026-12-08T22:15:54Z"},
                   "data": {"num_failures": 3, "msg": "  Got 3 results  ",
                            "node_info": {"unique_id": "test.shop.t.1", "node_status": status}}})
        };
        assert!(matches!(from_log(&line("LogTestResult", "fail")),
                         Some(Event::Failed(f)) if f.status == "fail" && f.failing_rows == Some(3)));
        assert_eq!(from_log(&line("LogTestResult", "pass")), None);
        assert_eq!(from_log(&line("LogStartLine", "error")), None);
        assert!(matches!(from_log(&line("RunResultError", "None")),
                         Some(Event::Error { message, .. }) if message == "Got 3 results"));
    }

    fn manifest() -> Value {
        json!({"nodes": {
            "model.shop.people": {"name": "people", "alias": "people", "database": "db", "schema": "main",
                                  "tags": ["core"], "config": {"meta": {"owner": "@data-team"}, "materialized": "table"},
                                  "original_file_path": "models/people.sql"},
            "test.shop.not_null_people_email.1": {"name": "not_null_people_email", "attached_node": "model.shop.people",
                                  "column_name": "email", "test_metadata": {"name": "not_null", "kwargs": {}}},
            "test.shop.custom": {"name": "custom", "depends_on": {"nodes": ["model.shop.people"]}}}})
    }

    fn message(unique_id: &str, status: &'static str, error: Option<&str>) -> String {
        let Event::Failed(failure) = failed(unique_id, status) else { unreachable!() };
        let rows = Value::Array(row(&manifest(), &failure, error, false).into_iter().collect()).to_string();
        let time = |_, _| "then".to_owned();
        let now = Utc::now().naive_utc();
        let messages = live(&rows, &Settings::default(), now, &time).unwrap();
        let body = messages.first().map(|message| gannet_core::alerts::slack::format(&message.body, &mut |_| None));
        body.map(|body| body.to_string()).unwrap_or_default()
    }

    #[test]
    fn tells_what_monitor_would_tell() {
        let test = message("test.shop.not_null_people_email.1", "fail", None);
        for part in ["not_null", "db.main.people.email", "@data-team", "core", "2 failing rows"] {
            assert!(test.contains(part), "{part} is not in {test}");
        }
        assert!(message("test.shop.custom", "warn", None).contains("db.main.people"), "the only table it reads");
        let model = message("model.shop.people", "error", Some("Binder Error: no such column"));
        assert!(model.contains("dbt failed to build table") && model.contains("Binder Error"), "{model}");
        assert!(message("test.shop.gone.9", "fail", None).contains("gone"), "a test the manifest lacks");
        assert_eq!(message("unit_test.shop.people.x", "fail", None), "");
    }

    #[test]
    fn a_group_lists_the_errors_too() {
        let rows: Vec<Value> = [("test.shop.not_null_people_email.1", "fail"), ("test.shop.custom", "warn"),
                                ("test.shop.broken.7", "error")]
            .iter()
            .filter_map(|(id, status)| match failed(id, status) {
                Event::Failed(failure) => row(&manifest(), &failure, Some("Binder Error"), false),
                _ => None,
            })
            .collect();
        let time = |_, _| "then".to_owned();
        let messages = live(&Value::Array(rows).to_string(), &Settings::default(), Utc::now().naive_utc(), &time).unwrap();
        assert_eq!(messages.len(), 1);
        let body = gannet_core::alerts::slack::format(&messages[0].body, &mut |_| None).to_string();
        for part in ["3 issues detected", "Test Failures", "Test Warnings", "Test Errors", "broken"] {
            assert!(body.contains(part), "{part} is not in {body}");
        }
    }

    fn teller(chat: Destination) -> Teller {
        let project = Project { dbt: vec![], args: vec![], started: SystemTime::now(), work: PathBuf::new() };
        let mut teller = Teller::new(Ready { chat, zone: None }, Settings::default(), project, false);
        teller.manifest = Some(manifest());
        teller.gather = Duration::ZERO;
        teller.webhook_later = Duration::from_secs(3600);
        teller
    }

    fn told(teller: Teller, events: Vec<Event>) -> Teller {
        let (sender, receiver) = channel();
        for event in events {
            sender.send(event).unwrap();
        }
        drop(sender);
        teller.listen(receiver)
    }

    #[test]
    fn a_webhook_gets_the_first_at_once_and_the_rest_together() {
        for chat in [Destination::SlackWebhook, Destination::GoogleChat] {
            let (at, server) = serve(vec![("200 OK", "ok"), ("200 OK", "ok")]);
            let events = vec![
                failed("test.shop.not_null_people_email.1", "fail"),
                failed("test.shop.custom", "warn"),
                failed("model.shop.people", "error"),
                failed("test.shop.custom", "warn"),
            ];
            let teller = told(teller(chat(Webhook::new("a chat", &at).unwrap())), events);
            let requests = server.join().unwrap();
            assert!(requests[0].contains("not_null") && !requests[0].contains("custom"));
            assert!(requests[1].contains("2 issues detected"), "{}", requests[1]);
            assert_eq!((teller.sent, teller.failed), (3, 0));
        }
    }

    #[test]
    fn a_bot_puts_later_ones_in_the_thread_with_late_errors() {
        let first = ("200 OK", r#"{"ok":true,"channel":"C1","ts":"11.5"}"#);
        let (api, server) = serve(vec![first, first, first]);
        let slack = Destination::SlackBot { bot: Box::new(Bot::at(&api, "SECRET")), channel: "data".into() };
        let events = vec![
            failed("test.shop.not_null_people_email.1", "fail"),
            failed("model.shop.people", "error"),
            Event::Error { unique_id: "model.shop.people".into(), message: "Binder Error".into() },
        ];
        let mut bot = teller(slack);
        bot.manifest = Some(json!({}));
        told(bot, events);
        let requests = server.join().unwrap();
        assert!(requests[0].contains(r#""channel":"data""#) && !requests[0].contains("thread_ts"));
        for reply in &requests[1..] {
            assert!(reply.contains(r#""channel":"C1""#) && reply.contains(r#""thread_ts":"11.5""#), "{reply}");
        }
        assert!(requests[1].contains(r#""reply_broadcast":true"#), "an alert reply also shows in the channel");
        assert!(!requests[0].contains("reply_broadcast"));
        assert!(requests[2].contains("Error messages") && requests[2].contains("Binder Error"));
        assert!(!requests[2].contains("reply_broadcast"), "the error texts stay in the thread");
    }
}
