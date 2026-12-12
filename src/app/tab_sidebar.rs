//! Optional companion to the native TabView. Both lists use the same group IDs
//! and the same cache lifetime, including when the focused split changes.
use super::*;
use crate::input::TabSidebarWidth;
use std::collections::BTreeSet;
use w11term::{pane_layout::Layout, tabs::Tab};

const DEFAULT_WIDTH: u16 = 240;
const MIN_WIDTH: u16 = 192;
const MAX_WIDTH: u16 = 480;
const STEP: u16 = 48;
const ROW_INSET: u16 = 66;
const DISCLOSURE: u16 = 30;
const PANE_INDENT: u16 = 18;
const MIN_CONTENT: f64 = 800.0;
const RENAME_PANE: &str = "Rename pane…";
const OPTIONS: [KeyAction; 6] = [
    KeyAction::ExpandSidebarTabs,
    KeyAction::CollapseSidebarTabs,
    KeyAction::FitTabSidebar,
    KeyAction::WidenTabSidebar,
    KeyAction::NarrowTabSidebar,
    KeyAction::ResetTabSidebarWidth,
];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Target {
    group: TabId,
    leaf: TabId,
    pane: u64,
}

#[derive(Clone, Copy, Debug)]
pub enum PaneAction {
    Select,
    Zoom,
    Restore,
    Rename,
    Session(pane_menu::Action),
    Alerts,
}

impl Target {
    fn zoomed<T>(self, tabs: &Tabs<T>) -> bool {
        tabs.group_zoomed(self.group) && tabs.group_focus(self.group) == Some(self.leaf)
    }

    fn select<T>(self, tabs: &mut Tabs<T>, action: PaneAction) -> bool {
        // A flyout may outlive a focus change. In particular, never restore
        // a different pane that has since taken over the zoomed view.
        match action {
            PaneAction::Select => {}
            PaneAction::Zoom => {
                if tabs.set_zoom(self.leaf, true).is_none() {
                    return false;
                }
            }
            PaneAction::Restore if self.zoomed(tabs) => {
                tabs.set_zoom(self.leaf, false);
            }
            PaneAction::Restore
            | PaneAction::Rename
            | PaneAction::Session(_)
            | PaneAction::Alerts => return false,
        }
        tabs.select(self.leaf)
    }
}

fn fits(width: f64) -> bool {
    width >= MIN_CONTENT + f64::from(DEFAULT_WIDTH)
}

fn fitted_width(window: f64, desired: u16) -> u16 {
    let available = (window - MIN_CONTENT) as u16;
    desired.clamp(MIN_WIDTH, MAX_WIDTH).min(available)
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
    pub(super) fn sidebar_option_enabled(&self, shortcut: Shortcut, saved: Option<u16>) -> bool {
        match shortcut {
            Shortcut::ExpandSidebarTabs(expand) => {
                self.tab_sidebar.can_expand_all(&self.tabs, expand)
            }
            Shortcut::TabSidebarWidth(action) => self
                .tab_sidebar
                .adjusted_width(action, self.width, saved)
                .is_some(),
            Shortcut::FitTabSidebar => self.tab_sidebar.visible(),
            _ => false,
        }
    }

    pub(super) fn fit_tab_sidebar(&mut self) {
        if !self.tab_sidebar.visible() {
            return;
        }
        let desired = {
            let expanded = self.tab_sidebar.expanded.borrow();
            let unread = self.unread_counts().panes;
            let names = self.tabs.entries().iter().filter_map(|entry| {
                if !expanded.contains(&entry.group_id()) {
                    return None;
                }
                let Page::Terminal(live) = &entry.value.page else {
                    return None;
                };
                let title = pane_title(live, &entry.value.label);
                let count = unread
                    .get(&live.session.pane_id)
                    .copied()
                    .unwrap_or_default();
                Some(unread_label(title, count))
            });
            self.tab_sidebar.captions.borrow().sidebar_width(
                self.tab_sidebar.width() as u16,
                names,
                ROW_INSET + PANE_INDENT,
            )
        };
        if let Some(desired) = desired {
            // Store the preferred size, even if this particular window can
            // only show a narrower list. Future title changes never resize it.
            self.tab_sidebar.divider.cancel();
            let width = desired.clamp(MIN_WIDTH, MAX_WIDTH);
            self.save_tab_sidebar_width((width != DEFAULT_WIDTH).then_some(width));
        }
    }

    pub(super) fn adjust_tab_sidebar(&mut self, action: TabSidebarWidth) {
        let saved = self.appearance.read().unwrap().tab_sidebar_width;
        if let Some(width) = self.tab_sidebar.adjusted_width(action, self.width, saved) {
            self.tab_sidebar.divider.cancel();
            self.save_tab_sidebar_width(width);
        }
    }

    pub(super) fn drag_tab_sidebar(&mut self, epoch: u64, motion: sidebar_resize::Motion) {
        if !self.tab_sidebar.visible() || !fits(self.width) {
            return;
        }
        let maximum = fitted_width(self.width, MAX_WIDTH);
        if let Some(width) = self.tab_sidebar.divider.update(
            epoch,
            motion,
            sidebar_resize::Side::Left,
            self.tab_sidebar.width(),
            (f64::from(MIN_WIDTH), f64::from(maximum)),
        ) {
            self.save_tab_sidebar_width((width != DEFAULT_WIDTH).then_some(width));
        }
    }

    fn save_tab_sidebar_width(&mut self, width: Option<u16>) {
        let previous = self.appearance.read().unwrap().clone();
        if previous.tab_sidebar_width != width {
            let mut updated = previous.clone();
            updated.tab_sidebar_width = width;
            self.persist_preferences(&previous, &updated);
            self.appearance.write().unwrap().tab_sidebar_width = width;
        }
    }

    pub(super) fn sidebar_pane(
        &mut self,
        target: Target,
        action: PaneAction,
        context: &ComponentContext<Self>,
    ) {
        if !self.tab_sidebar.current(&self.tabs, target) {
            return;
        }
        match action {
            PaneAction::Rename => self.rename_listed_pane(target.group, target.leaf, target.pane),
            PaneAction::Session(action) => {
                self.listed_pane_action(target.leaf, target.pane, action, context)
            }
            PaneAction::Alerts => self.update(attention::open_pane(target.pane), context),
            _ if target.select(&mut self.tabs, action) => {
                self.sync_selection(context);
                self.activate(context);
            }
            _ => {}
        }
    }

    /// DIPs shared by the terminal and its right-hand tools. The title strip,
    /// window overlays and native sizing still use the whole client width.
    pub(super) fn workspace_width(&self) -> f64 {
        (self.width - self.tab_sidebar.width()).max(0.0)
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) left: Rc<Cell<f32>>,
    divider: sidebar_resize::Divider,
    options: std::cell::OnceCell<Callback<String>>,
    captions: RefCell<tab_caption::Captions>,
    expanded: RefCell<BTreeSet<TabId>>,
    pane_menus: RefCell<BTreeMap<Target, PaneMenu>>,
    selected: Cell<Option<(TabId, usize, Option<TabId>)>>,
    target: ElementRef<Button>,
}

struct PaneMenu {
    offer: pane_menu::Offer,
    callback: Callback<String>,
}

pub(super) struct Indicators<'a> {
    state: &'a State,
    unread: &'a BTreeMap<u64, usize>,
    activity: BTreeMap<u64, String>,
    connections: BTreeMap<TabId, ConnectionSummary>,
}

#[derive(Default)]
struct ConnectionSummary {
    single: Option<&'static str>,
    prompts: usize,
    pending: usize,
    offline: usize,
}

impl ConnectionSummary {
    fn record(&mut self, status: ssh_status::Status) {
        // A prompt is also a pending login. Count the pane only once and
        // put the action the user can take first in a narrow sidebar.
        if ssh_status::Filter::Prompt.matches(status) {
            self.prompts += 1;
        } else if status.phase.pending() {
            self.pending += 1;
        } else if status.phase.offline() {
            self.offline += 1;
        } else {
            return;
        }
        self.single = Some(status.label());
    }

    fn label(&self, split: bool) -> Option<String> {
        let single = self.single?;
        if !split {
            return Some(single.to_owned());
        }
        let mut labels = Vec::new();
        if self.prompts > 0 {
            let noun = if self.prompts == 1 {
                "prompt"
            } else {
                "prompts"
            };
            labels.push(format!("{} SSH {noun}", self.prompts));
        }
        for (count, label) in [(self.offline, "offline"), (self.pending, "pending")] {
            if count > 0 {
                let prefix = if labels.is_empty() { "SSH " } else { "" };
                labels.push(format!("{count} {prefix}{label}"));
            }
        }
        Some(labels.join(" · "))
    }
}

impl Indicators<'_> {
    // Use the header's snapshot, and only format activity for disclosed rows.
    pub(super) fn record(
        &mut self,
        group: TabId,
        live: &LiveTab,
        progress: wezterm_term::Progress,
        program: Option<&wezterm_term::ProgramStatus>,
    ) {
        if !self.state.visible() {
            return;
        }
        let expanded = self.state.expanded.borrow().contains(&group);
        let pane = live.session.pane_id;
        if matches!(live.source, Source::Ssh(_))
            && let Some(phase) = live.session.events.ssh_connection_phase()
            && phase != w11term::events::SshConnectionPhase::Connected
        {
            let status = ssh_status::Status::new(phase, live.session.frames.load().prompt.as_ref());
            // Show the connection problem in place of a previous program
            // report. Count hidden siblings even when PowerShell has focus.
            if expanded {
                self.activity.insert(pane, status.label().to_owned());
            } else {
                self.connections.entry(group).or_default().record(status);
            }
        } else if expanded && let Some(activity) = taskbar::pane_activity(progress, program) {
            self.activity.insert(pane, activity.label);
        }
    }
}

impl State {
    pub(super) fn indicators<'a>(&'a self, unread: &'a BTreeMap<u64, usize>) -> Indicators<'a> {
        Indicators {
            state: self,
            unread,
            activity: BTreeMap::new(),
            connections: BTreeMap::new(),
        }
    }

    pub(super) fn adjusted_width(
        &self,
        action: TabSidebarWidth,
        window: f64,
        saved: Option<u16>,
    ) -> Option<Option<u16>> {
        if !self.visible() || !fits(window) {
            return None;
        }
        let current = fitted_width(window, saved.unwrap_or(DEFAULT_WIDTH));
        let desired = match action {
            TabSidebarWidth::Narrow => current - STEP,
            TabSidebarWidth::Widen => current + STEP,
            TabSidebarWidth::Reset => return saved.map(|_| None),
        };
        let next = fitted_width(window, desired);
        (next != current).then_some((next != DEFAULT_WIDTH).then_some(next))
    }

    pub(super) fn layout(&self, width: f64, enabled: bool, focus_mode: bool, saved: Option<u16>) {
        let show = enabled && !focus_mode && fits(width);
        let actual = if show {
            let preview = self.divider.preview().map(|w| w.round() as u16);
            fitted_width(width, preview.or(saved).unwrap_or(DEFAULT_WIDTH))
        } else {
            if self.visible() {
                self.divider.cancel();
            }
            0
        };
        self.left.set(f32::from(actual));
        if !show && self.selected.take().is_some() {
            self.captions.take();
            self.pane_menus.borrow_mut().clear();
        }
    }

    pub(super) fn visible(&self) -> bool {
        self.left.get() > 0.0
    }

    pub(super) fn width(&self) -> f64 {
        f64::from(self.left.get())
    }

    fn split<T>(tabs: &Tabs<T>, group: TabId) -> bool {
        matches!(tabs.group_layout(group), Some(Layout::Split { .. }))
    }

    fn can_expand_all<T>(&self, tabs: &Tabs<T>, expand: bool) -> bool {
        let expanded = self.expanded.borrow();
        self.visible()
            && tabs
                .split_group_ids()
                .any(|id| expanded.contains(&id) != expand)
    }

    pub(super) fn expand_all<T>(&self, tabs: &Tabs<T>, expand: bool) {
        if !self.visible() {
            return;
        }
        let mut expanded = self.expanded.borrow_mut();
        expanded.clear();
        if expand {
            expanded.extend(tabs.split_group_ids());
        }
    }

    fn options_menu(
        &self,
        app: &TerminalApp,
        count: usize,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let saved = app.appearance.read().unwrap().tab_sidebar_width;
        let mut items = Vec::new();
        for action in OPTIONS {
            if action == KeyAction::FitTabSidebar {
                items.push(MenuItem::separator("width"));
            }
            let binding = action.binding();
            items.push(command_menu_item(
                binding.id,
                binding.label,
                app.sidebar_option_enabled(action.into(), saved),
            ));
        }
        // Keep the native menu attached across terminal activity updates.
        let callback = self.options.get_or_init(|| {
            ctx.callback(|label: String| {
                OPTIONS
                    .into_iter()
                    .find(|action| action.binding().label == label)
                    .map_or(Message::ControlIdle, |action| {
                        Message::Shortcut(action.into())
                    })
            })
        });
        let label = "Tab sidebar options";
        Button::new()
            .automation_name(label)
            .automation_help_text(format!("{count} tabs"))
            .style(ButtonStyle::Subtle)
            .padding(Thickness::new(8.0, 0.0, 6.0, 0.0))
            .height(36.0)
            .horizontal_alignment(HorizontalAlignment::Left)
            .content(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        TextBlock::new()
                            .vertical_alignment(VerticalAlignment::Center)
                            .text(format!("Tabs · {count}")),
                        FontIcon::new().glyph("\u{e70d}"),
                    ))
                    .tooltip_with(title_tools::below(label)),
            )
            .menu(Menu::new(items, callback.clone()))
    }

    pub(super) fn set_expanded<T>(&self, tabs: &Tabs<T>, group: TabId, expand: bool) {
        if self.visible() && Self::split(tabs, group) {
            if expand {
                self.expanded.borrow_mut().insert(group);
            } else {
                self.expanded.borrow_mut().remove(&group);
            }
        }
    }

    fn accepts<T>(&self, tabs: &Tabs<T>, group: TabId, leaf: TabId) -> bool {
        self.visible()
            && self.expanded.borrow().contains(&group)
            && Self::split(tabs, group)
            && tabs.group_id(leaf) == Some(group)
    }

    fn current(&self, tabs: &Tabs<AppTab>, target: Target) -> bool {
        self.accepts(tabs, target.group, target.leaf)
            && tabs.get(target.leaf).and_then(AppTab::pane_id) == Some(target.pane)
    }

    pub(super) fn rows<'a>(
        &'a self,
        tabs: &'a Tabs<AppTab>,
        count: usize,
        scale: f64,
    ) -> Option<Rows<'a>> {
        self.expanded
            .borrow_mut()
            .retain(|&group| Self::split(tabs, group));
        self.visible().then(|| {
            self.pane_menus
                .borrow_mut()
                .retain(|&target, _| self.current(tabs, target));
            self.captions.borrow_mut().prepare(count, scale);
            Rows {
                state: self,
                tabs,
                entries: Vec::with_capacity(count),
            }
        })
    }

    fn selected_row(
        &self,
        group: TabId,
        index: usize,
        leaf: Option<TabId>,
        ctx: &ViewContext<TerminalApp>,
    ) -> &ElementRef<Button> {
        let next = Some((group, index, leaf));
        if self.selected.replace(next) != next {
            ctx.sender().send(Message::RevealSidebarTab(group));
        }
        &self.target
    }

    pub(super) fn reveal(&self, id: TabId) {
        if self.selected.get().is_some_and(|(group, _, _)| group == id) {
            let _ = self.target.request_bring_into_view();
        }
    }
}

pub(super) struct Rows<'a> {
    state: &'a State,
    tabs: &'a Tabs<AppTab>,
    entries: Vec<Row<'a>>,
}

struct Row<'a> {
    tab: &'a Tab<AppTab>,
    panes: Vec<TabId>,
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
        activity: Option<&taskbar::Activity>,
    ) {
        let index = self.entries.len();
        let panes = match self.tabs.group_layout(tab.group_id()) {
            Some(layout @ Layout::Split { .. }) => layout.leaves(),
            _ => Vec::new(),
        };
        // Reserve the number column, button padding and scrollbar. Fit by the
        // same grapheme-aware rule as the strip, keeping distinct host suffixes.
        self.state.captions.borrow_mut().measure(
            index,
            header.to_owned(),
            title,
            (self.state.width() as u32).saturating_sub(u32::from(
                ROW_INSET + if panes.is_empty() { 0 } else { DISCLOSURE },
            )),
            activity,
        );
        self.entries.push(Row {
            tab,
            panes,
            name: format!("Sidebar tab {} · {name}", index + 1),
            detail: tab_title::switcher_detail(&tab.value, title),
            unread,
        });
    }

    pub(super) fn view(
        self,
        app: &TerminalApp,
        windows: &[MenuItem; 2],
        indicators: &Indicators<'_>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let active = app.tabs.active_group_id();
        let labels = self.state.captions.borrow_mut().labels(TabNumbers::Never);
        let count = self.entries.len();
        let mut rows = Vec::with_capacity(count);
        for (index, (row, (caption, _))) in self.entries.into_iter().zip(labels).enumerate() {
            let group = row.tab.group_id();
            let selected = active == Some(group);
            let expanded = self.state.expanded.borrow().contains(&group);
            let mut button = row_button(&row.name, selected && !expanded)
                .min_height(46.0)
                .on_click(ctx.callback(move |_| Message::SelectSidebarTab(group)));
            let mut status = Vec::new();
            if selected {
                if !expanded {
                    button = button.element_ref(self.state.selected_row(group, index, None, ctx));
                }
                status.push("Selected".to_owned());
            }
            if row.unread > 0 {
                status.push(format!("{} unread", row.unread));
            }
            let mut detail = row.detail;
            if let Some(destination) = &detail {
                button = button.automation_help_text(destination);
            }
            if let Some(connection) = indicators
                .connections
                .get(&group)
                .and_then(|summary| summary.label(!row.panes.is_empty()))
            {
                detail = Some(match detail {
                    Some(destination) => format!("{connection} · {destination}"),
                    None => connection.clone(),
                });
                status.push(connection);
            }
            if !status.is_empty() {
                button = button.automation_item_status(status.join(", "));
            }
            let mut tip = row.name;
            if let Some(line) = &detail {
                tip.push('\n');
                tip.push_str(line);
            }
            let header = button
                .content(row_content((index + 1).to_string(), caption, detail, None))
                .tooltip_with(title_tools::below(tip))
                .button_context_menu(app.tab_header_menu(group, &row.tab.value.page, windows));
            if row.panes.is_empty() {
                rows.push(KeyedView::new(group.to_string(), header));
                continue;
            }

            let verb = if expanded { "Hide" } else { "Show" };
            let name = format!("{verb} {} panes in tab {}", row.panes.len(), index + 1);
            let disclosure = title_tools::button(&name)
                .width(f64::from(DISCLOSURE))
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .on_click(ctx.callback(move |_| Message::ExpandSidebarTab(group, !expanded)))
                .content(FontIcon::new().glyph(if expanded { "\u{e70d}" } else { "\u{e76c}" }))
                .tooltip_with(title_tools::below(name));
            rows.push(KeyedView::new(
                group.to_string(),
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((header, disclosure)),
            ));
            if expanded {
                for (position, &leaf) in row.panes.iter().enumerate() {
                    if let Some(pane) = self
                        .state
                        .pane_row(self.tabs, leaf, index, position, indicators, ctx)
                    {
                        rows.push(pane);
                    }
                }
            }
        }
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
            .margin(Thickness::new(0.0, 6.0, 0.0, 0.0))
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .children((
                self.state.options_menu(app, count, ctx),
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
            .padding(Thickness::new(6.0, 0.0, 0.0, 0.0))
            .content(
                Grid::new()
                    .columns([
                        GridLength::STAR,
                        GridLength::Pixel(sidebar_resize::THICKNESS),
                    ])
                    .rows([GridLength::Auto, GridLength::STAR])
                    .children((
                        heading,
                        ScrollViewer::new()
                            .grid_row(1)
                            .margin(Thickness::new(0.0, 0.0, 0.0, 6.0))
                            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
                            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                            .content(StackPanel::new().spacing(2.0).keyed_children(rows)),
                        Border::new()
                            .grid_column(1)
                            .grid_row_span(2)
                            .content(self.state.divider.view(ctx, Message::DragTabSidebar)),
                    )),
            )
    }
}

fn row_button(name: &str, selected: bool) -> Button {
    Button::new()
        .automation_name(name)
        .padding(4.0)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .style(if selected {
            ButtonStyle::Accent
        } else {
            ButtonStyle::Subtle
        })
}

fn row_content(
    prefix: String,
    title: String,
    detail: Option<String>,
    activity: Option<&str>,
) -> View {
    let text = |label: String, size: f64| {
        TextBlock::new()
            .font_size(size)
            .text(label)
            .text_trimming(TextTrimming::CharacterEllipsis)
    };
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR])
        .children((
            TextBlock::new()
                .min_width(30.0)
                .font_size(12.0)
                .vertical_alignment(VerticalAlignment::Center)
                .text(prefix),
            StackPanel::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .children((
                    text(title, 12.0),
                    detail.map_or_else(View::empty, |line| text(line, 11.0).into()),
                    activity.map_or_else(View::empty, |line| text(line.to_owned(), 11.0).into()),
                )),
        ))
}

impl State {
    fn pane_row(
        &self,
        tabs: &Tabs<AppTab>,
        leaf: TabId,
        index: usize,
        position: usize,
        indicators: &Indicators<'_>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let group = tabs.group_id(leaf)?;
        let AppTab {
            label,
            page: Page::Terminal(live),
        } = tabs.get(leaf)?
        else {
            return None;
        };
        let pane = live.session.pane_id;
        let target = Target { group, leaf, pane };
        let unread = indicators.unread.get(&pane).copied().unwrap_or_default();
        let activity = indicators.activity.get(&pane).map(String::as_str);
        let selected = tabs.active_id() == Some(leaf);
        let focused = tabs.group_focus(group) == Some(leaf);
        let zoomed = target.zoomed(tabs);
        let title = pane_title(live, label);
        let name = format!("Sidebar pane {pane} · {title}");
        let detail = tab_title::pane_destination(live, &title, false);
        let mut button = row_button(&name, selected)
            .margin(Thickness::new(f64::from(PANE_INDENT), 0.0, 0.0, 0.0))
            .min_height(34.0)
            .on_click(ctx.callback(move |_| Message::SidebarPane(target, PaneAction::Select)));
        let mut tip = name;
        let status = pane_status(selected, focused, zoomed, unread, activity);
        if !status.is_empty() {
            tip.push_str(&format!(" · {status}"));
            button = button.automation_item_status(status);
        }
        if selected {
            button = button.element_ref(self.selected_row(group, index, Some(leaf), ctx));
        }
        if let Some(line) = &detail {
            tip.push('\n');
            tip.push_str(line);
            button = button.automation_help_text(line);
        }
        let prefix = if zoomed {
            "⤢".to_owned()
        } else if focused && !selected {
            "›".to_owned()
        } else {
            (position + 1).to_string()
        };
        // A shell can change its title while the context menu is open. Reuse
        // the binding for this session so a refresh leaves the flyout alone.
        let alerts = KeyAction::ShowPaneAlerts.binding().label;
        let offer = pane_menu::Offer::capture(live);
        let mut menus = self.pane_menus.borrow_mut();
        let binding = if let Some(menu) = menus.get(&target).filter(|menu| menu.offer == offer) {
            menu.callback.clone()
        } else {
            let callback = ctx.callback(move |choice: String| {
                let action = match choice.as_str() {
                    "Zoom pane" => PaneAction::Zoom,
                    "Restore panes" => PaneAction::Restore,
                    RENAME_PANE => PaneAction::Rename,
                    label if label == alerts => PaneAction::Alerts,
                    other => match offer.action(other) {
                        Some(action) => PaneAction::Session(action),
                        None => return Message::ControlIdle,
                    },
                };
                Message::SidebarPane(target, action)
            });
            menus.insert(
                target,
                PaneMenu {
                    offer,
                    callback: callback.clone(),
                },
            );
            callback
        };
        let mut items = vec![
            MenuItem::item(
                "zoom-pane",
                if zoomed { "Restore panes" } else { "Zoom pane" },
            ),
            MenuItem::item("rename-pane", RENAME_PANE),
        ];
        offer.append(live, &mut items);
        items.push(MenuItem::item("pane-alerts", alerts));
        let menu = Menu::new(items, binding);
        Some(KeyedView::new(
            format!("pane-{leaf}"),
            button
                .content(row_content(
                    prefix,
                    unread_label(title, unread),
                    detail,
                    activity,
                ))
                .tooltip_with(title_tools::below(tip))
                .button_context_menu(menu),
        ))
    }
}

fn pane_title(live: &LiveTab, label: &str) -> String {
    w11term::diagnostic_text::approval_text_preview(
        live.pane_name.as_ref().map_or(label, |name| name.as_str()),
        128,
    )
}

fn pane_status(
    selected: bool,
    focused: bool,
    zoomed: bool,
    unread: usize,
    activity: Option<&str>,
) -> String {
    let mut status = Vec::new();
    if selected {
        status.push("Selected".to_owned());
    } else if focused {
        status.push("Last focused".to_owned());
    }
    if zoomed {
        status.push("zoomed".to_owned());
    }
    if unread > 0 {
        let noun = if unread == 1 { "alert" } else { "alerts" };
        status.push(format!("{unread} unread {noun}"));
    }
    if let Some(label) = activity {
        status.push(label.to_owned());
    }
    status.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_targets_a_background_pane_and_stale_restore_leaves_its_sibling_alone() {
        let state = State::default();
        let mut tabs = Tabs::default();
        let terminal = || live_tab("shell".into(), Source::Demo, false);
        let left = tabs.insert(terminal());
        let group = tabs.active_group_id().unwrap();
        let right = tabs.split(left, terminal(), Axis::Columns).unwrap();
        let other = tabs.insert(terminal());
        let target = Target {
            group,
            leaf: left,
            pane: tabs.get(left).unwrap().pane_id().unwrap(),
        };
        state.layout(1200.0, true, false, None);
        state.set_expanded(&tabs, group, true);
        assert!(state.current(&tabs, target));
        assert_eq!(tabs.active_id(), Some(other));
        assert!(target.select(&mut tabs, PaneAction::Zoom));
        assert_eq!(tabs.active_id(), Some(left));
        assert!(tabs.zoomed());
        tabs.select(right);
        assert!(!target.select(&mut tabs, PaneAction::Restore));
        assert_eq!(tabs.active_id(), Some(right));
        assert!(tabs.zoomed());
        assert!(target.select(&mut tabs, PaneAction::Zoom));
        assert_eq!(tabs.active_id(), Some(left));
        assert!(target.select(&mut tabs, PaneAction::Restore));
        assert!(!tabs.zoomed());
        assert!(!target.select(&mut tabs, PaneAction::Restore));
        *tabs.get_mut(left).unwrap() = terminal();
        assert!(!state.current(&tabs, target));
    }

    #[test]
    fn sidebar_names_single_ssh_failures_and_counts_hidden_split_problems() {
        use w11term::events::SshConnectionPhase::{self, *};
        let connection_summary = |phases: &[SshConnectionPhase], split| {
            let mut summary = ConnectionSummary::default();
            for phase in phases {
                summary.record(ssh_status::Status::new(phase.clone(), None));
            }
            summary.label(split)
        };
        let reconnecting = Reconnecting { attempt: None };
        let failed = Failed("untrusted".into());
        assert_eq!(connection_summary(&[], false), None);
        assert_eq!(connection_summary(&[Connected], false), None);
        assert_eq!(connection_summary(&[Connected, Connected], true), None);
        assert_eq!(
            connection_summary(std::slice::from_ref(&reconnecting), false).as_deref(),
            Some("SSH reconnecting")
        );
        assert_eq!(
            connection_summary(std::slice::from_ref(&failed), false).as_deref(),
            Some("SSH failed")
        );
        assert_eq!(
            connection_summary(&[Disconnected], true).as_deref(),
            Some("1 SSH offline")
        );
        assert_eq!(
            connection_summary(&[Queued, Connecting], true).as_deref(),
            Some("2 SSH pending")
        );
        assert_eq!(
            connection_summary(
                &[Disconnected, failed, Stopped, Connected, reconnecting],
                true
            )
            .as_deref(),
            Some("3 SSH offline · 1 pending")
        );
    }

    #[test]
    fn collapsed_prompts_take_priority_without_counting_the_same_login_twice() {
        use w11term::{
            events::SshConnectionPhase::*,
            prompts::{Prompt, Question},
        };
        let prompt = Prompt {
            id: 1,
            question: Question::IdentityPassphrase {
                identity: "private".into(),
                retry: false,
            },
        };
        let waiting = ssh_status::Status::new(Connecting, Some(&prompt));
        let mut summary = ConnectionSummary::default();
        summary.record(waiting);
        assert_eq!(
            summary.label(false).as_deref(),
            Some("SSH key passphrase required")
        );
        assert_eq!(summary.label(true).as_deref(), Some("1 SSH prompt"));
        summary.record(ssh_status::Status::new(Queued, None));
        summary.record(ssh_status::Status::new(Disconnected, None));
        summary.record(waiting);
        assert_eq!(
            summary.label(true).as_deref(),
            Some("2 SSH prompts · 1 offline · 1 pending")
        );
    }

    #[test]
    fn pane_alerts_preserve_focus_and_zoom_and_only_abbreviate_the_visual_count() {
        assert_eq!(pane_status(false, false, false, 0, None), "");
        assert_eq!(pane_status(false, false, false, 1, None), "1 unread alert");
        assert_eq!(
            pane_status(false, true, true, 2, None),
            "Last focused, zoomed, 2 unread alerts"
        );
        assert_eq!(
            pane_status(true, true, false, 37, Some("Paused 31%")),
            "Selected, 37 unread alerts, Paused 31%"
        );
        assert_eq!(unread_label("Server".into(), 37), "• 9+  Server");
    }

    #[test]
    fn sidebar_targets_only_current_leaves_of_expanded_split_groups() {
        let state = State::default();
        let mut tabs = Tabs::default();
        let first = tabs.insert(());
        let group = tabs.active_group_id().unwrap();
        let second = tabs.split(first, (), Axis::Columns).unwrap();
        let third = tabs.split(first, (), Axis::Rows).unwrap();
        state.layout(1200.0, true, false, None);
        assert!(!state.accepts(&tabs, group, second));
        state.set_expanded(&tabs, group, true);
        tabs.set_zoom(first, true);
        assert!(state.accepts(&tabs, group, second));
        assert!(tabs.select(second));
        assert!(tabs.zoomed());
        assert!(tabs.move_active_to_new_tab());
        assert!(!state.accepts(&tabs, group, second));
        assert!(state.accepts(&tabs, group, third));
        state.set_expanded(&tabs, group, false);
        assert!(!state.accepts(&tabs, group, third));
        state.set_expanded(&tabs, group, true);
        state.layout(800.0, true, false, None);
        assert!(!state.accepts(&tabs, group, first));
        state.layout(1100.0, true, false, None);
        tabs.remove(third);
        assert!(!state.accepts(&tabs, group, first));
    }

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
    fn all_split_tabs_ignore_singletons_and_preserve_focus_zoom_and_later_splits() {
        let state = State::default();
        let mut tabs = Tabs::default();
        let first = tabs.insert(());
        let left = tabs.active_group_id().unwrap();
        let child = tabs.split(first, (), Axis::Rows).unwrap();
        tabs.set_zoom(child, true);
        let second = tabs.insert(());
        let right = tabs.active_group_id().unwrap();
        tabs.split(second, (), Axis::Columns).unwrap();
        let other = tabs.insert(());
        state.expand_all(&tabs, true);
        assert!(state.expanded.borrow().is_empty());
        state.layout(1240.0, true, false, None);
        assert!(state.can_expand_all(&tabs, true));
        assert!(!state.can_expand_all(&tabs, false));
        state.set_expanded(&tabs, left, true);
        assert!(state.can_expand_all(&tabs, true) && state.can_expand_all(&tabs, false));
        state.expand_all(&tabs, true);
        assert_eq!(*state.expanded.borrow(), BTreeSet::from([left, right]));
        assert!(!state.can_expand_all(&tabs, true));
        assert!(state.can_expand_all(&tabs, false));
        state.expand_all(&tabs, false);
        assert!(state.expanded.borrow().is_empty());
        assert_eq!(tabs.active_id(), Some(other));
        assert!(tabs.group_zoomed(left));
        assert_eq!(tabs.group_focus(left), Some(child));
        state.expand_all(&tabs, true);
        tabs.split(other, (), Axis::Rows).unwrap();
        assert!(state.can_expand_all(&tabs, true));
    }

    #[test]
    fn sidebar_width_clamps_to_the_workspace_without_erasing_the_preference() {
        use TabSidebarWidth::*;
        let state = State::default();
        let saved = Some(384);
        state.layout(1500.0, true, false, saved);
        assert_eq!(state.width(), 384.0);
        state.layout(1088.5, true, false, saved);
        assert_eq!(state.width(), 288.0);
        assert_eq!(state.adjusted_width(Widen, 1088.5, saved), None);
        assert_eq!(state.adjusted_width(Narrow, 1088.5, saved), Some(None));
        assert_eq!(state.adjusted_width(Reset, 1088.5, saved), Some(None));
        state.layout(1000.0, true, false, saved);
        assert!(!state.visible());
        assert_eq!(state.adjusted_width(Narrow, 1000.0, saved), None);
        state.layout(1400.0, true, false, saved);
        assert_eq!(state.width(), 384.0);
        assert_eq!(state.adjusted_width(Reset, 1400.0, None), None);
        assert_eq!(state.adjusted_width(Narrow, 1400.0, Some(1)), None);
        assert_eq!(state.adjusted_width(Widen, 1400.0, Some(u16::MAX)), None);
        assert_eq!(state.adjusted_width(Widen, 1400.0, None), Some(Some(288)));
        assert_eq!(state.adjusted_width(Narrow, 1400.0, None), Some(Some(192)));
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
            state.selected.set(Some((3, 2, None)));
            state.layout(width, enabled, focus, None);
            assert_eq!(state.width(), expected);
            assert_eq!(state.selected.get().is_some(), expected > 0.0);
        }
    }
}
