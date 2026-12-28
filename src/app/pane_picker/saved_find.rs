//! Explicit local library, independent of the active pane's in-memory history.
use super::*;
use w11term::search::highlights::Ink;
mod highlights;
use w11term::search::saved::{self, Change, Entry, Query};

pub enum Action {
    Open(Option<clipboard_paste::Origin>, u64),
    Edit(Arc<()>, String),
    Select(Arc<()>, Choice),
    Finished(Arc<()>, Result<Vec<Entry>, String>),
}

#[derive(Clone, Copy)]
pub enum Choice {
    Highlight(Ink),
    ToggleHighlight(u64),
    Name,
    Edit(u64),
    Replace(u64, bool),
    Save,
    Apply(u64),
    Review(u64),
    Remove(u64),
}

#[derive(Clone, Copy, PartialEq)]
enum PageState {
    Browse,
    Name(Option<u64>),
    Review(u64),
}

enum Source {
    Find(clipboard_paste::Origin, u64),
    Panes(Box<TextReturn>),
}

pub(super) struct State {
    source: Source,
    current: Query,
    replace: bool,
    items: Vec<Entry>,
    visible: Vec<usize>,
    page: PageState,
    version: Arc<()>,
    busy: bool,
    notice: Option<String>,
}

pub(super) fn page_size(app: &TerminalApp) -> usize {
    ((app.window_height - 340.0) / 62.0)
        .floor()
        .clamp(1.0, 10.0) as usize
}

fn caption(search: &Query) -> String {
    let mut label = if search.options.regex {
        "Regex"
    } else {
        "Literal"
    }
    .to_owned();
    if search.options.sensitive {
        label.push_str(" · Match case");
    }
    if search.options.whole_word {
        label.push_str(" · Whole word");
    }
    format!("{label}   {}", search.query)
}

fn filter(items: &[Entry], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    items
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            (needle.is_empty()
                || e.name.to_lowercase().contains(&needle)
                || e.search.query.to_lowercase().contains(&needle))
            .then_some(i)
        })
        .collect()
}

impl State {
    pub(super) fn len(&self) -> usize {
        if self.page == PageState::Browse {
            self.visible.len()
        } else {
            0
        }
    }

    fn show(&mut self, page: PageState) {
        self.version = Arc::new(());
        self.page = page;
        self.replace = false;
        self.notice = None;
    }

    fn original(&self) -> Option<&Entry> {
        let PageState::Name(Some(id)) = self.page else {
            return None;
        };
        self.items.iter().find(|e| e.id == id)
    }

    fn checked_search(&self, name: &str) -> anyhow::Result<&Query> {
        let PageState::Name(original) = self.page else {
            anyhow::bail!("Open the search editor first.")
        };
        saved::check_name(&self.items, original, name)?;
        let search = if let Some(entry) = self.original() {
            anyhow::ensure!(
                entry.name != name.trim() || self.replace,
                "Change the name or select a different query to save."
            );
            if self.replace {
                &self.current
            } else {
                &entry.search
            }
        } else {
            &self.current
        };
        search.check_text()?;
        Ok(search)
    }

    fn replacement(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let Some(entry) = self.original() else {
            return View::empty();
        };
        if self.current == entry.search || self.current.check_text().is_err() {
            return View::empty();
        }
        let id = entry.id;
        let token = self.version.clone();
        let preview = caption(&self.current);
        StackPanel::new().spacing(2.0).children((
            CheckBox::new()
                .automation_name("Use current Find query and options")
                .is_enabled(!self.busy)
                .is_checked(self.replace)
                .on_is_checked_changed(ctx.callback(move |value| {
                    Message::SavedFind(Action::Select(token.clone(), Choice::Replace(id, value)))
                }))
                .content("Use current Find query and options"),
            TextBlock::new()
                .text(&preview)
                .text_trimming(TextTrimming::CharacterEllipsis)
                .tooltip_with(title_tools::below(preview)),
        ))
    }

    fn request(&mut self, change: Option<Change>, ctx: &ComponentContext<TerminalApp>) {
        self.busy = true;
        self.version = Arc::new(());
        let ticket = self.version.clone();
        let rejected = Action::Finished(
            ticket.clone(),
            Err("Saved searches are busy. Try again.".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = change.map_or_else(saved::list, Change::apply);
                Message::SavedFind(Action::Finished(ticket, result.map_err(|e| e.to_string())))
            },
            Message::SavedFind(rejected),
        );
    }

    fn choice(&self, ctx: &ViewContext<TerminalApp>, choice: Choice) -> Callback<()> {
        let version = self.version.clone();
        ctx.callback(move |_| Message::SavedFind(Action::Select(version.clone(), choice)))
    }

    fn row(
        &self,
        e: &Entry,
        selected: bool,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let details = caption(&e.search);
        let remove = format!("Remove saved search {}", e.name);
        let edit = format!("Edit saved search {}", e.name);
        let apply = format!("Use saved search {}", e.name);
        let row = Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .children((
                Button::new()
                    .automation_name(&apply)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .style(if selected {
                        ButtonStyle::Accent
                    } else {
                        ButtonStyle::Subtle
                    })
                    .on_click(self.choice(ctx, Choice::Apply(e.id)))
                    .content(
                        StackPanel::new().children((
                            TextBlock::new()
                                .text(&e.name)
                                .text_trimming(TextTrimming::CharacterEllipsis),
                            TextBlock::new()
                                .font_size(12.0)
                                .text(&details)
                                .text_trimming(TextTrimming::CharacterEllipsis),
                        )),
                    )
                    .tooltip_with(title_tools::below(details)),
                self.highlight_button(app, e, ctx),
                title_tools::button(&edit)
                    .grid_column(2)
                    .on_click(self.choice(ctx, Choice::Edit(e.id)))
                    .content(FontIcon::new().glyph("\u{e70f}"))
                    .tooltip_with(title_tools::below(edit)),
                title_tools::button(&remove)
                    .grid_column(3)
                    .on_click(self.choice(ctx, Choice::Review(e.id)))
                    .content(FontIcon::new().glyph("\u{e74d}"))
                    .tooltip_with(title_tools::below(remove)),
            ));
        KeyedView::new(format!("saved-find-{}", e.id), row)
    }

    pub(super) fn view(
        &self,
        picker: &Picker,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let page = page_size(app);
        let first = picker.selected / page * page;
        let last = (first + page).min(self.len());
        let naming = matches!(self.page, PageState::Name(_));
        let reviewing = matches!(self.page, PageState::Review(_));
        let (title, label, choice, error, details) = match self.page {
            PageState::Browse => (
                "Saved searches",
                "Save current…",
                Choice::Name,
                self.current.check_text().err(),
                None,
            ),
            PageState::Name(id) => (
                if id.is_some() {
                    "Edit saved search"
                } else {
                    "Name this search"
                },
                if id.is_some() {
                    "Save changes"
                } else {
                    "Save search"
                },
                Choice::Save,
                self.checked_search(&picker.query).err(),
                Some(self.original().map_or_else(
                    || caption(&self.current),
                    |e| format!("Saved · {}", caption(&e.search)),
                )),
            ),
            PageState::Review(id) => (
                "Remove saved search?",
                "Confirm removal",
                Choice::Remove(id),
                None,
                self.items
                    .iter()
                    .find(|e| e.id == id)
                    .map(|e| caption(&e.search)),
            ),
        };
        let close = if naming || reviewing {
            "Cancel"
        } else {
            "Back to Find"
        };
        let header = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                TextBlock::new().font_size(19.0).text(title),
                title_tools::button(close)
                    .grid_column(1)
                    .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerCancel)))
                    .content(FontIcon::new().glyph("\u{e711}"))
                    .tooltip_with(title_tools::below(format!("{close} · Esc"))),
            ));
        let field = if reviewing {
            "Search to remove"
        } else if naming {
            "Saved search name"
        } else {
            "Filter saved searches"
        };
        let edit = self.version.clone();
        let bar = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(6.0)
            .children((
                TextBox::new()
                    .element_ref(&picker.input)
                    .is_enabled(!(reviewing || (self.busy && naming)))
                    .text(if let PageState::Review(id) = self.page {
                        self.items
                            .iter()
                            .find(|e| e.id == id)
                            .map_or("", |e| e.name.as_str())
                    } else {
                        &picker.query
                    })
                    .placeholder_text(field)
                    .automation_name(field)
                    .on_text_changed(ctx.callback(move |text| {
                        Message::SavedFind(Action::Edit(edit.clone(), text))
                    })),
                Button::new()
                    .grid_column(1)
                    .automation_name(label)
                    .is_enabled(error.is_none() && !self.busy)
                    .on_click(self.choice(ctx, choice))
                    .content(label),
            ));
        let mut rows = Vec::new();
        for pos in first..last {
            rows.push(self.row(
                &self.items[self.visible[pos]],
                picker.selected == pos,
                app,
                ctx,
            ));
        }
        let status = if self.busy {
            if naming || reviewing {
                "Updating saved searches…"
            } else {
                "Loading saved searches…"
            }
        } else if let Some(text) = &self.notice {
            text
        } else if reviewing {
            "Remove only this saved search. Your current Find query will stay in place."
        } else if naming {
            "Only the query and Find options are saved, protected by Windows for your account."
        } else if self.items.is_empty() {
            "No saved searches yet."
        } else if self.visible.is_empty() {
            "No searches match this filter."
        } else if matches!(self.source, Source::Find(..)) {
            "Enter to use · Ctrl+Enter to toggle highlight · Esc to go back"
        } else {
            "Enter to use · ↑↓ to select · Esc to go back"
        };
        let count = if last > 0 {
            format!("{}–{last} of {}   ", first + 1, self.len())
        } else {
            String::new()
        };
        let body = StackPanel::new().spacing(6.0).children((
            header,
            details.map_or_else(View::empty, |text| {
                TextBlock::new()
                    .text(&text)
                    .text_trimming(TextTrimming::CharacterEllipsis)
                    .tooltip_with(title_tools::below(text))
            }),
            bar,
            self.highlight_bar(app, ctx),
            self.replacement(ctx),
            error.map_or_else(View::empty, |e| {
                TextBlock::new()
                    .font_size(12.0)
                    .text(e.to_string())
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            }),
            StackPanel::new().spacing(2.0).keyed_children(rows),
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .font_size(12.0)
                        .text(format!("{count}{status}"))
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    if self.len() <= page {
                        View::empty()
                    } else {
                        title_tools::button("Previous saved searches")
                            .grid_column(1)
                            .is_enabled(first > 0)
                            .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerPage(-1))))
                            .content(FontIcon::new().glyph("\u{e76b}"))
                    },
                    if self.len() <= page {
                        View::empty()
                    } else {
                        title_tools::button("Next saved searches")
                            .grid_column(2)
                            .is_enabled(last < self.len())
                            .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerPage(1))))
                            .content(FontIcon::new().glyph("\u{e76c}"))
                    },
                )),
        ));
        Picker::overlay(
            ScrollViewer::new()
                .max_height((app.window_height - 68.0).max(90.0))
                .content(body),
            (app.width - 32.0).clamp(1.0, 620.0),
        )
    }
}

impl TerminalApp {
    fn open_saved_find(
        &mut self,
        origin: clipboard_paste::Origin,
        epoch: u64,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() || self.paste_origin() != Some(origin) {
            return;
        }
        let Some(Page::Terminal(tab)) = self.tabs.active().map(|t| &t.page) else {
            return;
        };
        if !tab.find_available() || !tab.find.open || tab.find.epoch != epoch {
            return;
        }
        self.start_saved_find(Source::Find(origin, epoch), tab.find.entry(), ctx);
    }

    pub(super) fn open_saved_pane_search(
        &mut self,
        prior: TextReturn,
        current: Query,
        ctx: &ComponentContext<Self>,
    ) {
        self.start_saved_find(Source::Panes(Box::new(prior)), current, ctx);
    }

    fn start_saved_find(&mut self, source: Source, current: Query, ctx: &ComponentContext<Self>) {
        self.start_picker(Mode::SavedFind, ctx);
        let Some(picker) = &mut self.picker else {
            return;
        };
        let mut state = State {
            source,
            current,
            replace: false,
            items: vec![],
            visible: vec![],
            page: PageState::Browse,
            version: Arc::new(()),
            busy: false,
            notice: None,
        };
        state.request(None, ctx);
        picker.saved_find = Some(state);
        // The native Find button can take focus back after its click returns.
        // Retry only for this launch and only while the editor is untouched.
        self.restore_picker_focus_after_menu(ctx);
    }

    fn return_to_saved_pane_search(&mut self, query: Option<Query>, ctx: &ComponentContext<Self>) {
        if let Some(State {
            source: Source::Panes(prior),
            ..
        }) = self.picker.take().and_then(|p| p.saved_find)
        {
            self.restore_saved_pane_search(*prior, query, ctx);
        }
    }

    pub(super) fn cancel_saved_find(&mut self, ctx: &ComponentContext<Self>) -> bool {
        let Some(picker) = &mut self.picker else {
            return false;
        };
        let Some(state) = &mut picker.saved_find else {
            return false;
        };
        if state.page == PageState::Browse {
            if matches!(state.source, Source::Panes(_)) {
                self.return_to_saved_pane_search(None, ctx);
                return true;
            }
            return false;
        }
        if !state.busy {
            if matches!(state.page, PageState::Name(_)) {
                picker.query.clear();
                picker.selected = 0;
                state.visible = filter(&state.items, "");
            }
            state.show(PageState::Browse);
            self.focus_picker_input(0, ctx);
        }
        true
    }

    pub(in crate::app) fn accept_saved_find(
        &mut self,
        highlight: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        let Some(state) = &picker.saved_find else {
            return;
        };
        let choice = match state.page {
            PageState::Name(_) => Choice::Save,
            PageState::Review(_) => return, // require an explicit click on Confirm removal
            PageState::Browse => {
                let Some(&i) = state.visible.get(picker.selected) else {
                    return;
                };
                if highlight && matches!(state.source, Source::Find(..)) {
                    Choice::ToggleHighlight(state.items[i].id)
                } else {
                    Choice::Apply(state.items[i].id)
                }
            }
        };
        self.handle_saved_find(Action::Select(state.version.clone(), choice), ctx);
    }

    pub(in crate::app) fn handle_saved_find(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if let Action::Open(Some(origin), epoch) = action {
            self.open_saved_find(origin, epoch, ctx);
            return;
        }
        let origin = self.paste_origin();
        let Some(picker) = &mut self.picker else {
            return;
        };
        let Some(state) = &mut picker.saved_find else {
            return;
        };
        match action {
            Action::Edit(token, mut text)
                if Arc::ptr_eq(&state.version, &token)
                    && text != picker.query
                    && (state.page == PageState::Browse
                        || (matches!(state.page, PageState::Name(_)) && !state.busy)) =>
            {
                Find::limit_query(&mut text, false);
                picker.query = text;
                picker.selected = 0;
                if state.page == PageState::Browse {
                    state.visible = filter(&state.items, &picker.query);
                }
                state.notice = None;
                return;
            }
            Action::Finished(token, result)
                if state.busy && Arc::ptr_eq(&state.version, &token) =>
            {
                state.busy = false;
                match result {
                    Ok(items) => {
                        let page = state.page;
                        state.items = items;
                        state.show(PageState::Browse);
                        match page {
                            PageState::Name(_) => {
                                picker.selected = state
                                    .items
                                    .iter()
                                    .position(|e| e.name == picker.query.trim())
                                    .unwrap_or(0);
                                picker.query.clear();
                                state.notice = Some("Search saved. Enter to use it.".into());
                            }
                            PageState::Review(_) => state.notice = Some("Search removed.".into()),
                            PageState::Browse => {}
                        }
                        state.visible = filter(&state.items, &picker.query);
                        picker.selected = picker.selected.min(state.len().saturating_sub(1));
                    }
                    Err(error) => state.notice = Some(error),
                }
            }
            Action::Select(token, choice) if !state.busy && Arc::ptr_eq(&state.version, &token) => {
                match choice {
                    Choice::Highlight(_) | Choice::ToggleHighlight(_) => {
                        if let Source::Find(expected, _) = state.source
                            && origin == Some(expected)
                            && let Some(id) = self.tabs.active_id()
                            && let Some(AppTab {
                                page: Page::Terminal(tab),
                                ..
                            }) = self.tabs.get_mut(id)
                        {
                            state.highlight(choice, tab, id, ctx);
                        }
                    }
                    Choice::Name
                        if state.page == PageState::Browse
                            && state.current.check_text().is_ok() =>
                    {
                        state.show(PageState::Name(None));
                        picker.query.clear();
                        picker.selected = 0;
                    }
                    Choice::Save => {
                        let PageState::Name(original) = state.page else {
                            return;
                        };
                        let Ok(search) = state.checked_search(&picker.query) else {
                            return;
                        };
                        let change = Change::Save {
                            original,
                            name: picker.query.clone(),
                            search: search.clone(),
                        };
                        state.request(Some(change), ctx);
                    }
                    Choice::Replace(id, replace) if state.page == PageState::Name(Some(id)) => {
                        state.replace = replace;
                        state.notice = None;
                        return;
                    }
                    Choice::Remove(id) if state.page == PageState::Review(id) => {
                        state.request(Some(Change::Remove(id)), ctx);
                    }
                    Choice::Review(id) | Choice::Apply(id) | Choice::Edit(id)
                        if state.page == PageState::Browse =>
                    {
                        let Some(&i) = state.visible.iter().find(|&&i| state.items[i].id == id)
                        else {
                            return;
                        };
                        if matches!(choice, Choice::Review(_)) {
                            state.show(PageState::Review(id));
                        } else if matches!(choice, Choice::Edit(_)) {
                            state.show(PageState::Name(Some(id)));
                            picker.query = state.items[i].name.clone();
                            picker.selected = 0;
                        } else {
                            let query = state.items[i].search.clone();
                            let Source::Find(expected, epoch) = state.source else {
                                let change = (query != state.current).then_some(query);
                                self.return_to_saved_pane_search(change, ctx);
                                return;
                            };
                            let Some(id) = self.tabs.active_id() else {
                                return;
                            };
                            let Some(AppTab {
                                page: Page::Terminal(tab),
                                ..
                            }) = self.tabs.get_mut(id)
                            else {
                                return;
                            };
                            if origin != Some(expected)
                                || !tab.find_available()
                                || !tab.find.open
                                || tab.find.epoch != epoch
                            {
                                state.notice = Some(
                                    "Find changed. Reopen saved searches to try again.".into(),
                                );
                                return;
                            }
                            if query != state.current {
                                tab.find.history.reset(true);
                                tab.find.remember(tab.session.frames.load().search.as_ref());
                                tab.find.history.reset(false);
                                tab.find.restore_entry(query);
                                tab.find.apply(&tab.session);
                            }
                            self.close_picker(ctx);
                            return;
                        }
                    }
                    _ => return,
                }
            }
            _ => return,
        }
        self.focus_picker_input(0, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn find_saved_filter_supports_names_and_literal_regex_source() {
        let entries: Vec<_> = ["Delays", "Deploy"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| Entry {
                name: name.into(),
                id: i as u64,
                search: Query {
                    query: format!("job-{i}[.]"),
                    options: Default::default(),
                },
            })
            .collect();
        assert_eq!(filter(&entries, " DEl "), vec![0]);
        assert_eq!(filter(&entries, "1[.]"), vec![1]);
        assert_eq!(filter(&entries, ""), vec![0, 1]);
        assert!(filter(&entries, "JOB-.*").is_empty());
    }
}
