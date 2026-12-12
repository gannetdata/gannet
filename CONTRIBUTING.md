# Contribution guidelines

This is how to work on `gannet`, the program. To work on the dbt package, see
[its contribution guidelines](https://github.com/gannetdata/dbt-gannet/blob/main/CONTRIBUTING.md).

## Getting started

You need [Rust](https://rustup.rs) 1.94.1 or newer.

```
git clone https://github.com/gannetdata/gannet.git
git clone https://github.com/gannetdata/dbt-gannet.git
cd gannet/gannet-cli
cargo build --release
```

The program built from your copy of the code is `target/release/gannet` (`gannet.exe` on Windows).

The report page, `gannet-cli/page/report.html`, is a built file. The source it is built from is not in this
repository, so a pull request cannot change the page. Please open an issue instead.

## First contributions

If you are looking for something to do, browse the [issues](https://github.com/gannetdata/gannet/issues),
especially these:

- [good first issue](https://github.com/gannetdata/gannet/labels/good%20first%20issue)
- [help wanted](https://github.com/gannetdata/gannet/labels/help%20wanted)
- [documentation](https://github.com/gannetdata/gannet/labels/documentation)

You don't need to ask before working on one of them. If you get stuck, comment on the issue and say what you tried
and where you looked, or ask in [Discussions](https://github.com/gannetdata/gannet/discussions) or on
[Discord](https://discord.gg/N3qVCDHfEw).

## Sending changes

We use the usual GitHub [pull request](https://docs.github.com/pull-requests) flow. If the change is a big one, open
an issue first and say what you plan, so we can talk about it before you spend the time.

A good pull request does one thing, says what it is for and why it is right, and has tests for any change in what
the program does.

## Running tests

The tests must pass before a change is merged. From the top folder of the repository:

```
cargo test --manifest-path gannet-core/Cargo.toml
cargo test --manifest-path gannet-cli/Cargo.toml
```

To try the whole program on the demo project (made-up data, DuckDB), with `dbt-gannet` cloned beside this
repository:

```
pip install dbt-core dbt-duckdb
cargo run --manifest-path demo/gannet_social/Cargo.toml -- --no-open --check
```

The code is not formatted with `cargo fmt` yet, so please don't let your editor reformat whole files.
