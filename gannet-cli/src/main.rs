mod bot;
mod buckets;
mod column_lineage;
mod columns;
mod dbt;
mod http;
mod listen;
mod monitor;
mod send_report;
mod source_freshness;
mod tracking;
mod webhook;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;
use std::{env, fs};

use chrono::{FixedOffset, Local, NaiveDate, NaiveDateTime, Offset, SecondsFormat, TimeZone, Utc};
use gannet_core::alerts::Filters;
use gannet_core::models_report::ModelRows;
use gannet_core::report::{About, Env, Report, Rows, report};
use gannet_core::summary::{SummaryOptions, summary};
use serde_json::{Value, json};
use tracking::Tracking;

const PAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/report.html"));

const USAGE: &str = "\
Usage:
  gannet report --package <folder> [options]
  gannet send-report --package <folder> <where to send it> [options]
  gannet monitor --package <folder> [options]
  gannet listen [options] -- <your dbt command>
  gannet debug --package <folder> [options]
  gannet run-operation upload-source-freshness --package <folder> --project-dir <folder> [options]
  gannet run-operation upload-column-lineage --package <folder> --project-dir <folder> [options]

Anonymous usage statistics are sent; GANNET_SEND_ANONYMOUS_USAGE_STATS=False turns them off.

--package is the folder of the Gannet dbt package. Every command but listen also takes:
  --profiles-dir <folder>   where profiles.yml is (dbt's own default if left out)
  --profile-target <name>   the target to use in the `gannet` profile
  --dbt <program>           default: GANNET_DBT, else `dbt`
  --work-dir <folder>       default: .gannet/report in your home folder

report:
  --days-back <number>      how far back to look (default 30)
  --select <which run>      show one dbt run's test results: last_invocation,
                            invocation_id:<id> or invocation_time:<your local time>
  --disable-samples <bool>  leave the sample rows of failing tests out, default false
  --project-dir <folder>    your dbt project: adds every column with its type, and column-level\n                            lineage (needs dbt v2)
  --env <name>              default dev
  --project-name <name>     default: the project of the last dbt run
  --output <file>           the report's data, default gannet_output.json
  --page <file>             the report's page, default gannet_report.html
  --open-browser <bool>     open the page when done, default true

send-report: makes the report, then sends it to Slack, an S3 bucket, a Google Cloud Storage bucket or
an Azure container (one or several). It takes report's options (the browser is not opened; --days-back
is 7 here) and:
  --slack-token <token>     a Slack app's bot token, default: GANNET_SLACK_TOKEN
  --slack-channel-name <n>  where to post a summary of the test results, with the page attached
  --slack-file-name <file>  the page's file name, the same as --page
  --include descriptions    put each test's description in the summary
  --disable html_attachment post the summary only
  --s3-bucket-name <name>   upload to this S3 bucket. AWS is signed in to as its own tools are, or
                            with --aws-profile-name, --aws-access-key-id, --aws-secret-access-key
                            and --aws-session-token. Also --aws-region-name, --s3-acl and
                            --s3-endpoint-url (storage that speaks S3)
  --gcs-bucket-name <name>  upload to this Google Cloud Storage bucket, signed in as `gcloud auth
                            application-default login` left you, or with
                            --google-service-account-path. Also --gcs-timeout-limit (default 60 s)
  --azure-container-name <n>  upload to this Azure container, with --azure-connection-string
                            (default: GANNET_AZURE_CONNECTION_STRING)
  --bucket-file-path <path> the page's name in the bucket, folders and all
  --update-bucket-website <bool>  also make it the bucket's web page, and post that link to Slack
                            instead of the file (default false)
  --report-url <address>    S3 and Google: the link to post in place of the bucket's own

monitor: sends new test, model and source freshness failures to Slack or Google Chat, once each.
  --slack-webhook <address> default: GANNET_SLACK_WEBHOOK
  --slack-token <token>     a Slack app's bot token, default: GANNET_SLACK_TOKEN. Used instead of
                            a webhook; it can mention people and use `meta.channel`
  --slack-channel-name <n>  where a token's messages go, unless `meta.channel` says
  --google-chat-webhook <address>  a Google Chat space's webhook, instead of Slack,
                            default: GANNET_GOOGLE_CHAT_WEBHOOK
  --days-back <number>      how far back to look for failures (default 1)
  --env <name>              shown in messages when not dev
  --filters <name:values>   send only these: tags:, owners:, models:, statuses: or
                            resource_types:, values separated by commas. Repeat to need all.
  --excludes <name:values>  send all but these, written the same way
  --group-by <alert|table>  one message for each alert (default) or for each table
  --group-alerts-threshold <n>  with this many alerts, send one message for all (default 100)
  --suppression-interval <hours>  stay quiet this long about what was just sent (default 0)
  --override-dbt-project-config <bool>  use these options over `meta` in the dbt project
  --timezone <name>         like Europe/London (default: this computer's)
  --disable-samples <bool>  leave the sample rows of failing tests out, default false
  --maximum-columns-in-alert-samples <n>  wider rows are shown as JSON (default 4)
  --test <bool>             send a test message when there is nothing to alert on

listen: runs your dbt command, and tells Slack or Google Chat while dbt is still running when a test or
model fails. It needs no Gannet package. Example: gannet listen -- dbt build --target prod
  --slack-webhook, --slack-token, --slack-channel-name, --google-chat-webhook, --env, --filters,
  --excludes, --timezone and --override-dbt-project-config, as for monitor. --work-dir too. dbt's own
  options go after --.

debug: checks that dbt can read Gannet's tables.

run-operation upload-source-freshness: loads the results of `dbt source freshness`.
  --project-dir <folder>    your dbt project
  --rows-per-insert <n>     default 25

run-operation upload-column-lineage: loads your project's columns and column-level lineage, replacing
what was there. It compiles the project with dbt v2.
  --project-dir <folder>    your dbt project";

#[derive(Debug, PartialEq)]
enum Select {
    Last,
    Id(String),
    Before(NaiveDateTime),
}

fn select(value: &str) -> Result<Select, String> {
    let after = |name: &str| value.split_once(name).map(|(_, rest)| rest);
    if value.contains("last_invocation") {
        return Ok(Select::Last);
    }
    if let Some(id) = after("invocation_id:").filter(|id| !id.is_empty()) {
        return Ok(Select::Id(id.into()));
    }
    if let Some(time) = after("invocation_time:").filter(|time| !time.is_empty()) {
        return local_time(time)
            .map(Select::Before)
            .ok_or(format!("invocation_time must be like 2026-12-08T14:30:00, not {time}"));
    }
    Err(format!(
        "--select must be last_invocation, invocation_id:<id> or invocation_time:<time>, not {value}"
    ))
}

fn local_time(text: &str) -> Option<NaiveDateTime> {
    let text = text.replacen('T', " ", 1);
    ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(&text, format).ok())
        .or_else(|| {
            let day = NaiveDate::parse_from_str(&text, "%Y-%m-%d").ok()?;
            day.and_hms_opt(0, 0, 0)
        })
}

fn macro_args(days_back: u32, select: Option<&Select>) -> Result<Value, String> {
    let mut args = json!({ "days_back": days_back });
    match select {
        None => {}
        Some(Select::Last) => args["last_invocation"] = json!(true),
        Some(Select::Id(id)) => args["invocation_id"] = json!(id),
        Some(Select::Before(local)) => {
            let utc = Local
                .from_local_datetime(local)
                .earliest()
                .ok_or(format!("there is no {local} in this time zone"))?
                .with_timezone(&Utc);
            args["invocation_max_time"] = json!(utc.format("%Y-%m-%d %H:%M:%S").to_string());
        }
    }
    Ok(args)
}

#[derive(Debug)]
struct ReportOptions {
    select: Option<Select>,
    disable_samples: bool,
    project_dir: Option<PathBuf>,
    days_back: u32,
    env: String,
    project_name: Option<String>,
    output: PathBuf,
    page: PathBuf,
    open_browser: bool,
    send: Option<Box<send_report::Options>>,
}

impl Default for ReportOptions {
    fn default() -> Self {
        ReportOptions {
            select: None,
            disable_samples: false,
            project_dir: None,
            days_back: 30,
            env: "dev".into(),
            project_name: None,
            output: "gannet_output.json".into(),
            page: "gannet_report.html".into(),
            open_browser: true,
            send: None,
        }
    }
}

enum Task {
    Report(ReportOptions),
    Monitor(Box<monitor::Options>),
    Listen {
        monitor: Box<monitor::Options>,
        command: Vec<String>,
    },
    Debug,
    UploadSourceFreshness {
        project_dir: PathBuf,
        rows_per_insert: usize,
    },
    UploadColumnLineage {
        project_dir: PathBuf,
    },
}

struct Options {
    package: PathBuf,
    profiles_dir: Option<PathBuf>,
    target: Option<String>,
    dbt: String,
    work_dir: PathBuf,
    task: Task,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut task = match args.next().as_deref() {
        Some("report") => Task::Report(ReportOptions::default()),
        // The summary in Slack counts a week.
        Some("send-report") => Task::Report(ReportOptions {
            days_back: 7,
            open_browser: false,
            send: Some(Box::default()),
            ..ReportOptions::default()
        }),
        Some("monitor") => Task::Monitor(Box::default()),
        Some("listen") => Task::Listen {
            monitor: Box::default(),
            command: Vec::new(),
        },
        Some("debug") => Task::Debug,
        Some("run-operation") => match args.next().as_deref() {
            Some("upload-source-freshness") => Task::UploadSourceFreshness {
                project_dir: PathBuf::new(),
                rows_per_insert: 25,
            },
            Some("upload-column-lineage") => Task::UploadColumnLineage {
                project_dir: PathBuf::new(),
            },
            _ => return Err(USAGE.into()),
        },
        _ => return Err(USAGE.into()),
    };
    let mut package = env::var_os("GANNET_PACKAGE").map(PathBuf::from);
    let (mut profiles_dir, mut target, mut work_dir) = (None, None, None);
    let (mut filters, mut excludes) = (Vec::new(), Vec::new());
    let mut program = env::var("GANNET_DBT").unwrap_or_else(|_| "dbt".into());
    while let Some(name) = args.next() {
        if name == "--help" || name == "-h" {
            return Err(USAGE.into());
        }
        if let Task::Listen { command, .. } = &mut task {
            if name == "--" {
                *command = args.by_ref().collect();
                break;
            }
            if ["--package", "--profiles-dir", "--profile-target", "--dbt"].contains(&name.as_str()) {
                return Err(format!("listen takes no {name}: dbt's own options go after --\n\n{USAGE}"));
            }
        }
        let value = args
            .next()
            .ok_or(format!("{name} needs a value\n\n{USAGE}"))?;
        let true_or_false = |value: &str| {
            value
                .parse()
                .map_err(|_| format!("{name} must be true or false, not {value}"))
        };
        let number = |value: &str| format!("{name} must be a whole number, not {value}");
        if let Task::Report(ReportOptions { send: Some(send), .. }) = &mut task
            && send.buckets.set(&name, &value)?
        {
            continue;
        }
        match (name.as_str(), &mut task) {
            ("--package", _) => package = Some(PathBuf::from(value)),
            ("--profiles-dir", _) => profiles_dir = Some(PathBuf::from(value)),
            ("--profile-target", _) => target = Some(value),
            ("--dbt", _) => program = value,
            ("--work-dir", _) => work_dir = Some(PathBuf::from(value)),
            ("--days-back", Task::Report(report)) => {
                report.days_back = value.parse().map_err(|_| number(&value))?
            }
            ("--select", Task::Report(report)) => report.select = Some(select(&value)?),
            ("--disable-samples", Task::Report(report)) => {
                report.disable_samples = true_or_false(&value)?
            }
            ("--project-dir", Task::Report(report)) => report.project_dir = Some(value.into()),
            ("--env", Task::Report(report)) => report.env = value,
            ("--project-name", Task::Report(report)) => report.project_name = Some(value),
            ("--output", Task::Report(report)) => report.output = value.into(),
            ("--page", Task::Report(report)) => report.page = value.into(),
            ("--open-browser", Task::Report(report)) => report.open_browser = true_or_false(&value)?,
            ("--slack-token", Task::Report(ReportOptions { send: Some(send), .. })) => send.token = Some(value),
            ("--slack-channel-name", Task::Report(ReportOptions { send: Some(send), .. })) => {
                send.channel = Some(value)
            }
            ("--slack-file-name", Task::Report(report)) if report.send.is_some() => report.page = value.into(),
            ("--include", Task::Report(ReportOptions { send: Some(send), .. })) => match value.as_str() {
                "description" | "descriptions" => send.include_description = true,
                _ => return Err(format!("{name} can only be descriptions, not {value}")),
            },
            ("--disable", Task::Report(ReportOptions { send: Some(send), .. })) => match value.as_str() {
                "html_attachment" => send.attach = false,
                _ => return Err(format!("{name} can only be html_attachment, not {value}")),
            },
            ("--slack-webhook", Task::Monitor(monitor) | Task::Listen { monitor, .. }) => monitor.webhook = Some(value),
            ("--slack-token", Task::Monitor(monitor) | Task::Listen { monitor, .. }) => monitor.token = Some(value),
            ("--slack-channel-name", Task::Monitor(monitor) | Task::Listen { monitor, .. }) => monitor.channel = Some(value),
            ("--google-chat-webhook", Task::Monitor(monitor) | Task::Listen { monitor, .. }) => {
                monitor.google_chat = Some(value)
            }
            ("--days-back", Task::Monitor(monitor)) => {
                monitor.days_back = value.parse().map_err(|_| number(&value))?
            }
            ("--env", Task::Monitor(monitor) | Task::Listen { monitor, .. }) => {
                monitor.settings.env = Some(value).filter(|env| env != "dev")
            }
            ("--filters", Task::Monitor(_) | Task::Listen { .. }) => filters.push(value),
            ("--excludes", Task::Monitor(_) | Task::Listen { .. }) => excludes.push(value),
            ("--group-by", Task::Monitor(monitor)) => {
                monitor.settings.group_by_table = match value.as_str() {
                    "table" => true,
                    "alert" => false,
                    _ => return Err(format!("{name} must be alert or table, not {value}")),
                }
            }
            ("--group-alerts-threshold", Task::Monitor(monitor)) => {
                monitor.settings.group_threshold = value.parse().map_err(|_| number(&value))?
            }
            ("--suppression-interval", Task::Monitor(monitor)) => {
                monitor.settings.suppression_interval =
                    f64::from(value.parse::<u32>().map_err(|_| number(&value))?)
            }
            ("--override-dbt-project-config", Task::Monitor(monitor) | Task::Listen { monitor, .. }) => {
                monitor.settings.override_config = true_or_false(&value)?
            }
            ("--timezone", Task::Monitor(monitor) | Task::Listen { monitor, .. }) => monitor.timezone = Some(value),
            ("--disable-samples", Task::Monitor(monitor)) => {
                monitor.settings.disable_samples = true_or_false(&value)?
            }
            ("--maximum-columns-in-alert-samples", Task::Monitor(monitor)) => {
                monitor.settings.sample_columns = value.parse().map_err(|_| number(&value))?
            }
            ("--test", Task::Monitor(monitor)) => monitor.test = true_or_false(&value)?,
            (
                "--project-dir",
                Task::UploadSourceFreshness { project_dir, .. } | Task::UploadColumnLineage { project_dir },
            ) => *project_dir = value.into(),
            ("--rows-per-insert", Task::UploadSourceFreshness { rows_per_insert, .. }) => {
                *rows_per_insert = value.parse().map_err(|_| number(&value))?
            }
            _ => return Err(format!("unknown option {name}\n\n{USAGE}")),
        }
    }
    if let Task::UploadSourceFreshness { project_dir, .. } | Task::UploadColumnLineage { project_dir } = &task
        && project_dir.as_os_str().is_empty()
    {
        return Err(format!("--project-dir is missing\n\n{USAGE}"));
    }
    if let Task::Monitor(monitor) | Task::Listen { monitor, .. } = &mut task {
        monitor.settings.filters = Filters::from_options(&filters, &excludes)?;
        monitor.webhook = monitor.webhook.take().or_else(|| env::var("GANNET_SLACK_WEBHOOK").ok());
        monitor.token = monitor.token.take().or_else(|| env::var("GANNET_SLACK_TOKEN").ok());
        let google_chat = || env::var("GANNET_GOOGLE_CHAT_WEBHOOK").ok();
        monitor.google_chat = monitor.google_chat.take().or_else(google_chat);
    }
    if let Task::Report(report) = &mut task
        && let Some(send) = &mut report.send
    {
        send.token = send.token.take().or_else(|| env::var("GANNET_SLACK_TOKEN").ok());
        send.buckets.read_environment();
        if let Some(path) = &send.buckets.file_path {
            let name = buckets::file_name(path);
            if !name.ends_with(".html") && !name.ends_with(".htm") {
                return Err(format!("--bucket-file-path must end with .html, not {path}"));
            }
            report.page = name.into();
        }
    }
    if let Task::Listen { command, .. } = &task
        && command.is_empty()
    {
        return Err(format!("the dbt command is missing, after --\n\n{USAGE}"));
    }
    let home = || env::var_os("USERPROFILE").or_else(|| env::var_os("HOME"));
    let package = match (&task, package) {
        (Task::Listen { .. }, _) => PathBuf::new(),
        (_, Some(package)) => package,
        (_, None) => return Err(format!("--package is missing\n\n{USAGE}")),
    };
    Ok(Options {
        package,
        profiles_dir,
        target,
        dbt: program,
        work_dir: work_dir
            .or_else(|| home().map(|home| PathBuf::from(home).join(".gannet").join("report")))
            .ok_or("no home folder found: give --work-dir")?,
        task,
    })
}

fn local_offset(utc: NaiveDateTime) -> FixedOffset {
    Local.offset_from_utc_datetime(&utc).fix()
}

fn project_name(latest_invocation: &str) -> Option<String> {
    let rows: Value = serde_json::from_str(latest_invocation).ok()?;
    rows.get(0)?
        .get("project_name")?
        .as_str()
        .map(str::to_owned)
}

/// Says which command started, with its settings: never an address, a token, a folder or a name.
fn track_start(tracking: &mut Tracking, task: &Task) {
    let (module, command, settings, has_project_dir) = match task {
        Task::Report(report) => {
            tracking.set("use_select", report.select.is_some());
            let select = report.select.as_ref().map(|select| match select {
                Select::Last => "last_invocation",
                Select::Id(_) => "invocation_id",
                Select::Before(_) => "invocation_time",
            });
            let (module, command) = match report.send {
                Some(_) => ("monitor-send-report", "send-report"),
                None => ("monitor-report", "report"),
            };
            let settings = json!({
                "days_back": report.days_back,
                "select": select,
                "disable_samples": report.disable_samples,
            });
            (module, command, settings, report.project_dir.is_some())
        }
        Task::Monitor(monitor) => {
            let settings = json!({
                "days_back": monitor.days_back,
                "timezone": monitor.timezone,
                "group_by": if monitor.settings.group_by_table { "table" } else { "alert" },
                "suppression_interval": monitor.settings.suppression_interval,
                "override_dbt_project_config": monitor.settings.override_config,
                "disable_samples": monitor.settings.disable_samples,
            });
            ("monitor", "monitor", settings, false)
        }
        Task::Listen { .. } => ("listen", "listen", json!({}), false),
        Task::Debug => ("debug", "debug", json!({}), false),
        Task::UploadSourceFreshness { .. } => ("run-operation", "upload-source-freshness", json!({}), true),
        Task::UploadColumnLineage { .. } => ("run-operation", "upload-column-lineage", json!({}), true),
    };
    tracking.start(module, command, settings, has_project_dir);
}

fn run(options: Options, tracking: &mut Tracking) -> Result<ExitCode, Box<dyn Error>> {
    let start = Instant::now();
    if let Task::Listen { monitor, command } = options.task {
        let ready = monitor::check(&monitor)?;
        let code = listen::run(&command, ready, monitor.settings, &options.work_dir)?;
        return Ok(ExitCode::from(code));
    }
    let sending = match &options.task {
        Task::Report(ReportOptions { send: Some(send), .. }) => Some(send_report::check(send, !PAGE.is_empty())?),
        _ => None,
    };
    let ready = match &options.task {
        Task::Monitor(monitor) => Some(monitor::check(monitor)?),
        _ => None,
    };
    let dbt = dbt::Dbt::new(
        options.dbt,
        &options.work_dir,
        options.profiles_dir.as_deref(),
        options.target,
    )?;
    dbt.prepare(&options.package)?;
    match options.task {
        Task::Report(report) => make_report(&dbt, report, sending, start, tracking),
        Task::Monitor(monitor) => monitor::run(&dbt, *monitor, ready.ok_or("not checked")?, tracking),
        Task::Debug => debug(&dbt),
        Task::UploadSourceFreshness {
            project_dir,
            rows_per_insert,
        } => source_freshness::upload(&dbt, &project_dir, rows_per_insert),
        Task::UploadColumnLineage { project_dir } => column_lineage::upload(&dbt, &project_dir),
        Task::Listen { .. } => Err("listen was handled above".into()),
    }?;
    Ok(ExitCode::SUCCESS)
}

fn debug(dbt: &dbt::Dbt) -> Result<(), Box<dyn Error>> {
    dbt.run_operation("gannet_cli.test_conn", &json!({}))
        .map_err(|error| {
            format!("Could not connect to the Gannet db and schema. See details below\n\n{error}")
        })?;
    println!("Connected to the Gannet db and schema successfully");
    Ok(())
}

fn make_report(
    dbt: &dbt::Dbt,
    options: ReportOptions,
    sending: Option<send_report::Ready>,
    start: Instant,
    tracking: &mut Tracking,
) -> Result<(), Box<dyn Error>> {
    let args = macro_args(options.days_back, options.select.as_ref())?;
    let logged = dbt.report_rows(&args)?;
    let dbt_seconds = start.elapsed().as_secs_f64();
    tracking.dbt_said(&logged);

    let rows = |name: &str| logged.get(name).map_or("[]", String::as_str);
    let input = Rows {
        test_results: rows("get_test_results"),
        tests: rows("get_tests"),
        singular_tests: rows("get_singular_tests"),
        source_freshness: rows("get_source_freshness_results"),
        tables: ModelRows {
            seeds: rows("get_seeds"),
            snapshots: rows("get_snapshots"),
            models: rows("get_models"),
            sources: rows("get_sources"),
            exposures: rows("get_exposures"),
            models_runs: rows("get_models_runs"),
            test_coverage: rows("get_dbt_models_test_coverage"),
            depends_on: rows("get_nodes_depends_on_nodes"),
        },
        invocations: rows("get_models_latest_invocations_data"),
        resources_invocation: rows("get_models_latest_invocation"),
        test_invocation: rows("get_test_last_invocation"),
    };
    if options.select.is_some() && input.test_invocation == "[]" {
        eprintln!("No dbt run matches --select: the report shows each test's latest result.");
    }
    let about = About {
        creation_time: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false),
        days_back: options.days_back,
        env: Env {
            project_name: options
                .project_name
                .clone()
                .or_else(|| project_name(rows("get_latest_invocation"))),
            env: Some(options.env),
            warehouse_type: serde_json::from_str(rows("target_type")).ok(),
        },
        disable_samples: options.disable_samples,
    };
    let summed = (input.test_results, input.test_invocation);
    let summary_options = options.send.as_ref().map(|send| SummaryOptions {
        days_back: options.days_back,
        env: about.env.env.clone().unwrap_or_default(),
        project_name: options.project_name.clone(),
        selector: options.select.as_ref().map(told),
        include_description: send.include_description,
        report_url: None,
    });
    let mut data: Report = report(input, about, local_offset)?;
    data.tracking = tracking.page();
    count_tests(tracking, &data)?;
    let compiled = options.project_dir.as_deref().map(|folder| column_lineage::read(dbt, folder));
    let mut value = serde_json::to_value(&data)?;
    let found = match compiled {
        Some(Ok(found)) => {
            println!("Column lineage: {} links.", found.links.len());
            value["column_lineage"] = json!(found.links);
            found.columns
        }
        Some(Err(error)) => {
            eprintln!("Column lineage is left out (it needs dbt v2): {error}");
            Vec::new()
        }
        None => Vec::new(),
    };
    columns::add(&mut value, rows("get_columns"), &found);
    let json = value.to_string();
    fs::write(&options.output, &json)
        .map_err(|error| format!("cannot write {}: {error}", options.output.display()))?;
    println!(
        "Wrote {}: {} tests, {} tables. dbt took {dbt_seconds:.0} s, {:.0} s in all.",
        options.output.display(),
        data.tests.len(),
        data.models.len(),
        start.elapsed().as_secs_f64(),
    );

    if PAGE.is_empty() {
        println!("This build has no report page, so only the data was written.");
    } else {
        fs::write(&options.page, filled(PAGE, &json))
            .map_err(|error| format!("cannot write {}: {error}", options.page.display()))?;
        println!("Wrote {}", options.page.display());
        if options.open_browser {
            open(&options.page);
        }
    }
    match (sending, summary_options) {
        (Some(ready), Some(mut summary_options)) => send_report::send(ready, &options.page, |link| {
            summary_options.report_url = link.map(str::to_owned);
            summary(summed.0, summed.1, &summary_options)
        }),
        _ => Ok(()),
    }
}

/// How many tests the report holds, and how many of them are the package's own kinds rather than dbt's.
fn count_tests(tracking: &mut Tracking, data: &Report) -> Result<(), serde_json::Error> {
    let by_table = serde_json::to_value(&data.test_results)?;
    let kinds: Vec<&Value> = by_table
        .as_object()
        .into_iter()
        .flat_map(|tables| tables.values())
        .filter_map(Value::as_array)
        .flatten()
        .map(|result| &result["metadata"]["test_type"])
        .collect();
    tracking.count("test_result_count", kinds.len());
    tracking.count("gannet_test_count", kinds.iter().filter(|kind| **kind != "dbt_test").count());
    Ok(())
}

fn told(select: &Select) -> String {
    match select {
        Select::Last => "last_invocation".into(),
        Select::Id(id) => format!("invocation_id: {id}"),
        Select::Before(time) => format!("invocation_time: {}", time.format("%Y-%m-%dT%H:%M:%S")),
    }
}

fn filled(page: &str, data: &str) -> String {
    page.replacen("__GANNET_DATA__", &data.replace('<', "\\u003c"), 1)
}

fn open(page: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Ok(full) = std::path::absolute(page) {
        let _ = Command::new(program).arg(full).status();
    }
}

fn main() -> ExitCode {
    let mut tracking = Tracking::new();
    let options = match options(env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            if message == USAGE {
                tracking.help();
            }
            return ExitCode::from(2);
        }
    };
    track_start(&mut tracking, &options.task);
    match run(options, &mut tracking) {
        Ok(code) => {
            tracking.end();
            code
        }
        Err(error) => {
            eprintln!("gannet: {error}");
            tracking.failed(&error.to_string());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(args: &[&str]) -> Result<Options, String> {
        options(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn reads_the_options_with_their_defaults() {
        let options = given(&["report", "--package", "p", "--work-dir", "w"]).unwrap();
        let Task::Report(report) = options.task else {
            panic!("not a report");
        };
        assert_eq!((report.days_back, report.env.as_str()), (30, "dev"));
        let sent = given(&["send-report", "--package", "p", "--work-dir", "w", "--s3-bucket-name", "reports"]).unwrap();
        let Task::Report(sent) = sent.task else {
            panic!("not a report");
        };
        assert_eq!(sent.days_back, 7);
        assert!(given(&["report", "--package", "p", "--days-back", "x"]).is_err());
        assert!(given(&["report", "--colour", "red"]).is_err());
        assert!(given(&["send"]).is_err());
    }

    #[test]
    fn each_command_takes_its_own_options() {
        let freshness = ["run-operation", "upload-source-freshness", "--package", "p", "--work-dir", "w"];
        assert!(given(&freshness).is_err(), "the project is missing");
        let options = given(&[&freshness[..], &["--project-dir", "d"]].concat()).unwrap();
        assert!(matches!(options.task, Task::UploadSourceFreshness { rows_per_insert: 25, .. }));
        assert!(matches!(given(&["debug", "--package", "p", "--work-dir", "w"]).unwrap().task, Task::Debug));
        assert!(given(&["debug", "--package", "p", "--days-back", "3"]).is_err());
        assert!(given(&["run-operation", "something-else"]).is_err());
        let columns = ["run-operation", "upload-column-lineage", "--package", "p", "--work-dir", "w"];
        assert!(given(&columns).is_err(), "the project is missing");
        let options = given(&[&columns[..], &["--project-dir", "d"]].concat()).unwrap();
        assert!(matches!(options.task, Task::UploadColumnLineage { .. }));
    }

    #[test]
    fn send_report_takes_reports_options_and_slacks() {
        let command = ["send-report", "--package", "p", "--work-dir", "w", "--days-back", "3"];
        let slack = ["--slack-channel-name", "data", "--slack-file-name", "r.html", "--disable", "html_attachment"];
        let Task::Report(report) = given(&[&command[..], &slack[..]].concat()).unwrap().task else {
            panic!("not a report");
        };
        let send = report.send.unwrap();
        assert_eq!((report.days_back, report.open_browser, report.page), (3, false, "r.html".into()));
        assert_eq!((send.channel.as_deref(), send.attach), (Some("data"), false));
        assert!(given(&["report", "--package", "p", "--slack-channel-name", "data"]).is_err());
    }

    #[test]
    fn send_report_takes_a_buckets_options() {
        let command = ["send-report", "--package", "p", "--work-dir", "w", "--s3-bucket-name", "reports"];
        let name = ["--bucket-file-path", "team/today.html", "--update-bucket-website", "true"];
        let Task::Report(report) = given(&[&command[..], &name[..]].concat()).unwrap().task else {
            panic!("not a report");
        };
        assert_eq!(report.page, PathBuf::from("today.html"));
        assert!(report.send.unwrap().buckets.any());
        assert!(given(&[&command[..], &["--bucket-file-path", "team/today.txt"]].concat()).is_err());
        assert!(given(&["report", "--package", "p", "--s3-bucket-name", "reports"]).is_err());
    }

    #[test]
    fn reads_the_monitor_options() {
        let command = ["monitor", "--package", "p", "--work-dir", "w", "--slack-webhook", "https://x"];
        let more = ["--env", "dev", "--group-by", "table", "--filters", "tags:a", "--filters", "owners:b"];
        let options = given(&[&command[..], &more[..]].concat()).unwrap();
        let Task::Monitor(monitor) = options.task else {
            panic!("not monitor");
        };
        assert_eq!((monitor.days_back, monitor.settings.group_by_table), (1, true));
        assert_eq!(monitor.settings.env, None, "dev is not shown");
        let bot = ["--slack-token", "xoxb-made-up", "--slack-channel-name", "data"];
        let Task::Monitor(monitor) = given(&[&command[..], &bot[..]].concat()).unwrap().task else {
            panic!("not monitor");
        };
        assert_eq!(monitor.channel.as_deref(), Some("data"));
        assert!(given(&[&command[..], &["--filters", "colour:red"]].concat()).is_err());
        assert!(given(&[&command[..], &["--group-by", "owner"]].concat()).is_err());
        let chat = ["monitor", "--package", "p", "--work-dir", "w", "--google-chat-webhook", "https://y"];
        let Task::Monitor(monitor) = given(&chat).unwrap().task else {
            panic!("not monitor");
        };
        assert_eq!(monitor.google_chat.as_deref(), Some("https://y"));
    }

    #[test]
    fn reads_which_run_to_show() {
        assert_eq!(select("last_invocation"), Ok(Select::Last));
        assert_eq!(select("invocation_id:ab-1"), Ok(Select::Id("ab-1".into())));
        let half_past_two = local_time("2026-12-08 14:30").unwrap();
        assert_eq!(select("invocation_time:2026-12-08T14:30:00"), Ok(Select::Before(half_past_two)));
        assert_eq!(local_time("2026-12-08"), local_time("2026-12-08T00:00:00"));
        for wrong in ["tag:finance", "invocation_id:", "invocation_time:yesterday"] {
            assert!(select(wrong).is_err(), "{wrong}");
        }
        let args = macro_args(7, Some(&Select::Id("ab-1".into()))).unwrap();
        assert_eq!(args, json!({ "days_back": 7, "invocation_id": "ab-1" }));
        assert_eq!(macro_args(7, None).unwrap(), json!({ "days_back": 7 }));
    }

    #[test]
    fn the_data_cannot_end_the_tag_that_holds_it() {
        let page = filled("<script>__GANNET_DATA__</script>", r#"{"a":"</script>"}"#);
        assert_eq!(page, r#"<script>{"a":"\u003c/script>"}</script>"#);
    }

    #[test]
    fn takes_the_project_from_the_last_run() {
        assert_eq!(
            project_name(r#"[{"project_name": "shop"}]"#).as_deref(),
            Some("shop")
        );
        assert_eq!(project_name("[]"), None);
    }
}
