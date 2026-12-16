//! A local search belongs to one expanded result. The attachment is a copy
//! of the visible match window, independent of the multi-check selection.
use super::*;

#[derive(Default)]
pub(super) struct Panel {
    pub(super) ticket: Arc<()>,
    pub(super) revision: Arc<()>,
    input: ElementRef<TextBox>,
    search: search::Search,
}

impl State {
    pub(in crate::app::openrouter_assistance) fn focus_finder(
        &self,
        ctx: &mut ViewContext<TerminalApp>,
    ) {
        if let Some(panel) = &self.finder {
            let input = panel.input.clone();
            ctx.use_effect(
                "focus scratchpad search",
                Arc::as_ptr(&panel.ticket),
                move || {
                    let _ = input.request_focus();
                    None
                },
            );
        }
    }

    pub(super) fn open_result(&self) -> Option<(usize, &results::Entry)> {
        let current = self.editing.as_ref()?;
        self.results
            .entries
            .iter()
            .enumerate()
            .find(|(_, entry)| Arc::ptr_eq(&entry.ticket, current))
    }

    pub(super) fn refresh_search(&mut self) {
        if let Some(mut panel) = self.finder.take()
            && let Some((_, entry)) = self.open_result()
        {
            if panel.search.error().is_none() {
                panel
                    .search
                    .update(&entry.text, panel.search.query().to_owned());
            }
            panel.revision = Arc::new(());
            self.finder = Some(panel);
        }
    }
}

impl PageState {
    pub(super) fn find_scratchpad(&mut self, edit: Edit) {
        let can_attach = self.can_attach();
        let pad = &mut self.scratchpad;
        let Some((_, entry)) = pad.open_result() else {
            return;
        };
        if let Edit::Find(ticket, editor) = edit {
            if editor == pad.editor_number
                && Arc::ptr_eq(&ticket, &entry.ticket)
                && pad.finder.is_none()
            {
                pad.finder = Some(Panel::default());
            }
            return;
        }
        let Some(mut panel) = pad.finder.take() else {
            return;
        };
        let Some((index, entry)) = pad.open_result() else {
            return;
        };
        match edit {
            Edit::CloseFind(ticket) if Arc::ptr_eq(&ticket, &panel.ticket) => return,
            Edit::Query(ticket, text) if Arc::ptr_eq(&ticket, &panel.ticket) => {
                panel.search.update(&entry.text, text);
                panel.revision = Arc::new(());
            }
            Edit::Step(revision, backwards) if Arc::ptr_eq(&revision, &panel.revision) => {
                panel.search.next(&entry.text, backwards);
                panel.revision = Arc::new(());
            }
            Edit::AttachMatch(revision, results)
                if can_attach
                    && Arc::ptr_eq(&revision, &panel.revision)
                    && Arc::ptr_eq(&results, &pad.revision)
                    && let Some(scratchpad) = panel.quote(index, entry)
                    && scratchpad.len() <= self.input_limit.bytes() =>
            {
                let ticket = entry.ticket.clone();
                pad.dismiss();
                self.stage_excerpt(Attachment::Scratchpad { scratchpad });
                self.scratchpad.results.stage_match(&ticket);
                return;
            }
            _ => {}
        }
        pad.finder = Some(panel);
    }
}

impl Panel {
    fn quote(&self, index: usize, entry: &results::Entry) -> Option<String> {
        let body = self.search.excerpt(&entry.text)?;
        let mut heading = format!("Scratchpad result {} · Excerpt", index + 1);
        if entry.partial() {
            heading.push('\n');
            heading.push_str(progress::PARTIAL);
        }
        Some(format!("{heading}\n{body}"))
    }

    pub(super) fn view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        page: &PageState,
        idle: bool,
    ) -> View {
        let pad = &page.scratchpad;
        let ticket = self.ticket.clone();
        let close = self.ticket.clone();
        let revision = self.revision.clone();
        let results = pad.revision.clone();
        let quote = pad
            .open_result()
            .and_then(|(i, entry)| self.quote(i, entry));
        let position = self.search.position();
        let status = match position {
            Some((at, count)) => format!("Match {at} of {count}"),
            None if self.search.query().is_empty() => {
                "Find a line to attach with nearby context.".into()
            }
            None => self.search.error().unwrap_or("No matches").into(),
        };
        let step = |name: &str, glyph: &str, backwards: bool| {
            let current = self.revision.clone();
            title_tools::button(name)
                .is_enabled(idle && position.is_some_and(|(_, count)| count > 1))
                .on_click(ctx.callback(move |_| event(id, Edit::Step(current.clone(), backwards))))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(name))
        };
        StackPanel::new().spacing(6.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBox::new()
                        .element_ref(&self.input)
                        .automation_name("Find in scratchpad output")
                        .placeholder_text("Find in this result")
                        .is_enabled(idle)
                        .text(self.search.query())
                        .on_text_changed(
                            ctx.callback(move |value| {
                                event(id, Edit::Query(ticket.clone(), value))
                            }),
                        ),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .grid_column(1)
                        .children((
                            step("Previous scratchpad match", "\u{e70e}", true),
                            step("Next scratchpad match", "\u{e70d}", false),
                            title_tools::button("Close scratchpad search")
                                .is_enabled(idle)
                                .on_click(
                                    ctx.callback(move |_| {
                                        event(id, Edit::CloseFind(close.clone()))
                                    }),
                                )
                                .content(FontIcon::new().glyph("\u{e8bb}"))
                                .tooltip_with(title_tools::below("Close scratchpad search")),
                        )),
                )),
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text(status)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    if quote.is_some() && page.can_attach() {
                        Button::new()
                            .grid_column(1)
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| {
                                event(id, Edit::AttachMatch(revision.clone(), results.clone()))
                            }))
                            .content("Attach match")
                            .tooltip_with(title_tools::below(
                                "Attach only the preview below, regardless of checked results",
                            ))
                    } else {
                        View::empty()
                    },
                )),
            quote.map_or_else(View::empty, |text| {
                ScrollViewer::new()
                    .max_height(190.0)
                    .content(selectable_text(&text, "scratchpad-match-preview"))
            }),
        ))
    }
}
