# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Fondkoll is a native Rust desktop app (egui/eframe) that estimates mutual funds' intraday returns from their
holdings, live prices and FX, and compares the estimates with the official NAVs.

**Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before changing code.** It maps the crates, the engine's step
phases, the estimate model, storage, config and the data sources, and has recipes for common changes (new source,
new UI value, new setting, new stored column). [docs/ROADMAP.md](docs/ROADMAP.md) lists planned improvements.
`PLAN.md` (original research and design) and `fondkoll-prompt.md` (original requirements) are local notes,
git-ignored and not in the repository; read them if present.

## Commands

```powershell
cargo build --release --bin fondkoll                 # the app: target/release/fondkoll.exe
cargo run --release -- --once                        # one update, prints estimates + accuracy, then exits
cargo run --release -- --export out                  # stored history as CSV (data/src/export.rs), then exits
cargo run --release -- --config path\to\fondkoll.toml # without --config (or FONDKOLL_CONFIG): %APPDATA%\fondkoll
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p fondkoll-engine accuracy               # one crate, tests whose name contains "accuracy"
cargo test -p fondkoll-data live_yahoo -- --ignored  # live network tests are #[ignore]d
```

Every change should end with fmt, clippy `-D warnings` and the workspace tests passing. Logging: set
`FONDKOLL_LOG` (an `EnvFilter`, e.g. `fondkoll_engine=debug`). Releases are made on GitHub (Releases → Draft a new release, tag `vX.Y.Z`, publish; then set `version` in `Cargo.toml` to it, or CI fails);
`.github/workflows/release.yml` builds the tag and attaches the program, and the app's update check finds it
(`docs/ARCHITECTURE.md`, Updates). Release builds use the Windows GUI subsystem, so
stdout is not visible; use `--once` for console output. The window app also logs to `<data_dir>/logs`.
`.github/workflows/ci.yml` runs the three checks on every push; `live.yml` runs the live tests weekly.

## Rules that are easy to break

* `core` stays free of I/O, async and tokio.
* The UI reads the engine's `Snapshot`; new data reaches the UI through `engine/src/view.rs`. Only the History tab
  reads the database directly, through the read-only `Store::open_reader`.
* SQLite migrations are append-only (`MIGRATIONS` in `data/src/store.rs`).
* API keys and the SEC User-Agent come only from `fondkoll.toml` or environment variables (`[api]`), are held as
  `Secret` and are never logged or hard-coded. Requests to Yahoo/Avanza use the generic `BROWSER_USER_AGENT`.
* `fondkoll.toml` and `.data/` are git-ignored and local to the user; `config/fondkoll.example.toml` is the
  documented template. Keep it in sync when adding settings.
* Yahoo and Avanza endpoints are unofficial: failures must degrade to stale/missing data, never panic.
* HTTP tests use recorded fixtures in `crates/data/tests/fixtures/` with `wiremock`.
* Code, comments and docs are in English. Window texts live in `crates/app/i18n/en.ftl` and `sv.ftl`; add every new
  one to both (a test fails otherwise).
