use super::{Action, TabId, message};
use crate::app::TerminalApp;
use w11term::ssh::health::group::comparison::Comparison;
use windows_reactor::*;

pub(super) fn view(
    comparison: &Comparison,
    id: TabId,
    revision: u64,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    Grid::new()
        .margin(16.0)
        .row_spacing(12.0)
        .rows([GridLength::Auto, GridLength::STAR])
        .children((
            StackPanel::new().spacing(8.0).children((
                TextBlock::new()
                    .text("SSH group Health comparison")
                    .font_size(24.0),
                caption(comparison.baseline_caption()),
                caption(comparison.current_caption()),
                Button::new()
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .on_click(ctx.callback(move |_| message(id, Action::CloseComparison(revision))))
                    .content("Back to Health report"),
            )),
            ScrollViewer::new()
                .grid_row(1)
                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                .content(StackPanel::new().spacing(12.0).keyed_children(
                    comparison.hosts().iter().enumerate().map(|(i, host)| {
                        KeyedView::new(
                            i,
                            StackPanel::new()
                                .spacing(4.0)
                                .children((caption(host.title()), caption(host.detail()))),
                        )
                    }),
                )),
        ))
}

fn caption(text: String) -> TextBlock {
    TextBlock::new()
        .text(text)
        .text_wrapping(TextWrapping::Wrap)
}
