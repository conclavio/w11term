//! Reload the selected history item only on request. Keep the current reader
//! until the server answers and retain a way back if its active path diverged.
use super::*;

pub(super) struct Location {
    pub(super) key: String,
    url: String,
    version: api::Version,
    replacement: Option<Box<(Reader, api::Version)>>,
}

impl Location {
    pub(super) fn new(key: String, url: String, version: api::Version) -> Self {
        Self {
            key,
            url,
            version,
            replacement: None,
        }
    }

    pub(super) fn confirming(&self) -> bool {
        self.replacement.is_some()
    }

    fn update(&mut self, old: &mut Reader, history: api::Branches) -> String {
        let version = history.version().clone();
        if version.generating {
            return "Open WebUI is still generating a reply. Refresh again when it finishes."
                .into();
        }
        let Some(mut fresh) = Reader::from_history(old.title.clone(), history) else {
            return "Could not read the refreshed chat.".into();
        };
        // Default selection is for an initial open only. Never add material
        // to a pending quote just because the server returned it.
        for message in &mut fresh.messages {
            message.quote = Quote::Omit;
        }
        if !old.active_path() || !version.extends(&self.version) {
            self.replacement = Some(Box::new((fresh, version)));
            return "The active branch changed. Loading it clears the current selection and search.".into();
        }
        self.version = version;
        let added = fresh.messages.len() - old.messages.len();
        if added == 0 {
            // Same text. Update the branch chooser while preserving search,
            // excerpts and the visible page of messages.
            old.browser = fresh.browser;
            old.omitted = fresh.omitted;
            old.ticket = fresh.ticket;
            return "No new messages on the active branch.".into();
        }
        for (to, from) in fresh.messages.iter_mut().zip(&mut old.messages) {
            to.quote = std::mem::replace(&mut from.quote, Quote::Omit);
        }
        *old = fresh;
        let noun = if added == 1 { "message" } else { "messages" };
        format!("{added} new {noun}. Your selection is unchanged.")
    }

    pub(super) fn decide(&mut self, reader: &mut Reader, ticket: Arc<()>, replace: bool) -> bool {
        let Some(next) = self
            .replacement
            .take_if(|pair| Arc::ptr_eq(&pair.0.ticket, &ticket))
        else {
            return false;
        };
        if replace {
            (*reader, self.version) = *next;
        } else {
            reader.ticket = Arc::new(());
        }
        true
    }

    pub(super) fn controls(
        &self,
        fields: &mut Vec<KeyedView>,
        reader: &Reader,
        id: TabId,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        if let Some(pair) = &self.replacement {
            let decision =
                |label: &str, replace: bool| {
                    let key = pair.0.ticket.clone();
                    Button::new()
                        .on_click(ctx.callback(move |_| {
                            event(id, Action::DecideReload(key.clone(), replace))
                        }))
                        .content(label)
                };
            fields.push(KeyedView::new(
                "choose-version",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        decision("Keep reading", false),
                        decision("Load active branch", true),
                    )),
            ));
            return;
        }
        let available = idle && !reader.choosing() && reader.review_page.is_none();
        let back = Button::new()
            .is_enabled(idle)
            .on_click(ctx.callback(move |_| event(id, Action::Back)))
            .content("Back to chat titles");
        let tool = |label: &str, glyph: &'static str, action: fn(Arc<()>) -> Action| {
            let key = reader.ticket.clone();
            title_tools::button(label)
                .is_enabled(available)
                .on_click(ctx.callback(move |_| event(id, action(key.clone()))))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(label)),
                )
        };
        fields.push(KeyedView::new(
            "chat-tools",
            Grid::new()
                .columns([
                    GridLength::Auto,
                    GridLength::STAR,
                    GridLength::Auto,
                    GridLength::Auto,
                ])
                .column_spacing(8.0)
                .children((
                    back,
                    Border::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .content(view::label(&self.url)),
                    Border::new().grid_column(2).content(tool(
                        "Open active chat in browser",
                        "\u{e8a7}",
                        Action::Browser,
                    )),
                    Border::new().grid_column(3).content(tool(
                        "Refresh chat",
                        "\u{e72c}",
                        Action::Reload,
                    )),
                )),
        ));
    }
}

impl PageState {
    pub(super) fn refreshed_chat(&mut self, ticket: Arc<()>, history: api::Branches) {
        if let Some(panel) = self.web.as_deref_mut()
            && let Some(location) = &mut panel.location
            && let Some(reader) = &mut panel.reader
            && Arc::ptr_eq(&ticket, &reader.ticket)
            && !location.confirming()
        {
            self.status = Some(location.update(reader, history));
        }
    }

    pub(super) fn history_tool(
        &mut self,
        id: TabId,
        ticket: Arc<()>,
        reload: bool,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = self.web.as_deref() else {
            return;
        };
        let (Some(location), Some(reader), Some(server)) =
            (&panel.location, &panel.reader, &panel.server)
        else {
            return;
        };
        if !Arc::ptr_eq(&ticket, &reader.ticket)
            || location.confirming()
            || reader.choosing()
            || reader.review_page.is_some()
        {
            return;
        }
        if !reload {
            TerminalApp::open_link(&location.url);
            return;
        }
        let key = location.key.clone();
        let server = server.clone();
        self.web_job(id, ctx, "Refreshing chat…", true, move |stop| {
            Ok(Change::Refreshed(
                ticket,
                api::open_branches(&server, &key, stop)?,
            ))
        });
    }
}
