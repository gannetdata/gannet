use chrono::{NaiveDateTime, TimeDelta, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs, io};

const WORDS: [&str; 15] = [
    "sunny", "walk", "coffee", "new", "song", "garden", "city", "night", "match", "code", "book",
    "trip", "photo", "friends", "rain",
];
const USERS: i64 = 200;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    fn between(&mut self, low: i64, high: i64) -> i64 {
        low + (self.next() % (high - low + 1) as u64) as i64
    }

    fn index(&mut self, length: usize) -> usize {
        (self.next() % length as u64) as usize
    }

    fn sample(&mut self, length: usize, count: usize) -> Vec<usize> {
        let mut all: Vec<usize> = (0..length).collect();
        for at in 0..count {
            let other = at + self.index(length - at);
            all.swap(at, other);
        }
        all.truncate(count);
        all
    }

    fn text(&mut self) -> String {
        let count = self.between(3, 6) as usize;
        let words = self.sample(WORDS.len(), count);
        words
            .iter()
            .map(|&at| WORDS[at])
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn during(&mut self, now: NaiveDateTime, days_ago: i64) -> NaiveDateTime {
        let today = now.date().and_time(Default::default());
        let start = today - TimeDelta::days(days_ago);
        let end = (start + TimeDelta::days(1)).min(now);
        start + TimeDelta::seconds(self.between(0, (end - start).num_seconds().max(1) - 1))
    }
}

fn stamp(moment: NaiveDateTime) -> String {
    moment.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn write_csv(path: PathBuf, header: &str, rows: Vec<Vec<String>>) -> io::Result<()> {
    let mut text = format!("{header}\n");
    for row in rows {
        text.push_str(&row.join(","));
        text.push('\n');
    }
    fs::write(path, text)
}

fn make_data(folder: &Path, now: NaiveDateTime) -> io::Result<()> {
    let mut rng = Rng(7);

    let mut users = Vec::new();
    for user in 1..=USERS {
        let days_ago = rng.between(31, 120);
        let signed_up = stamp(rng.during(now, days_ago));
        let country = ["AA", "BB", "CC"][rng.index(3)];
        users.push(vec![
            user.to_string(),
            format!("user_{user:03}"),
            format!("user_{user:03}@example.com"),
            signed_up,
            country.to_string(),
        ]);
    }
    write_csv(
        folder.join("raw_users.csv"),
        "user_id,handle,email,signed_up_at,country",
        users,
    )?;

    let mut posts: Vec<Vec<String>> = Vec::new();
    for days_ago in (0..=30).rev() {
        let count = if days_ago == 1 {
            7
        } else {
            rng.between(54, 66)
        };
        for _ in 0..count {
            posts.push(vec![
                (posts.len() + 1).to_string(),
                rng.between(1, USERS).to_string(),
                rng.text(),
                stamp(rng.during(now, days_ago)),
            ]);
        }
    }
    for at in rng.sample(posts.len(), 12) {
        posts[at][2].clear();
    }
    let post_count = posts.len() as i64;
    write_csv(
        folder.join("raw_posts.csv"),
        "post_id,user_id,body,created_at",
        posts,
    )?;

    let mut comments: Vec<Vec<String>> = Vec::new();
    for comment in 1..=2200 {
        let days_ago = rng.between(0, 29);
        comments.push(vec![
            comment.to_string(),
            rng.between(1, post_count).to_string(),
            rng.between(1, USERS).to_string(),
            rng.text(),
            stamp(rng.during(now, days_ago)),
        ]);
    }
    for at in rng.sample(comments.len(), 5) {
        comments[at][1] = (900_000 + at + 1).to_string();
    }
    write_csv(
        folder.join("raw_comments.csv"),
        "comment_id,post_id,user_id,body,created_at",
        comments,
    )?;

    let mut likes: Vec<Vec<String>> = Vec::new();
    let mut moment = now - TimeDelta::days(30);
    while moment < now {
        likes.push(vec![
            (likes.len() + 1).to_string(),
            rng.between(1, post_count).to_string(),
            rng.between(1, USERS).to_string(),
            stamp(moment),
        ]);
        moment += TimeDelta::minutes(rng.between(7, 13));
    }
    write_csv(
        folder.join("raw_likes.csv"),
        "like_id,post_id,user_id,created_at",
        likes,
    )?;

    let pairs: BTreeSet<(i64, i64)> = (0..900)
        .map(|_| (rng.between(1, USERS), rng.between(1, USERS)))
        .collect();
    let mut follows = Vec::new();
    for (follower, followed) in pairs {
        if follower != followed {
            let days_ago = rng.between(0, 29);
            let created = stamp(rng.during(now, days_ago));
            follows.push(vec![follower.to_string(), followed.to_string(), created]);
        }
    }
    write_csv(
        folder.join("raw_follows.csv"),
        "follower_id,followed_id,created_at",
        follows,
    )
}

fn set_up(demo: &Path, work: &Path, package: &Path) -> io::Result<()> {
    let project = work.join("project");
    if project.exists() {
        fs::remove_dir_all(&project)?;
    }
    fs::create_dir_all(project.join("seeds"))?;
    fs::create_dir_all(project.join("models"))?;
    for entry in fs::read_dir(demo.join("models"))? {
        let entry = entry?;
        fs::copy(entry.path(), project.join("models").join(entry.file_name()))?;
    }
    fs::copy(
        demo.join("dbt_project.yml"),
        project.join("dbt_project.yml"),
    )?;
    fs::write(
        project.join("packages.yml"),
        format!("packages:\n  - local: \"{}\"\n", forward(package)),
    )?;

    let database = work.join("data.duckdb");
    if database.exists() {
        fs::remove_file(&database)?;
    }
    let profiles: String = [("gannet_social", "social"), ("gannet", "social_gannet")]
        .iter()
        .map(|(name, schema)| {
            format!(
                "{name}:\n  target: default\n  outputs:\n    default:\n      type: duckdb\n      path: \"{}\"\n      schema: {schema}\n      threads: 1\n",
                forward(&database)
            )
        })
        .collect();
    fs::write(work.join("profiles.yml"), profiles)?;
    make_data(&project.join("seeds"), Utc::now().naive_utc())
}

fn forward(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn run_dbt(dbt: &str, work: &Path, args: &[&str], tests_may_fail: bool) -> Result<(), String> {
    println!("> dbt {}", args.join(" "));
    let project = work.join("project");
    let done = Command::new(dbt)
        .args(args)
        .arg("--project-dir")
        .arg(&project)
        .arg("--profiles-dir")
        .arg(work)
        .current_dir(&project)
        .env("DBT_SEND_ANONYMOUS_USAGE_STATS", "False")
        .output()
        .map_err(|error| {
            format!("cannot start {dbt}: {error}. Install dbt, or set GANNET_DBT to it.")
        })?;
    let said = String::from_utf8_lossy(&done.stdout);
    let summary = said.lines().rfind(|line| line.contains("Done. PASS="));
    println!(
        "{}",
        summary.map_or("", |line| line
            .split_once("  ")
            .map_or(line, |parts| parts.1))
    );
    let allowed = if tests_may_fail { 1 } else { 0 };
    if done.status.code().is_none_or(|code| code > allowed) {
        let errors = String::from_utf8_lossy(&done.stderr);
        return Err(format!("{}\n{}", tail(&said, 3000), tail(&errors, 1000)));
    }
    Ok(())
}

fn tail(text: &str, count: usize) -> String {
    let skip = text.chars().count().saturating_sub(count);
    text.chars().skip(skip).collect()
}

fn check(work: &Path) -> Result<(), String> {
    let read = |name: &str| {
        fs::read_to_string(work.join(name)).map_err(|error| format!("{name}: {error}"))
    };
    let data: Value =
        serde_json::from_str(&read("gannet_output.json")?).map_err(|error| error.to_string())?;
    let mut results = BTreeMap::new();
    for tests in data["test_results"]
        .as_object()
        .into_iter()
        .flat_map(|all| all.values())
    {
        for test in tests.as_array().into_iter().flatten() {
            let status = test["metadata"]["latest_run_status"]
                .as_str()
                .unwrap_or("none");
            *results.entry(status.to_string()).or_insert(0) += 1;
        }
    }
    let expected = BTreeMap::from([
        ("fail".to_string(), 3),
        ("pass".to_string(), 18),
        ("warn".to_string(), 1),
    ]);
    if results != expected {
        return Err(format!("unexpected test results: {results:?}"));
    }
    let page = read("gannet_report.html")?;
    if page.len() <= 1_000_000 || !page.contains("model.gannet_social.comments") {
        return Err("the report page does not hold the data".to_string());
    }
    println!("The report holds {results:?}, and the page has the data.");
    Ok(())
}

fn run() -> Result<(), String> {
    let asked: Vec<String> = env::args().skip(1).collect();
    let has = |flag: &str| asked.iter().any(|arg| arg == flag);
    let demo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let top = demo
        .ancestors()
        .nth(2)
        .ok_or("no folder two above the demo")?;
    let work = top.join(".local").join("gannet_social");

    let package = match env::var_os("GANNET_PACKAGE") {
        Some(folder) => PathBuf::from(folder),
        None => top
            .parent()
            .ok_or("no folder above the repo")?
            .join("dbt-gannet"),
    };
    if !package.join("dbt_project.yml").is_file() {
        return Err(format!(
            "The Gannet dbt package is not in {}. Clone it there, or set GANNET_PACKAGE to its folder.",
            package.display()
        ));
    }
    let built = top
        .join("gannet-cli")
        .join("target")
        .join("release")
        .join(format!("gannet{}", env::consts::EXE_SUFFIX));
    let gannet = match env::var_os("GANNET_BIN") {
        Some(file) => PathBuf::from(file),
        None if built.exists() => built,
        None => PathBuf::from("gannet"),
    };
    let dbt = env::var("GANNET_DBT").unwrap_or_else(|_| "dbt".to_string());

    fs::create_dir_all(&work).map_err(|error| error.to_string())?;
    set_up(demo, &work, &package).map_err(|error| format!("cannot set up the project: {error}"))?;

    run_dbt(&dbt, &work, &["deps"], false)?;
    run_dbt(&dbt, &work, &["run", "--select", "gannet"], false)?;
    run_dbt(&dbt, &work, &["seed"], false)?;
    run_dbt(&dbt, &work, &["run", "--exclude", "package:gannet"], false)?;
    run_dbt(&dbt, &work, &["test", "--exclude", "package:gannet"], true)?;

    let done = Command::new(&gannet)
        .arg("report")
        .arg("--package")
        .arg(&package)
        .arg("--profiles-dir")
        .arg(&work)
        .args(["--dbt", &dbt])
        .arg("--work-dir")
        .arg(work.join("report"))
        .arg("--output")
        .arg(work.join("gannet_output.json"))
        .arg("--page")
        .arg(work.join("gannet_report.html"))
        .args([
            "--open-browser",
            if has("--no-open") { "false" } else { "true" },
        ])
        .env("DBT_SEND_ANONYMOUS_USAGE_STATS", "False")
        .status()
        .map_err(|error| {
            format!(
                "cannot start {}: {error}. Build it first: cargo build --release",
                gannet.display()
            )
        })?;
    if !done.success() {
        return Err("gannet report failed".to_string());
    }
    if has("--check") {
        check(&work)?;
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
