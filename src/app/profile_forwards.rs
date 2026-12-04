use super::*;
use w11term::options::LocalForwardPreset;

const TITLE: &str = "Saved local forwards";

#[derive(Clone, Default)]
pub(super) struct Editor {
    expanded: bool,
    local: String,
    remote: String,
}

pub enum Edit {
    Expand(bool),
    Local(String),
    Remote(String),
    Add(LocalForwardPreset),
    Remove(LocalForwardPreset),
    StartOnConnect(LocalForwardPreset, bool),
}

impl Editor {
    fn candidate(&self) -> Option<LocalForwardPreset> {
        Some(LocalForwardPreset {
            local_port: local_forwards::parse_port(&self.local)?,
            remote_port: local_forwards::parse_port(&self.remote)?,
            start_on_connect: false,
        })
    }

    pub(super) fn update(&mut self, presets: &mut Vec<LocalForwardPreset>, edit: Edit) -> bool {
        match edit {
            Edit::Expand(expanded) => self.expanded = expanded,
            Edit::Local(text) => self.local = text,
            Edit::Remote(text) => self.remote = text,
            Edit::Add(preset) => {
                if self.candidate() == Some(preset)
                    && !presets.iter().any(|saved| saved.ports() == preset.ports())
                {
                    presets.push(preset);
                    self.local.clear();
                    self.remote.clear();
                    return true;
                }
            }
            Edit::Remove(preset) => {
                let count = presets.len();
                presets.retain(|saved| saved.ports() != preset.ports());
                return count != presets.len();
            }
            Edit::StartOnConnect(preset, enabled) => {
                let mut changed = false;
                for saved in presets
                    .iter_mut()
                    .filter(|saved| saved.ports() == preset.ports())
                {
                    changed |= saved.start_on_connect != enabled;
                    saved.start_on_connect = enabled;
                }
                return changed;
            }
        }
        false
    }

    pub(super) fn view(
        &self,
        id: TabId,
        presets: &[LocalForwardPreset],
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let mut seen = std::collections::HashSet::new();
        let rows = presets
            .iter()
            .copied()
            .filter(|preset| seen.insert(preset.ports()))
            .map(|preset| {
                let label = local_forwards::preset_label(preset);
                let enabled = presets
                    .iter()
                    .any(|saved| saved.ports() == preset.ports() && saved.start_on_connect);
                KeyedView::new(
                    label.clone(),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            StackPanel::new().children((
                                TextBlock::new()
                                    .text(&label)
                                    .text_wrapping(TextWrapping::Wrap),
                                CheckBox::new()
                                    .automation_name(format!("Start on connect: {label}"))
                                    .is_checked(enabled)
                                    .on_is_checked_changed(context.callback(move |checked| {
                                        Message::ProfileForward(
                                            id,
                                            Edit::StartOnConnect(preset, checked),
                                        )
                                    }))
                                    .content("Start on connect"),
                            )),
                            Button::new()
                                .grid_column(1)
                                .vertical_alignment(VerticalAlignment::Top)
                                .automation_name(format!("Remove {label}"))
                                .on_click(context.callback(move |_| {
                                    Message::ProfileForward(id, Edit::Remove(preset))
                                }))
                                .content("Remove"),
                        )),
                )
            })
            .collect::<Vec<_>>();
        let count = rows.len();
        let candidate = self
            .candidate()
            .filter(|preset| !presets.iter().any(|saved| saved.ports() == preset.ports()));
        let fields =
            Grid::new()
                .columns([GridLength::STAR, GridLength::STAR])
                .column_spacing(8.0)
                .children((
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new().text("Windows loopback port"),
                        TextBox::new()
                            .automation_name("Saved forward Windows port")
                            .text(&self.local)
                            .on_text_changed(context.callback(move |text| {
                                Message::ProfileForward(id, Edit::Local(text))
                            })),
                    )),
                    StackPanel::new().grid_column(1).spacing(4.0).children((
                        TextBlock::new().text("Remote loopback port"),
                        TextBox::new()
                            .automation_name("Saved forward remote port")
                            .text(&self.remote)
                            .on_text_changed(context.callback(move |text| {
                                Message::ProfileForward(id, Edit::Remote(text))
                            })),
                    )),
                ));
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(
                context
                    .callback(move |expanded| Message::ProfileForward(id, Edit::Expand(expanded))),
            )
            .slots([
                SlotView::new(
                    ExpanderSlot::Header,
                    TextBlock::new().text(format!("{TITLE} ({count})")),
                ),
                SlotView::new(
                    ExpanderSlot::Content,
                    StackPanel::new().spacing(8.0).children((
                        StackPanel::new().spacing(4.0).keyed_children(rows),
                        fields,
                        Button::new()
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(candidate.is_some())
                            .on_click(context.callback(move |_| {
                                candidate.map_or(Message::ControlIdle, |preset| {
                                    Message::ProfileForward(id, Edit::Add(preset))
                                })
                            }))
                            .content("Add saved forward"),
                    )),
                ),
            ])
    }
}
