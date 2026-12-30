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
    staged: Option<StagedName>,
}

#[derive(Clone)]
struct StagedName {
    ports: (u16, u16),
    token: Arc<()>,
    input: ElementRef<TextBox>,
}

impl ProfileDraft {
    pub(super) fn stage_forward(&mut self, ports: (u16, u16)) -> Option<Arc<()>> {
        if self.pending_edit().is_some() || self.local_forwards.iter().any(|p| p.ports() == ports) {
            return None;
        }
        self.local_forwards.push(LocalForwardPreset {
            local_port: ports.0.try_into().ok()?,
            remote_port: ports.1.try_into().ok()?,
            start_on_connect: false,
            name: None,
        });
        self.saved = false;
        self.clear_feedback();
        let token = Arc::new(());
        self.forward_editor.expanded = true;
        self.forward_editor.staged = Some(StagedName {
            ports,
            token: token.clone(),
            input: ElementRef::new(),
        });
        Some(token)
    }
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
    pub(super) fn reveal_name(&self, token: &Arc<()>) -> Option<&ElementRef<TextBox>> {
        let target = self.staged.as_ref()?;
        if self.expanded && Arc::ptr_eq(token, &target.token) {
            let _ = target.input.request_bring_into_view();
            Some(&target.input)
        } else {
            None
        }
    }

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
                if self.staged.as_ref().is_some_and(|s| s.ports == ports) {
                    self.staged = None;
                }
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
                let mut name = TextBox::new();
                if let Some(staged) = self.staged.as_ref().filter(|s| s.ports == ports) {
                    name = name.element_ref(&staged.input);
                }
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
                                name.automation_name(format!("Saved forward name: {label}"))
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
    fn a_running_forward_stages_one_manual_pair_without_replacing_an_automatic_destination() {
        let mut draft = ProfileDraft::default();
        draft.local_forwards.push(preset(15000, 80, true));
        assert!(draft.stage_forward((0, 81)).is_none());
        assert!(draft.stage_forward((15000, 0)).is_none());
        let pair = (15000, 81);
        let token = draft.stage_forward(pair).unwrap();
        assert!(draft.forward_editor.expanded && draft.has_changes());
        assert!(draft.local_forwards[0].start_on_connect);
        let added = &draft.local_forwards[1];
        assert_eq!(added.ports(), pair);
        assert!(added.name.is_none() && !added.start_on_connect);
        assert!(draft.stage_forward(pair).is_none());
        assert_eq!(draft.local_forwards.len(), 2);
        let editor = &mut draft.forward_editor;
        assert!(editor.reveal_name(&Arc::new(())).is_none());
        assert!(editor.update(&mut draft.local_forwards, Edit::Remove(pair)));
        assert!(editor.reveal_name(&token).is_none());
        editor.update(&mut draft.local_forwards, Edit::Local("12345".into()));
        assert!(draft.stage_forward(pair).is_none());
        assert_eq!(draft.forward_editor.local, "12345");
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
