use super::*;
use w11term::ssh::health::LogRange;
use w11term::ssh::health::group::watch::JournalWindow;

pub(super) fn overlap_notice(before: LogRange, after: LogRange) -> View {
    if before == after {
        caption("Both rounds have the same journal window.").into()
    } else if before.overlaps(after) {
        caption("The journal windows overlap and may contain the same entries.").into()
    } else {
        View::empty()
    }
}

const PRESETS: [(u64, &str); 6] = [
    (1, "1 second"),
    (5, "5 seconds"),
    (30, "30 seconds"),
    (60, "1 minute"),
    (300, "5 minutes"),
    (900, "15 minutes"),
];

pub(super) fn chooser(
    window: JournalWindow,
    name: &'static str,
    enabled: bool,
    select: impl Fn(JournalWindow) -> Message + 'static,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(6.0)
        .children((
            caption("Window length").vertical_alignment(VerticalAlignment::Center),
            ComboBox::new()
                .automation_name(name)
                .items_source(PRESETS.map(|(_, label)| label))
                .selected_index(
                    PRESETS
                        .iter()
                        .position(|&(seconds, _)| seconds == u64::from(window)),
                )
                .is_enabled(enabled)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|index| PRESETS.get(index))
                        .and_then(|&(seconds, _)| JournalWindow::try_from(seconds).ok())
                        .map_or(Message::ControlIdle, &select)
                })),
        ))
}
