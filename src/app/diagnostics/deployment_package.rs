use super::*;
use std::path::PathBuf;
use w11term::sftp::{
    TransferCancel,
    deployment_settings_bundle::{Comparison, EarlierChange, Inspection, compare, inspect},
};

type ResultView = Result<Opened, String>;

#[derive(Clone)]
pub(super) enum Input {
    Package(PathBuf),
    Pair([PathBuf; 2]),
}

impl Input {
    fn paths(&self) -> &[PathBuf] {
        match self {
            Self::Package(path) => std::slice::from_ref(path),
            Self::Pair(paths) => paths,
        }
    }

    fn open(&self, cancel: &TransferCancel) -> anyhow::Result<Opened> {
        match self {
            Self::Package(path) => Ok(Opened::Package(Box::new(inspect(path, cancel)?))),
            Self::Pair([before, after]) => Ok(Opened::Comparison(Box::new(compare(
                before, after, cancel,
            )?))),
        }
    }

    fn view(&self) -> View {
        match self {
            Self::Package(path) => text(safe_text(&path.to_string_lossy())).into(),
            Self::Pair([before, after]) => StackPanel::new().spacing(2.0).children((
                text(format!("Before  {}", safe_text(&before.to_string_lossy()))),
                text(format!("After  {}", safe_text(&after.to_string_lossy()))),
            )),
        }
    }
}

pub enum Opened {
    Package(Box<Inspection>),
    Comparison(Box<Comparison>),
}

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Loading(Job),
    Open {
        input: Input,
        result: ResultView,
    },
}

pub(super) struct Job {
    input: Input,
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
        let (input, details): (&Input, View) = match self {
            Self::Idle => return None,
            Self::Loading(job) => (
                &job.input,
                text(match job.input {
                    Input::Package(_) => "Verifying package…",
                    Input::Pair(_) => "Verifying and comparing packages…",
                })
                .into(),
            ),
            Self::Open { input, result } => {
                let details = match result {
                    Ok(Opened::Package(inspection)) => StackPanel::new().spacing(4.0).children((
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
                    Ok(Opened::Comparison(comparison)) => comparison_details(comparison),
                    Err(error) => StackPanel::new().spacing(4.0).children((
                        text(match input {
                            Input::Package(_) => "Could not verify the settings package",
                            Input::Pair(_) => "Could not compare the settings packages",
                        }),
                        text(safe_text(error)),
                    )),
                };
                (input, details)
            }
        };
        let (title, close) = match input {
            Input::Package(_) => (
                "Deployment settings package",
                "Close deployment settings package",
            ),
            Input::Pair(_) => (
                "Deployment settings comparison",
                "Close deployment settings comparison",
            ),
        };
        Some(KeyedView::new(
            "deployment-settings-package",
            StackPanel::new().spacing(4.0).children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        text(title).font_size(16.0),
                        title_tools::button(close)
                            .grid_column(1)
                            .on_click(ctx.callback(|_| message(Action::Close)))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e8bb}")
                                    .tooltip_with(title_tools::below(close)),
                            ),
                    )),
                input.view(),
                details,
            )),
        ))
    }
}

fn comparison_details(comparison: &Comparison) -> View {
    let Comparison {
        before,
        after,
        changes,
        identical,
    } = comparison;
    let root = if changes.remote_folder {
        format!(
            "{} → {}",
            safe_text(&before.current_root),
            safe_text(&after.current_root)
        )
    } else {
        safe_text(&after.current_root)
    };
    let timeout = if changes.timeout {
        format!("{} s → {} s", before.timeout_seconds, after.timeout_seconds)
    } else {
        format!("{} s", after.timeout_seconds)
    };
    let changed = |value| if value { "Changed" } else { "Same" };
    let earlier = match changes.earlier_evidence {
        EarlierChange::Absent => "Absent from both",
        EarlierChange::Same => "Same",
        EarlierChange::Added => "Added",
        EarlierChange::Removed => "Removed",
        EarlierChange::Replaced => "Replaced",
    };
    StackPanel::new().spacing(4.0).children((
        text(if *identical {
            "Package inputs match"
        } else {
            "Package inputs differ"
        }),
        text(format!("Remote folder  {root}")),
        text(format!("Timeout  {timeout}")),
        text(format!(
            "Baseline archive  {}",
            changed(changes.baseline_archive)
        )),
        text(format!("Policy file  {}", changed(changes.policy_file))),
        text(format!(
            "Policy criteria  {}",
            changed(changes.policy_criteria)
        )),
        text(format!("Earlier evidence  {earlier}")),
        preflight("Before", before),
        preflight("After", after),
    ))
}

fn preflight(side: &str, inspection: &Inspection) -> View {
    let status = if inspection.check.ready {
        "Ready"
    } else {
        "Needs attention"
    };
    let caption = format!("{side} preflight  {status}");
    Expander::new().automation_name(caption.clone()).slots([
        SlotView::new(ExpanderSlot::Header, text(caption)),
        SlotView::new(
            ExpanderSlot::Content,
            host_groups::verification_details(&inspection.check),
        ),
    ])
}

impl TerminalApp {
    pub(super) fn open_deployment_package_preview(
        &mut self,
        input: Input,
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
            input: input.clone(),
            ticket: ticket.clone(),
            cancel: cancel.clone(),
        });
        let finished = move |result| message(Action::Ready(ticket.clone(), result));
        let rejected = finished(Err("The local deployment worker is unavailable.".into()));
        ctx.spawn_background_with_rejection(
            move |_| finished(input.open(&cancel).map_err(|error| format!("{error:#}"))),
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
                let input = job.input.clone();
                let reply = result.as_ref().map(Some).map_err(Clone::clone);
                self.diagnostic_control.finish_with(
                    &ticket,
                    &reply,
                    |receipt, opened| match opened {
                        Opened::Package(inspection) => {
                            receipt["ready"] = inspection.check.ready.into();
                        }
                        Opened::Comparison(comparison) => {
                            receipt["identical"] = comparison.identical.into();
                            receipt["before_ready"] = comparison.before.check.ready.into();
                            receipt["after_ready"] = comparison.after.check.ready.into();
                        }
                    },
                );
                if result.is_ok() {
                    for path in input.paths() {
                        self.remember_diagnostic(
                            Kind::DeploymentSettingsPackage,
                            [path.clone()],
                            ctx,
                        );
                    }
                    if let Input::Pair(paths) = &input {
                        self.remember_diagnostic_comparison(
                            Kind::DeploymentSettingsPackage,
                            paths.each_ref().map(|path| vec![path.clone()]),
                            ctx,
                        );
                    }
                }
                self.diagnostics_recent.deployment_package = State::Open { input, result };
            }
        }
    }
}
