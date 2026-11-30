use super::*;
use chrono::{DateTime, Local, Utc};

const ALL_BOOTS: &str = "All boots";
const LABEL: &str = "Journal boots";

pub enum Action {
    Expand(bool),
    Refresh,
    Select(Option<JournalBootId>),
}

#[derive(Default)]
pub(super) struct Picker {
    expanded: bool,
    loaded: bool,
    boots: Vec<JournalBoot>,
    pub(super) requested: bool,
    pub(super) error: Option<String>,
}

impl Picker {
    pub(super) fn expand(&mut self, open: bool, pending: bool) {
        self.expanded = open;
        self.requested = open && !pending && !self.loaded && self.error.is_none();
    }

    pub(super) fn replace(&mut self, boots: Vec<JournalBoot>) {
        self.loaded = true;
        self.boots = boots;
    }

    fn find(&self, id: &JournalBootId) -> Option<&JournalBoot> {
        self.boots.iter().find(|boot| &boot.id == id)
    }

    pub(super) fn contains(&self, id: &JournalBootId) -> bool {
        self.find(id).is_some()
    }

    pub(super) fn label(&self, id: Option<&JournalBootId>) -> String {
        match id {
            None => ALL_BOOTS.into(),
            Some(id) => self.find(id).map_or_else(
                || format!("Boot {}", &id.as_str()[..8]),
                |boot| format!("Boot {} · {}", boot.index, local(boot.first)),
            ),
        }
    }

    pub(super) fn view(
        &self,
        active: Option<&JournalBootId>,
        visit: &Arc<()>,
        waiting: bool,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let expand = visit.clone();
        let title = active.map_or_else(|| LABEL.into(), |id| self.label(Some(id)));
        let body = if self.expanded {
            self.controls(active, visit, waiting, enabled, ctx)
        } else {
            View::empty()
        };
        Expander::new()
            .automation_name(LABEL)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(
                ctx.callback(move |expanded| send(&expand, Action::Expand(expanded))),
            )
            .slots([
                SlotView::new(ExpanderSlot::Header, caption(&title)),
                SlotView::new(ExpanderSlot::Content, body),
            ])
    }

    fn controls(
        &self,
        active: Option<&JournalBootId>,
        visit: &Arc<()>,
        waiting: bool,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let refresh = visit.clone();
        let mut ids = vec![None];
        ids.extend(self.boots.iter().map(|boot| Some(boot.id.clone())));
        if let Some(id) = active.filter(|id| !self.contains(id)) {
            ids.push(Some(id.clone()));
        }
        let selector = if ids.len() > 1 {
            let labels = ids.iter().map(|id| self.label(id.as_ref()));
            let index = ids.iter().position(|id| id.as_ref() == active);
            let select = visit.clone();
            ComboBox::new()
                .automation_name("Journal boot")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_enabled(enabled)
                .items_source(labels)
                .selected_index(index)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|index| ids.get(index))
                        .map_or(Message::ControlIdle, |id| {
                            send(&select, Action::Select(id.clone()))
                        })
                }))
                .into()
        } else {
            View::empty()
        };
        let status = if waiting {
            caption("Reading journal boots…").into()
        } else if let Some(error) = &self.error {
            caption(&triage::display_output(error)).into()
        } else if self.loaded && self.boots.is_empty() {
            caption("No boots are available to this SSH account").into()
        } else {
            View::empty()
        };
        StackPanel::new().spacing(5.0).children((
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    selector,
                    title_tools::button("Refresh journal boots")
                        .grid_column(1)
                        .is_enabled(enabled)
                        .on_click(ctx.callback(move |_| send(&refresh, Action::Refresh)))
                        .content(
                            FontIcon::new()
                                .glyph("\u{e72c}")
                                .tooltip_with(title_tools::below("Refresh journal boots")),
                        ),
                )),
            status,
            active
                .and_then(|id| self.find(id))
                .map_or_else(View::empty, |boot| {
                    caption(&format!("Last entry · {}", local(boot.last))).into()
                }),
            if active.is_some() {
                caption("Choose All boots for live follow").into()
            } else {
                View::empty()
            },
        ))
    }
}

fn local(instant: DateTime<Utc>) -> String {
    instant
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M %:z")
        .to_string()
}

fn send(visit: &Arc<()>, action: Action) -> Message {
    message(super::Action::JournalBoots(visit.clone(), action))
}
