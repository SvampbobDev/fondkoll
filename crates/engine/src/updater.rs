//! Checks for new versions in the background and installs one on request.
//!
//! Runs on its own thread, apart from the engine, so a config reload does not
//! lose what it found. The UI reads [`UpdateState`] from [`Updater::state`]
//! and asks for an install with [`Updater::install`]; once the state is
//! [`UpdateState::Ready`], starting the program again runs the new version.

use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::{DateTime, Utc};
use fondkoll_data::update::{self, GitHubReleases, Release, Version};
use fondkoll_data::{Result, UpdateConfig};
use tokio::sync::{mpsc, watch};

use crate::Notify;

/// Wait after start before the first check, so it does not compete with the
/// first update of the estimates.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(20);
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq)]
pub enum UpdateState {
    /// Checks are off, or not done yet.
    Idle,
    Checking,
    UpToDate {
        checked: DateTime<Utc>,
    },
    /// A newer release with the program for this platform attached.
    /// `installable` is false when it has no checksum or the program's
    /// location is unknown (debug builds).
    Available {
        release: Release,
        installable: bool,
    },
    Downloading {
        version: Version,
    },
    /// Installed; runs from the next start.
    Ready {
        version: Version,
    },
    /// The last check failed (offline, rate limited); retried with the next.
    CheckFailed {
        message: String,
    },
    /// Downloading or installing failed.
    Failed {
        message: String,
    },
}

#[derive(Debug)]
enum Request {
    Check,
    Install,
    Shutdown,
}

/// A running update checker.
#[derive(Debug)]
pub struct Updater {
    current: Version,
    exe: Option<PathBuf>,
    state: watch::Receiver<UpdateState>,
    requests: mpsc::UnboundedSender<Request>,
    thread: Option<JoinHandle<()>>,
}

impl Updater {
    /// Start checking `cfg.repo` for versions newer than `current`. `exe` is
    /// the running program, replaced on install (`None`: notify only).
    pub fn start(cfg: &UpdateConfig, current: Version, exe: Option<PathBuf>, notify: Notify) -> Updater {
        let (state_tx, state_rx) = watch::channel(UpdateState::Idle);
        let (req_tx, req_rx) = mpsc::unbounded_channel();
        if let Some(exe) = &exe {
            update::remove_old(exe);
        }
        let source = if cfg.check {
            let ua = format!("fondkoll/{current}");
            match GitHubReleases::new(&cfg.repo, &ua) {
                Ok(s) => Some(s),
                Err(e) => {
                    let _ = state_tx.send(UpdateState::CheckFailed { message: e.to_string() });
                    None
                }
            }
        } else {
            None
        };
        let thread = source.map(|source| {
            let current = current.clone();
            let exe = exe.clone();
            std::thread::Builder::new()
                .name("fondkoll-updater".into())
                .spawn(move || {
                    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                        Ok(rt) => rt,
                        Err(e) => {
                            let _ = state_tx.send(UpdateState::Failed {
                                message: format!("cannot start runtime: {e}"),
                            });
                            return;
                        }
                    };
                    let worker = Worker {
                        source,
                        current,
                        exe,
                        state: state_tx,
                        notify,
                    };
                    rt.block_on(worker.run(req_rx));
                })
                .expect("spawn updater thread")
        });
        Updater {
            current,
            exe,
            state: state_rx,
            requests: req_tx,
            thread,
        }
    }

    /// The running version.
    pub fn current(&self) -> &Version {
        &self.current
    }

    /// The program an install replaces, as found at start (after the swap,
    /// the running program's own path may name the old file).
    pub fn exe(&self) -> Option<&std::path::Path> {
        self.exe.as_deref()
    }

    pub fn state(&self) -> UpdateState {
        self.state.borrow().clone()
    }

    /// Whether checks run (`[update] check`).
    pub fn enabled(&self) -> bool {
        self.thread.is_some()
    }

    /// Check now instead of waiting for the daily check.
    pub fn check(&self) {
        let _ = self.requests.send(Request::Check);
    }

    /// Download, verify and install the available release.
    pub fn install(&self) {
        let _ = self.requests.send(Request::Install);
    }
}

impl Drop for Updater {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Shutdown);
        // A download in progress is abandoned rather than waited for.
        drop(self.thread.take());
    }
}

struct Worker {
    source: GitHubReleases,
    current: Version,
    exe: Option<PathBuf>,
    state: watch::Sender<UpdateState>,
    notify: Notify,
}

impl Worker {
    fn set(&self, s: UpdateState) {
        let _ = self.state.send(s);
        (self.notify)();
    }

    async fn run(self, mut requests: mpsc::UnboundedReceiver<Request>) {
        let mut wait = FIRST_CHECK_DELAY;
        loop {
            let request = tokio::select! {
                _ = tokio::time::sleep(wait) => Request::Check,
                r = requests.recv() => r.unwrap_or(Request::Shutdown),
            };
            match request {
                Request::Check => {
                    // Once installed, the next start shows the result.
                    if !matches!(
                        *self.state.borrow(),
                        UpdateState::Ready { .. } | UpdateState::Downloading { .. }
                    ) {
                        self.check().await;
                    }
                    wait = CHECK_INTERVAL;
                }
                Request::Install => self.install().await,
                Request::Shutdown => return,
            }
        }
    }

    async fn check(&self) {
        self.set(UpdateState::Checking);
        let state = match self.source.latest().await {
            // A release is created on GitHub first and its program attached
            // by the release workflow minutes later: until then it is not
            // offered.
            Ok(Some(release)) if release.version > self.current && release.asset.is_some() => {
                tracing::info!(version = %release.version, "new version available");
                let installable = self.exe.is_some() && release.asset.as_ref().is_some_and(|a| a.sha256.is_some());
                UpdateState::Available { release, installable }
            }
            Ok(_) => UpdateState::UpToDate { checked: Utc::now() },
            Err(e) => {
                tracing::warn!("update check: {e}");
                UpdateState::CheckFailed { message: e.to_string() }
            }
        };
        self.set(state);
    }

    async fn install(&self) {
        let UpdateState::Available {
            release,
            installable: true,
        } = self.state.borrow().clone()
        else {
            return;
        };
        let (Some(asset), Some(exe)) = (&release.asset, &self.exe) else {
            return;
        };
        self.set(UpdateState::Downloading {
            version: release.version.clone(),
        });
        let result: Result<()> = async {
            let bytes = self.source.download(asset).await?;
            let exe = exe.clone();
            tokio::task::spawn_blocking(move || update::install(&exe, &bytes))
                .await
                .map_err(|e| std::io::Error::other(e.to_string()))?
        }
        .await;
        self.set(match result {
            Ok(()) => {
                tracing::info!(version = %release.version, "installed update");
                UpdateState::Ready {
                    version: release.version.clone(),
                }
            }
            Err(e) => {
                tracing::warn!("update install: {e}");
                UpdateState::Failed {
                    message: format!("Could not install {}: {e}", release.version),
                }
            }
        });
    }
}
