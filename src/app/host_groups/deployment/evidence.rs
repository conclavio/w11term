use super::*;
use anyhow::Result;
use w11term::sftp::deployment_evidence::{Export, compare::EarlierRun};

pub(super) const FOLDER: &str = "Choose evidence folder…";
pub(super) const ZIP: &str = "Choose evidence ZIP…";
pub(super) const EARLIER: &str = "Choose earlier deployment ZIP…";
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
                    command_menu_item("clear-earlier", CLEAR_EARLIER, has_earlier),
                ],
                self.0.callback(move |label: String| match label.as_str() {
                    ZIP => message(id, Action::Pick(revision, Input::EvidenceZip)),
                    FOLDER => message(id, Action::Pick(revision, Input::EvidenceFolder)),
                    CLEAR => message(id, Action::ClearEvidence(revision)),
                    EARLIER => message(id, Action::Pick(revision, Input::EarlierEvidence)),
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

enum Destination {
    None,
    Folder(PathBuf),
    Zip(Export),
}

struct TemporaryArchive {
    export: Export,
    directory: tempfile::TempDir,
}

struct PendingComparison {
    before: EarlierRun,
    path: PathBuf,
    temporary: Option<TemporaryArchive>,
}

pub(super) struct Prepared {
    destination: Destination,
    comparison: Option<PendingComparison>,
}

impl Prepared {
    pub(super) fn new(
        output: Option<Output>,
        earlier: Option<PathBuf>,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let destination = match output {
            None => Destination::None,
            Some(Output::Folder(path)) => Destination::Folder(path),
            Some(Output::Zip(path)) => Destination::Zip(Export::new(path)?),
        };
        let comparison = earlier
            .map(|path| -> Result<_> {
                let before = EarlierRun::open(&path, cancel)?;
                let temporary = if matches!(destination, Destination::Zip(_)) {
                    None
                } else {
                    let directory = tempfile::Builder::new()
                        .prefix("w11term-deployment-comparison-")
                        .tempdir()
                        .context("Creating temporary deployment comparison storage")?;
                    let export = Export::new(directory.path().join("current.zip"))?;
                    Some(TemporaryArchive { export, directory })
                };
                Ok(PendingComparison {
                    before,
                    path,
                    temporary,
                })
            })
            .transpose()?;
        Ok(Self {
            destination,
            comparison,
        })
    }

    pub(super) fn directory(&self) -> Option<PathBuf> {
        match &self.destination {
            Destination::None => self
                .private_export()
                .map(|export| export.directory().to_owned()),
            Destination::Folder(path) => Some(path.clone()),
            Destination::Zip(export) => Some(export.directory().to_owned()),
        }
    }

    fn private_export(&self) -> Option<&Export> {
        match &self.destination {
            Destination::Zip(export) => Some(export),
            Destination::None => Some(&self.comparison.as_ref()?.temporary.as_ref()?.export),
            Destination::Folder(_) => None,
        }
    }

    pub(super) fn finish(
        self,
        mut batch: SftpDeploymentBatch,
        roster: &str,
        cancel: &TransferCancel,
    ) -> Completed {
        let archive = match &self.destination {
            Destination::Zip(export) => {
                Some(publish(export, export.directory(), &batch, roster, cancel))
            }
            Destination::None | Destination::Folder(_) => None,
        };
        let directory = self.directory();
        let temporary_archive = self
            .comparison
            .as_ref()
            .and_then(|comparison| comparison.temporary.as_ref())
            .zip(directory.as_deref())
            .map(|(temporary, directory)| {
                publish(&temporary.export, directory, &batch, roster, cancel)
            });
        if let Some(export) = self.private_export() {
            for target in &mut batch.targets {
                target.report_path = None;
                if let Some(error) = &mut target.error {
                    *error = export.redact_staging_path(error);
                }
            }
        }
        let compared = self.comparison.map(|comparison| {
            let after = if let Some(temporary) = &temporary_archive {
                temporary.as_ref().map_err(Clone::clone)?
            } else {
                archive
                    .as_ref()
                    .and_then(|result| result.as_ref().ok())
                    .ok_or_else(|| "The new deployment evidence is unavailable.".to_owned())?
            };
            let opened = comparison
                .before
                .compare_with(after, cancel)
                .map_err(|error| format!("{error:#}"))?;
            Ok(Arc::new(CapturedComparison::new(
                opened,
                &comparison.path,
                if comparison.temporary.is_none() {
                    Some(after)
                } else {
                    None
                },
                comparison.temporary.map(|temporary| temporary.directory),
            )))
        });
        Completed {
            batch,
            archive,
            compared,
        }
    }
}

fn publish(
    export: &Export,
    directory: &Path,
    batch: &SftpDeploymentBatch,
    roster: &str,
    cancel: &TransferCancel,
) -> Result<PathBuf, String> {
    let result = (|| -> Result<PathBuf> {
        let mut reply = serde_json::to_value(batch)?;
        reply["roster"] = serde_json::json!({ "label": roster });
        export.publish_from(&reply, directory, cancel)?;
        Ok(export.destination().to_owned())
    })();
    result.map_err(|error| export.redact_staging_path(&format!("{error:#}")))
}
