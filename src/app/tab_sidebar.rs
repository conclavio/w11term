//! Optional companion to the native TabView. Both lists use the same group IDs
//! and the same cache lifetime, including when the focused split changes.
use super::*;
use w11term::tabs::Tab;

const WIDTH: f32 = 240.0;
const MIN_CONTENT: f64 = 800.0;

fn fits(width: f64) -> bool {
    width >= MIN_CONTENT + f64::from(WIDTH)
}

pub(super) fn command_label(enabled: bool, width: f64, focus_mode: bool) -> &'static str {
    match (enabled, fits(width), focus_mode) {
        (true, _, _) => "Hide tab sidebar",
        (false, false, _) => "Show tab sidebar in wide windows",
        (false, true, true) => "Show tab sidebar outside focus mode",
        (false, true, false) => "Show tab sidebar",
    }
}

impl TerminalApp {
    /// DIPs shared by the terminal and its right-hand tools. The title strip,
    /// window overlays and native sizing still use the whole client width.
    pub(super) fn workspace_width(&self) -> f64 {
        (self.width - self.tab_sidebar.width()).max(0.0)
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) left: Rc<Cell<f32>>,
    captions: RefCell<tab_caption::Captions>,
    selected: Cell<Option<(TabId, usize)>>,
    target: ElementRef<Button>,
}

impl State {
    pub(super) fn layout(&self, width: f64, enabled: bool, focus_mode: bool) {
        let show = enabled && !focus_mode && fits(width);
        self.left.set(if show { WIDTH } else { 0.0 });
        if !show && self.selected.take().is_some() {
            self.captions.take();
        }
    }

    pub(super) fn visible(&self) -> bool {
        self.left.get() > 0.0
    }

    pub(super) fn width(&self) -> f64 {
        f64::from(self.left.get())
    }

    pub(super) fn rows(&self, count: usize, scale: f64) -> Option<Rows<'_>> {
        self.visible().then(|| {
            self.captions.borrow_mut().prepare(count, scale);
            Rows {
                state: self,
                entries: Vec::with_capacity(count),
            }
        })
    }

    pub(super) fn reveal(&self, id: TabId) {
        if self.selected.get().is_some_and(|(group, _)| group == id) {
            let _ = self.target.request_bring_into_view();
        }
    }
}

pub(super) struct Rows<'a> {
    state: &'a State,
    entries: Vec<Row<'a>>,
}

struct Row<'a> {
    tab: &'a Tab<AppTab>,
    name: String,
    detail: Option<String>,
    unread: usize,
}

impl<'a> Rows<'a> {
    pub(super) fn add(
        &mut self,
        tab: &'a Tab<AppTab>,
        title: &str,
        header: &str,
        name: &str,
        unread: usize,
    ) {
        let index = self.entries.len();
        // Reserve the number column, button padding and scrollbar. Fit by the
        // same grapheme-aware rule as the strip, keeping distinct host suffixes.
        self.state
            .captions
            .borrow_mut()
            .measure(index, header.to_owned(), title, 174);
        self.entries.push(Row {
            tab,
            name: format!("Sidebar tab {} · {name}", index + 1),
            detail: tab_title::switcher_detail(&tab.value, title),
            unread,
        });
    }

    pub(super) fn view(
        self,
        app: &TerminalApp,
        windows: &[MenuItem; 2],
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let active = app.tabs.active_group_id();
        let labels = self.state.captions.borrow_mut().labels(TabNumbers::Never);
        let count = self.entries.len();
        let rows =
            self.entries
                .into_iter()
                .zip(labels)
                .enumerate()
                .map(|(index, (row, (caption, _)))| {
                    let group = row.tab.group_id();
                    let selected = active == Some(group);
                    let mut button = Button::new()
                        .automation_name(&row.name)
                        .min_height(46.0)
                        .padding(4.0)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Stretch)
                        .style(if selected {
                            ButtonStyle::Accent
                        } else {
                            ButtonStyle::Subtle
                        })
                        .on_click(ctx.callback(move |_| Message::SelectSidebarTab(group)));
                    let mut status = Vec::new();
                    if selected {
                        button = button.element_ref(&self.state.target);
                        status.push("Selected".to_owned());
                        // Reveal on navigation or reorder, never on a busy shell's title refresh.
                        let next = Some((group, index));
                        if self.state.selected.replace(next) != next {
                            ctx.sender().send(Message::RevealSidebarTab(group));
                        }
                    }
                    if row.unread > 0 {
                        status.push(format!("{} unread", row.unread));
                    }
                    if !status.is_empty() {
                        button = button.automation_item_status(status.join(", "));
                    }
                    let mut tip = row.name;
                    let subtitle = match row.detail {
                        Some(detail) => {
                            button = button.automation_help_text(&detail);
                            tip.push('\n');
                            tip.push_str(&detail);
                            TextBlock::new()
                                .font_size(11.0)
                                .text(detail)
                                .text_trimming(TextTrimming::CharacterEllipsis)
                                .into()
                        }
                        None => View::empty(),
                    };
                    let content = Grid::new()
                        .columns([GridLength::Auto, GridLength::STAR])
                        .children((
                            TextBlock::new()
                                .min_width(30.0)
                                .font_size(12.0)
                                .vertical_alignment(VerticalAlignment::Center)
                                .text((index + 1).to_string()),
                            StackPanel::new()
                                .grid_column(1)
                                .vertical_alignment(VerticalAlignment::Center)
                                .children((
                                    TextBlock::new()
                                        .font_size(12.0)
                                        .text(caption)
                                        .text_trimming(TextTrimming::CharacterEllipsis),
                                    subtitle,
                                )),
                        ));
                    KeyedView::new(
                        group.to_string(),
                        button
                            .content(content)
                            .tooltip_with(title_tools::below(tip))
                            .menu(app.tab_header_menu(group, &row.tab.value.page, windows)),
                    )
                });
        let collapse_tip = app
            .appearance
            .read()
            .unwrap()
            .shortcuts
            .get(KeyAction::ToggleTabSidebar.binding())
            .map_or_else(
                || "Hide tab sidebar".to_owned(),
                |chord| format!("Hide tab sidebar ({chord})"),
            );
        let heading = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .children((
                TextBlock::new()
                    .margin(8.0)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(format!("Tabs · {count}")),
                title_tools::button("Find a tab in the sidebar")
                    .grid_column(1)
                    .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::FindTab)))
                    .content(FontIcon::new().glyph("\u{e721}"))
                    .tooltip_with(title_tools::below("Find tab")),
                title_tools::button("Collapse tab sidebar")
                    .grid_column(2)
                    .on_click(
                        ctx.callback(|_| Message::Interaction(InteractionField::TabSidebar, false)),
                    )
                    .content(FontIcon::new().glyph("\u{e76b}"))
                    .tooltip_with(title_tools::below(collapse_tip)),
            ));
        Border::new()
            .grid_row(1)
            .width(self.state.width())
            .horizontal_alignment(HorizontalAlignment::Left)
            .background(Color::rgb(29, 31, 36))
            .padding(6.0)
            .content(
                Grid::new()
                    .rows([GridLength::Auto, GridLength::STAR])
                    .children((
                        heading,
                        ScrollViewer::new()
                            .grid_row(1)
                            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
                            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                            .content(StackPanel::new().spacing(2.0).keyed_children(rows)),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_explains_when_showing_the_sidebar_will_take_effect() {
        assert_eq!(command_label(false, 1040.0, false), "Show tab sidebar");
        assert_eq!(
            command_label(false, 1039.0, false),
            "Show tab sidebar in wide windows"
        );
        assert_eq!(
            command_label(false, 1040.0, true),
            "Show tab sidebar outside focus mode"
        );
        assert_eq!(command_label(true, 800.0, true), "Hide tab sidebar");
    }

    #[test]
    fn sidebar_runs_in_logical_units_and_releases_the_space_and_selection_when_hidden() {
        let state = State::default();
        for (width, enabled, focus, expected) in [
            (1440.0, false, false, 0.0),
            (1039.5, true, false, 0.0),
            (1040.0, true, false, 240.0),
            (1440.0, true, true, 0.0),
            (1440.0, true, false, 240.0),
        ] {
            state.selected.set(Some((3, 2)));
            state.layout(width, enabled, focus);
            assert_eq!(state.width(), expected);
            assert_eq!(state.selected.get().is_some(), expected > 0.0);
        }
    }
}
