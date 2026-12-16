//! A small progress indicator shared by the preset picker and SSH reviews.
use super::*;
use crate::ui_timer::RetryTimer;
use std::sync::Mutex;
use w11term::sftp::{TransferCancel, UtilityArchitecture};

#[derive(Clone, Default)]
pub(super) struct Progress {
    latest: Arc<Mutex<String>>,
    pub cancel: TransferCancel,
}

impl Progress {
    pub fn set(&self, label: String) {
        *self.latest.lock().unwrap() = label;
    }

    pub fn preparing(&self, current: usize, total: usize, name: &str, arch: UtilityArchitecture) {
        self.set(format!(
            "Preparing {current} of {total} · {name} · Linux {}",
            profile_tools::architecture_label(arch)
        ));
    }

    fn label(&self) -> String {
        let latest = self.latest.lock().unwrap();
        if latest.is_empty() {
            "Checking the Windows cache…".into()
        } else {
            latest.clone()
        }
    }
}

// Only the UI owns the task. Copies of a profile draft can temporarily share
// it, so release the worker when the last owner goes away.
pub(super) struct Running {
    task: ComponentTask,
    progress: Progress,
}

impl Running {
    pub fn new(task: ComponentTask, progress: Progress) -> Self {
        Self { task, progress }
    }

    pub fn cancel(&self) {
        self.progress.cancel.cancel();
        self.task.cancel();
    }

    pub fn view(&self) -> View {
        View::component::<Indicator>(self.progress.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.progress.cancel.cancel();
    }
}

impl PartialEq for Progress {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.latest, &other.latest)
    }
}

// Only this mounted view refreshes. No timer when idle and no queued message
// per cache hit or network chunk on the terminal's UI loop.
struct Indicator {
    _timer: Option<RetryTimer>,
}

impl Component for Indicator {
    type Input = Progress;
    type Message = ();

    fn create(_: &Progress, ctx: &ComponentContext<Self>) -> Self {
        let sender = ctx.sender();
        let timer = RetryTimer::with_next_delay(250, move || {
            sender.send(());
            250
        })
        .ok();
        Self { _timer: timer }
    }

    fn view(&self, progress: &Progress, _: &mut ViewContext<Self>) -> View {
        StackPanel::new().spacing(4.0).children((
            TextBlock::new()
                .text(progress.label())
                .text_wrapping(TextWrapping::Wrap),
            ProgressBar::new()
                .automation_name("Preparing Linux tools")
                .is_indeterminate(true),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_attempt_displays_the_latest_build() {
        let current = Progress::default();
        let worker = current.clone();
        let retry = Progress::default();
        worker.preparing(1, 2, "rg", UtilityArchitecture::X86_64);
        assert_eq!(current.label(), "Preparing 1 of 2 · rg · Linux x86-64");
        worker.preparing(2, 2, "jq", UtilityArchitecture::Aarch64);
        assert_eq!(current.label(), "Preparing 2 of 2 · jq · Linux ARM64");
        current.cancel.cancel();
        assert!(worker.cancel.is_cancelled());
        assert!(!retry.cancel.is_cancelled());
        assert_ne!(current.label(), retry.label());
    }
}
