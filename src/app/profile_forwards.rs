use super::*;
use std::collections::BTreeSet;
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
    StartOnConnect((u16, u16), Arc<BTreeSet<u16>>, bool),
    Name((u16, u16), String),
}

// Several manual presets may share a loopback port. Only one destination
// can listen there at login. Share the displayed choices across those rows.
fn automatic_ports(presets: &[LocalForwardPreset]) -> BTreeMap<u16, Arc<BTreeSet<u16>>> {
    let mut ports = BTreeMap::new();
    for saved in presets.iter().filter(|p| p.start_on_connect) {
        let (local, remote) = saved.ports();
        let active: &mut Arc<BTreeSet<_>> = ports.entry(local).or_default();
        Arc::make_mut(active).insert(remote);
    }
    ports
}

fn start_label(remote: u16, active: &BTreeSet<u16>) -> String {
    if active.contains(&remote) && active.len() > 1 {
        return "Start on connect (Windows port conflict)".into();
    }
    if active.contains(&remote) || active.is_empty() {
        return "Start on connect".into();
    }
    if active.len() == 1 {
        format!(
            "Start on connect instead of remote {}",
            active.first().unwrap()
        )
    } else {
        format!("Replace {} automatic destinations on connect", active.len())
    }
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
            Edit::StartOnConnect((local, remote), shown, enabled) => {
                // A delayed checkbox event must not replace a newer choice or
                // change imported settings just because a row was rendered.
                let current: BTreeSet<_> = presets
                    .iter()
                    .filter(|p| p.local_port.get() == local && p.start_on_connect)
                    .map(|p| p.remote_port.get())
                    .collect();
                if shown.contains(&remote) == enabled
                    || current != *shown
                    || !presets.iter().any(|p| p.ports() == (local, remote))
                {
                    return false;
                }
                for saved in presets.iter_mut().filter(|p| p.local_port.get() == local) {
                    if saved.remote_port.get() == remote {
                        saved.start_on_connect = enabled;
                    } else if enabled {
                        saved.start_on_connect = false;
                    }
                }
                return true;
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
        let automatic = automatic_ports(presets);
        let rows = presets
            .iter()
            .filter(|preset| seen.insert(preset.ports()))
            .map(|preset| {
                let label = local_forwards::preset_label(preset);
                let ports = preset.ports();
                let active = automatic.get(&ports.0).cloned().unwrap_or_default();
                let action = start_label(ports.1, &active);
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
                                    .automation_name(format!("{action}: {label}"))
                                    .is_checked(active.contains(&ports.1))
                                    .on_is_checked_changed(context.callback(move |checked| {
                                        Message::ProfileForward(
                                            id,
                                            Edit::StartOnConnect(ports, active.clone(), checked),
                                        )
                                    }))
                                    .content(
                                        TextBlock::new()
                                            .text(action)
                                            .text_wrapping(TextWrapping::Wrap),
                                    ),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(local: u16, remote: u16, auto: bool) -> LocalForwardPreset {
        LocalForwardPreset {
            local_port: local.try_into().unwrap(),
            remote_port: remote.try_into().unwrap(),
            start_on_connect: auto,
            name: Some(format!("Service {remote}")),
        }
    }

    #[test]
    fn switching_ports_preserves_manual_presets_and_rejects_an_outdated_choice() {
        let mut editor = Editor::default();
        let mut saved = vec![
            preset(9000, 80, true),
            preset(9000, 81, false),
            preset(9001, 80, true),
        ];
        let active = automatic_ports(&saved)[&9000].clone();
        assert_eq!(start_label(80, &active), "Start on connect");
        assert_eq!(
            start_label(81, &active),
            "Start on connect instead of remote 80"
        );
        assert!(!editor.update(
            &mut saved,
            Edit::StartOnConnect((9000, 82), active.clone(), true)
        ));
        assert!(editor.update(
            &mut saved,
            Edit::StartOnConnect((9000, 81), active.clone(), true)
        ));
        assert_eq!(
            saved,
            [
                preset(9000, 80, false),
                preset(9000, 81, true),
                preset(9001, 80, true)
            ]
        );
        assert!(!editor.update(&mut saved, Edit::StartOnConnect((9000, 80), active, false)));
        let active = automatic_ports(&saved)[&9000].clone();
        assert!(editor.update(&mut saved, Edit::StartOnConnect((9000, 81), active, false)));
        assert_eq!(
            saved,
            [
                preset(9000, 80, false),
                preset(9000, 81, false),
                preset(9001, 80, true)
            ]
        );
    }

    #[test]
    fn existing_conflicts_are_preserved_until_explicitly_resolved() {
        let mut editor = Editor::default();
        let mut saved = vec![
            preset(7000, 80, true),
            preset(7000, 81, true),
            preset(7000, 82, false),
        ];
        let original = saved.clone();
        let active = automatic_ports(&saved)[&7000].clone();
        assert!(start_label(80, &active).contains("conflict"));
        assert!(start_label(82, &active).contains("Replace 2"));
        assert!(!editor.update(
            &mut saved,
            Edit::StartOnConnect((7000, 80), active.clone(), true)
        ));
        assert_eq!(saved, original);
        assert!(editor.update(
            &mut saved,
            Edit::StartOnConnect((7000, 81), active.clone(), false)
        ));
        assert!(!editor.update(&mut saved, Edit::StartOnConnect((7000, 82), active, true)));
        assert_eq!(
            saved,
            [
                preset(7000, 80, true),
                preset(7000, 81, false),
                preset(7000, 82, false)
            ]
        );
    }
}
