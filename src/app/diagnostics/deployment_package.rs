use super::*;
use std::path::PathBuf;
use w11term::sftp::{
    TransferCancel,
    deployment_settings_bundle::{Inspection, inspect},
};

const TITLE: &str = "Deployment settings package";
const CLOSE: &str = "Close deployment settings package";
type ResultView = Result<Box<Inspection>, String>;

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Loading(Job),
    Open {
        path: PathBuf,
        result: ResultView,
    },
}

pub(super) struct Job {
    path: PathBuf,
    ticket: Arc<()>,
    cancel: TransferCancel,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub enum Action {
    Ready(Arc<()>, ResultView),
    Close,
}

fn message(action: Action) -> Message {
    Message::Diagnostics(super::Action::DeploymentPackage(action))
}

fn text(value: impl Into<String>) -> TextBlock {
    TextBlock::new()
        .text(value.into())
        .text_wrapping(TextWrapping::Wrap)
}

impl State {
    pub(super) fn ticket(&self) -> Option<Arc<()>> {
        if let Self::Loading(job) = self {
            Some(job.ticket.clone())
        } else {
            None
        }
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> Option<KeyedView> {
        let (path, details): (&Path, View) = match self {
            Self::Idle => return None,
            Self::Loading(job) => (&job.path, text("Verifying package…").into()),
            Self::Open { path, result } => {
                let details = match result {
                    Ok(inspection) => StackPanel::new().spacing(4.0).children((
                        text(if inspection.check.ready {
                            "Package inputs verified"
                        } else {
                            "Package inputs need attention"
                        }),
                        text(format!(
                            "Remote folder  {}",
                            safe_text(&inspection.current_root)
                        )),
                        text(format!("Timeout  {} s", inspection.timeout_seconds)),
                        host_groups::verification_details(&inspection.check),
                    )),
                    Err(error) => StackPanel::new().spacing(4.0).children((
                        text("Could not verify the settings package"),
                        text(safe_text(error)),
                    )),
                };
                (path, details)
            }
        };
        Some(KeyedView::new(
            "deployment-settings-package",
            StackPanel::new().spacing(4.0).children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        text(TITLE).font_size(16.0),
                        title_tools::button(CLOSE)
                            .grid_column(1)
                            .on_click(ctx.callback(|_| message(Action::Close)))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e8bb}")
                                    .tooltip_with(title_tools::below(CLOSE)),
                            ),
                    )),
                text(safe_text(&path.to_string_lossy())),
                details,
            )),
        ))
    }
}

impl TerminalApp {
    pub(super) fn open_deployment_package_preview(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self
            .diagnostics_recent
            .deployment_package
            .ticket()
            .is_some()
        {
            return false;
        }
        self.command_reference.close();
        self.set_diagnostics_drawer(Some(Drawer::Overview));
        self.diagnostics_recent.status = None;
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        self.diagnostics_recent.deployment_package = State::Loading(Job {
            path: path.clone(),
            ticket: ticket.clone(),
            cancel: cancel.clone(),
        });
        let finished = move |result| message(Action::Ready(ticket.clone(), result));
        let rejected = finished(Err("The local deployment worker is unavailable.".into()));
        ctx.spawn_background_with_rejection(
            move |_| {
                finished(
                    inspect(&path, &cancel)
                        .map(Box::new)
                        .map_err(|error| format!("{error:#}")),
                )
            },
            rejected,
        );
        true
    }

    pub(super) fn close_deployment_package_preview(&mut self) {
        if let Some(ticket) = self.diagnostics_recent.deployment_package.ticket() {
            self.diagnostic_control.cancel(&ticket);
        }
        self.diagnostics_recent.deployment_package = State::Idle;
    }

    pub(super) fn deployment_package_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Close => self.close_deployment_package_preview(),
            Action::Ready(ticket, result) => {
                let State::Loading(job) = &self.diagnostics_recent.deployment_package else {
                    return;
                };
                if !Arc::ptr_eq(&job.ticket, &ticket) {
                    return;
                }
                let path = job.path.clone();
                let reply = result.as_ref().map(Some).map_err(Clone::clone);
                self.diagnostic_control
                    .finish_with(&ticket, &reply, |receipt, inspection| {
                        receipt["ready"] = inspection.check.ready.into();
                    });
                if result.is_ok() {
                    self.remember_diagnostic(Kind::DeploymentSettingsPackage, [path.clone()], ctx);
                }
                self.diagnostics_recent.deployment_package = State::Open { path, result };
            }
        }
    }
}
