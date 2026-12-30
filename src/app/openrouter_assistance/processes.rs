//! Local return paths for a reviewed process page. The editable evidence
//! and model output are never used to choose a live process.
use super::*;

impl TerminalApp {
    pub(in crate::app) fn existing_process_review(
        &self,
        key: &Arc<health::ReviewedProcesses>,
    ) -> Option<(TabId, u64)> {
        self.tabs.entries().iter().find_map(|tab| {
            let Page::OpenRouter(page) = &tab.value.page else {
                return None;
            };
            (page.task == Some(Task::ProcessPage)
                && page
                    .process_key
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, key)))
            .then_some((tab.id, page.sequence))
        })
    }

    pub(in crate::app) fn review_process_page(
        &mut self,
        text: String,
        local_key: Arc<health::ReviewedProcesses>,
        target: Option<(TabId, u64)>,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.can_start_analysis()
            || self.incoming.is_some()
            || self.outgoing.is_some()
            || self.existing_process_review(&local_key) != target
        {
            return;
        }
        if let Some((tab, _)) = target {
            self.tabs.select(tab);
            self.sync_selection(ctx);
            self.activate(ctx);
        } else {
            self.show_openrouter(
                Task::ProcessPage,
                Evidence::ProcessPage {
                    text,
                    local_key: Some(local_key),
                },
                ctx,
            );
        }
    }

    pub(super) fn show_reviewed_processes(
        &mut self,
        id: TabId,
        sequence: u64,
        row: Option<usize>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id)
            || !self.can_open_window_dialog()
            || self.picker.is_some()
            || self.switcher.is_some()
            || self.incoming.is_some()
            || self.outgoing.is_some()
        {
            return;
        }
        let Some(Page::OpenRouter(page)) = self.tabs.active().map(|t| &t.page) else {
            return;
        };
        if page.sequence != sequence {
            return;
        }
        let Some(tab) = page.paused_process_tab(self) else {
            return;
        };
        let Some(review) = page.process_key.clone() else {
            return;
        };
        if row.is_some_and(|number| {
            !page.expanded.contains(&Section::ProcessKey)
                || !review.key.iter().any(|entry| entry.number == number)
        }) {
            return;
        }
        self.tabs.select(tab);
        self.sync_selection(ctx);
        self.activate(ctx);
        if let Some(number) = row {
            self.inspect_reviewed_process(&review, number, ctx);
        }
    }
}

impl PageState {
    pub(in crate::app) fn has_process_key(&self) -> bool {
        self.task == Some(Task::ProcessPage) && self.process_key.is_some()
    }

    fn paused_process_tab(&self, app: &TerminalApp) -> Option<TabId> {
        if !self.has_process_key() || !self.conversation_visible() {
            return None;
        }
        app.process_review_tab(self.process_key.as_ref()?)
    }

    pub(in crate::app) fn process_back(&self, id: TabId, app: &TerminalApp) -> Option<Message> {
        self.paused_process_tab(app)?;
        Some(message(Action::ShowProcesses(id, self.sequence, None)))
    }

    pub(super) fn process_key_field(
        &self,
        id: TabId,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        if !self.has_process_key() {
            return None;
        }
        let key = self.process_key.as_ref()?;
        let mut rows = Vec::new();
        if self.expanded.contains(&Section::ProcessKey) {
            let live = self.paused_process_tab(app).is_some();
            let sequence = self.sequence;
            for entry in &key.key {
                let number = entry.number;
                let text = selectable_text(&entry.label, "");
                let content = if live {
                    let label = format!("Inspect process for [row:{number}]");
                    Grid::new().columns([GridLength::Auto, GridLength::STAR])
                        .column_spacing(8.)
                        .children((
                            title_tools::button(&label)
                                .width(32.).height(28.)
                                .on_click(ctx.callback(move |_| message(Action::ShowProcesses(id, sequence, Some(number)))))
                                .content(FontIcon::new().glyph("\u{e721}").tooltip_with(title_tools::below(
                                    format!("{label} · Read current details over the original SSH connection")
                                ))),
                            Border::new().grid_column(1).vertical_alignment(VerticalAlignment::Center).content(text)
                        ))
                } else {
                    text
                };
                rows.push(KeyedView::new(number, content));
            }
        }
        Some(KeyedView::new(
            "process-key",
            self.expander(id, Section::ProcessKey, ctx)
                .automation_name("Local process key")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .slots([
                    SlotView::new(
                        ExpanderSlot::Header,
                        TextBlock::new().text("Local process key · Original rows · Never sent"),
                    ),
                    SlotView::new(
                        ExpanderSlot::Content,
                        ScrollViewer::new()
                            .max_height(220.)
                            .content(StackPanel::new().spacing(4.).keyed_children(rows)),
                    ),
                ]),
        ))
    }
}
