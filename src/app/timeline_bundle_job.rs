use super::*;
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicU8, Ordering};
use tokio::sync::watch;
use w11term::{sftp::TransferCancel, ssh::health::log_snapshot::timeline_report::bundle::Progress};

const COPYING_OR_VERIFYING: u8 = 0;
const CANCELED: u8 = 1;
const PUBLISHING: u8 = 2;

pub struct Worker {
    state: AtomicU8,
    cancel: TransferCancel,
    progress: watch::Sender<Option<Progress>>,
}

impl Worker {
    pub(super) fn token(&self) -> &TransferCancel {
        &self.cancel
    }

    fn cancel(&self) {
        if self
            .state
            .compare_exchange(
                COPYING_OR_VERIFYING,
                CANCELED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            self.cancel.cancel();
        }
    }

    pub(super) fn observe(&self, progress: Progress) -> Result<()> {
        if progress == Progress::Publishing {
            ensure!(
                self.state
                    .compare_exchange(
                        COPYING_OR_VERIFYING,
                        PUBLISHING,
                        Ordering::AcqRel,
                        Ordering::Acquire
                    )
                    .is_ok(),
                "The portable SSH log timeline operation was canceled"
            );
        } else {
            ensure!(
                self.state.load(Ordering::Acquire) != CANCELED,
                "The portable SSH log timeline operation was canceled"
            );
        }
        self.progress.send_replace(Some(progress));
        #[cfg(feature = "ui-smoke")]
        if progress == (Progress::Copying { percent: 0 })
            && let Some(marker) = std::env::var_os("W11TERM_TEST_TIMELINE_BUNDLE_PAUSE")
        {
            let marker = std::path::Path::new(&marker);
            while marker.exists() && !self.cancel.is_cancelled() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Save,
    Restore,
    BuildBookmarks,
}

impl Kind {
    fn active(self) -> &'static str {
        match self {
            Self::Save => "Saving portable SSH log timeline",
            Self::Restore => "Restoring portable SSH log timeline",
            Self::BuildBookmarks => "Building SSH log bookmark timeline",
        }
    }

    fn cancel_name(self) -> &'static str {
        match self {
            Self::Save => "Cancel portable timeline save",
            Self::Restore => "Cancel portable timeline restore",
            Self::BuildBookmarks => "Cancel bookmark timeline build",
        }
    }

    fn canceling(self) -> &'static str {
        match self {
            Self::Save => "Canceling portable timeline save…",
            Self::Restore => "Canceling portable timeline restore…",
            Self::BuildBookmarks => "Canceling bookmark timeline build…",
        }
    }
}

pub(super) struct Job {
    kind: Kind,
    worker: Arc<Worker>,
    progress: Option<Progress>,
    _updates: Option<crate::ui_timer::RetryTimer>,
}

impl Job {
    pub(super) fn new(kind: Kind) -> Self {
        Self {
            kind,
            worker: Arc::new(Worker {
                state: AtomicU8::new(COPYING_OR_VERIFYING),
                cancel: TransferCancel::default(),
                progress: watch::channel(None).0,
            }),
            progress: None,
            _updates: None,
        }
    }

    pub(super) fn with_updates(
        mut self,
        mut send: impl FnMut(Arc<Worker>, Progress) + 'static,
    ) -> Self {
        let worker = self.worker();
        let mut progress = worker.progress.subscribe();
        self._updates = crate::ui_timer::RetryTimer::new(move || {
            if progress.has_changed().unwrap_or(false)
                && let Some(progress) = *progress.borrow_and_update()
            {
                send(worker.clone(), progress);
            }
        })
        .ok();
        self
    }

    pub(super) fn worker(&self) -> Arc<Worker> {
        self.worker.clone()
    }

    pub(super) fn update(&mut self, worker: &Arc<Worker>, progress: Progress) {
        if Arc::ptr_eq(worker, &self.worker) && !self.canceled() {
            self.progress = Some(progress);
        }
    }

    pub(super) fn cancel(&self, worker: &Arc<Worker>) {
        if Arc::ptr_eq(worker, &self.worker) {
            self.worker.cancel();
        }
    }

    pub(super) fn canceled(&self) -> bool {
        self.worker.state.load(Ordering::Acquire) == CANCELED
    }

    pub(super) fn canceled_label(&self) -> &'static str {
        match self.kind {
            Kind::Save => "Portable timeline save canceled",
            Kind::Restore => "Portable timeline restore canceled",
            Kind::BuildBookmarks => "Bookmark timeline build canceled",
        }
    }

    pub(super) fn view(&self, cancel: Callback<()>) -> View {
        let task = self.kind.active();
        let state = self.worker.state.load(Ordering::Acquire);
        let label = if state == CANCELED {
            self.kind.canceling().into()
        } else {
            match self.progress {
                Some(Progress::Verifying { current, total }) => {
                    format!("{task} · Verifying snapshot {current} of {total}")
                }
                Some(Progress::Copying { percent }) => format!("{task} · Copying {percent}%"),
                Some(Progress::Publishing) => format!("{task} · Finishing…"),
                None => format!("{task}…"),
            }
        };
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                TextBlock::new()
                    .text(label)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text_wrapping(TextWrapping::Wrap),
                Button::new()
                    .automation_name(self.kind.cancel_name())
                    .is_enabled(state == COPYING_OR_VERIFYING)
                    .on_click(cancel)
                    .content("Cancel"),
            ))
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.worker.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_prevents_publishing() {
        let job = Job::new(Kind::Save);
        let worker = job.worker();
        job.cancel(&worker);
        assert!(worker.token().is_cancelled());
        assert!(worker.observe(Progress::Publishing).is_err());
    }

    #[test]
    fn cancellation_cannot_undo_a_started_publication() {
        let job = Job::new(Kind::Restore);
        let worker = job.worker();
        worker.observe(Progress::Publishing).unwrap();
        job.cancel(&worker);
        assert!(!job.canceled());
        assert!(!worker.token().is_cancelled());
    }
}
