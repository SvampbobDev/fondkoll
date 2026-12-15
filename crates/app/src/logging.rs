//! Logging: to stderr, and for the window app also to a daily log file in
//! `<data_dir>/logs`. Release builds have no console, so the file is what is
//! left to look at when something goes wrong. The level comes from
//! `FONDKOLL_LOG` (an `EnvFilter`, default `info`). Secrets never reach the
//! log: they are held as `Secret` and URLs are redacted.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, fmt};

/// Daily files kept, about a week (the appender may keep one fewer).
const LOG_FILES: usize = 8;

/// The folder the log file is written to, once logging has started with one.
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

fn filter() -> EnvFilter {
    EnvFilter::try_from_env("FONDKOLL_LOG").unwrap_or_else(|_| EnvFilter::new("info"))
}

/// Log to stderr, and to `fondkoll.<date>.log` in `dir` if given. A folder
/// that cannot be created only costs the file: the app runs on.
pub fn init(dir: Option<&Path>) {
    let file = dir.and_then(|d| {
        RollingFileAppender::builder()
            .rotation(Rotation::DAILY)
            .filename_prefix("fondkoll")
            .filename_suffix("log")
            .max_log_files(LOG_FILES)
            .build(d)
            .inspect_err(|e| eprintln!("fondkoll: no log file in {}: {e}", d.display()))
            .ok()
            .map(|appender| (d.to_path_buf(), appender))
    });
    let stderr = fmt::layer().with_writer(std::io::stderr).with_filter(filter());
    let file_layer = file.map(|(d, appender)| {
        let _ = LOG_DIR.set(d);
        fmt::layer()
            .with_ansi(false)
            .with_writer(appender)
            .with_filter(filter())
    });
    if tracing_subscriber::registry()
        .with(stderr)
        .with(file_layer)
        .try_init()
        .is_ok()
        && LOG_DIR.get().is_some()
    {
        log_panics();
        tracing::info!(version = env!("CARGO_PKG_VERSION"), "Fondkoll started");
    }
}

/// Panics go to the log as well, then to the default handler.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        default(info);
    }));
}

/// The folder with the log files, if logging to a file.
pub fn dir() -> Option<&'static Path> {
    LOG_DIR.get().map(PathBuf::as_path)
}

/// Open a folder in the file manager. The path is made absolute with the
/// platform's separators first: Explorer opens Documents instead of a path
/// written with `/`, as `data_dir` may be in `fondkoll.toml`.
pub fn open_folder(dir: &Path) {
    let dir = &std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(e) = std::process::Command::new(program).arg(dir).spawn() {
        tracing::warn!("cannot open {}: {e}", dir.display());
    }
}
