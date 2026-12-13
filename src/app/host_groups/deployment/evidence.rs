use super::*;
use anyhow::Result;
use w11term::sftp::deployment_evidence::{BatchArchive, compare::EarlierRun};

pub(super) const FOLDER: &str = "Choose evidence folder…";
pub(super) const ZIP: &str = "Choose evidence ZIP…";
pub(super) const EARLIER: &str = "Choose earlier deployment ZIP…";
const EARLIER_HISTORY: &str = "Choose earlier ZIP from Diagnostics…";
const CLEAR: &str = "Clear evidence destination";
const CLEAR_EARLIER: &str = "Clear earlier deployment ZIP";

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
    has_earlier: bool,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        (
            self.id,
            self.revision,
            self.enabled,
            self.has_destination,
            self.has_earlier,
        ) == (
            other.id,
            other.revision,
            other.enabled,
            other.has_destination,
            other.has_earlier,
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
            has_earlier,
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
                    MenuItem::item("earlier", EARLIER),
                    MenuItem::item("earlier-history", EARLIER_HISTORY),
                    command_menu_item("clear-earlier", CLEAR_EARLIER, has_earlier),
                ],
                self.0.callback(move |label: String| match label.as_str() {
                    ZIP => message(id, Action::Pick(revision, Input::EvidenceZip)),
                    FOLDER => message(id, Action::Pick(revision, Input::EvidenceFolder)),
                    CLEAR => message(id, Action::ClearEvidence(revision)),
                    EARLIER => message(id, Action::Pick(revision, Input::EarlierEvidence)),
                    EARLIER_HISTORY => message(
                        id,
                        Action::PickFromHistory(
                            revision,
                            diagnostics::DeploymentInput::EarlierEvidence,
                        ),
                    ),
                    CLEAR_EARLIER => message(id, Action::ClearEarlierEvidence(revision)),
                    _ => Message::ControlIdle,
                }),
            ))
    }
}

pub(super) fn field(
    output: Option<&Output>,
    earlier: Option<&Path>,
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
                has_earlier: earlier.is_some(),
            }),
            StackPanel::new().grid_column(1).spacing(3.0).children((
                text(destination),
                earlier.map_or_else(View::empty, |path| {
                    text(format!("Earlier run  {}", path.display()))
                }),
            )),
        ))
}

pub(super) struct Prepared {
    folder: Option<PathBuf>,
    capture: Option<BatchArchive>,
    earlier: Option<(PathBuf, EarlierRun)>,
}

impl Prepared {
    pub(super) fn new(
        output: Option<Output>,
        earlier: Option<DeploymentInput<EarlierEvidence>>,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let (zip, folder) = match output {
            None => (None, None),
            Some(Output::Folder(folder)) => (None, Some(folder)),
            Some(Output::Zip(zip)) => (Some(zip), None),
        };
        let earlier = earlier
            .map(|input| -> Result<_> {
                Ok((
                    input.value().path().to_owned(),
                    EarlierRun::open_input(&input, cancel)?,
                ))
            })
            .transpose()?;
        let capture = (zip.is_some() || earlier.is_some())
            .then(|| BatchArchive::new(zip, folder.clone()))
            .transpose()?;
        Ok(Self {
            folder,
            capture,
            earlier,
        })
    }

    pub(super) fn directory(&self) -> Option<PathBuf> {
        self.capture
            .as_ref()
            .map(BatchArchive::directory)
            .or(self.folder.as_deref())
            .map(Path::to_owned)
    }

    pub(super) fn finish(
        self,
        mut batch: SftpDeploymentBatch,
        roster: &str,
        cancel: &TransferCancel,
    ) -> Completed {
        let Some(capture) = self.capture else {
            return Completed {
                batch,
                archive: None,
                compared: None,
            };
        };
        let packed = (|| -> Result<()> {
            let mut reply = serde_json::to_value(&batch)?;
            reply["roster"] = serde_json::json!({ "label": roster });
            capture.publish(&reply, cancel)
        })()
        .map_err(|error| capture.redact_staging_path(&format!("{error:#}")));
        if capture.private_reports() {
            for target in &mut batch.targets {
                target.report_path = None;
                if let Some(error) = &mut target.error {
                    *error = capture.redact_staging_path(error);
                }
            }
        }
        let published = capture.published_path().map(Path::to_owned);
        let archive = published
            .as_ref()
            .map(|path| packed.clone().map(|()| path.clone()));
        let compared = self.earlier.map(|(path, earlier)| {
            packed.map_err(|error| {
                if published.is_some() {
                    "The new deployment evidence is unavailable.".to_owned()
                } else {
                    error
                }
            })?;
            let opened = capture
                .compare(earlier, cancel)
                .map_err(|error| format!("{error:#}"))?;
            Ok(Arc::new(CapturedComparison::new(
                opened,
                &path,
                published.as_deref(),
            )))
        });
        Completed {
            batch,
            archive,
            compared,
        }
    }
}
