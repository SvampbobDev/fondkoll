//! Fondkoll desktop app.
//!
//! Usage:
//!
//! ```text
//! fondkoll [--config <path>]                     open the window
//! fondkoll --once [--config <path>]              print one estimate per fund and exit
//! fondkoll --export <folder> [--config <path>]   write the stored history as CSV and exit
//! ```

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod accuracy;
mod chart;
mod fund_list;
mod header;
mod history;
mod holdings;
mod install;
mod locale;
mod logging;
mod lookup;
mod owned;
mod quick_add;
mod settings;
mod sources;
mod theme;
mod ui;
mod update;

use std::path::PathBuf;
use std::process::ExitCode;

use fondkoll_data::Config;
use fondkoll_engine::{AccuracyView, HoldingsInfo, Snapshot, status_summary};

struct Args {
    config: Option<PathBuf>,
    once: bool,
    /// Write the stored history as CSV into this folder and exit.
    export: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        config: None,
        once: false,
        export: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--once" => args.once = true,
            "--export" => args.export = Some(it.next().ok_or("--export needs a folder")?.into()),
            "--config" => args.config = Some(it.next().ok_or("--config needs a path")?.into()),
            "-h" | "--help" => {
                return Err("usage: fondkoll [--config <path>] [--once | --export <folder>]".into());
            }
            other => {
                return Err(format!(
                    "unknown argument `{other}`\nusage: fondkoll [--config <path>] [--once | --export <folder>]"
                ));
            }
        }
    }
    Ok(args)
}

/// Load the config, or fall back to an empty one, with a note for the log.
fn load_config(explicit: Option<&std::path::Path>) -> Result<(Config, String), String> {
    let mut moved = None;
    let path = match explicit {
        Some(p) => Some(p.to_path_buf()),
        None => match move_old_config() {
            Ok(m) => {
                moved = m;
                Config::locate(None)
            }
            // Keep using the old file rather than start without the funds.
            Err((from, e)) => {
                eprintln!("fondkoll: could not move {} to its new place: {e}", from.display());
                Some(from)
            }
        },
    };
    let moved = moved.map_or_else(String::new, |m| format!(" (moved from {})", m.from.display()));
    match path {
        Some(p) => Config::load(&p)
            .map(|c| (c, format!("Config: {}{moved}", p.display())))
            .map_err(|e| e.to_string()),
        None => Ok((
            Config::default(),
            format!(
                "No config yet; Settings saves one to {}",
                Config::default_path().display()
            ),
        )),
    }
}

/// Move API keys saved as plain text in the config into Windows Credential
/// Manager (only for the config in its normal place; see
/// `fondkoll_data::secrets`). If that fails they stay in the file and work.
fn move_keys_to_store(cfg: &Config) {
    let Some(path) = cfg.path.as_deref() else { return };
    let Some(store) = fondkoll_data::secrets::store_for(Some(path)) else {
        return;
    };
    store.forget_removed();
    let result = fondkoll_data::ConfigDocument::open(path).and_then(|mut doc| {
        let n = fondkoll_data::secrets::move_values_to_store(&mut doc, &store)?;
        if n > 0 {
            doc.save()?;
        }
        Ok(n)
    });
    match result {
        Ok(0) => {}
        Ok(n) => tracing::info!("moved {n} API key(s) from the config file to Windows Credential Manager"),
        Err(e) => tracing::warn!("API keys stay in the config file: {e}"),
    }
}

/// Older versions read `fondkoll.toml` from the folder they started in,
/// normally next to the program. Move such a file to the config's one place,
/// once. Not for development builds, and not when `FONDKOLL_CONFIG` names a
/// file.
fn move_old_config() -> Result<Option<fondkoll_data::MovedConfig>, (PathBuf, String)> {
    if cfg!(debug_assertions) || std::env::var_os(fondkoll_data::config::CONFIG_ENV).is_some() {
        return Ok(None);
    }
    let (Ok(exe), Ok(base)) = (std::env::current_exe(), std::env::current_dir()) else {
        return Ok(None);
    };
    let Some(from) = exe.parent().map(|d| d.join(fondkoll_data::config::FILE_NAME)) else {
        return Ok(None);
    };
    fondkoll_data::move_legacy_config(&from, &Config::default_path(), &base).map_err(|e| (from, e.to_string()))
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let (cfg, note) = match load_config(args.config.as_deref()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("fondkoll: {e}");
            return ExitCode::FAILURE;
        }
    };
    if args.once {
        logging::init(None);
        return run_once(cfg);
    }
    if let Some(dir) = &args.export {
        logging::init(None);
        return run_export(&cfg, dir);
    }
    logging::init(Some(&cfg.data_dir().join("logs")));
    tracing::info!("{note}");
    move_keys_to_store(&cfg);
    install::sync_installed_version();
    match ui::run(cfg, note) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fondkoll: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_export(cfg: &Config, dir: &std::path::Path) -> ExitCode {
    let funds: Vec<_> = cfg.funds.iter().map(|f| (f.isin, f.name.clone())).collect();
    let result = fondkoll_data::Store::open_reader(cfg.database_path())
        .and_then(|store| fondkoll_data::export::export_csv(&store, &funds, dir));
    match result {
        Ok(s) => {
            println!(
                "{} NAVs, {} intraday estimates and {} finals written to {}",
                s.navs,
                s.intraday,
                s.finals,
                dir.display()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("fondkoll: export failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_once(cfg: Config) -> ExitCode {
    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("fondkoll: {e}");
            return ExitCode::FAILURE;
        }
    };
    match rt.block_on(fondkoll_engine::run_once(cfg)) {
        Ok(snap) => {
            print_snapshot(&snap);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("fondkoll: {e}");
            ExitCode::FAILURE
        }
    }
}

fn print_accuracy(a: &AccuracyView) {
    let t = &a.tuning;
    let replayed = a.days.iter().filter(|d| d.replayed).count();
    match &t.stats {
        Some(s) => println!(
            "  accuracy: {} days with NAV ({} replayed of {} recorded), mean abs error {:.3}%, RMSE {:.3}%, bias {:+.3}%, direction {}, correlation {}{}",
            s.n,
            replayed,
            a.days.len(),
            s.mean_abs_error * 100.0,
            s.rmse * 100.0,
            s.mean_error * 100.0,
            s.direction_hit_rate
                .map_or("-".into(), |h| format!("{:.0}%", h * 100.0)),
            s.correlation.map_or("-".into(), |c| format!("{c:.2}")),
            if t.outliers > 0 {
                format!(", {} outlier days left out", t.outliers)
            } else {
                String::new()
            }
        ),
        None => println!(
            "  accuracy: {} final estimates, none with a published NAV yet",
            a.days.len()
        ),
    }
    if let Some(te) = t.tracking_error {
        let relative = t
            .relative_error()
            .map(|r| format!(" ({:.0}% of a typical day's move)", r * 100.0))
            .unwrap_or_default();
        println!(
            "  tuning: tracking error {:.3}%{relative}, whole estimate ×{:.2}, modelled part ×{:.2}",
            te * 100.0,
            t.scale,
            t.residual_beta
        );
    }
    for (i, d) in a.days.iter().enumerate().rev().take(5) {
        let note = if d.no_nav {
            "  (no NAV published; in the next day)".to_owned()
        } else {
            let folded: Vec<String> = a.days[..i]
                .iter()
                .rev()
                .take_while(|x| x.no_nav)
                .map(|x| x.nav_date.to_string())
                .collect();
            let mut s = String::new();
            if !folded.is_empty() {
                s.push_str(&format!("  (includes {})", folded.join(", ")));
            }
            if d.replayed {
                s.push_str("  (replayed)");
            }
            s
        };
        println!(
            "    {} estimate {:>7} actual {:>7} error {:>7}{note}",
            d.nav_date,
            pct(d.estimated),
            d.actual.map_or("-".into(), pct),
            d.actual.map_or("-".into(), |a| pct(d.estimated - a)),
        );
    }
}

fn pct(x: f64) -> String {
    format!("{:+.2}%", x * 100.0)
}

/// The line saying the largest holdings carry a newer list's weights.
fn reweighted_line(h: &HoldingsInfo) -> Option<String> {
    let (source, as_of) = h.reweighted.as_ref()?;
    Some(format!("  largest holdings re-weighted from {source} as of {as_of}"))
}

fn print_snapshot(snap: &Snapshot) {
    for f in &snap.funds {
        println!("{} ({})", f.name, f.isin);
        if let Some(h) = &f.holdings {
            println!(
                "  holdings: {} from {} as of {}, {} positions, disclosed {:.1}%, mapped to symbols {:.1}%",
                h.source_kind_label(),
                h.source_id,
                h.as_of,
                h.count,
                h.disclosed_weight * 100.0,
                h.resolved_weight * 100.0
            );
            if let Some(line) = reweighted_line(h) {
                println!("{line}");
            }
        }
        if let Some(r) = f.reference {
            println!("  measured from: {}", r.format("%Y-%m-%d %H:%M UTC"));
        }
        if let Some(n) = &f.last_nav {
            println!(
                "  last NAV: {:.4} {} on {}{}",
                n.value,
                n.currency,
                n.date,
                n.change.map(|c| format!(" ({})", pct(c))).unwrap_or_default()
            );
        }
        if let Some(m) = &f.model {
            println!(
                "  proxy model: {} betas {:?}, R² {:.2} over {} days{}",
                m.symbols.join(", "),
                m.betas.iter().map(|b| (b * 100.0).round() / 100.0).collect::<Vec<_>>(),
                m.r_squared,
                m.n_obs,
                if m.used { ", in use" } else { "" }
            );
        }
        match &f.estimate {
            Some(e) => {
                println!(
                    "  estimate: {} in {}{}, {} in {} (local {}, FX {}), coverage {:.1}%, confidence {:.0}%",
                    pct(e.nav_return),
                    f.nav_currency,
                    e.expected_error
                        .map(|x| format!(" ± {:.2}%", x * 100.0))
                        .unwrap_or_default(),
                    pct(e.base_return),
                    f.base_currency,
                    pct(e.local_return),
                    pct(e.fx_contribution),
                    e.coverage * 100.0,
                    e.confidence.score * 100.0
                );
                println!("  signals: {}", status_summary(e));
                if let Some(r) = &e.residual {
                    println!(
                        "  modelled part: {:.1}% by {} ({} → {:+.3}%), quality {:.2}{}",
                        r.weight * 100.0,
                        r.method,
                        pct(r.nav_return),
                        r.contribution * 100.0,
                        r.quality,
                        if r.beta == 1.0 {
                            String::new()
                        } else {
                            format!(", tuned ×{:.2}", r.beta)
                        }
                    );
                }
                println!("  top contributors:");
                for c in e.top_contributors(10) {
                    println!(
                        "    {:<34} {:>10} w {:>5.2}% price {:>7} fx {:>7} contrib {:>7}",
                        truncate(&c.name, 34),
                        c.symbol.as_deref().unwrap_or("-"),
                        c.weight * 100.0,
                        pct(c.price_return),
                        pct(c.fx_return),
                        format!("{:+.3}%", c.contribution * 100.0)
                    );
                }
            }
            None => println!("  no estimate yet"),
        }
        if let Some(a) = &f.accuracy {
            print_accuracy(a);
        }
        if let Some(p) = &f.problem {
            println!("  problem: {p}");
        }
    }
    if !snap.status.sources.is_empty() {
        println!(
            "
sources:"
        );
        for s in &snap.status.sources {
            let state = if s.is_healthy() {
                "ok"
            } else if s.rate_limited {
                "rate limited"
            } else {
                "failing"
            };
            print!(
                "  {:<9} {:<14} {:<12} {:>4} calls {:>3} failed",
                s.role.label(),
                s.id,
                state,
                s.calls,
                s.failures
            );
            match &s.last_failure {
                Some((_, why)) => println!("  last failure: {}", truncate(why, 80)),
                None => println!(),
            }
        }
    }
    for e in &snap.status.errors {
        eprintln!("warning: {e}");
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        s.chars().take(n - 1).chain(std::iter::once('…')).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_console_says_when_holdings_are_reweighted() {
        let mut h = HoldingsInfo {
            source_id: "fi_se".into(),
            source_kind: fondkoll_core::SourceKind::Regulatory,
            as_of: "2026-09-30".parse().unwrap(),
            count: 3,
            disclosed_weight: 1.0,
            resolved_weight: 1.0,
            unresolved_pending: 0,
            reweighted: None,
        };
        assert_eq!(reweighted_line(&h), None);
        h.reweighted = Some(("avanza".into(), "2026-11-30".parse().unwrap()));
        assert_eq!(
            reweighted_line(&h).as_deref(),
            Some("  largest holdings re-weighted from avanza as of 2026-11-30")
        );
    }
}
