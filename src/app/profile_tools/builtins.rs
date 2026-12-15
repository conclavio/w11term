//! Keep the preset menu open while the terminal behind the profile repaints.
use super::*;

const OPTIONS: [(&str, BuiltinPreparation); 4] = [
    ("Select manifest only", BuiltinPreparation::ManifestOnly),
    (
        "Download Linux x86-64 only",
        BuiltinPreparation::Architecture(UtilityArchitecture::X86_64),
    ),
    (
        "Download Linux ARM64 only",
        BuiltinPreparation::Architecture(UtilityArchitecture::Aarch64),
    ),
    ("Download both architectures", BuiltinPreparation::Both),
];

fn options(one_time: bool) -> &'static [(&'static str, BuiltinPreparation)] {
    if one_time { &OPTIONS } else { &OPTIONS[..3] }
}

fn review_name(preset: &ToolBundlePreset) -> String {
    match preset {
        ToolBundlePreset::Custom(_) => "Review selected tools on SSH".into(),
        _ => format!("Review {} on SSH", preset.label()),
    }
}

#[derive(Clone)]
struct Input {
    id: TabId,
    enabled: bool,
    one_time: bool,
    preset: ToolBundlePreset,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.enabled == other.enabled
            && self.one_time == other.one_time
            && self.preset == other.preset
    }
}

fn menu(
    id: TabId,
    enabled: bool,
    one_time: bool,
    preset: &ToolBundlePreset,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<Options>(Input {
        id,
        enabled,
        one_time,
        preset: preset.clone(),
        sender: ctx.sender(),
    })
}

struct Options;

impl Component for Options {
    type Input = Input;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let id = input.id;
        let preset = input.preset.clone();
        let options = options(input.one_time);
        let menu = Menu::new(
            options
                .iter()
                .map(|&(label, _)| MenuItem::item(label, label)),
            input.sender.callback(move |choice: String| {
                let Some((_, mode)) = options.iter().find(|(label, _)| *label == choice) else {
                    return Message::ControlIdle;
                };
                Message::ProfileTools(id, Action::Starter(preset.clone(), *mode))
            }),
        );
        title_tools::button("Built-in tool options")
            .width(32.0)
            .height(32.0)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e70d}")
                    .tooltip_with(title_tools::below(if input.one_time {
                        "Select the manifest or download builds for one or both architectures"
                    } else {
                        "Choose one architecture or select the manifest without downloads"
                    })),
            )
            .menu(menu)
    }
}

#[derive(Clone)]
pub(super) struct Pending {
    pub ticket: Arc<()>,
    pub task: Arc<tool_download::Running>,
    pub preparation: BuiltinPreparation,
    pub review: Option<(ToolBundlePreset, ToolPane)>,
}

impl Pending {
    pub fn status(&self) -> String {
        match self.preparation {
            BuiltinPreparation::Both => {
                "Preparing verified Linux builds for x86-64 and ARM64…".into()
            }
            BuiltinPreparation::Architecture(arch) => format!(
                "Preparing verified Linux builds for {}…",
                architecture_label(arch)
            ),
            BuiltinPreparation::ManifestOnly => "Preparing the built-in manifest…".into(),
        }
    }

    pub fn feedback(&self, preset: &ToolBundlePreset) -> String {
        match self.preparation {
            BuiltinPreparation::ManifestOnly => "Manifest selected. Choose Review on SSH to download only the builds this server needs.".into(),
            BuiltinPreparation::Architecture(arch) => format!("Linux {} builds are ready. The manifest includes both architectures.", architecture_label(arch)),
            BuiltinPreparation::Both => match preset {
                ToolBundlePreset::Custom(_) => "Selected tools are ready. Review the bundle to approve sync.".into(),
                preset => format!("{} is ready. Review the bundle to approve sync.", preset.label()),
            }
        }
    }
}

impl TerminalApp {
    pub(super) fn finish_tool_preset(
        &mut self,
        id: TabId,
        ticket: &Arc<()>,
        result: Result<(String, String), String>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) else {
            return;
        };
        let Some(work) = draft
            .tool_bundle
            .starter
            .take_if(|pending| Arc::ptr_eq(&pending.ticket, ticket))
        else {
            return;
        };
        // Only an explicit review of a still-empty draft may continue on SSH.
        // A standalone manifest selection from the menu never opens a review.
        if let Some((preset, target)) = &work.review
            && (work.preparation != BuiltinPreparation::ManifestOnly
                || !draft.tool_bundle.can_start_preset(true, preset)
                || !self.can_review_tool_preset(id, *target))
        {
            return;
        }
        let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) else {
            return;
        };
        let one_time = draft.one_time_setup();
        let editor = &mut draft.tool_bundle;
        match result {
            Ok((path, digest)) => {
                editor.prepared = Some((PathBuf::from(&path), digest));
                editor.bundle = path;
                editor.edited();
                if let Some((_, target)) = work.review {
                    self.review_connected_tools(id, target, ctx);
                } else {
                    editor.feedback = Some(
                        if one_time && work.preparation == BuiltinPreparation::Both {
                            "Linux builds are ready. Choose Review on SSH to check them on this host.".into()
                        } else {
                            work.feedback(&editor.preset)
                        },
                    );
                }
            }
            Err(error) => editor.feedback = Some(error),
        }
    }
}

impl Editor {
    pub(super) fn show_presets(&self, one_time: bool) -> bool {
        !one_time || self.bundle.trim().is_empty()
    }

    pub(super) fn can_start_preset(&self, one_time: bool, preset: &ToolBundlePreset) -> bool {
        self.expanded
            && self.can_open_setup()
            && self.show_presets(one_time)
            && self.preset == *preset
            && !matches!(preset, ToolBundlePreset::Custom(names) if names.is_empty())
    }

    pub(super) fn cancel_preset_review(&mut self) {
        if let Some(work) = self.starter.take_if(|work| work.review.is_some()) {
            work.task.cancel();
        }
    }

    fn primary(&self, one_time: bool, target: Option<ToolPane>) -> Option<Action> {
        if let Some(work) = &self.starter {
            return Some(Action::CancelStarter(work.ticket.clone()));
        }
        if !self.can_start_preset(one_time, &self.preset) {
            return None;
        }
        if one_time {
            // Losing the SSH login must never turn this into a download.
            Some(Action::ReviewPreset(self.preset.clone(), target?))
        } else {
            Some(Action::Starter(
                self.preset.clone(),
                BuiltinPreparation::Both,
            ))
        }
    }

    pub(super) fn preset_row(
        &self,
        id: TabId,
        one_time: bool,
        target: Option<ToolPane>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let primary = self.primary(one_time, target);
        let (name, caption, hint) = if let Some(work) = &self.starter {
            let label = if work.review.is_some() {
                "Cancel preset review"
            } else {
                "Cancel tool download"
            };
            (label.into(), "Cancel", label)
        } else if one_time {
            (
                review_name(&self.preset),
                "Review on SSH…",
                "Check this host and show which builds are missing. Download and install separately.",
            )
        } else {
            let name = match &self.preset {
                ToolBundlePreset::Custom(_) => "Use selected tools".into(),
                _ => format!("Use {}", self.preset.label()),
            };
            (
                name,
                "Download",
                "Download Linux builds for both x86-64 and ARM64",
            )
        };
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(4.0)
            .children((
                ComboBox::new()
                    .min_width(0.0)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .automation_name("Built-in Linux tool bundle")
                    .is_enabled(self.idle())
                    .items_source(ToolBundlePreset::LABELS)
                    .selected_index(self.preset.index())
                    .on_selection_changed(
                        ctx.callback(move |index| Message::ProfileTools(id, Action::Preset(index))),
                    ),
                Button::new()
                    .grid_column(1)
                    .automation_name(name)
                    .is_enabled(primary.is_some())
                    .on_click(ctx.callback(move |_| match &primary {
                        Some(action) => Message::ProfileTools(id, action.clone()),
                        None => Message::ControlIdle,
                    }))
                    .content(caption)
                    .tooltip_with(title_tools::below(hint)),
                Grid::new().grid_column(2).children((menu(
                    id,
                    self.can_start_preset(one_time, &self.preset),
                    one_time,
                    &self.preset,
                    ctx,
                ),)),
            ))
    }

    pub(super) fn prepared_pin(&self, path: &Path) -> Option<String> {
        self.prepared
            .as_ref()
            .filter(|(file, _)| profile_field::same_manifest_path(file, path))
            .map(|(_, pin)| pin.clone())
    }
}

pub(super) fn check_pin(prepared: Option<&str>, digest: &str) -> Result<(), String> {
    if prepared.is_some_and(|pin| pin != digest) {
        return Err("The built-in manifest changed. Select the preset again.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_time_preset_requires_an_explicit_review_or_a_download_menu_choice() {
        let target = ToolPane {
            pane: 7,
            generation: 2,
        };
        let mut editor = Editor {
            expanded: true,
            ..Editor::default()
        };
        assert!(editor.primary(true, None).is_none());
        for (preset, name) in [
            (
                ToolBundlePreset::Essentials,
                "Review Linux essentials on SSH",
            ),
            (ToolBundlePreset::Admin, "Review Linux admin tools on SSH"),
            (
                ToolBundlePreset::Custom(["rg".into()].into()),
                "Review selected tools on SSH",
            ),
        ] {
            editor.preset = preset.clone();
            assert_eq!(review_name(&preset), name);
            assert!(matches!(
                editor.primary(true, Some(target)),
                Some(Action::ReviewPreset(selected, login)) if selected == preset && login == target
            ));
            assert!(matches!(
                editor.primary(false, None),
                Some(Action::Starter(selected, BuiltinPreparation::Both)) if selected == preset
            ));
        }
        assert_eq!(options(false).len(), 3);
        assert_eq!(options(false), &options(true)[..3]);
        assert_eq!(
            options(true)[3],
            ("Download both architectures", BuiltinPreparation::Both)
        );
    }

    #[test]
    fn compact_presets_cannot_replace_an_existing_path_or_apply_a_stale_selection() {
        let mut editor = Editor {
            expanded: true,
            bundle: "custom.json".into(),
            ..Editor::default()
        };
        let original = editor.preset.clone();
        assert!(!editor.show_presets(true));
        assert!(!editor.can_start_preset(true, &original));
        assert!(editor.can_start_preset(false, &original));
        editor.bundle.clear();
        assert!(editor.can_start_preset(true, &original));
        editor.preset = ToolBundlePreset::Admin;
        assert!(!editor.can_start_preset(true, &original));
        editor.preset = ToolBundlePreset::Custom(Default::default());
        assert!(!editor.can_start_preset(true, &editor.preset));
        editor.preset = original.clone();
        editor.expanded = false;
        assert!(!editor.can_start_preset(true, &original));
    }
}
