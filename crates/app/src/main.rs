//! Fondkoll desktop app.
//!
//! Usage:
//!   fondkoll [--config <path>]          open the window
//!   fondkoll --once [--config <path>]   print one estimate per fund and exit

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use std::path::PathBuf;
use std::process::ExitCode;

use fondkoll_data::Config;
use fondkoll_engine::{Snapshot, status_summary};

struct Args {
    config: Option<PathBuf>,
    once: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        config: None,
        once: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--once" => args.once = true,
            "--config" => args.config = Some(it.next().ok_or("--config needs a path")?.into()),
            "-h" | "--help" => {
                return Err("usage: fondkoll [--config <path>] [--once]".into());
            }
            other => {
                return Err(format!(
                    "unknown argument `{other}`\nusage: fondkoll [--config <path>] [--once]"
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
    match ui::run(cfg, note) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fondkoll: {e}");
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
                    "  estimate: {} in {}, {} in {} (local {}, FX {}), coverage {:.1}%, confidence {:.0}%",
                    pct(e.nav_return),
                    f.nav_currency,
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
                        "  modelled part: {:.1}% by {} ({} → {:+.3}%), quality {:.2}",
                        r.weight * 100.0,
                        r.method,
                        pct(r.nav_return),
                        r.contribution * 100.0,
                        r.quality
                    );
                }
                println!("  top contributors:");
                for c in e.contributors.iter().take(10) {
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
        if let Some(p) = &f.problem {
            println!("  problem: {p}");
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
