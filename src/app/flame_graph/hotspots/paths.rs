use super::*;
use std::ops::Range;
use w11term::cpu_profile::{SymbolCallPath, sample_share};

const PAGE_SIZE: usize = 16;

pub enum Action {
    Back,
    Page(bool),
    Select(Arc<[SymbolCallPath]>, usize),
    Inspect(Arc<[SymbolCallPath]>, usize),
}

pub struct ViewState {
    symbol_frame: usize,
    paths: Arc<[SymbolCallPath]>,
    page: usize,
    selected: usize,
}

impl ViewState {
    pub(super) fn new(symbol_frame: usize, paths: Vec<SymbolCallPath>) -> Self {
        Self {
            symbol_frame,
            paths: paths.into(),
            page: 0,
            selected: 0,
        }
    }

    fn pages(&self) -> usize {
        self.paths.len().div_ceil(PAGE_SIZE).max(1)
    }

    fn visible_rows(&self) -> Range<usize> {
        let start = self.page * PAGE_SIZE;
        start..(start + PAGE_SIZE).min(self.paths.len())
    }

    pub(super) fn apply(&mut self, action: Action) -> Option<usize> {
        match action {
            Action::Page(forward) => {
                let page = if forward {
                    (self.page + 1).min(self.pages() - 1)
                } else {
                    self.page.saturating_sub(1)
                };
                if page != self.page {
                    self.page = page;
                    self.selected = self.visible_rows().start;
                }
            }
            Action::Select(paths, index)
                if Arc::ptr_eq(&self.paths, &paths) && self.visible_rows().contains(&index) =>
            {
                self.selected = index;
            }
            Action::Inspect(paths, index)
                if Arc::ptr_eq(&self.paths, &paths) && self.selected == index =>
            {
                return self.paths.get(index).map(|path| path.frame);
            }
            _ => {}
        }
        None
    }

    pub(super) fn fields(
        &self,
        graph: &Loaded,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let source = graph.ticket.clone();
        let event = move |action| {
            message(ViewerAction::Hotspots(
                source.clone(),
                super::Action::Path(action),
            ))
        };
        let send = |make_action: fn() -> Action| {
            let event = event.clone();
            ctx.callback(move |_| event(make_action()))
        };
        let profile = &graph.profile;
        let symbol: String = profile
            .frame(self.symbol_frame)
            .name
            .chars()
            .take(128)
            .collect();
        let pages = self.pages();
        let count = self.paths.len();
        let unit = if count == 1 {
            "call path"
        } else {
            "call paths"
        };
        let mut fields = vec![
            KeyedView::new(
                "hotspot-paths-back",
                Button::new()
                    .is_enabled(idle)
                    .on_click(send(|| Action::Back))
                    .content("Back to hotspots"),
            ),
            text("hotspot-paths-heading", format!("Call paths for {symbol}")),
            text(
                "hotspot-paths-count",
                format!("{count} {unit} · Page {} of {pages}", self.page + 1),
            ),
        ];
        if pages > 1 {
            fields.push(KeyedView::new(
                "hotspot-paths-page",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .is_enabled(idle && self.page > 0)
                            .on_click(send(|| Action::Page(false)))
                            .content("Previous page"),
                        Button::new()
                            .is_enabled(idle && self.page + 1 < pages)
                            .on_click(send(|| Action::Page(true)))
                            .content("Next page"),
                    )),
            ));
        }
        let visible = self.visible_rows();
        let first = visible.start;
        let selected = visible
            .contains(&self.selected)
            .then(|| self.selected - first);
        let paths = self.paths.clone();
        let select = event.clone();
        fields.push(KeyedView::new(
            format!("hotspot-paths-rows-{}", self.page),
            ListView::new()
                .automation_name("CPU hotspot call paths")
                .max_height(280.0)
                .selected_index(selected)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        select(Action::Select(paths.clone(), first + index))
                    })
                }))
                .collection_slot(
                    ListViewSlot::Items,
                    visible.map(|index| {
                        let path = &self.paths[index];
                        let name = profile.display_call_path(path.frame, 192);
                        let label = format!(
                            "{name} · Self {} · Inclusive {}",
                            path.self_samples, path.inclusive_samples
                        );
                        KeyedView::new(
                            path.frame.to_string(),
                            ListViewItem::new().automation_name(&label).content(
                                TextBlock::new()
                                    .text(label)
                                    .text_trimming(TextTrimming::CharacterEllipsis),
                            ),
                        )
                    }),
                ),
        ));
        if let Some(path) = self.paths.get(self.selected) {
            let total = profile.frame(0).samples;
            fields.push(KeyedView::new(
                "hotspot-path-selection",
                TextBlock::new()
                    .text(profile.display_call_path(path.frame, 32768))
                    .text_wrapping(TextWrapping::Wrap)
                    .is_text_selection_enabled(true),
            ));
            fields.push(text(
                "hotspot-path-samples",
                format!(
                    "Self {} ({:.1}%) · Inclusive {} ({:.1}%) of capture",
                    path.self_samples,
                    sample_share(path.self_samples, total),
                    path.inclusive_samples,
                    sample_share(path.inclusive_samples, total),
                ),
            ));
            let paths = self.paths.clone();
            let index = self.selected;
            fields.push(KeyedView::new(
                "inspect-hotspot-path",
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(move |_| event(Action::Inspect(paths.clone(), index))))
                    .content("Show call path on flame graph"),
            ));
        }
        fields
    }
}
