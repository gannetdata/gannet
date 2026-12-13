<p align="center">
  <img src="https://raw.githubusercontent.com/gannetdata/.github/main/profile/banner.png" alt="Gannet: free, open-source observability for dbt" width="100%">
</p>

<p align="center">
  <a href="https://discord.gg/N3qVCDHfEw"><img alt="Join our Discord" src="https://img.shields.io/badge/join-Discord-5865F2?logo=discord&logoColor=white"></a>
  <img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue">
</p>

# Gannet

`gannet` is a command-line program for data teams that use dbt. It reads the results of your dbt runs and
tests from your own warehouse, and turns them into a report you open in your browser. It can also post
alerts to Slack.

Your results stay on your computer and in your warehouse: `gannet` sends them nowhere unless you ask it to
(Slack, a storage bucket).

It may fail on setups we have not tried: if it does, please
[open an issue](https://github.com/gannetdata/gannet/issues).

It works together with the Gannet dbt package, in the repo [`dbt-gannet`](https://github.com/gannetdata/dbt-gannet).
The package runs inside your dbt project and stores the results; this program reads them.

## Why Gannet

- **Know about a failure while dbt is still running.** `gannet listen -- dbt build` tells Slack as soon as
  a test or model fails, with dbt 1.x and 2.
- **Column-level lineage, free.** With dbt 2, `gannet report --project-dir <your project>` shows which column
  feeds which, and lists every column of your tables with its type.
- **One file, no Python to install.** Gannet is a single program written in Rust. (dbt 1.x itself runs on
  Python.)
- **dbt starts once.** The report asks dbt for everything in one call.

## What it does

| Command | What it does |
|---|---|
| `gannet report` | Makes the report: the page `gannet_report.html` and its data `gannet_output.json`. |
| `gannet send-report` | Makes the report, then sends it to Slack, an S3 bucket, a Google Cloud Storage bucket or an Azure container. |
| `gannet monitor` | Sends new test, model and source-freshness failures to Slack, once each. |
| `gannet listen -- dbt build` | Runs your dbt command, and tells Slack while it runs when a test or model fails. |
| `gannet debug` | Checks that `gannet` can reach its tables. |
| `gannet run-operation …` | Saves source freshness, or column-level lineage, into the package's tables. |

Run `gannet` with no arguments to see every option.

## Warehouses tried

| Warehouse | Status |
|---|---|
| DuckDB | Everything, with dbt 1.x and dbt 2 (Fusion). |
| Amazon Redshift | Everything, with dbt 1.x and dbt 2, on Redshift Serverless with made-up data. |
| BigQuery | The report only, in the free sandbox. Saving results needs billing and has not been tried. |
| Others | Not tried. Amazon Athena waits until dbt 2 supports it. |

## Get it

You do not need Rust or Python. Download the file for your system from the
[Releases](https://github.com/gannetdata/gannet/releases) page, unpack it and run `gannet`:
`gannet-windows-x64.zip`, `gannet-mac-apple.tar.gz`, `gannet-mac-intel.tar.gz`, `gannet-linux-x64.tar.gz` or
`gannet-linux-arm64.tar.gz`. The programs are not signed, so Windows or Mac may warn about a file
downloaded in a browser.

If you already have Python, you can install the same program with `pip` or `uv` instead:

```
pip install gannet-observability        # one of the two
uv tool install gannet-observability
```

The **Build** workflow (Actions tab) makes these files for Windows, Mac (Apple and Intel chips) and Linux (x86
and ARM), and adds them to a release when a version is tagged.

## Build it from source

Only if you want to build it yourself: you need [Rust](https://rustup.rs) 1.94.1 or newer. Otherwise,
[download the program](#get-it) instead.

```
cd gannet-cli
cargo build --release
```

The program is `gannet-cli/target/release/gannet` (`gannet.exe` on Windows). The report page is part of
this repo as a built file, `gannet-cli/page/report.html`; the source it is built from is not in this repo.

## Use it on your dbt project

1. Add the package to your project's `packages.yml`:

   ```yaml
   packages:
     - git: "https://github.com/gannetdata/dbt-gannet.git"
       revision: v0.1.0
   ```

   Or clone it beside your dbt project and use the clone:

   ```
   git clone https://github.com/gannetdata/dbt-gannet.git
   ```

   ```yaml
   packages:
     - local: ../dbt-gannet
   ```

2. Add this to your `dbt_project.yml`:

   ```yaml
   flags:
     require_explicit_package_overrides_for_builtin_materializations: false

   models:
     gannet:
       +schema: gannet
   ```

   The flag is for dbt 1.x. Without it, no sample rows of failing tests are kept. dbt 2 needs a small
   override file for that, which is not described here yet.

3. Run dbt:

   ```
   dbt deps
   dbt run --select gannet
   dbt test
   ```

4. Add a profile named `gannet` to your `profiles.yml`. This prints one, when run in your dbt project:

   ```
   dbt run-operation gannet.generate_gannet_cli_profile
   ```

   Copy what it prints into `profiles.yml`, and fill in anything in angle brackets, such as `<PASSWORD>`.

5. Make the report:

   ```
   gannet report
   ```

   The first time, `gannet` downloads its own copy of the package, which needs git. To use a folder you
   already have, such as `dbt_packages/gannet`, give `--package <folder>` or set `GANNET_PACKAGE`.

Before you use it on a real warehouse, know what it does there: the package adds a schema with about 30
tables and views, adds a step at the start and end of every dbt run and test, and saves up to 5 failing
rows per test. To save none, set `test_sample_row_count: 0` under `vars:` in `dbt_project.yml`. The report
holds your SQL, table names and those sample rows: treat it like your data.

## Try it first

`demo/gannet_social/` is a made-up social app on DuckDB, with problems planted on purpose. See its README.

## Contributing

Contributions are welcome, see the [contribution guidelines](https://github.com/gannetdata/gannet/blob/main/CONTRIBUTING.md). To report a security problem, see the
[security policy](https://github.com/gannetdata/gannet/blob/main/SECURITY.md).

## Licence

Apache License 2.0, see `LICENSE`. `NOTICE` holds the notices, and `THIRD-PARTY-NOTICES.txt` the licences
of the libraries the program carries.
