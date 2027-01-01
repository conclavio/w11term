use super::*;

const KEYBOARD_FIELDS: [(&str, bool); 3] = [
    ("Tools", true),
    ("Keyboard", true),
    ("shortcuts keys keybindings remap", false),
];

pub(super) struct Query(command_palette::query::Query);

impl Query {
    pub(super) fn new(input: &str) -> Self {
        Self(command_palette::query::Query::names_and_details(input))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn keyboard_section(&self) -> bool {
        self.0
            .rank_text_fields(KEYBOARD_FIELDS.into_iter())
            .is_some()
    }

    pub(super) fn opens_unfiltered_keyboard(&self) -> bool {
        self.keyboard_section() && !self.0.has_exclusions()
    }

    pub(super) fn shortcut(&self, label: &str, caption: &str, keywords: &str) -> bool {
        self.0
            .rank_text_fields(
                [(label, true), (caption, false), (keywords, false)]
                    .into_iter()
                    .chain(KEYBOARD_FIELDS),
            )
            .is_some()
    }

    fn setting(&self, section: &str, label: &str, keywords: &str) -> bool {
        self.0
            .rank_text_fields([(section, true), (label, true), (keywords, false)].into_iter())
            .is_some()
    }
}

struct Section<'a> {
    title: &'static str,
    query: &'a Query,
    rows: Vec<KeyedView>,
}

impl<'a> Section<'a> {
    fn new(title: &'static str, query: &'a Query) -> Self {
        Self {
            title,
            query,
            rows: Vec::new(),
        }
    }

    fn setting(&mut self, label: &'static str, keywords: &str, view: impl FnOnce() -> View) {
        if self.query.setting(self.title, label, keywords) {
            self.rows.push(KeyedView::new(label, view()));
        }
    }

    fn append(mut self, results: &mut Vec<KeyedView>) {
        if self.rows.is_empty() {
            return;
        }
        self.rows.insert(
            0,
            KeyedView::new("heading", TextBlock::new().text(self.title).font_size(20.0)),
        );
        results.push(KeyedView::new(
            self.title,
            StackPanel::new().spacing(12.0).keyed_children(self.rows),
        ));
    }
}

pub(super) fn search_with_help(
    field: TextBox,
    show_help: bool,
    width: Option<f64>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let help = if show_help {
        command_palette::search_guide(
            130.0,
            "Settings search syntax",
            [
                "cmdplt matches Command palette by letters in order.",
                "'cursor' matches a whole word. ^appearance$ selects the Appearance section.",
                "Use ^f7$ to find shortcuts assigned exactly to F7.",
                "!paste excludes a term. cursor | font matches either term.",
                r"Use \ to escape a space or operator, as in ^cursor\ guide$.",
            ],
        )
    } else {
        View::empty()
    };
    let mut search = StackPanel::new().spacing(6.0);
    if let Some(width) = width {
        search = search.width(width);
    }
    search.children((
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                field,
                command_palette::search_help_button(
                    "settings",
                    show_help,
                    false,
                    ctx.callback(|_| Message::ToggleSettingsSearchHelp),
                ),
            )),
        help,
    ))
}

fn field(label: &str, control: View) -> View {
    StackPanel::new().spacing(4.0).children((
        TextBlock::new()
            .text(label)
            .text_wrapping(TextWrapping::Wrap),
        control,
    ))
}

fn note(text: &str) -> View {
    TextBlock::new()
        .text(text)
        .text_wrapping(TextWrapping::Wrap)
        .into()
}

impl TerminalApp {
    pub(super) fn settings_view(&self, id: TabId, ctx: &ViewContext<Self>) -> View {
        let appearance = self.appearance.read().unwrap().clone();
        let query = Query::new(&self.settings_filter);
        let mut results = Vec::new();

        let mut tools = Section::new("Tools", &query);
        if query.keyboard_section()
            || keyboard_settings::matches_any(
                &query,
                &appearance.shortcuts,
                self.keyboard.summon_chord(),
            )
        {
            tools.rows.push(KeyedView::new(
                "Keyboard",
                Button::new()
                    .automation_name("Keyboard")
                    .on_click(ctx.callback(|_| Message::Keyboard(keyboard_settings::Edit::Show)))
                    .content("Keyboard"),
            ));
        }
        tools.setting("Hint patterns", "regex URL path keyboard hints", || {
            Button::new()
                .on_click(ctx.callback(|_| Message::Patterns(pattern_settings::Edit::Show)))
                .content("Hint patterns")
        });
        tools.setting(
            "Saved commands",
            "snippets command library templates",
            || {
                Button::new()
                    .on_click(ctx.callback(|_| Message::SavedCommands(saved_commands::Edit::Show)))
                    .content("Saved commands")
            },
        );
        tools.append(&mut results);

        let mut profiles = Section::new("Profiles", &query);
        profiles.setting(
            "Audit SSH tool profiles",
            "managed utilities rollout",
            || {
                Button::new()
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .on_click(ctx.callback(move |_| {
                        Message::ToolProfileAudit(id, tool_profile_audit::Action::Open)
                    }))
                    .content("Audit SSH tool profiles")
            },
        );
        profiles.setting(
            "Startup profile",
            "startup workspace fallback default launch",
            || self.settings_startup_profile(ctx),
        );
        profiles.setting(
            "Saved profiles",
            "edit reorder pin filter SSH local",
            || self.settings_saved_profiles(ctx),
        );
        profiles.setting(
            "New local shell profile",
            "PowerShell ConPTY command executable",
            || {
                Button::new()
                    .on_click(
                        ctx.callback(|_| Message::LocalProfile(local_profile::Action::Open(None))),
                    )
                    .content("New local shell profile…")
            },
        );
        profiles.setting("New Profile", "create SSH host connection", || {
            Button::new()
                .on_click(ctx.callback(|_| Message::ProfileMenu(NEW_PROFILE.into())))
                .content("New Profile…")
        });
        profiles.setting(
            "Import OpenSSH config",
            "ssh aliases jump hosts proxyjump",
            || {
                Button::new()
                    .on_click(ctx.callback(|_| Message::ImportConfig(config_import::Action::Show)))
                    .content("Import OpenSSH config…")
            },
        );
        if !profiles.rows.is_empty() {
            for (index, error) in self
                .profile_error
                .iter()
                .chain(&self.profile_action_error)
                .enumerate()
            {
                profiles.rows.push(KeyedView::new(
                    format!("profile-error-{index}"),
                    TextBlock::new()
                        .text(error)
                        .text_wrapping(TextWrapping::Wrap)
                        .foreground(Color::rgb(255, 150, 130)),
                ));
            }
        }
        profiles.append(&mut results);

        let mut app = Section::new("Application", &query);
        app.setting(
            openrouter_assistance::LABEL,
            "AI LLM API key model OpenRouter",
            || {
                Button::new()
                    .on_click(ctx.callback(|_| {
                        Message::OpenRouter(openrouter_assistance::Action::Show(
                            w11term::openrouter::Task::Draft,
                        ))
                    }))
                    .content(openrouter_assistance::LABEL)
            },
        );
        app.setting(
            "Windows release",
            "update version build install check downloads",
            || self.windows_release.view(ctx),
        );
        app.setting(
            explorer_settings::LABEL,
            "Open w11term here shell folder background drive context right click install remove",
            || self.explorer_settings.view(ctx),
        );
        app.append(&mut results);

        let mut terminal = Section::new("Appearance", &query);
        terminal.setting("Terminal font", "Cascadia Consolas JetBrains Monaspace Fira Code family", || {
            StackPanel::new().spacing(4.0).children((
                TextBlock::new().text("Terminal font").font_size(18.0),
                ComboBox::new()
                    .width(360.0)
                    .automation_name("Terminal font")
                    .items_source(self.fonts.iter().cloned())
                    .selected_index(self.fonts.iter().position(|font| font == &appearance.font_family))
                    .on_selection_changed(ctx.callback(Message::Font)),
                note("Installed Cascadia Code, Cascadia Mono, Consolas, JetBrains Mono, Monaspace and Fira Code fonts."),
            ))
        });
        terminal.setting("Programming ligatures", "font glyph symbols", || {
            StackPanel::new().spacing(4.0).children((
                field(
                    "Programming ligatures",
                    ToggleSwitch::new()
                        .automation_name("Programming ligatures")
                        .is_on(appearance.ligatures)
                        .on_toggled(ctx.callback(Message::Ligatures))
                        .into(),
                ),
                note("Used by fonts with ligature support, such as Cascadia Code, JetBrains Mono and Fira Code."),
            ))
        });
        terminal.setting(
            "Follow Windows text size",
            "DPI accessibility scaling font",
            || {
                field(
                    "Follow Windows text size",
                    ToggleSwitch::new()
                        .automation_name("Follow Windows text size")
                        .is_on(appearance.follow_windows_text_size)
                        .on_toggled(ctx.callback(Message::FollowWindowsTextSize))
                        .into(),
                )
            },
        );
        terminal.setting(
            "Default cursor style",
            "caret shape bar underline block blink",
            || {
                field(
                    "Default cursor style",
                    ComboBox::new()
                        .width(260.0)
                        .automation_name("Default cursor style")
                        .items_source(DefaultCursorStyle::CHOICES.iter().map(|(_, label)| *label))
                        .selected_index(
                            DefaultCursorStyle::CHOICES
                                .iter()
                                .position(|(style, _)| *style == appearance.default_cursor_style),
                        )
                        .on_selection_changed(ctx.callback(Message::DefaultCursorStyle))
                        .into(),
                )
            },
        );
        terminal.setting("Cursor guide", "caret row column crosshair", || {
            field(
                "Cursor guide",
                ComboBox::new()
                    .width(260.0)
                    .automation_name("Cursor guide")
                    .items_source(CursorGuide::CHOICES.iter().map(|(_, label)| *label))
                    .selected_index(
                        CursorGuide::CHOICES
                            .iter()
                            .position(|(mode, _)| *mode == appearance.cursor_guide),
                    )
                    .on_selection_changed(ctx.callback(Message::CursorGuide))
                    .into(),
            )
        });
        terminal.setting("Font size", "text zoom Ctrl++ Ctrl+- Ctrl+0", || {
            TextBlock::new()
                .text(format!(
                    "Font size: {}  ·  Ctrl++ / Ctrl+- / Ctrl+0",
                    appearance.font_size
                ))
                .into()
        });
        if query.is_empty() {
            terminal.rows.push(KeyedView::new(
                "appearance-help",
                note("Changes apply to all tabs and save automatically."),
            ));
        }
        terminal.append(&mut results);

        interaction(&query, &appearance, ctx).append(&mut results);
        if results.is_empty() {
            results.push(KeyedView::new(
                "empty",
                TextBlock::new().text("No settings match this search."),
            ));
        }
        if let Some(error) = &self.appearance_error {
            results.push(KeyedView::new(
                "error",
                TextBlock::new()
                    .text(error)
                    .foreground(Color::rgb(255, 150, 130))
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new()
                    .margin(Thickness::new(32.0, 24.0, 32.0, 12.0))
                    .max_width(720.0)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .spacing(8.0)
                    .children((
                        TextBlock::new().text("Settings").font_size(26.0),
                        search_with_help(
                            TextBox::new()
                                .automation_name("Search settings")
                                .placeholder_text("Search settings")
                                .text(&self.settings_filter)
                                .on_text_changed(ctx.callback(Message::FilterSettings)),
                            self.settings_search_help,
                            Some((self.width - 64.0).clamp(1.0, 440.0)),
                            ctx,
                        ),
                    )),
                ScrollViewer::new().grid_row(1).content(
                    StackPanel::new()
                        .spacing(20.0)
                        .margin(Thickness::new(32.0, 4.0, 32.0, 28.0))
                        .max_width(720.0)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .keyed_children(results),
                ),
            ))
    }
}

fn interaction<'a>(
    query: &'a Query,
    appearance: &Appearance,
    ctx: &ViewContext<TerminalApp>,
) -> Section<'a> {
    let mut interaction = Section::new("Interaction", query);
    interaction.setting(
        "Word selection delimiters",
        "copy mode double click boundaries",
        || {
            Button::new()
                .on_click(ctx.callback(|_| Message::WordDelimiters(word_delimiters::Edit::Show)))
                .content("Word selection delimiters…")
        },
    );
    let options = &appearance.interaction;
    // Captureless mappers keep each toggle's event subscription across redraws.
    for (on_toggled, label, aliases, value) in [
        (
            ctx.callback(|value| Message::Interaction(InteractionField::CopyOnSelect, value)),
            "Automatically copy selection",
            "copy on select copyOnSelect auto copy clipboard",
            options.copy_on_select,
        ),
        (
            ctx.callback(|value| {
                Message::Interaction(InteractionField::SendCtrlVToTerminal, value)
            }),
            "Send Ctrl+V to the terminal",
            "keyboard paste clipboard vim neovim visual block editor literal ctrl v sendCtrlVToTerminal",
            options.send_ctrl_v_to_terminal,
        ),
        (
            ctx.callback(|value| Message::Interaction(InteractionField::TrimBlock, value)),
            "Remove trailing whitespace in block selections",
            "copy trim trailing space rectangular selection",
            options.trim_block_selection,
        ),
        (
            ctx.callback(|value| Message::Interaction(InteractionField::TrimPaste, value)),
            "Trim trailing whitespace on paste",
            "clipboard trim trailing space raw paste",
            options.trim_paste,
        ),
        (
            ctx.callback(|value| Message::Interaction(InteractionField::LargePasteWarning, value)),
            "Warn about large pastes",
            "clipboard confirm paste length",
            options.large_paste_warning,
        ),
        (
            ctx.callback(|value| Message::Interaction(InteractionField::Snap, value)),
            "Snap window resizing to the character grid",
            "resize cells columns rows snapToGridOnResize",
            options.snap_to_grid_on_resize,
        ),
        (
            ctx.callback(|value| {
                Message::Interaction(InteractionField::ApplicationTabTitles, value)
            }),
            "Use application titles for tabs",
            "title OSC 0 OSC 2",
            options.application_tab_titles,
        ),
        (
            ctx.callback(|value| {
                Message::Interaction(InteractionField::RestoreWindowOnTabSwitch, value)
            }),
            "Restore window size and position on tab switch",
            "profile placement host move resize geometry keep fixed grid tabs",
            options.restore_window_on_tab_switch,
        ),
        (
            ctx.callback(|value| Message::Interaction(InteractionField::FailedCommandMarks, value)),
            "Mark failed commands on the scrollbar",
            "shell history exit status",
            options.failed_command_marks,
        ),
        (
            ctx.callback(|value| {
                Message::Interaction(InteractionField::StickyCommandContext, value)
            }),
            "Show command context in scrollback",
            "shell history sticky prompt",
            options.sticky_command_context,
        ),
        (
            ctx.callback(|value| Message::Interaction(InteractionField::VisualBell, value)),
            "Show a visual bell",
            "flash outline alert",
            options.visual_bell,
        ),
        (
            ctx.callback(|value| Message::Interaction(InteractionField::ScrollZoom, value)),
            "Ctrl+scroll to zoom",
            "mouse wheel font size",
            options.scroll_to_zoom,
        ),
        (
            ctx.callback(|value| Message::Interaction(InteractionField::FocusFollowsMouse, value)),
            "Focus follows mouse",
            "hover pointer split panes keyboard focusFollowsMouse",
            options.focus_follows_mouse,
        ),
        (
            ctx.callback(|value| Message::Interaction(InteractionField::DetectUrls, value)),
            "Detect URLs and file paths (Ctrl+click to open)",
            "hyperlink clickable web link OSC 8 SSH SFTP file diagnostic source line PowerShell WSL File Explorer",
            options.detect_urls,
        ),
        (
            ctx.callback(|value| Message::Interaction(InteractionField::Osc52, value)),
            "Allow remote clipboard copy (OSC 52)",
            "osc52 SSH clipboard writes",
            options.osc52,
        ),
        (
            ctx.callback(|value| {
                Message::Interaction(InteractionField::Osc52ForegroundOnly, value)
            }),
            "Limit OSC 52 to the foreground pane",
            "osc52 remote clipboard background pane",
            options.osc52_foreground_only,
        ),
    ] {
        interaction.setting(label, aliases, || {
            field(
                label,
                ToggleSwitch::new()
                    .automation_name(label)
                    .is_on(value)
                    .on_toggled(on_toggled)
                    .into(),
            )
        });
    }
    interaction.setting("Multiline paste warning", "clipboard multi-line bracketed raw paste confirm", || {
        StackPanel::new().spacing(4.0).children((
            field(
                "Multiline paste warning",
                ComboBox::new()
                    .automation_name("Multiline paste warning")
                    .items_source(MULTILINE_PASTE_CHOICES.map(|(_, label)| label))
                    .selected_index(MULTILINE_PASTE_CHOICES.iter().position(|(mode, _)| {
                        *mode == options.multi_line_paste_warning
                    }))
                    .on_selection_changed(ctx.callback(Message::MultilinePasteWarning))
                    .into(),
            ),
            note("Automatic warns when the application will receive multiple lines without bracketed paste. Raw paste always sends text without brackets."),
        ))
    });
    if query.is_empty() {
        interaction.rows.push(KeyedView::new(
            "clipboard-help",
            note("Clipboard copies contain plain text only. Alt+drag selects a block. Hold Shift to select or paste over a mouse-reporting TUI."),
        ));
    }
    interaction.setting(
        "Tab placement",
        "show tab sidebar in wide windows tabs horizontal vertical left top list navigation hostnames strip",
        || {
            field(
                "Tab placement",
                ComboBox::new()
                    .width(360.0)
                    .automation_name("Tab placement")
                    .items_source(title_tools::TAB_PLACEMENTS.map(|(_, label)| label))
                    .selected_index(
                        title_tools::TAB_PLACEMENTS.iter()
                            .position(|(placement, _)| *placement == options.tab_placement()),
                    )
                    .on_selection_changed(ctx.callback(Message::TabPlacement))
                    .into(),
            )
        },
    );
    interaction.setting(
        "Tab width",
        "title bar strip compact standard wide adaptive labels size",
        || {
            field(
                "Tab width",
                ComboBox::new()
                    .width(360.0)
                    .automation_name("Tab width")
                    .items_source(title_tools::TAB_WIDTHS.map(|(_, label)| label))
                    .selected_index(
                        title_tools::TAB_WIDTHS
                            .iter()
                            .position(|(width, _)| *width == options.tab_width),
                    )
                    .on_selection_changed(ctx.callback(Message::TabWidth))
                    .into(),
            )
        },
    );
    interaction.setting(
        "Tab numbers",
        "strip position index Ctrl+Alt matching duplicate titles always never",
        || {
            field(
                "Tab numbers",
                ComboBox::new()
                    .width(360.0)
                    .automation_name("Tab numbers")
                    .items_source(title_tools::TAB_NUMBERS.map(|(_, label)| label))
                    .selected_index(
                        title_tools::TAB_NUMBERS
                            .iter()
                            .position(|(mode, _)| *mode == options.tab_numbers),
                    )
                    .on_selection_changed(ctx.callback(Message::TabNumbers))
                    .into(),
            )
        },
    );
    interaction.setting(
        "Title bar tools",
        "toolbar compact automatic minimal icons inbox more new tab",
        || {
            field(
                "Title bar tools",
                ComboBox::new()
                    .width(360.0)
                    .automation_name("Title bar tools")
                    .items_source(title_tools::TOOLBAR_MODES.map(|(_, label)| label))
                    .selected_index(
                        title_tools::TOOLBAR_MODES
                            .iter()
                            .position(|(mode, _)| *mode == options.toolbar_mode),
                    )
                    .on_selection_changed(ctx.callback(Message::ToolbarMode))
                    .into(),
            )
        },
    );
    interaction.setting("Tab switcher", "MRU order recent Ctrl+Tab", || {
        field(
            "Tab switcher",
            ComboBox::new()
                .width(360.0)
                .automation_name("Tab switcher")
                .items_source(["In tab order", "Most recently used", "Disabled"])
                .selected_index(Some(match options.tab_switcher_mode {
                    TabSwitcherMode::InOrder => 0,
                    TabSwitcherMode::Mru => 1,
                    TabSwitcherMode::Disabled => 2,
                }))
                .on_selection_changed(ctx.callback(Message::TabMode))
                .into(),
        )
    });
    interaction
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_match_words_in_any_order_across_labels_sections_and_aliases() {
        let matches = |query| {
            Query::new(query).setting("Interaction", "Allow remote clipboard copy", "OSC 52 osc52")
        };
        assert!(matches(" 52 REMOTE interaction "));
        assert!(matches("Osc52"));
        assert!(!matches("clipboard ligatures"));
        assert!(matches(" \t "));
        assert!(matches("^interaction$ rmtclp 'osc52' !paste"));
        assert!(matches(r"^allow\ remote | ^copy !paste"));
        assert!(!matches("^interaction$ !clipboard"));
    }

    #[test]
    fn keyboard_section_routes_exclusions_to_the_shortcut_list() {
        assert!(Query::new("^keyboard$").opens_unfiltered_keyboard());
        let query = Query::new("^keyboard$ !close");
        assert!(!query.opens_unfiltered_keyboard());
        assert!(query.shortcut("Command palette", "F7", ""));
        assert!(!query.shortcut("Close pane", "Ctrl+W", ""));
    }
}
