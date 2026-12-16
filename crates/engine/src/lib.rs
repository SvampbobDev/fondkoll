//! Orchestration: the live update loop that turns holdings, prices and FX
//! into published estimates. Kept apart from the UI so a future server can
//! reuse it.
//!
//! The engine runs on its own thread with a tokio runtime and publishes
//! immutable [`Snapshot`]s over a `watch` channel. The UI reads the latest
//! snapshot each frame and sends [`Command`]s back.

pub mod accuracy;
mod engine;
mod fund;
pub mod health;
mod model;
mod pricing;
pub mod updater;
pub mod view;

use std::sync::Arc;
use std::thread::JoinHandle;

use chrono::{NaiveDate, Utc};
use fondkoll_data::Config;
use tokio::sync::{mpsc, watch};

pub use accuracy::Tuning;
pub use engine::{Engine, Sources, StepOutcome, status_label, status_summary};
pub use health::{SourceHealth, SourceRole};
pub use updater::{UpdateState, Updater};
pub use view::{
    AccuracyView, EngineStatus, EstimateView, FundView, HoldingView, HoldingsInfo, ModelInfo, NavInfo, OwnedView,
    PortfolioView, Region, ResidualView, Snapshot, ValuationFitView, ValuationWindow, daily_currency_key, owned_view,
    portfolio_view,
};

/// Requests from the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Run an update now instead of waiting.
    Refresh,
    Shutdown,
}

/// Called after each published snapshot (the UI requests a repaint).
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// Something worth a desktop notification (see `[alerts]` in the config).
/// The app words it, in the window's language.
#[derive(Debug, Clone, PartialEq)]
pub enum Alert {
    /// The estimate moved past the threshold since the last NAV.
    EstimateMove {
        fund: String,
        nav_return: f64,
        /// Share of the fund priced live.
        coverage: f64,
    },
    /// A published NAV differs from the final estimate by the threshold.
    NavDiffers {
        fund: String,
        nav_date: NaiveDate,
        nav_return: f64,
        estimated: f64,
    },
}

/// Receives alerts, on the engine thread.
pub type AlertSink = Arc<dyn Fn(Alert) + Send + Sync>;

/// A running engine.
#[derive(Debug)]
pub struct EngineHandle {
    snapshot: watch::Receiver<Arc<Snapshot>>,
    commands: mpsc::UnboundedSender<Command>,
    config: watch::Sender<(Arc<Config>, Option<String>)>,
    thread: Option<JoinHandle<()>>,
}

impl EngineHandle {
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot.borrow().clone()
    }

    pub fn refresh(&self) {
        let _ = self.commands.send(Command::Refresh);
    }

    /// The config the engine runs with.
    pub fn config(&self) -> Arc<Config> {
        self.config.borrow().0.clone()
    }

    /// Restart the engine with a new config, abandoning the current update.
    /// `config_note` replaces the note shown in the status.
    pub fn reload(&self, cfg: Config, config_note: Option<String>) {
        self.config.send_replace((Arc::new(cfg), config_note));
    }

    /// Stop the engine and wait for its thread.
    pub fn shutdown(mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
    }
}

/// Start the engine on a background thread. `config_note` is shown in the
/// UI status (where the config came from).
pub fn start(cfg: Config, config_note: Option<String>, notify: Notify, alerts: AlertSink) -> EngineHandle {
    let (snap_tx, snap_rx) = watch::channel(Arc::new(Snapshot::default()));
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (cfg_tx, cfg_rx) = watch::channel((Arc::new(cfg), config_note.clone()));
    let thread = std::thread::Builder::new()
        .name("fondkoll-engine".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    publish_error(&snap_tx, &notify, format!("cannot start runtime: {e}"), config_note);
                    return;
                }
            };
            rt.block_on(run(cfg_rx, snap_tx, cmd_rx, notify, alerts));
        })
        .expect("spawn engine thread");
    EngineHandle {
        snapshot: snap_rx,
        commands: cmd_tx,
        config: cfg_tx,
        thread: Some(thread),
    }
}

fn publish_error(tx: &watch::Sender<Arc<Snapshot>>, notify: &Notify, msg: String, config_note: Option<String>) {
    tracing::error!("{msg}");
    let mut s = Snapshot::default();
    s.status.errors.push(msg);
    s.status.config_note = config_note;
    let _ = tx.send(Arc::new(s));
    notify();
}

/// Run engines until shut down: one per config, replaced whenever `configs`
/// changes (the update in progress is abandoned).
async fn run(
    mut configs: watch::Receiver<(Arc<Config>, Option<String>)>,
    tx: watch::Sender<Arc<Snapshot>>,
    mut commands: mpsc::UnboundedReceiver<Command>,
    notify: Notify,
    alerts: AlertSink,
) {
    let publish = |s: Arc<Snapshot>| {
        let _ = tx.send(s);
        notify();
    };
    'engines: loop {
        let (cfg, config_note) = configs.borrow_and_update().clone();
        let mut engine = match Sources::from_config(&cfg) {
            Ok(sources) => Engine::new((*cfg).clone(), sources),
            Err(e) => {
                publish_error(&tx, &notify, format!("cannot open data sources: {e}"), config_note);
                // Wait for a config that works.
                tokio::select! {
                    r = configs.changed() => if r.is_err() { return } else { continue 'engines },
                    cmd = commands.recv() => match cmd {
                        Some(Command::Refresh) => continue 'engines,
                        Some(Command::Shutdown) | None => return,
                    },
                }
            }
        };
        engine.status_mut().config_note = config_note;
        engine.set_alert_sink(alerts.clone());
        publish(Arc::new(engine.snapshot(Utc::now())));
        loop {
            let now = Utc::now();
            // A new config that only changes how many units you own is taken
            // in place: the estimate stays and the money shows at once (an
            // update that was running is started again).
            let outcome = tokio::select! {
                o = engine.step(now, &publish) => o,
                r = configs.changed() => if r.is_err() {
                    return
                } else if take_units(&mut engine, &mut configs) {
                    publish(Arc::new(engine.snapshot(Utc::now())));
                    continue
                } else {
                    continue 'engines
                },
            };
            let next = engine.next_run(Utc::now(), outcome);
            engine.status_mut().next_update = Some(next);
            publish(Arc::new(engine.snapshot(Utc::now())));
            let wait = (next - Utc::now()).to_std().unwrap_or_default();
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                r = configs.changed() => if r.is_err() {
                    return
                } else if take_units(&mut engine, &mut configs) {
                    publish(Arc::new(engine.snapshot(Utc::now())));
                } else {
                    continue 'engines
                },
                cmd = commands.recv() => match cmd {
                    Some(Command::Refresh) => {}
                    Some(Command::Shutdown) | None => return,
                },
            }
        }
    }
}

/// If the new config in `configs` differs from the engine's only in how many
/// units of each fund you own, give the engine the new units and return
/// true; otherwise false (the engine must start over).
fn take_units(engine: &mut Engine, configs: &mut watch::Receiver<(Arc<Config>, Option<String>)>) -> bool {
    let (cfg, note) = configs.borrow_and_update().clone();
    if !engine.config().same_except_units(&cfg) {
        return false;
    }
    engine.set_units(&cfg);
    engine.status_mut().config_note = note;
    true
}

/// Run updates until all symbols are resolved and one full estimate is
/// made, then return the snapshot. For `fondkoll --once` and tests.
pub async fn run_once(cfg: Config) -> fondkoll_data::Result<Snapshot> {
    let sources = Sources::from_config(&cfg)?;
    let mut engine = Engine::new(cfg, sources);
    let progress = |s: Arc<Snapshot>| {
        if let Some(a) = &s.status.activity {
            tracing::info!("{a}");
        }
    };
    loop {
        let outcome = engine.step(Utc::now(), &progress).await;
        if !outcome.more_work {
            break;
        }
    }
    Ok(engine.snapshot(Utc::now()))
}
