//! Fondkoll desktop app.
//!
//! Usage:
//!   fondkoll [--config <path>]          open the window
//!   fondkoll --once [--config <path>]   print one estimate per fund and exit

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod history;
mod holdings;
mod lookup;
mod settings;
mod sources;
mod ui;
mod update;

use std::path::PathBuf;
use std::process::ExitCode;

use fondkoll_data::Config;
use fondkoll_engine::{AccuracyView, Snapshot, status_summary};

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

/// Load the config, or fall back to an empty one with a note for the UI.
fn load_config(explicit: Option<&std::path::Path>) -> Result<(Config, String), String> {
    let path = match explicit {
        Some(p) => Some(p.to_path_buf()),
        None => Config::locate(None),
    };
    match path {
        Some(p) => Config::load(&p)
            .map(|c| (c, format!("Config: {}", p.display())))
            .map_err(|e| e.to_string()),
        None => Ok((
            Config::default(),
            "No fondkoll.toml found. Copy config/fondkoll.example.toml to fondkoll.toml next to the program \
             or to %APPDATA%\\fondkoll\\ and add your funds."
                .to_owned(),
        )),
    }
}

fn init_logging() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_env("FONDKOLL_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

fn main() -> ExitCode {
    init_logging();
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
        return run_once(cfg);
    }
    if let Some(dir) = &args.export {
        return run_export(&cfg, dir);
    }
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
