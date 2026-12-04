use super::*;
use std::path::PathBuf;
use w11term::sftp::{
    FolderChange, FolderEntry, TransferCancel,
    deployment_settings_bundle::{
        BaselineChanges, BaselinePathChange, Comparison, EarlierChange, Inspection,
        PolicyAssessment, PolicyChanges, ValueChange, compare, inspect,
    },
};

type ResultView = Result<Opened, String>;

mod baseline_filter;
mod export;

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
            Self::Pair([before, after]) => Ok(Opened::Comparison(Arc::new(compare(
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
    Comparison(Arc<Comparison>),
}

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Loading(Job),
    Open {
        input: Input,
        result: ResultView,
        ticket: Arc<()>,
        policy: Details,
        baseline: baseline_filter::Browser,
        export: export::State,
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
    Expand(Section, bool),
    Page(Section, usize),
    BrowseBaseline(baseline_filter::Action),
    ExportMarkdown,
    MarkdownExported(Arc<()>, Result<Option<PathBuf>, String>),
    RestoreReviewed {
        ticket: Arc<()>,
        tab: TabId,
        revision: u64,
    },
    Close,
}

#[derive(Clone, Copy)]
pub enum Section {
    Policy,
    Baseline,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Details {
    expanded: bool,
    page: usize,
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
    fn details_mut(&mut self, section: Section) -> Option<&mut Details> {
        match (self, section) {
            (Self::Open { policy, .. }, Section::Policy) => Some(policy),
            (Self::Open { baseline, .. }, Section::Baseline) => Some(&mut baseline.details),
            _ => None,
        }
    }

    pub(super) fn ticket(&self) -> Option<Arc<()>> {
        if let Self::Loading(job) = self {
            Some(job.ticket.clone())
        } else {
            None
        }
    }

    pub(super) fn view(
        &self,
        review_target: Option<(TabId, u64)>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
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
                policy,
                baseline,
                export,
                ..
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
                        StackPanel::new().spacing(4.0).children((
                            export.view(ctx),
                            comparison_details(comparison, *policy, baseline, ctx),
                        ))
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
                review_target.map_or_else(View::empty, |(tab, revision)| {
                    self.restore_action(tab, revision, ctx)
                }),
                details,
            )),
        ))
    }

    fn restore_action(&self, tab: TabId, revision: u64, ctx: &ViewContext<TerminalApp>) -> View {
        let Self::Open {
            result: Ok(opened),
            ticket,
            ..
        } = self
        else {
            return View::empty();
        };
        let label = match opened {
            Opened::Package(_) => "Restore reviewed package…",
            Opened::Comparison(_) => "Restore reviewed candidate…",
        };
        let ticket = ticket.clone();
        Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .on_click(ctx.callback(move |_| {
                message(Action::RestoreReviewed {
                    ticket: ticket.clone(),
                    tab,
                    revision,
                })
            }))
            .content(label)
    }
}

fn comparison_details(
    comparison: &Comparison,
    policy: Details,
    baseline: &baseline_filter::Browser,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Comparison {
        before,
        after,
        changes,
        policy_changes,
        policy_assessment,
        baseline_changes,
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
        baseline_changes
            .as_ref()
            .map_or_else(View::empty, |changes| {
                baseline_details(changes, before, after, baseline, ctx)
            }),
        text(format!("Policy file  {}", changed(changes.policy_file))),
        text(format!(
            "Policy criteria  {}",
            changed(changes.policy_criteria)
        )),
        if changes.policy_criteria {
            text(policy_assessment.status.label()).into()
        } else {
            View::empty()
        },
        policy_changes.as_ref().map_or_else(View::empty, |changes| {
            policy_details(changes, policy_assessment, policy, ctx)
        }),
        text(format!("Earlier evidence  {earlier}")),
        preflight("Before", before),
        preflight("After", after),
    ))
}

const PATHS_PER_PAGE: usize = 12;

fn page_for(details: Details, count: usize) -> (usize, usize) {
    let pages = count.div_ceil(PATHS_PER_PAGE).max(1);
    (details.page.min(pages - 1), pages)
}

fn baseline_details(
    changes: &BaselineChanges,
    before: &Inspection,
    after: &Inspection,
    browser: &baseline_filter::Browser,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    if let Some(path) = browser.inspected(&changes.paths) {
        return baseline_path_details(path, browser.details.expanded, ctx);
    }
    let counts = &changes.counts;
    let previous = &before.check.baseline;
    let current = &after.check.baseline;
    let matched = browser.match_count(changes.paths.len());
    let (page, pages) = page_for(browser.details, matched);
    let mut rows = vec![KeyedView::new(
        "coverage",
        text(format!(
            "Entries  {} → {} · Files with SHA-256  {} → {}",
            changes.before_entries,
            changes.after_entries,
            changes.before_hashed_files,
            changes.after_hashed_files
        )),
    )];
    if previous.path != current.path {
        rows.push(KeyedView::new(
            "root",
            text(format!(
                "Captured root  {} → {}",
                source_value(Some(&previous.path)),
                source_value(Some(&current.path)),
            )),
        ));
    }
    if previous.ssh_destination != current.ssh_destination {
        let destination = |value: Option<&str>| {
            value.map_or_else(|| "Unrecorded".into(), |value| source_value(Some(value)))
        };
        rows.push(KeyedView::new(
            "destination",
            text(format!(
                "Captured SSH destination  {} → {}",
                destination(previous.ssh_destination.as_deref()),
                destination(current.ssh_destination.as_deref()),
            )),
        ));
    }
    if changes.paths.is_empty() {
        rows.push(KeyedView::new(
            "empty",
            text("No recorded path or SHA-256 changes"),
        ));
    } else {
        rows.extend([
            KeyedView::new("entries", text(format!(
                "Paths  {} added · {} removed · {} type changes · {} metadata changes · {} need inspection",
                counts.added, counts.removed, counts.types_changed, counts.metadata_changed, counts.needs_inspection,
            ))),
            KeyedView::new("digests", text(format!(
                "Recorded SHA-256  {} changed · {} added · {} removed",
                counts.sha256_changed, counts.sha256_added, counts.sha256_removed,
            ))),
        ]);
        if matched == 0 {
            rows.push(KeyedView::new(
                "no-matches",
                text("No matching baseline paths"),
            ));
        }
    }
    rows.extend(
        browser
            .page_rows(&changes.paths, page * PATHS_PER_PAGE, PATHS_PER_PAGE)
            .map(|(index, change)| {
                let entry = change.entry_change.map(|change| match change {
                    FolderChange::CurrentOnly => "Added",
                    FolderChange::ReferenceOnly => "Removed",
                    FolderChange::Type => "Type changed",
                    FolderChange::Metadata => "Metadata changed",
                    FolderChange::Unknown => "Needs inspection",
                });
                let digest = change.sha256_change.as_ref().map(|digest| {
                    match (&digest.before, &digest.after) {
                        (None, Some(_)) => "SHA-256 added",
                        (Some(_), None) => "SHA-256 removed",
                        _ => "SHA-256 changed",
                    }
                });
                let tags = entry
                    .into_iter()
                    .chain(digest)
                    .collect::<Vec<_>>()
                    .join(" · ");
                let path = safe_text(&change.path);
                KeyedView::new(
                    format!("path-{index}"),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name(format!("Inspect baseline path {path}"))
                        .on_click(ctx.callback(move |_| {
                            message(Action::BrowseBaseline(baseline_filter::Action::Inspect(
                                index,
                            )))
                        }))
                        .content(text(format!("{path}  {tags}"))),
                )
            }),
    );
    let controls = if changes.paths.is_empty() {
        View::empty()
    } else {
        browser.filters(changes.paths.len(), ctx)
    };
    change_details(
        Section::Baseline,
        browser.details.expanded,
        page,
        pages,
        rows,
        controls,
        ctx,
    )
}

fn baseline_path_details(
    change: &BaselinePathChange,
    expanded: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let back = Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Left)
        .on_click(ctx.callback(|_| message(Action::BrowseBaseline(baseline_filter::Action::Back))))
        .content("Back to baseline paths");
    change_details(
        Section::Baseline,
        expanded,
        0,
        1,
        vec![
            KeyedView::new(
                "path",
                text(safe_text(&change.path)).is_text_selection_enabled(true),
            ),
            KeyedView::new(
                "before",
                baseline_path_side("Before", change.before, change.before_sha256.as_deref()),
            ),
            KeyedView::new(
                "after",
                baseline_path_side("After", change.after, change.after_sha256.as_deref()),
            ),
        ],
        back,
        ctx,
    )
}

fn baseline_path_side(side: &str, entry: Option<FolderEntry>, digest: Option<&str>) -> View {
    let Some(entry) = entry else {
        return text(format!("{side}  Path absent")).into();
    };
    let size = entry
        .size
        .map_or_else(|| "Not reported".into(), |bytes| format!("{bytes} B"));
    let modified = crate::app::file_drawer::file_timestamp(entry.mtime);
    StackPanel::new().spacing(2.0).children((
        text(format!("{side}  {}", entry.kind_label())),
        text(format!("{side} size  {size}")),
        text(format!("{side} modified  {modified}")),
        text(format!(
            "{side} SHA-256  {}",
            digest.unwrap_or("Unrecorded")
        ))
        .is_text_selection_enabled(true),
    ))
}

fn policy_details(
    policy: &PolicyChanges,
    assessment: &PolicyAssessment,
    details: Details,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let mut rows = assessment
        .findings
        .iter()
        .enumerate()
        .map(|(index, finding)| KeyedView::new(format!("finding-{index}"), text(finding.summary())))
        .collect::<Vec<_>>();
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
    let (page, pages) = page_for(details, count);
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
            .skip(page * PATHS_PER_PAGE)
            .take(PATHS_PER_PAGE)
            .enumerate()
            .map(|(row, (label, action, path))| {
                KeyedView::new(
                    format!("path-{page}-{row}"),
                    text(format!("{label} {action}  {}", safe_text(path))),
                )
            }),
    );
    change_details(
        Section::Policy,
        details.expanded,
        page,
        pages,
        rows,
        View::empty(),
        ctx,
    )
}

fn change_details(
    section: Section,
    expanded: bool,
    page: usize,
    pages: usize,
    rows: Vec<KeyedView>,
    controls: View,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let (caption, topic) = match section {
        Section::Policy => ("Policy rule changes", "policy changes"),
        Section::Baseline => ("Baseline inventory changes", "baseline changes"),
    };
    let pager =
        if pages > 1 {
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children((
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .automation_name(format!("Previous {topic} page"))
                        .is_enabled(page > 0)
                        .on_click(ctx.callback(move |_| {
                            message(Action::Page(section, page.saturating_sub(1)))
                        }))
                        .content("Previous"),
                    text(format!("{} / {pages}", page + 1))
                        .vertical_alignment(VerticalAlignment::Center),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .automation_name(format!("Next {topic} page"))
                        .is_enabled(page + 1 < pages)
                        .on_click(ctx.callback(move |_| message(Action::Page(section, page + 1))))
                        .content("Next"),
                ))
        } else {
            View::empty()
        };
    Expander::new()
        .automation_name(caption)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .is_expanded(expanded)
        .on_is_expanded_changed(ctx.callback(move |open| message(Action::Expand(section, open))))
        .slots([
            SlotView::new(ExpanderSlot::Header, text(caption)),
            SlotView::new(
                ExpanderSlot::Content,
                StackPanel::new().spacing(4.0).children((
                    controls,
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
            Action::Expand(section, open) => {
                if let Some(details) = self
                    .diagnostics_recent
                    .deployment_package
                    .details_mut(section)
                {
                    details.expanded = open;
                }
            }
            Action::Page(section, page) => {
                if let Some(details) = self
                    .diagnostics_recent
                    .deployment_package
                    .details_mut(section)
                {
                    details.page = page;
                }
            }
            Action::BrowseBaseline(action) => {
                if let State::Open {
                    baseline,
                    result: Ok(Opened::Comparison(comparison)),
                    ..
                } = &mut self.diagnostics_recent.deployment_package
                    && let Some(changes) = &comparison.baseline_changes
                {
                    baseline.update(changes, action);
                }
            }
            Action::ExportMarkdown => {
                if let State::Open {
                    input: Input::Pair(paths),
                    result: Ok(Opened::Comparison(comparison)),
                    export,
                    ..
                } = &mut self.diagnostics_recent.deployment_package
                {
                    export.start(paths, comparison, ctx);
                }
            }
            Action::MarkdownExported(ticket, result) => {
                if let State::Open { export, .. } = &mut self.diagnostics_recent.deployment_package
                {
                    export.complete(&ticket, result);
                }
            }
            Action::RestoreReviewed {
                ticket,
                tab,
                revision,
            } => {
                let State::Open {
                    input,
                    result: Ok(opened),
                    ticket: current,
                    ..
                } = &self.diagnostics_recent.deployment_package
                else {
                    return;
                };
                if !Arc::ptr_eq(&ticket, current) {
                    return;
                }
                let (source, reviewed) = match (input, opened) {
                    (Input::Package(source), Opened::Package(inspection)) => {
                        (source, inspection.as_ref())
                    }
                    (Input::Pair([_, source]), Opened::Comparison(comparison)) => {
                        (source, &comparison.after)
                    }
                    _ => return,
                };
                let reviewed = reviewed.reviewed_inputs();
                self.restore_deployment_package(tab, revision, source.clone(), Some(reviewed), ctx);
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
                            receipt["policy_preserved"] =
                                comparison.policy_assessment.preserves_checks().into();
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
                    ticket,
                    policy: Details::default(),
                    baseline: baseline_filter::Browser::default(),
                    export: export::State::default(),
                };
            }
        }
    }
}
