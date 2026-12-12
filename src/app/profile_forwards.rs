use super::*;
use w11term::options::LocalForwardPreset;

const TITLE: &str = "Saved local forwards";

#[derive(Clone, Default)]
pub(super) struct Editor {
    expanded: bool,
    revision: u64,
    local: String,
    remote: String,
    local_input: ElementRef<TextBox>,
    remote_input: ElementRef<TextBox>,
}

pub enum Edit {
    Expand(bool),
    Local(String),
    Remote(String),
    Clear(u64),
    Add((u16, u16)),
    Remove((u16, u16)),
    StartOnConnect((u16, u16), bool),
    Name((u16, u16), String),
}

impl Editor {
    pub(super) fn has_input(&self) -> bool {
        !self.local.is_empty() || !self.remote.is_empty()
    }

    pub(super) fn pending_edit(&self) -> Option<u64> {
        self.has_input().then_some(self.revision)
    }

    fn candidate(
        &self,
        presets: &[LocalForwardPreset],
    ) -> Result<LocalForwardPreset, &'static str> {
        let preset = LocalForwardPreset {
            local_port: local_forwards::parse_port(&self.local)
                .ok_or("Enter a Windows port from 1 to 65535 for this forward.")?,
            remote_port: local_forwards::parse_port(&self.remote)
                .ok_or("Enter a remote port from 1 to 65535 for this forward.")?,
            start_on_connect: false,
            name: None,
        };
        if presets.iter().any(|saved| saved.ports() == preset.ports()) {
            return Err("This port pair is already in Saved local forwards.");
        }
        Ok(preset)
    }

    pub(super) fn pending_reason(&self, presets: &[LocalForwardPreset]) -> Option<&'static str> {
        self.has_input().then(|| {
            self.candidate(presets)
                .err()
                .unwrap_or("Choose Add saved forward to keep this port pair.")
        })
    }

    pub(super) fn target(&mut self) -> (&mut bool, profile_form::EditTarget<'_>) {
        let input = if local_forwards::parse_port(&self.local).is_some()
            && local_forwards::parse_port(&self.remote).is_none()
        {
            &self.remote_input
        } else {
            &self.local_input
        };
        (&mut self.expanded, profile_form::EditTarget::Field(input))
    }

    fn clear(&mut self) {
        self.local.clear();
        self.remote.clear();
        self.revision += 1;
    }

    pub(super) fn update(&mut self, presets: &mut Vec<LocalForwardPreset>, edit: Edit) -> bool {
        match edit {
            Edit::Expand(expanded) => self.expanded = expanded,
            Edit::Local(text) => {
                if self.local != text {
                    self.local = text;
                    self.revision += 1;
                }
            }
            Edit::Remote(text) => {
                if self.remote != text {
                    self.remote = text;
                    self.revision += 1;
                }
            }
            Edit::Clear(revision) => {
                if self.pending_edit() == Some(revision) {
                    self.clear();
                }
            }
            Edit::Add(ports) => {
                if let Ok(preset) = self.candidate(presets)
                    && preset.ports() == ports
                {
                    presets.push(preset);
                    self.clear();
                    return true;
                }
            }
            Edit::Remove(ports) => {
                let count = presets.len();
                presets.retain(|saved| saved.ports() != ports);
                return count != presets.len();
            }
            Edit::StartOnConnect(ports, enabled) => {
                let mut changed = false;
                for saved in presets.iter_mut().filter(|saved| saved.ports() == ports) {
                    changed |= saved.start_on_connect != enabled;
                    saved.start_on_connect = enabled;
                }
                return changed;
            }
            Edit::Name(ports, name) => {
                let name = (!name.is_empty()).then_some(name);
                let mut changed = false;
                for saved in presets.iter_mut().filter(|saved| saved.ports() == ports) {
                    if saved.name != name {
                        saved.name = name.clone();
                        changed = true;
                    }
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
            .filter(|preset| seen.insert(preset.ports()))
            .map(|preset| {
                let label = local_forwards::preset_label(preset);
                let ports = preset.ports();
                let enabled = presets
                    .iter()
                    .any(|saved| saved.ports() == ports && saved.start_on_connect);
                KeyedView::new(
                    label.clone(),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            StackPanel::new().spacing(4.0).children((
                                TextBlock::new()
                                    .text(&label)
                                    .text_wrapping(TextWrapping::Wrap),
                                TextBox::new()
                                    .automation_name(format!("Saved forward name: {label}"))
                                    .placeholder_text("Forward name (optional)")
                                    .text(preset.name.as_deref().unwrap_or_default())
                                    .on_text_changed(context.callback(move |name| {
                                        Message::ProfileForward(id, Edit::Name(ports, name))
                                    })),
                                CheckBox::new()
                                    .automation_name(format!("Start on connect: {label}"))
                                    .is_checked(enabled)
                                    .on_is_checked_changed(context.callback(move |checked| {
                                        Message::ProfileForward(
                                            id,
                                            Edit::StartOnConnect(ports, checked),
                                        )
                                    }))
                                    .content("Start on connect"),
                            )),
                            Button::new()
                                .grid_column(1)
                                .vertical_alignment(VerticalAlignment::Top)
                                .automation_name(format!("Remove {label}"))
                                .on_click(context.callback(move |_| {
                                    Message::ProfileForward(id, Edit::Remove(ports))
                                }))
                                .content("Remove"),
                        )),
                )
            })
            .collect::<Vec<_>>();
        let count = rows.len();
        let candidate = self.candidate(presets).ok().map(|preset| preset.ports());
        let fields =
            Grid::new()
                .columns([GridLength::STAR, GridLength::STAR])
                .column_spacing(8.0)
                .children((
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new().text("Windows loopback port"),
                        TextBox::new()
                            .element_ref(&self.local_input)
                            .automation_name("Saved forward Windows port")
                            .text(&self.local)
                            .on_text_changed(context.callback(move |text| {
                                Message::ProfileForward(id, Edit::Local(text))
                            })),
                    )),
                    StackPanel::new().grid_column(1).spacing(4.0).children((
                        TextBlock::new().text("Remote loopback port"),
                        TextBox::new()
                            .element_ref(&self.remote_input)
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
                                candidate.map_or(Message::ControlIdle, |ports| {
                                    Message::ProfileForward(id, Edit::Add(ports))
                                })
                            }))
                            .content("Add saved forward"),
                    )),
                ),
            ])
    }
}
