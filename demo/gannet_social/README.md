# gannet_social: a demo project

A made-up social app (users, posts, comments, likes, follows, daily activity) for showing Gannet's report.
It runs on DuckDB, a database that is one file on your computer. Every row is invented by `src/main.rs`.

## Run it

You need dbt with DuckDB, and [Rust](https://rustup.rs). On Windows, dbt 2 also needs permission to make
links (Developer Mode); dbt 1.x does not.

1. Clone the dbt package beside this repo (`../dbt-gannet`), or put the folder of the package in the
   environment variable `GANNET_PACKAGE`.
2. From the root of this repo:

       cargo build --release --manifest-path gannet-cli/Cargo.toml
       cargo run --manifest-path demo/gannet_social/Cargo.toml

It makes the data, runs dbt and opens the report. Files go to `.local/gannet_social/`. Set `GANNET_DBT`
to use another dbt than the one on your PATH.

## What is wrong on purpose

| In the report | Cause |
|---|---|
| Warning | Some posts have no text |
| Failure | A few comments are on posts that do not exist |
| Volume alert | Yesterday got far fewer posts than usual |
| Schema change | `users` has no `country` column, though it is declared |

All runs happen at once, so the daily charts show only today.
