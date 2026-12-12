use wezterm_term::{ProgramStatus, Progress};
use windows::Win32::{
    Foundation::HWND,
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    UI::Shell::{
        ITaskbarList3, TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
        TBPFLAG, TaskbarList,
    },
};

pub(super) use w11term::events::activity::{
    ActivityKind, most_important, prefer_program, program_progress,
};
use w11term::events::activity::{Report, RequestKind};

pub(super) fn tab_header(label: &str, progress: Progress) -> String {
    with_activity(label, Report::from_progress(progress))
}

pub(super) fn program_tab_header(label: &str, status: &ProgramStatus) -> String {
    with_activity(label, Report::from_program(status))
}

fn with_activity(label: &str, report: Option<Report>) -> String {
    report.map_or_else(
        || label.into(),
        |report| format!("{} · {label}", activity_label(report)),
    )
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Activity {
    pub(super) kind: ActivityKind,
    pub(super) label: String,
}

pub(super) fn pane_activity(legacy: Progress, program: Option<&ProgramStatus>) -> Option<Activity> {
    let report = Report::from_reports(legacy, program)?;
    Some(Activity {
        kind: report.state,
        label: activity_label(report),
    })
}

fn activity_label(report: Report) -> String {
    let state = match report.state {
        ActivityKind::Working => {
            return report
                .percent
                .map_or_else(|| "In progress".into(), |n| format!("{n}%"));
        }
        ActivityKind::Paused => "Paused",
        ActivityKind::Done => "Done",
        ActivityKind::Error => "Error",
        ActivityKind::Waiting => match report.request {
            Some(RequestKind::Permission) => "Needs approval",
            Some(RequestKind::Question) => "Needs an answer",
            Some(RequestKind::Auth) => "Needs sign-in",
            None => "Waiting for input",
        },
    };
    report
        .percent
        .map_or_else(|| state.into(), |n| format!("{state} {n}%"))
}

pub(super) fn program_tooltip(label: &str, pane: u64, status: &ProgramStatus) -> String {
    let mut lines = vec![format!("{label} (pane {pane})")];
    for field in [
        status.title.as_deref().or(status.app.as_deref()),
        status.message.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let mut printable = field
            .chars()
            .map(|c| {
                if matches!(c, '\u{2028}' | '\u{2029}') {
                    ' '
                } else {
                    c
                }
            })
            .filter(|&c| {
                !matches!(c, '\u{00ad}' | '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' |
                '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
            });
        let mut text: String = printable.by_ref().take(300).collect();
        if printable.next().is_some() {
            text.push('…');
        }
        if !text.trim().is_empty() {
            lines.push(text);
        }
    }
    lines.join("\n")
}

fn button(progress: Progress) -> (TBPFLAG, Option<u8>) {
    match progress {
        Progress::None => (TBPF_NOPROGRESS, None),
        Progress::Indeterminate => (TBPF_INDETERMINATE, None),
        Progress::Percentage(value) => (TBPF_NORMAL, Some(value)),
        Progress::Error(value) => (TBPF_ERROR, Some(value)),
        Progress::Paused(value) => (TBPF_PAUSED, Some(value)),
    }
}

#[derive(Default)]
pub(super) struct Taskbar {
    list: Option<ITaskbarList3>,
    last: Progress,
}

impl Taskbar {
    pub(super) fn show(&mut self, hwnd: HWND, progress: Progress) {
        if progress == self.last {
            return;
        }
        self.last = progress;
        if let Err(error) = self.update_button(hwnd, progress) {
            log::debug!("Windows taskbar progress: {error}");
            self.list = None;
        }
    }

    pub(super) fn shell_restarted(&mut self) {
        *self = Self::default();
    }

    fn update_button(&mut self, hwnd: HWND, progress: Progress) -> windows::core::Result<()> {
        // Reactor owns the UI thread's COM apartment and this window's HWND.
        unsafe {
            if self.list.is_none() {
                let list: ITaskbarList3 =
                    CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
                list.HrInit()?;
                self.list = Some(list);
            }
            let list = self.list.as_ref().unwrap();
            let (state, value) = button(progress);
            list.SetProgressState(hwnd, state)?;
            if let Some(value) = value {
                list.SetProgressValue(hwnd, value.into(), 100)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Progress::*;
    use wezterm_term::{ProgramBlockKind, ProgramState};

    #[test]
    fn program_header_and_tooltip_attribute_a_plain_text_report_to_its_pane() {
        let status = ProgramStatus {
            state: ProgramState::Blocked,
            kind: Some(ProgramBlockKind::Permission),
            progress: Some(31),
            app: Some("cargo".into()),
            title: Some("Build\u{202e} tests".into()),
            message: Some("Proceed?\u{2028}Confirm in the terminal.".into()),
        };
        assert_eq!(
            program_tab_header("SSH", &status),
            "Needs approval 31% · SSH"
        );
        assert_eq!(program_progress(&status), Paused(31));
        assert!(prefer_program(&status, Percentage(20)));
        assert!(!prefer_program(&status, Error(23)));
        assert_eq!(
            pane_activity(Percentage(20), Some(&status)),
            Some(Activity {
                kind: ActivityKind::Waiting,
                label: "Needs approval 31%".into()
            })
        );
        assert_eq!(
            pane_activity(Error(23), Some(&status)),
            Some(Activity {
                kind: ActivityKind::Error,
                label: "Error 23%".into()
            })
        );
        assert_eq!(pane_activity(None, Option::None), Option::None);
        assert_eq!(
            program_tooltip("Needs approval 31% · SSH", 7, &status),
            "Needs approval 31% · SSH (pane 7)\nBuild tests\nProceed? Confirm in the terminal.",
        );
    }

    #[test]
    fn explorer_priority_is_independent_of_pane_order() {
        let states = [
            None,
            Indeterminate,
            Percentage(90),
            Percentage(12),
            Paused(80),
            Error(70),
            Error(42),
        ];
        for (index, &higher) in states.iter().enumerate() {
            for &lower in &states[..=index] {
                assert_eq!(most_important(higher, lower), higher);
                assert_eq!(most_important(lower, higher), higher);
            }
        }
    }

    #[test]
    fn tab_and_windows_taskbar_distinguish_every_state() {
        for (state, title, flag, value) in [
            (None, "Build", TBPF_NOPROGRESS, Option::None),
            (
                Indeterminate,
                "In progress · Build",
                TBPF_INDETERMINATE,
                Option::None,
            ),
            (Percentage(0), "0% · Build", TBPF_NORMAL, Some(0)),
            (Paused(12), "Paused 12% · Build", TBPF_PAUSED, Some(12)),
            (Error(71), "Error 71% · Build", TBPF_ERROR, Some(71)),
        ] {
            assert_eq!(tab_header("Build", state), title);
            assert_eq!(button(state), (flag, value));
        }
    }
}
