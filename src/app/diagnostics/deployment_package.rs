use super::*;
use std::path::PathBuf;
use w11term::sftp::{
    TransferCancel,
    deployment_settings_bundle::{
        Comparison, EarlierChange, Inspection, PolicyChanges, ValueChange, compare, inspect,
    },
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
        policy_expanded: bool,
        policy_page: usize,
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
    ExpandPolicy(bool),
    PolicyPage(usize),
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
            Self::Open {
                input,
                result,
                policy_expanded,
                policy_page,
            } => {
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
                    Ok(Opened::Comparison(comparison)) => {
                        comparison_details(comparison, *policy_expanded, *policy_page, ctx)
                    }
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

fn comparison_details(
    comparison: &Comparison,
    policy_expanded: bool,
    policy_page: usize,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Comparison {
        before,
        after,
        changes,
        policy_changes,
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
        policy_changes.as_ref().map_or_else(View::empty, |policy| {
            policy_details(policy, policy_expanded, policy_page, ctx)
        }),
        text(format!("Earlier evidence  {earlier}")),
        preflight("Before", before),
        preflight("After", after),
    ))
}

const POLICY_PATHS_PER_PAGE: usize = 12;

fn policy_details(
    policy: &PolicyChanges,
    expanded: bool,
    page: usize,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let caption = "Policy rule changes";
    let mut rows = Vec::new();
    if let Some(limit) = &policy.max_changed_paths {
        rows.push(KeyedView::new(
            "maximum",
            text(format!(
                "Maximum changed paths  {} → {}",
                limit.before, limit.after
            )),
        ));
    }
    for (label, change) in [
        ("Baseline root", policy.reference.root.as_ref()),
        (
            "Baseline SSH destination",
            policy.reference.destination.as_ref(),
        ),
        ("Current root", policy.current.root.as_ref()),
        (
            "Current SSH destination",
            policy.current.destination.as_ref(),
        ),
    ] {
        if let Some(ValueChange { before, after }) = change {
            rows.push(KeyedView::new(
                label,
                text(format!(
                    "{label}  {} → {}",
                    source_value(before.as_deref()),
                    source_value(after.as_deref())
                )),
            ));
        }
    }
    let groups = [
        ("Include prefix", &policy.path_prefixes),
        ("Exclude prefix", &policy.exclude_path_prefixes),
        ("SHA-256 requirement", &policy.require_matching_sha256),
    ];
    let count: usize = groups
        .iter()
        .map(|(_, paths)| paths.added.len() + paths.removed.len())
        .sum();
    let pages = count.div_ceil(POLICY_PATHS_PER_PAGE).max(1);
    let page = page.min(pages - 1);
    rows.extend(
        groups
            .into_iter()
            .flat_map(|(label, paths)| {
                paths
                    .added
                    .iter()
                    .map(move |path| (label, "added", path))
                    .chain(
                        paths
                            .removed
                            .iter()
                            .map(move |path| (label, "removed", path)),
                    )
            })
            .skip(page * POLICY_PATHS_PER_PAGE)
            .take(POLICY_PATHS_PER_PAGE)
            .enumerate()
            .map(|(row, (label, action, path))| {
                KeyedView::new(
                    format!("path-{page}-{row}"),
                    text(format!("{label} {action}  {}", safe_text(path))),
                )
            }),
    );
    let pager = if pages > 1 {
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name("Previous policy changes page")
                    .is_enabled(page > 0)
                    .on_click(
                        ctx.callback(move |_| message(Action::PolicyPage(page.saturating_sub(1)))),
                    )
                    .content("Previous"),
                text(format!("{} / {pages}", page + 1))
                    .vertical_alignment(VerticalAlignment::Center),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name("Next policy changes page")
                    .is_enabled(page + 1 < pages)
                    .on_click(ctx.callback(move |_| message(Action::PolicyPage(page + 1))))
                    .content("Next"),
            ))
    } else {
        View::empty()
    };
    Expander::new()
        .automation_name(caption)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .is_expanded(expanded)
        .on_is_expanded_changed(ctx.callback(|open| message(Action::ExpandPolicy(open))))
        .slots([
            SlotView::new(ExpanderSlot::Header, text(caption)),
            SlotView::new(
                ExpanderSlot::Content,
                StackPanel::new().children((
                    ScrollViewer::new()
                        .max_height(230.0)
                        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .content(StackPanel::new().spacing(3.0).keyed_children(rows)),
                    pager,
                )),
            ),
        ])
}

fn source_value(value: Option<&str>) -> String {
    let Some(value) = value else {
        return "Any".into();
    };
    value.char_indices().nth(512).map_or_else(
        || safe_text(value),
        |(end, _)| format!("{}…", safe_text(&value[..end])),
    )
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
            Action::ExpandPolicy(open) => {
                if let State::Open {
                    policy_expanded, ..
                } = &mut self.diagnostics_recent.deployment_package
                {
                    *policy_expanded = open;
                }
            }
            Action::PolicyPage(page) => {
                if let State::Open { policy_page, .. } =
                    &mut self.diagnostics_recent.deployment_package
                {
                    *policy_page = page;
                }
            }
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
                self.diagnostics_recent.deployment_package = State::Open {
                    input,
                    result,
                    policy_expanded: false,
                    policy_page: 0,
                };
            }
        }
    }
}
