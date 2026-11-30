use super::*;
use windows_reactor::Callback;

pub(super) fn button(label: &str, glyph: &str, enabled: bool, action: Callback<()>) -> View {
    title_tools::button(label)
        .is_enabled(enabled)
        .on_click(action)
        .content(FontIcon::new().glyph(glyph))
        .tooltip_with(title_tools::below(label))
}

pub(super) fn toolbar(
    owner: &Arc<()>,
    directory: Option<(bool, Callback<()>)>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let [memory, threads, io] = process_inspection::buttons(owner, ctx);
    let (separator, folder) = directory.map_or_else(
        || (View::empty(), View::empty()),
        |(enabled, callback)| {
            (
                Border::new()
                    .width(1.0)
                    .height(18.0)
                    .margin(Thickness::xy(3.0, 0.0))
                    .vertical_alignment(VerticalAlignment::Center)
                    .background(Color::rgb(80, 81, 84))
                    .into(),
                button(
                    "Open working directory in Files",
                    "\u{e838}",
                    enabled,
                    callback,
                ),
            )
        },
    );
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .horizontal_alignment(HorizontalAlignment::Left)
        .spacing(3.0)
        .children((
            process_handles::button(owner.clone(), ctx),
            memory,
            threads,
            io,
            separator,
            folder,
        ))
}
