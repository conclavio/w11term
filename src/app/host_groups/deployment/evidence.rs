use super::*;
use anyhow::Result;
use w11term::sftp::deployment_evidence::Export;

pub(super) const FOLDER: &str = "Choose evidence folder…";
pub(super) const ZIP: &str = "Choose evidence ZIP…";
const CLEAR: &str = "Clear evidence destination";

#[derive(Clone)]
pub enum Output {
    Folder(PathBuf),
    Zip(PathBuf),
}

struct OutputMenu(LocalSender<Message>);

#[derive(Clone)]
struct MenuInput {
    sender: LocalSender<Message>,
    id: TabId,
    revision: u64,
    enabled: bool,
    has_destination: bool,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        (self.id, self.revision, self.enabled, self.has_destination)
            == (
                other.id,
                other.revision,
                other.enabled,
                other.has_destination,
            )
    }
}

impl Component for OutputMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(input: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self(input.sender.clone())
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let MenuInput {
            id,
            revision,
            enabled,
            has_destination,
            ..
        } = *input;
        Button::new()
            .is_enabled(enabled)
            .content("Evidence output")
            .menu(Menu::new(
                [
                    MenuItem::item("zip", ZIP),
                    MenuItem::item("folder", FOLDER),
                    command_menu_item("clear", CLEAR, has_destination),
                ],
                self.0.callback(move |label: String| match label.as_str() {
                    ZIP => message(id, Action::Pick(revision, Input::EvidenceZip)),
                    FOLDER => message(id, Action::Pick(revision, Input::EvidenceFolder)),
                    CLEAR => message(id, Action::ClearEvidence(revision)),
                    _ => Message::ControlIdle,
                }),
            ))
    }
}

pub(super) fn field(
    output: Option<&Output>,
    id: TabId,
    revision: u64,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let destination = match output {
        Some(Output::Folder(path)) => format!("Folder  {}", path.display()),
        Some(Output::Zip(path)) => format!("ZIP  {}", path.display()),
        None => "Optional evidence destination".into(),
    };
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR])
        .column_spacing(8.0)
        .children((
            View::component::<OutputMenu>(MenuInput {
                sender: ctx.sender(),
                id,
                revision,
                enabled,
                has_destination: output.is_some(),
            }),
            TextBlock::new()
                .grid_column(1)
                .text(destination)
                .text_wrapping(TextWrapping::Wrap),
        ))
}

pub(super) enum Prepared {
    None,
    Folder(PathBuf),
    Zip(Export),
}

impl Prepared {
    pub(super) fn new(output: Option<Output>) -> Result<Self> {
        Ok(match output {
            None => Self::None,
            Some(Output::Folder(path)) => Self::Folder(path),
            Some(Output::Zip(path)) => Self::Zip(Export::new(path)?),
        })
    }

    pub(super) fn directory(&self) -> Option<PathBuf> {
        match self {
            Self::None => None,
            Self::Folder(path) => Some(path.clone()),
            Self::Zip(export) => Some(export.directory().to_owned()),
        }
    }

    pub(super) fn finish(
        self,
        mut batch: SftpDeploymentBatch,
        roster: &str,
        cancel: &TransferCancel,
    ) -> Completed {
        let archive = if let Self::Zip(export) = self {
            let result = (|| -> Result<PathBuf> {
                let mut reply = serde_json::to_value(&batch)?;
                reply["roster"] = serde_json::json!({ "label": roster });
                export.publish(&reply, cancel)?;
                Ok(export.destination().to_owned())
            })();
            for target in &mut batch.targets {
                target.report_path = None;
                if let Some(error) = &mut target.error {
                    *error = export.redact_staging_path(error);
                }
            }
            Some(result.map_err(|error| export.redact_staging_path(&format!("{error:#}"))))
        } else {
            None
        };
        Completed { batch, archive }
    }
}
