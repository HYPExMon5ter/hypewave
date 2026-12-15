//! Desktop update policy. Checking and downloading never occupy Studio's work queue.
mod feed;
mod install;
#[cfg(test)]
mod tests;
mod view;

use super::{agent, Mixer, Result};
use feed::{Latest, Release};
use install::{Progress, Staged};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{atomic::Ordering::Relaxed, mpsc, Arc},
    time::{Duration, Instant},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub(super) enum Mode {
    Manual,
    #[default]
    Ask,
    Automatic,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub(super) mode: Mode,
    pub(super) skipped: Option<String>,
    checked_ms: u64,
}

impl Preferences {
    fn wait(&self, now: u64) -> Duration {
        if self.checked_ms == 0 || self.checked_ms > now {
            return Duration::ZERO;
        }
        DAY.saturating_sub(Duration::from_millis(now - self.checked_ms))
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Checking(mpsc::Receiver<Result<Latest>>),
    Unpublished,
    Current,
    Available(Release),
    Downloading {
        release: Release,
        progress: Arc<Progress>,
        result: mpsc::Receiver<Result<Staged>>,
    },
    Ready(Staged),
    Failed(String),
    Installed,
}

impl Phase {
    fn busy(&self) -> bool {
        matches!(
            self,
            Self::Checking(_) | Self::Downloading { .. } | Self::Ready(_)
        )
    }
}

pub struct Updater {
    phase: Phase,
    due: Option<Instant>,
    show: bool,
    percent: u8,
}

impl Default for Updater {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            due: None,
            show: false,
            percent: 0,
        }
    }
}

fn worker<T: Send + 'static>(
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> mpsc::Receiver<Result<T>> {
    let (tx, rx) = mpsc::sync_channel(1);
    // A disconnected channel is handled as a failure, including thread startup errors.
    let _ = std::thread::Builder::new()
        .name("release-update".into())
        .spawn(move || {
            let _ = tx.send(job());
        });
    rx
}

fn poll<T>(rx: &mpsc::Receiver<Result<T>>) -> Option<Result<T>> {
    match rx.try_recv() {
        Ok(result) => Some(result),
        Err(mpsc::TryRecvError::Empty) => None,
        Err(mpsc::TryRecvError::Disconnected) => {
            Some(Err("Update check stopped. Try again.".into()))
        }
    }
}

pub use install::previous;

impl Updater {
    pub fn start(&mut self, prefs: &Preferences, previous: Option<bool>) {
        let delay = match previous {
            Some(true) => {
                self.phase = Phase::Installed;
                DAY
            }
            Some(false) => {
                self.phase = Phase::Failed("The last update did not finish. Check folder permissions or download from GitHub.".into());
                self.show = true;
                RETRY
            }
            None => prefs.wait(agent::now()).max(Duration::from_secs(15)),
        };
        self.due = Some(Instant::now() + delay);
    }

    fn check(&mut self, simulated: bool) {
        if self.phase.busy() {
            return;
        }
        self.show = false;
        self.phase = if simulated {
            Phase::Current
        } else {
            Phase::Checking(worker(feed::check))
        };
    }

    fn download(&mut self, simulated: bool) {
        let Phase::Available(release) = &self.phase else {
            return;
        };
        if simulated {
            return;
        }
        let progress = Arc::new(Progress::default());
        self.show = false;
        self.percent = 0;
        let report = progress.clone();
        let target = release.clone();
        self.phase = Phase::Downloading {
            release: release.clone(),
            progress,
            result: worker(move || install::download(target, &report)),
        };
    }

    fn cancel(&mut self) {
        if let Phase::Downloading { progress, .. } = &self.phase {
            progress.cancel.store(true, Relaxed);
        }
        // Dropping the channel also discards any result racing with cancellation.
        self.phase = match std::mem::take(&mut self.phase) {
            Phase::Ready(s) => Phase::Available(s.release),
            Phase::Downloading { release, .. } => Phase::Available(release),
            Phase::Checking(_) => Phase::Idle,
            other => other,
        };
        self.show = false;
        self.due = Some(Instant::now() + DAY);
    }

    // Return true only when the user has already authorized this download.
    fn checked(&mut self, result: Result<Latest>, prefs: &mut Preferences) -> bool {
        self.show = false;
        self.due = Some(Instant::now() + DAY);
        self.phase = match result {
            Err(message) => {
                self.due = Some(Instant::now() + RETRY);
                Phase::Failed(message)
            }
            Ok(Latest::Current) => {
                prefs.checked_ms = agent::now();
                Phase::Current
            }
            Ok(Latest::Unpublished) => {
                prefs.checked_ms = agent::now();
                Phase::Unpublished
            }
            Ok(Latest::Available(release)) => {
                let skipped = prefs.skipped.as_deref() == Some(&release.version.to_string());
                // An unanswered offer must still be discoverable after closing the app.
                prefs.checked_ms = if skipped { agent::now() } else { 0 };
                self.show = !skipped && prefs.mode != Mode::Manual;
                Phase::Available(release)
            }
        };
        self.show && prefs.mode == Mode::Automatic
    }

    fn skip(&mut self, prefs: &mut Preferences) {
        if let Phase::Available(release) = &self.phase {
            prefs.skipped = Some(release.version.to_string());
            prefs.checked_ms = agent::now();
            self.show = false;
        }
    }

    fn tick(&mut self, prefs: &mut Preferences) -> bool {
        match &self.phase {
            Phase::Checking(rx) => {
                let Some(result) = poll(rx) else {
                    return false;
                };
                if self.checked(result, prefs) {
                    self.download(false);
                }
                true
            }
            Phase::Downloading {
                progress, result, ..
            } => {
                if let Some(result) = poll(result) {
                    self.phase = match result {
                        Ok(staged) => Phase::Ready(staged),
                        Err(error) => Phase::Failed(error),
                    };
                    self.show = true;
                    return true;
                }
                let percent = progress.percent.load(Relaxed);
                std::mem::replace(&mut self.percent, percent) != percent
            }
            _ if !self.phase.busy()
                && prefs.mode != Mode::Manual
                && self.due.is_some_and(|t| t <= Instant::now()) =>
            {
                self.check(false);
                true
            }
            _ => false,
        }
    }

    pub fn close(&mut self, dir: Option<&Path>) {
        if matches!(self.phase, Phase::Downloading { .. }) {
            self.cancel();
        }
        if let (Phase::Ready(staged), Some(dir)) = (std::mem::take(&mut self.phase), dir) {
            staged.finish(dir);
        }
    }
}

impl Mixer {
    pub fn update_tick(&mut self, cx: &mut super::Cx) {
        // Studio jobs replace the workspace on completion. Wait for an idle frame
        // before recording a check so an older workspace cannot undo the preference.
        if self.s.simulated || self.s.dir.is_none() || !self.busy.is_empty() {
            return;
        }
        let prefs = &mut self.s.w.updates;
        let before = prefs.checked_ms;
        if self.updates.tick(prefs) {
            if prefs.checked_ms != before {
                self.dirty = Some(Instant::now());
            }
            cx.notify();
        }
    }

    fn update_mode(&mut self, mode: Mode) {
        let prefs = &mut self.s.w.updates;
        if mode != Mode::Automatic {
            self.updates.cancel();
        }
        if prefs.mode == Mode::Manual && mode != Mode::Manual {
            self.updates.due = Some(Instant::now());
        }
        prefs.mode = mode;
        if mode == Mode::Automatic {
            if let Phase::Available(r) = &self.updates.phase {
                if prefs.skipped.as_deref() != Some(&r.version.to_string()) {
                    self.updates.download(self.s.simulated);
                }
            }
        }
        self.dirty = Some(Instant::now());
    }

    fn skip_update(&mut self) {
        self.updates.skip(&mut self.s.w.updates);
        self.dirty = Some(Instant::now());
    }

    fn cancel_update(&mut self) {
        self.updates.cancel();
        if self.s.w.updates.mode == Mode::Automatic {
            self.skip_update();
        }
    }
}
