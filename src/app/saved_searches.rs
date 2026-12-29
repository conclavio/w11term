//! Terminal Find and local log views share one explicit, user-protected library.
//! A saved query carries no connection, file, timestamp preference or log rows.
use super::*;
use w11term::search::{
    SearchOptions,
    saved::{self, Change, Entry, Query},
};

pub(super) fn caption(search: &Query) -> String {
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

pub(super) fn filter(items: &[Entry], query: &str) -> Vec<usize> {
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

fn from_log(value: &log_text::Query) -> Query {
    Query {
        query: value.text.clone(),
        options: SearchOptions {
            regex: value.regex,
            sensitive: value.match_case,
            whole_word: value.whole_word,
        },
    }
}

fn to_log(value: &Query) -> log_text::Query {
    log_text::Query {
        text: value.query.clone(),
        regex: value.options.regex,
        match_case: value.options.sensitive,
        whole_word: value.options.whole_word,
    }
}

#[derive(Default)]
pub(super) struct LogLibrary {
    version: Arc<()>,
    open: Option<Box<Browser>>,
}

const PAGE: usize = 3;

#[derive(Default)]
struct Browser {
    entries: Arc<[Entry]>,
    rows: Vec<usize>,
    first: usize,
    filter: String,
    save: Option<(String, Query)>,
    remove: Option<u64>,
    busy: bool,
    notice: Option<String>,
}

#[derive(Clone)]
pub struct Action(Arc<()>, Intent);

#[derive(Clone)]
enum Intent {
    Toggle,
    Loaded(Result<Arc<[Entry]>, String>),
    Edit(String),
    Page(usize),
    Apply(u64),
    Name,
    Save,
    Remove(u64),
    Confirm,
    Cancel,
}

impl Browser {
    fn visible(&self) -> impl Iterator<Item = &Entry> {
        self.rows
            .iter()
            .skip(self.first)
            .take(PAGE)
            .map(|&i| &self.entries[i])
    }

    fn select(&self, id: u64) -> Option<&Entry> {
        self.visible().find(|item| item.id == id)
    }

    fn saving_error(&self) -> Option<String> {
        let (name, _) = self.save.as_ref()?;
        saved::check_name(&self.entries, None, name)
            .err()
            .map(|e| e.to_string())
    }
}

impl LogLibrary {
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn close(&mut self) {
        *self = Self::default();
    }

    /// Run DPAPI and file access off the window thread. Closing, navigating or
    /// replacing a document retires the ticket for pending results and clicks.
    pub(super) fn update<C: Component>(
        &mut self,
        Action(ticket, intent): Action,
        query: &log_text::Query,
        ctx: &ComponentContext<C>,
        dispatch: impl Fn(Action) -> C::Message + Send + 'static,
    ) -> Option<log_text::Query>
    where
        C::Message: Send,
    {
        if !Arc::ptr_eq(&ticket, &self.version) {
            return None;
        }
        let change = if matches!(intent, Intent::Toggle) {
            if self.is_open() {
                self.close();
                return None;
            }
            self.open = Some(Box::default());
            None
        } else {
            let state = self.open.as_mut()?;
            if let Intent::Loaded(result) = intent {
                self.version = Arc::new(());
                state.busy = false;
                match result {
                    Ok(entries) => {
                        if let Some((name, _)) = state.save.take() {
                            state.filter = name.trim().to_owned();
                            state.notice = Some("Search saved.".into());
                        } else if state.remove.take().is_some() {
                            state.notice = Some("Search removed.".into());
                        }
                        state.entries = entries;
                        state.rows = filter(&state.entries, &state.filter);
                        state.first = 0;
                    }
                    Err(message) => state.notice = Some(message),
                }
                return None;
            }
            if state.busy {
                return None;
            }
            let browsing = state.save.is_none() && state.remove.is_none();
            state.notice = None;
            let mut change = None;
            match intent {
                Intent::Edit(text) if state.remove.is_none() => {
                    if let Some((name, _)) = &mut state.save {
                        *name = text;
                    } else {
                        state.filter = text;
                        state.rows = filter(&state.entries, &state.filter);
                        state.first = 0;
                    }
                    return None;
                }
                Intent::Page(first) if browsing && first < state.rows.len() => state.first = first,
                Intent::Apply(id) if browsing => {
                    let chosen = to_log(&state.select(id)?.search);
                    self.close();
                    return Some(chosen);
                }
                Intent::Name if browsing => {
                    let pattern = from_log(query);
                    if let Err(err) = pattern.check_text() {
                        state.notice = Some(err.to_string());
                    } else {
                        state.save = Some((String::new(), pattern));
                    }
                }
                Intent::Save if state.saving_error().is_none() => {
                    let (name, search) = state.save.as_ref()?;
                    change = Some(Change::Save {
                        original: None,
                        name: name.clone(),
                        search: search.clone(),
                    });
                }
                Intent::Remove(id) if browsing => {
                    state.remove = Some(state.select(id)?.id);
                }
                Intent::Confirm => change = Some(Change::Remove(state.remove?)),
                Intent::Cancel => {
                    state.save = None;
                    state.remove = None;
                }
                _ => return None,
            }
            let Some(change) = change else {
                self.version = Arc::new(());
                return None;
            };
            Some(change)
        };
        self.version = Arc::new(());
        self.open.as_mut()?.busy = true;
        let version = self.version.clone();
        let rejected = dispatch(Action(
            version.clone(),
            Intent::Loaded(Err("Saved searches are busy. Try again.".into())),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = change
                    .map_or_else(saved::list, Change::apply)
                    .map(Arc::from)
                    .map_err(|e| e.to_string());
                dispatch(Action(version, Intent::Loaded(result)))
            },
            rejected,
        );
        None
    }

    pub(super) fn button<C: Component>(
        &self,
        column: i32,
        ctx: &ViewContext<C>,
        dispatch: impl Fn(Action) -> C::Message + 'static,
    ) -> View {
        let open = self.is_open();
        let name = if open {
            "Close saved searches"
        } else {
            "Saved searches"
        };
        let ticket = self.version.clone();
        title_tools::button(name)
            .grid_column(column)
            .width(32.0)
            .on_click(ctx.callback(move |_| dispatch(Action(ticket.clone(), Intent::Toggle))))
            .content(FontIcon::new().glyph(if open { "\u{e735}" } else { "\u{e734}" }))
    }

    pub(super) fn panel<C: Component>(
        &self,
        query: &log_text::Query,
        ctx: &ViewContext<C>,
        dispatch: impl Fn(Action) -> C::Message + Clone + 'static,
    ) -> Option<View> {
        let state = self.open.as_ref()?;
        let click = |intent: Intent| {
            let ticket = self.version.clone();
            let send = dispatch.clone();
            ctx.callback(move |_| send(Action(ticket.clone(), intent.clone())))
        };
        let edit = |label: &'static str, value: &str| {
            let ticket = self.version.clone();
            let send = dispatch.clone();
            TextBox::new()
                .min_width(0.0)
                .automation_name(label)
                .placeholder_text(label)
                .is_enabled(!state.busy)
                .text(value)
                .on_text_changed(
                    ctx.callback(move |value| send(Action(ticket.clone(), Intent::Edit(value)))),
                )
        };
        let action = |label: &'static str, enabled, intent, column| {
            Button::new()
                .grid_column(column)
                .automation_name(label)
                .is_enabled(!state.busy && enabled)
                .on_click(click(intent))
                .content(label)
        };
        let mut rows = Vec::new();
        let mut notice = state.notice.clone();
        if let Some((name, pattern)) = &state.save {
            rows.push(KeyedView::new(
                "pattern",
                TextBlock::new()
                    .text(caption(pattern))
                    .text_wrapping(TextWrapping::Wrap)
                    .max_lines(3),
            ));
            rows.push(KeyedView::new("name", edit("Saved search name", name)));
            let error = state.saving_error();
            rows.push(KeyedView::new(
                "save",
                StackPanel::new()
                    .spacing(4.0)
                    .orientation(Orientation::Horizontal)
                    .children((
                        action("Save search", error.is_none(), Intent::Save, 0),
                        action("Cancel", true, Intent::Cancel, 0),
                    )),
            ));
            if !name.is_empty() {
                notice = notice.or(error);
            }
        } else if let Some(item) = state.remove.and_then(|id| state.select(id)) {
            rows.push(KeyedView::new(
                "confirm",
                TextBlock::new()
                    .text(format!("Remove “{}” from all saved searches?", item.name))
                    .text_wrapping(TextWrapping::Wrap),
            ));
            rows.push(KeyedView::new(
                "remove",
                StackPanel::new()
                    .spacing(4.0)
                    .orientation(Orientation::Horizontal)
                    .children((
                        action("Confirm removal", true, Intent::Confirm, 0),
                        action("Cancel", true, Intent::Cancel, 0),
                    )),
            ));
        } else {
            rows.push(KeyedView::new(
                "filter",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(4.0)
                    .children((
                        edit("Filter saved searches", &state.filter),
                        action("Save current…", !query.text.is_empty(), Intent::Name, 1),
                    )),
            ));
            if state.rows.is_empty() && !state.busy && notice.is_none() {
                notice = Some(
                    if state.entries.is_empty() {
                        "Enter a log query, then choose Save current…"
                    } else {
                        "No matching saved searches."
                    }
                    .into(),
                );
            }
            for item in state.visible() {
                let name = format!("Use saved search {}", item.name);
                let remove = format!("Remove saved search {}", item.name);
                rows.push(KeyedView::new(
                    format!("saved-{}", item.id),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .children((
                            Button::new()
                                .automation_name(name)
                                .is_enabled(!state.busy)
                                .horizontal_alignment(HorizontalAlignment::Stretch)
                                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                                .style(ButtonStyle::Subtle)
                                .on_click(click(Intent::Apply(item.id)))
                                .content(
                                    StackPanel::new().children((
                                        TextBlock::new()
                                            .text(&item.name)
                                            .text_trimming(TextTrimming::CharacterEllipsis),
                                        TextBlock::new()
                                            .font_size(12.0)
                                            .text(caption(&item.search))
                                            .text_trimming(TextTrimming::CharacterEllipsis),
                                    )),
                                ),
                            title_tools::button(&remove)
                                .grid_column(1)
                                .width(32.0)
                                .is_enabled(!state.busy)
                                .on_click(click(Intent::Remove(item.id)))
                                .content(FontIcon::new().glyph("\u{e74d}")),
                        )),
                ));
            }
            let count = state.rows.len();
            if count > PAGE {
                rows.push(KeyedView::new(
                    "pages",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            title_tools::button("Previous saved searches")
                                .is_enabled(state.first > 0 && !state.busy)
                                .on_click(click(Intent::Page(state.first.saturating_sub(PAGE))))
                                .content(FontIcon::new().glyph("\u{e76b}")),
                            TextBlock::new()
                                .vertical_alignment(VerticalAlignment::Center)
                                .text(format!(
                                    "{}–{} of {count}",
                                    state.first + 1,
                                    (state.first + PAGE).min(count)
                                )),
                            title_tools::button("Next saved searches")
                                .is_enabled(state.first + PAGE < count && !state.busy)
                                .on_click(click(Intent::Page(state.first + PAGE)))
                                .content(FontIcon::new().glyph("\u{e76c}")),
                        )),
                ));
            }
        }
        if state.busy {
            notice = Some("Updating saved searches…".into());
        }
        if let Some(text) = notice {
            rows.push(KeyedView::new(
                "notice",
                TextBlock::new()
                    .text(text)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        Some(
            Border::new()
                .padding(6.0)
                .corner_radius(6.0)
                .border_brush(Color::rgb(84, 91, 100))
                .border_thickness(1.0)
                .content(StackPanel::new().spacing(4.0).keyed_children(rows)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_log_queries_round_trip_all_find_flags_and_spacing() {
        for bits in 0..8 {
            let query = log_text::Query {
                text: " café .* ".into(),
                regex: bits & 1 != 0,
                match_case: bits & 2 != 0,
                whole_word: bits & 4 != 0,
            };
            assert!(to_log(&from_log(&query)) == query);
        }
    }

    #[test]
    fn visible_saved_searches_require_the_current_page_and_filter() {
        let entries: Arc<[Entry]> = (1..=5)
            .map(|id| Entry {
                id,
                name: format!("Item {id}"),
                search: from_log(&log_text::Query {
                    text: format!("[{id}]"),
                    ..Default::default()
                }),
            })
            .collect();
        let mut browser = Browser {
            rows: filter(&entries, ""),
            entries,
            ..Default::default()
        };
        assert!(browser.select(1).is_some());
        assert!(browser.select(5).is_none());
        browser.first = PAGE;
        assert!(browser.select(1).is_none());
        assert!(browser.select(5).is_some());
        browser.rows = filter(&browser.entries, "[4]");
        browser.first = 0;
        assert!(browser.select(5).is_none());
        assert!(browser.select(4).is_some());
    }
}
