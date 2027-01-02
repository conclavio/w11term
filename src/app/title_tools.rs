use super::*;

const BUTTON_WIDTH: f64 = 36.0;
pub(super) const INBOX_WIDTH: f64 = 50.0;
const GAP: f64 = 2.0;
const CAPTION_BUTTONS: f64 = 3.0 * 48.0;
const CAPTION_GAP: f64 = 16.0;
const CAPTION_RESERVE: f64 = CAPTION_BUTTONS + CAPTION_GAP;
pub(super) const TAB_PLACEMENTS: [(TabPlacement, &str); 3] = [
    (TabPlacement::Top, "Top"),
    (TabPlacement::Left, "Left (when space allows)"),
    (TabPlacement::Both, "Top and left (when space allows)"),
];
pub(super) const TAB_WIDTHS: [(TabWidth, &str); 4] = [
    (TabWidth::Compact, "Compact"),
    (TabWidth::Standard, "Standard"),
    (TabWidth::Wide, "Wide"),
    (TabWidth::Adaptive, "Adaptive"),
];
pub(super) const TAB_NUMBERS: [(TabNumbers, &str); 3] = [
    (TabNumbers::Duplicates, "Matching titles only"),
    (TabNumbers::Always, "Always"),
    (TabNumbers::Never, "Never"),
];
pub(super) const TOOLBAR_MODES: [(ToolbarMode, &str); 3] = [
    (ToolbarMode::Automatic, "Automatic"),
    (ToolbarMode::Compact, "Compact (tools menu and inbox)"),
    (ToolbarMode::Minimal, "Minimal (New tab and More only)"),
];
const DRAG_RESERVE: f64 = 28.0;
const TAB_ACTIONS_WIDTH: f64 = 2.0 * BUTTON_WIDTH;
const FULL_TOOLS_WIDTH: f64 = 5.0 * (BUTTON_WIDTH + GAP) + INBOX_WIDTH;
const COMPACT_TOOLS_WIDTH: f64 = 2.0 * (BUTTON_WIDTH + GAP) + INBOX_WIDTH;
const TAB_CHROME_RESERVE: f64 = 390.0;
const MIN_TAB_STRIP_WIDTH: f64 = 140.0;

const SHOW_FILES: &str = "Show SFTP files";
const HIDE_FILES: &str = "Hide SFTP files";
pub(super) const FIND_SCROLLBACK: &str = "Find in scrollback";

pub(super) fn files_visibility(label: &str) -> Option<bool> {
    match label.split_once("    ").map_or(label, |(title, _)| title) {
        SHOW_FILES => Some(true),
        HIDE_FILES => Some(false),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tools {
    Full,
    Compact,
    Hidden,
}

pub(super) struct Layout {
    pub(super) content_width: f64,
    pub(super) tab_width: f64,
    tools: Tools,
}

impl Layout {
    pub(super) fn has_pane_tools(&self) -> bool {
        self.tools != Tools::Hidden
    }

    pub(super) fn caption_width(&self, tabs: usize, pinned: bool) -> u32 {
        // WinUI's equal-width tabs scroll at their minimum width. Leave room
        // for padding and the close button, all in device-independent pixels.
        let item = ((self.tab_width - 16.0) / tabs.max(1) as f64).max(100.0);
        (item - if pinned { 20.0 } else { 52.0 }) as u32
    }

    // WinUI's TitleBar template uses the physical AppWindow right inset as
    // DIPs and adds a 48 DIP drag column. Reclaim the extra padding while
    // retaining a gap at the caption buttons and a separate central drag area.
    pub(super) fn right_margin(dpi: u32) -> f64 {
        let scale = f64::from(dpi.max(96)) / 96.0;
        CAPTION_RESERVE - (CAPTION_BUTTONS * scale + 48.0)
    }

    pub(super) fn new(
        window_width: f64,
        tabs: usize,
        preference: TabWidth,
        toolbar: ToolbarMode,
    ) -> Self {
        let width = (window_width - CAPTION_RESERVE).max(TAB_ACTIONS_WIDTH);
        let strip = |item: f64| {
            if tabs == 0 {
                0.0
            } else {
                tabs as f64 * item + 16.0
            }
        };
        let wide = strip(192.0);
        // Adaptive chooses the same tools as Standard. Only after that
        // decision can it spend the remaining drag space on wider titles.
        let preferred = match preference {
            TabWidth::Compact => strip(110.0),
            TabWidth::Standard | TabWidth::Adaptive => strip(143.0),
            TabWidth::Wide => wide,
        };
        // Keep the former tab-strip budget when the tabs start to crowd. WinUI
        // can leave a newly selected tab outside the realized header range.
        let tab_budget =
            preferred.min((window_width - TAB_CHROME_RESERVE).max(MIN_TAB_STRIP_WIDTH));
        let room_for_tools = width - TAB_ACTIONS_WIDTH - DRAG_RESERVE - tab_budget;
        let (tools, tool_width) =
            if toolbar == ToolbarMode::Automatic && room_for_tools >= FULL_TOOLS_WIDTH {
                (Tools::Full, FULL_TOOLS_WIDTH)
            } else if toolbar != ToolbarMode::Minimal && room_for_tools >= COMPACT_TOOLS_WIDTH {
                (Tools::Compact, COMPACT_TOOLS_WIDTH)
            } else {
                (Tools::Hidden, 0.0)
            };
        // New tab and More share the native RightHeader with the optional tools.
        // WinUI can clip Content independently of this tab-width estimate.
        let content_width = width - tool_width - TAB_ACTIONS_WIDTH;
        let tabs_available = (content_width - DRAG_RESERVE).max(0.0);
        let tab_width = if preference == TabWidth::Adaptive {
            wide
        } else {
            preferred
        };
        Self {
            content_width,
            tab_width: tab_width.min(tabs_available),
            tools,
        }
    }
}

pub(super) fn button(name: &str) -> Button {
    Button::new()
        .style(ButtonStyle::Subtle)
        .padding(0.0)
        .horizontal_content_alignment(HorizontalAlignment::Center)
        .vertical_content_alignment(VerticalAlignment::Center)
        .width(BUTTON_WIDTH)
        .height(36.0)
        .automation_name(name)
}

pub(super) fn below(text: impl Into<String>) -> Tooltip {
    Tooltip::text(text).placement(TooltipPlacement::Bottom)
}

pub(super) fn toolbar_button(
    name: &str,
    glyph: &str,
    enabled: bool,
    callback: Callback<()>,
) -> View {
    button(name)
        .width(32.0)
        .height(32.0)
        .is_enabled(enabled)
        .on_click(callback)
        .content(FontIcon::new().glyph(glyph).tooltip_with(below(name)))
}

pub(super) fn new_tab_button(items: Vec<MenuItem>, ctx: &ViewContext<TerminalApp>) -> View {
    View::component::<NewTabMenu>(NewTabInput {
        items,
        sender: ctx.sender(),
    })
}

struct NewTabMenu(LocalSender<Message>);

#[derive(Clone)]
struct NewTabInput {
    items: Vec<MenuItem>,
    sender: LocalSender<Message>,
}

impl PartialEq for NewTabInput {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}

impl Component for NewTabMenu {
    type Input = NewTabInput;
    type Message = ();

    fn create(input: &NewTabInput, _: &ComponentContext<Self>) -> Self {
        Self(input.sender.clone())
    }

    fn view(&self, input: &NewTabInput, _: &mut ViewContext<Self>) -> View {
        button("New tab")
            .content(FontIcon::new().glyph("\u{e710}"))
            .menu(Menu::new(
                input.items.clone(),
                self.0.callback(Message::ProfileMenu),
            ))
    }
}

impl TerminalApp {
    pub(super) fn scrollback_find_item(&self) -> MenuItem {
        self.binding_menu_enabled(
            "find-scrollback",
            FIND_SCROLLBACK,
            KeyAction::Find,
            matches!(
                self.tabs.active().map(|tab| &tab.page),
                Some(Page::Terminal(live)) if live.find_available()
            ),
        )
    }

    pub(super) fn pane_layout_items(&self, arrangement: &PaneArrangement) -> Vec<MenuItem> {
        let mut items = Vec::from(self.split_items(arrangement));
        items.push(self.pane_text_size_menu());
        if self.active_layout_is_split() {
            items.push(MenuItem::separator("layout-adjustments"));
            items.push(self.pane_zoom_item());
            items.extend(self.split_arrangement_items(arrangement));
        }
        items.extend([MenuItem::separator("pane-name"), self.rename_pane_item()]);
        if let Some(AppTab {
            page: Page::Terminal(live),
            ..
        }) = self.tabs.active()
        {
            items.push(MenuItem::separator("pane-export"));
            items.push(command_menu_item(
                "save-scrollback",
                text_export::SCROLLBACK_LABEL,
                self.export.pending.is_none(),
            ));
            let can_capture =
                self.export.pending.is_none() && !live.browsing_sessions() && !live.device_busy;
            items.push(self.binding_menu_enabled(
                "copy-visible-text",
                text_export::COPY_VIEWPORT_LABEL,
                KeyAction::CopyPaneText,
                can_capture,
            ));
            items.push(match live.session.frames.load().copy_output_unavailable() {
                Some(why) => MenuItem::disabled(
                    "copy-last-output",
                    format!("Copy last command output ({why})"),
                ),
                None => MenuItem::item("copy-last-output", "Copy last command output"),
            });
            items.push(command_menu_item(
                "copy-pane-image",
                text_export::COPY_PANE_IMAGE_LABEL,
                can_capture,
            ));
            items.push(command_menu_item(
                "save-pane-image",
                text_export::SAVE_PANE_IMAGE_LABEL,
                can_capture,
            ));
            let clear = KeyAction::ClearScrollback.binding();
            items.push(self.binding_menu_enabled(
                clear.id,
                clear.label,
                clear.action,
                live.can_clear_scrollback,
            ));
        }
        items
    }

    fn shell_navigation(&self, forward: bool) -> Option<Message> {
        let Page::Terminal(live) = &self.tabs.active()?.page else {
            return None;
        };
        if live.find.open || self.copy_mode.borrow().is_some() || self.hints.borrow().is_some() {
            return None;
        }
        self.pane_history_message(forward)
    }

    /// Resolve again on activation. Cached title bars must never keep an
    /// action bound to an earlier pane, connection or diagnostic visit.
    pub(super) fn toolbar_forward(&self) -> Option<Message> {
        if self.picker.is_some() || self.switcher.is_some() || !self.can_open_window_dialog() {
            return None;
        }
        match self.active_drawer() {
            Some(ActiveDrawer::Health) => return self.health.process_forward(),
            Some(ActiveDrawer::Files) => {}
            None => return self.shell_navigation(true),
            _ => return None,
        }
        let Page::Terminal(live) = &self.tabs.active()?.page else {
            return None;
        };
        live.files.forward_message(
            live.session.pane_id,
            live.session.ssh_connection_generation()?,
        )
    }

    pub(super) fn toolbar_back(&self) -> Option<Message> {
        if self.picker.is_some() || self.switcher.is_some() || !self.can_open_window_dialog() {
            return None;
        }
        match self.active_drawer() {
            Some(ActiveDrawer::PacketCapture) => {
                let parent = self
                    .health_capture_back()
                    .or_else(|| self.triage_drawer_back());
                return Some(self.packet_capture.back_message(parent));
            }
            Some(ActiveDrawer::FlameGraph) => {
                let parent = self
                    .health_capture_back()
                    .or_else(|| self.triage_drawer_back());
                return Some(self.flame_graph.back_message(parent));
            }
            Some(ActiveDrawer::Triage) => {
                if let Some(draft) = &self.triage.trace.draft {
                    return draft.back_message();
                }
                return Some(self.triage.back_message(self.health_capture_back()));
            }
            Some(ActiveDrawer::Diagnostics) => {
                return Some(Message::Diagnostics(diagnostics::Action::Close));
            }
            Some(ActiveDrawer::CommandReference) => return self.command_reference.back_message(),
            Some(ActiveDrawer::Health) => return self.health_back_message(),
            Some(ActiveDrawer::Files) | None => {}
        }
        let tab = self.tabs.active_id()?;
        match &self.tabs.get(tab)?.page {
            Page::Attention(page) => page.back_message(),
            Page::LocalForwards(_) => self.health_capture_back(),
            Page::SyscallTrace(page) => page.back_message(
                tab,
                self.health_capture_back()
                    .or_else(|| self.triage_trace_back(tab)),
            ),
            Page::CommandHistory(page) => {
                page.back_message(|pane| self.tab_for_pane(pane).is_some())
            }
            Page::OpenRouter(page) => page
                .original_output_back(tab)
                .or_else(|| page.file_review_back(self))
                .or_else(|| page.reader_back(tab))
                .or_else(|| {
                    page.back_source()
                        .filter(|&source| self.tabs.get(source).is_some())
                        .map(|_| {
                            Message::OpenRouter(openrouter_assistance::Action::BackToSource(tab))
                        })
                })
                .or_else(|| page.process_back(tab, self))
                .or_else(|| self.health_capture_back()),
            Page::Terminal(live) if live.files.open => {
                let pane = live.session.pane_id;
                let health =
                    self.files_from_health(pane, live.session.health_connection_generation());
                let history = if health {
                    None
                } else {
                    self.history_from_files(live)
                };
                let running = self.running_from_files(live);
                let search = self.history_search_from_files(live);
                let parent = health || history.is_some() || running.is_some() || search.is_some();
                let back = live.files.back_message(pane, parent)?;
                if let Some(visit) = search
                    && matches!(back, Message::Files(FileAction::Close(_)))
                {
                    return Some(Message::WindowHistory(
                        pane_picker::WindowHistoryAction::BackFromFiles(visit.clone()),
                    ));
                }
                if let Some(visit) = running
                    && matches!(back, Message::Files(FileAction::Close(_)))
                {
                    return Some(Message::RunningDirectory(
                        pane_picker::RunningDirectoryAction::Back(visit.clone()),
                    ));
                }
                if let Some(tab) = history
                    && matches!(back, Message::Files(FileAction::Close(_)))
                {
                    Some(Message::History(command_history::Action::ReturnFromFiles(
                        pane, tab,
                    )))
                } else {
                    Some(back)
                }
            }
            Page::Terminal(_) => self.shell_navigation(false),
            _ => None,
        }
    }

    pub(super) fn title_tools(
        &self,
        layout: &Layout,
        arrangement: &PaneArrangement,
        menu_action: Callback<String>,
        context: &ViewContext<Self>,
    ) -> View {
        if layout.tools == Tools::Hidden {
            return View::empty();
        }
        let live = self.tabs.active().and_then(|tab| match &tab.page {
            Page::Terminal(live) => Some(live),
            _ => None,
        });
        let ssh = live.filter(|live| matches!(live.source, Source::Ssh(_)));
        let files_visible = self.active_drawer() == Some(ActiveDrawer::Files);
        let back = button("Go back in active view")
            .automation_id("w11term-title-back")
            .is_enabled(self.toolbar_back().is_some())
            .on_click(context.callback(|_| Message::Shortcut(Shortcut::NavigateBack)))
            .content(FontIcon::new().glyph("\u{e72b}"))
            .tooltip_with(below("Back"));
        let tools = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .horizontal_alignment(HorizontalAlignment::Right)
            .spacing(GAP);
        if layout.tools == Tools::Compact {
            let files_label = if files_visible {
                HIDE_FILES
            } else {
                SHOW_FILES
            };
            let panes = if live.is_some() {
                MenuItem::submenu(
                    "pane-layout",
                    "Pane layout",
                    self.pane_layout_items(arrangement),
                )
            } else {
                MenuItem::disabled("pane-layout", "Pane layout")
            };
            let compact = button("Terminal tools")
                .automation_id("w11term-title-terminal-tools")
                .content(
                    FontIcon::new()
                        .glyph("\u{e700}")
                        .tooltip_with(below("Terminal tools")),
                )
                .menu(Menu::new(
                    [
                        self.binding_menu_enabled(
                            "sftp-files",
                            files_label,
                            KeyAction::SftpFiles,
                            ssh.is_some(),
                        ),
                        panes,
                        self.scrollback_find_item(),
                        self.binding_menu(
                            "command-palette",
                            "Command palette…",
                            KeyAction::CommandPalette,
                        ),
                    ],
                    menu_action,
                ));
            return tools.keyed_children([
                KeyedView::new("back", back),
                KeyedView::new("compact", compact),
                KeyedView::new("inbox", self.inbox_button(context)),
            ]);
        }
        let shortcut_hint = |binding| {
            self.appearance
                .read()
                .unwrap()
                .shortcuts
                .get(binding)
                .map_or_else(
                    || binding.label.to_owned(),
                    |key| format!("{} ({key})", binding.label),
                )
        };
        let pane = ssh.map(|live| live.session.pane_id);
        let files = ToggleButton::new()
            .padding(0.0)
            .width(BUTTON_WIDTH)
            .height(36.0)
            .automation_name("Toggle SFTP file drawer")
            .automation_id("w11term-title-files")
            .is_enabled(pane.is_some())
            .is_checked(files_visible)
            .on_is_checked_changed(context.callback(move |checked| {
                pane.map_or(Message::ControlIdle, |id| {
                    Message::SetTitleFiles(id, checked)
                })
            }))
            .content(FontIcon::new().glyph("\u{e8b7}"))
            .tooltip_with(below(shortcut_hint(KeyAction::SftpFiles.binding())));

        let panes = button("Pane layout")
            .automation_id("w11term-title-layout")
            .is_enabled(live.is_some())
            .content(
                FontIcon::new()
                    .glyph("\u{e7c4}")
                    .tooltip_with(below("Pane layout")),
            )
            .menu(Menu::new(self.pane_layout_items(arrangement), menu_action));
        let find_binding = KeyAction::Find.binding();
        let palette_binding = KeyAction::CommandPalette.binding();
        let find = button("Find in terminal scrollback")
            .automation_id("w11term-title-find")
            .is_enabled(live.is_some_and(LiveTab::find_available))
            .on_click(context.callback(|_| Message::Shortcut(Shortcut::Find)))
            .content(FontIcon::new().glyph("\u{e721}"))
            .tooltip_with(below(shortcut_hint(find_binding)));
        let palette = button("Command palette")
            .automation_id("w11term-title-palette")
            .on_click(context.callback(|_| Message::PickerFromMenu(Shortcut::CommandPalette)))
            .content(FontIcon::new().glyph("\u{e756}"))
            .tooltip_with(below(shortcut_hint(palette_binding)));

        tools.keyed_children([
            KeyedView::new("back", back),
            KeyedView::new("files", files),
            KeyedView::new("panes", panes),
            KeyedView::new("find", find),
            KeyedView::new("palette", palette),
            KeyedView::new("inbox", self.inbox_button(context)),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_files_menu_keeps_its_requested_state_with_a_chord() {
        for suffix in ["", "    F13"] {
            assert_eq!(
                files_visibility(&format!("{SHOW_FILES}{suffix}")),
                Some(true)
            );
            assert_eq!(
                files_visibility(&format!("{HIDE_FILES}{suffix}")),
                Some(false)
            );
            assert_eq!(files_visibility(&format!("SFTP files{suffix}")), None);
        }
    }

    #[test]
    fn wide_tabs_use_the_reclaimed_caption_space_without_touching_window_buttons() {
        for dpi in [96, 120, 144, 168, 192, 240, 288] {
            let native_padding = 144.0 * f64::from(dpi) / 96.0 + 48.0;
            assert_eq!(native_padding + Layout::right_margin(dpi), 160.0);
        }
        let layout = Layout::new(1100.0, 4, TabWidth::default(), ToolbarMode::default());
        assert_eq!(layout.tools, Tools::Full);
        assert_eq!(layout.tab_width, 4.0 * 143.0 + 16.0);
        assert!(layout.tab_width + DRAG_RESERVE <= layout.content_width);
    }

    #[test]
    fn adaptive_tabs_use_only_space_left_by_the_standard_toolbar() {
        let width = 1680.0 / 1.5;
        let adaptive = Layout::new(width, 4, TabWidth::Adaptive, ToolbarMode::Automatic);
        assert_eq!(adaptive.tools, Tools::Full);
        assert_eq!(adaptive.tab_width, adaptive.content_width - DRAG_RESERVE);
        assert!(adaptive.caption_width(4, false) > 143 - 52);
        assert!(adaptive.caption_width(4, false) < 192 - 52);
        for mode in [
            ToolbarMode::Automatic,
            ToolbarMode::Compact,
            ToolbarMode::Minimal,
        ] {
            for width in (440..=2000).step_by(10) {
                for count in [0, 1, 3, 4, 8, 24] {
                    let layout = |preset| Layout::new(f64::from(width), count, preset, mode);
                    let standard = layout(TabWidth::Standard);
                    let adaptive = layout(TabWidth::Adaptive);
                    assert_eq!(adaptive.tools, standard.tools);
                    assert!(adaptive.tab_width >= standard.tab_width);
                    assert!(adaptive.tab_width <= layout(TabWidth::Wide).tab_width);
                    assert!(adaptive.tab_width + DRAG_RESERVE <= adaptive.content_width);
                }
            }
        }
    }

    #[test]
    fn tab_width_presets_share_the_same_caption_and_drag_reserves() {
        for (preset, preferred) in [
            (TabWidth::Compact, 110.0),
            (TabWidth::Standard, 143.0),
            (TabWidth::Wide, 192.0),
            (TabWidth::Adaptive, 192.0),
        ] {
            let roomy = Layout::new(1500.0, 4, preset, ToolbarMode::default());
            assert_eq!(roomy.tools, Tools::Full);
            assert_eq!(roomy.tab_width, preferred * 4.0 + 16.0);
            for width in [440.0, 640.0, 950.0, 1120.0, 1500.0] {
                for count in [1, 4, 12, 100] {
                    let layout = Layout::new(width, count, preset, ToolbarMode::default());
                    assert!(layout.tab_width + DRAG_RESERVE <= layout.content_width);
                    assert!(layout.content_width + TAB_ACTIONS_WIDTH + CAPTION_RESERVE <= width);
                }
            }
        }
    }

    #[test]
    fn back_arrow_fits_both_toolbars_at_150_percent() {
        let width = 1680.0 / 1.5;
        for (tabs, tools, buttons) in [(4, Tools::Full, 5), (8, Tools::Compact, 2)] {
            let layout = Layout::new(width, tabs, TabWidth::Standard, ToolbarMode::Automatic);
            assert_eq!(layout.tools, tools);
            let occupied = layout.content_width
                + CAPTION_RESERVE
                + TAB_ACTIONS_WIDTH
                + f64::from(buttons) * (BUTTON_WIDTH + GAP)
                + INBOX_WIDTH;
            assert_eq!(occupied, width);
            assert!(layout.tab_width + DRAG_RESERVE <= layout.content_width);
        }
    }

    #[test]
    fn toolbar_preferences_limit_tools_but_always_yield_to_narrow_windows() {
        for (mode, expected) in [
            (ToolbarMode::Automatic, Tools::Full),
            (ToolbarMode::Compact, Tools::Compact),
            (ToolbarMode::Minimal, Tools::Hidden),
        ] {
            let wide = Layout::new(1500.0, 4, TabWidth::Wide, mode);
            assert_eq!(wide.tools, expected);
            assert_eq!(wide.tab_width, 4.0 * 192.0 + 16.0);
            let narrow = Layout::new(440.0, 8, TabWidth::Wide, mode);
            assert_eq!(narrow.tools, Tools::Hidden);
            assert!(narrow.tab_width + DRAG_RESERVE <= narrow.content_width);
        }
        let compact = Layout::new(1120.0, 8, TabWidth::Wide, ToolbarMode::Compact);
        let minimal = Layout::new(1120.0, 8, TabWidth::Wide, ToolbarMode::Minimal);
        assert_eq!(minimal.tab_width - compact.tab_width, COMPACT_TOOLS_WIDTH);
    }

    #[test]
    fn toolbar_yields_space_to_a_crowded_tab_strip() {
        let single = Layout::new(1120.0, 1, TabWidth::default(), ToolbarMode::default());
        assert_eq!(single.tools, Tools::Full);
        assert_eq!(single.tab_width, 159.0);
        assert_eq!(
            single.content_width,
            1120.0 - CAPTION_RESERVE - FULL_TOOLS_WIDTH - TAB_ACTIONS_WIDTH
        );

        let crowded = Layout::new(1120.0, 8, TabWidth::default(), ToolbarMode::default());
        assert_eq!(crowded.tools, Tools::Compact);
        assert!(crowded.tab_width >= 730.0);
        assert_eq!(
            crowded.content_width,
            1120.0 - CAPTION_RESERVE - COMPACT_TOOLS_WIDTH - TAB_ACTIONS_WIDTH
        );

        let narrow = Layout::new(440.0, 8, TabWidth::default(), ToolbarMode::default());
        assert_eq!(narrow.tools, Tools::Hidden);
        assert!(narrow.tab_width >= MIN_TAB_STRIP_WIDTH);
        assert_eq!(
            narrow.content_width,
            440.0 - CAPTION_RESERVE - TAB_ACTIONS_WIDTH
        );
    }
}
