//! Keep the preset menu open while the terminal behind the profile repaints.
use super::*;

const OPTIONS: [(&str, BuiltinPreparation); 3] = [
    ("Select manifest only", BuiltinPreparation::ManifestOnly),
    (
        "Download Linux x86-64 only",
        BuiltinPreparation::Architecture(UtilityArchitecture::X86_64),
    ),
    (
        "Download Linux ARM64 only",
        BuiltinPreparation::Architecture(UtilityArchitecture::Aarch64),
    ),
];

#[derive(Clone)]
struct Input {
    id: TabId,
    enabled: bool,
    preset: ToolBundlePreset,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.enabled == other.enabled && self.preset == other.preset
    }
}

pub(super) fn menu(
    id: TabId,
    enabled: bool,
    preset: &ToolBundlePreset,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<Options>(Input {
        id,
        enabled,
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
        let menu = Menu::new(
            OPTIONS.map(|(label, _)| MenuItem::item(label, label)),
            input.sender.callback(move |choice: String| {
                let Some((_, mode)) = OPTIONS.iter().find(|(label, _)| *label == choice) else {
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
                    .tooltip_with(title_tools::below(
                        "Choose one architecture or select the manifest without downloads",
                    )),
            )
            .menu(menu)
    }
}

#[derive(Clone)]
pub(super) struct Pending {
    pub ticket: Arc<()>,
    pub task: Arc<tool_download::Running>,
    pub preparation: BuiltinPreparation,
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

impl Editor {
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
