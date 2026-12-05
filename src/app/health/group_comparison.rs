use crate::app::{Message, TabId, TerminalApp, diagnostics, file_picker, text_export};
use anyhow::{Context, Result};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use w11term::ssh::health::{
    group::{
        comparison::{Comparison, Limits},
        report::Report,
    },
    saved::Outcome,
};
use windows_reactor::*;

mod editor;
mod watch;
use editor::Draft;
use editor::Edit;

#[derive(Clone, Copy)]
enum PolicyFile {
    Open,
    Save(Limits),
}

#[derive(Clone)]
pub enum Target {
    Live(TabId, u64),
    Saved(Arc<()>),
}

#[derive(Clone)]
pub enum Action {
    Close,
    ChoosePolicy,
    ClearPolicy,
    EditPolicy(Edit),
    SavePolicyDraft,
    SavePolicyCheck,
    PolicyLoaded(Result<Option<PolicyDefinition>, String>),
    Watch(watch::Action),
}

impl Target {
    fn message(&self, action: Action) -> Message {
        Message::Health(super::Action::GroupComparison(self.clone(), action))
    }

    fn click(&self, action: Action, ctx: &ViewContext<TerminalApp>) -> Callback<()> {
        let target = self.clone();
        ctx.callback(move |_| target.message(action.clone()))
    }
}

pub struct Page {
    comparison: Arc<Comparison>,
    sources: Option<[PathBuf; 2]>,
    policy: Option<AppliedPolicy>,
    draft: Option<Draft>,
    policy_file: Option<PolicyFile>,
    policy_error: Option<String>,
    watch: Option<watch::ViewState>,
}

struct AppliedPolicy {
    name: String,
    limits: Limits,
    outcome: Outcome,
    hosts: Arc<[(Outcome, String)]>,
}

#[derive(Clone)]
pub(crate) struct PolicyDefinition {
    pub name: String,
    limits: Limits,
}

impl PolicyDefinition {
    pub(in crate::app) fn load(path: &Path) -> Result<Self> {
        Self::named(path, Limits::load_policy(path)?)
    }

    fn named(path: &Path, limits: Limits) -> Result<Self> {
        let name = path.file_name().context("The policy needs a file name")?;
        Ok(Self {
            name: w11term::diagnostic_text::safe_text(&name.to_string_lossy()),
            limits,
        })
    }
}

impl Page {
    pub(in crate::app) fn new(comparison: Arc<Comparison>, sources: Option<[PathBuf; 2]>) -> Self {
        Self {
            comparison,
            sources,
            policy: None,
            draft: None,
            policy_file: None,
            policy_error: None,
            watch: None,
        }
    }

    pub(in crate::app) fn live(baseline: Arc<Report>, current: &Report) -> Result<Self> {
        let comparison = Arc::new(Comparison::new(&baseline, current)?);
        let mut page = Self::new(comparison, None);
        page.watch = Some(watch::ViewState::new(baseline));
        Ok(page)
    }

    pub(in crate::app) fn watch_active(&self) -> bool {
        self.watch.as_ref().is_some_and(watch::ViewState::active)
    }

    pub(in crate::app) fn watch_due(&self, now: Instant) -> bool {
        self.watch.as_ref().is_some_and(|watch| watch.due(now))
    }

    fn edit_policy(&mut self, edit: Edit) {
        if self.policy_loading() {
            return;
        }
        match edit {
            Edit::Begin if self.draft.is_none() => {
                let limits = self
                    .policy
                    .as_ref()
                    .map_or_else(Limits::default, |policy| policy.limits);
                self.draft = Some(Draft::new(limits));
            }
            Edit::Begin => return,
            Edit::Change(field, value) => {
                let Some(draft) = &mut self.draft else { return };
                draft.change(field, value);
            }
            Edit::Cancel => self.draft = None,
        }
        self.policy_error = None;
    }

    fn begin_policy(&mut self, save: bool) -> Option<PolicyFile> {
        if self.policy_loading() {
            return None;
        }
        let file = if save {
            match self.draft.as_ref()?.limits() {
                Ok(limits) => PolicyFile::Save(limits),
                Err(error) => {
                    self.policy_error = Some(format!("{error:#}"));
                    return None;
                }
            }
        } else if self.draft.is_none() {
            PolicyFile::Open
        } else {
            return None;
        };
        self.policy_error = None;
        self.policy_file = Some(file);
        Some(file)
    }

    pub(in crate::app) fn apply_policy(&mut self, definition: PolicyDefinition) -> Result<()> {
        let PolicyDefinition { name, limits } = definition;
        let report = self.comparison.check(&limits)?;
        self.policy = Some(AppliedPolicy {
            name,
            limits,
            outcome: report.outcome,
            hosts: report.host_results().collect(),
        });
        self.draft = None;
        self.policy_error = None;
        Ok(())
    }

    fn finish_policy(&mut self, result: Result<Option<PolicyDefinition>, String>) {
        let Some(file) = self.policy_file.take() else {
            return;
        };
        if let Err(error) = result.and_then(|selected| {
            if let Some(policy) = selected {
                self.apply_policy(policy)
                    .map_err(|error| format!("{error:#}"))?;
            }
            Ok(())
        }) {
            let verb = match file {
                PolicyFile::Open => "open",
                PolicyFile::Save(_) => "save",
            };
            self.policy_error = Some(format!("Could not {verb} Health policy. {error}"));
        }
    }

    fn clear_policy(&mut self) {
        if !self.policy_loading() && self.draft.is_none() {
            self.policy = None;
            self.policy_error = None;
        }
    }

    pub(in crate::app) fn policy_loading(&self) -> bool {
        self.policy_file.is_some()
    }

    fn policy_for_export(&self) -> Option<(Arc<Comparison>, Limits)> {
        self.policy
            .as_ref()
            .filter(|_| !self.policy_loading() && self.draft.is_none())
            .map(|policy| (Arc::clone(&self.comparison), policy.limits))
    }

    pub(in crate::app) fn view(
        &self,
        target: &Target,
        export_busy: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let policy = self.policy.as_ref();
        if let Some(watch) = &self.watch
            && watch.open
            && let Some(view) = watch.view(
                target,
                policy.map(|policy| policy.name.as_str()),
                export_busy,
                ctx,
            )
        {
            return view;
        }
        let can_open_picker = !self.policy_loading() && !export_busy;
        if let Some(draft) = &self.draft {
            return draft.view(
                target,
                policy.is_some(),
                !can_open_picker,
                self.policy_error.as_deref(),
                ctx,
            );
        }
        let saved = matches!(target, Target::Saved(_));
        let mut labels = [
            self.comparison.baseline_caption(),
            self.comparison.current_caption(),
        ];
        if let Some(sources) = &self.sources {
            for (caption, path) in labels.iter_mut().zip(sources) {
                if let Some(name) = path.file_name() {
                    caption.push_str(" · ");
                    caption.push_str(&w11term::diagnostic_text::safe_text(
                        &name.to_string_lossy(),
                    ));
                }
            }
        }
        let [baseline, current] = labels;
        let open_actions = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                Button::new()
                    .is_enabled(!self.policy_loading())
                    .automation_name(if saved {
                        "Return to diagnostics overview"
                    } else {
                        "Back to Health report"
                    })
                    .on_click(target.click(Action::Close, ctx))
                    .content(if saved {
                        "Back"
                    } else {
                        "Back to Health report"
                    }),
                Button::new()
                    .is_enabled(can_open_picker)
                    .on_click(target.click(Action::ChoosePolicy, ctx))
                    .content(if policy.is_some() {
                        "Change policy…"
                    } else {
                        "Open policy…"
                    }),
            ));
        let policy_actions = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                Button::new()
                    .is_enabled(can_open_picker)
                    .on_click(target.click(Action::EditPolicy(Edit::Begin), ctx))
                    .content(if policy.is_some() {
                        "Edit policy…"
                    } else {
                        "New policy…"
                    }),
                policy.map_or_else(View::empty, |_| {
                    Button::new()
                        .is_enabled(!self.policy_loading())
                        .on_click(target.click(Action::ClearPolicy, ctx))
                        .content("Clear policy")
                }),
            ));
        let rows = comparison_rows(
            Arc::clone(&self.comparison),
            policy.map(|policy| Arc::clone(&policy.hosts)),
            self.comparison.hosts().len() as u64,
        );
        Grid::new()
            .margin(16.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new()
                        .text("SSH group Health comparison")
                        .font_size(24.0),
                    caption(baseline),
                    caption(current),
                    StackPanel::new()
                        .orientation(if saved {
                            Orientation::Vertical
                        } else {
                            Orientation::Horizontal
                        })
                        .spacing(8.0)
                        .children((open_actions, policy_actions)),
                    policy.map_or_else(View::empty, |policy| {
                        Grid::new()
                            .column_spacing(12.0)
                            .columns([GridLength::STAR, GridLength::Auto])
                            .children((
                                caption(format!("{} · {}", policy.name, policy.outcome.label()))
                                    .vertical_alignment(VerticalAlignment::Center),
                                StackPanel::new()
                                    .grid_column(1)
                                    .orientation(Orientation::Horizontal)
                                    .spacing(8.0)
                                    .children((
                                        self.watch.as_ref().map_or_else(View::empty, |_| {
                                            Button::new()
                                                .is_enabled(can_open_picker)
                                                .on_click(
                                                    target.click(
                                                        Action::Watch(watch::Action::Open),
                                                        ctx,
                                                    ),
                                                )
                                                .content("Watch Health…")
                                        }),
                                        Button::new()
                                            .is_enabled(can_open_picker)
                                            .on_click(target.click(Action::SavePolicyCheck, ctx))
                                            .content("Save check report…"),
                                    )),
                            ))
                    }),
                    if self.policy_loading() {
                        caption("Loading Health policy…".into()).into()
                    } else {
                        View::empty()
                    },
                    self.policy_error
                        .as_ref()
                        .map_or_else(View::empty, |error| caption(error.clone()).into()),
                )),
                ScrollViewer::new()
                    .grid_row(1)
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(rows),
            ))
    }
}

impl TerminalApp {
    fn group_comparison_mut(&mut self, target: &Target, active: bool) -> Option<&mut Page> {
        match target {
            Target::Live(id, revision) => {
                self.live_group_health_comparison_mut(*id, *revision, active)
            }
            Target::Saved(visit) => self.saved_group_health_comparison_mut(visit),
        }
    }

    pub(super) fn group_comparison_action(
        &mut self,
        target: Target,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Close => {
                if self
                    .group_comparison_mut(&target, true)
                    .is_some_and(|page| !page.policy_loading())
                {
                    match target {
                        Target::Live(id, revision) => {
                            self.close_live_group_health_comparison(id, revision)
                        }
                        Target::Saved(_) => {
                            self.close_health();
                            self.diagnostics_action(diagnostics::Action::Open, ctx);
                        }
                    }
                }
            }
            Action::ChoosePolicy | Action::SavePolicyDraft => {
                self.pick_group_health_policy(
                    target,
                    matches!(action, Action::SavePolicyDraft),
                    ctx,
                );
            }
            Action::ClearPolicy => {
                if let Some(page) = self.group_comparison_mut(&target, true) {
                    page.clear_policy();
                }
            }
            Action::EditPolicy(edit) => {
                if let Some(page) = self.group_comparison_mut(&target, true) {
                    page.edit_policy(edit);
                }
            }
            Action::PolicyLoaded(result) => {
                if let Some(page) = self.group_comparison_mut(&target, false) {
                    page.finish_policy(result);
                }
            }
            Action::SavePolicyCheck => {
                if self.export.pending.is_none()
                    && let Some((comparison, limits)) = self
                        .group_comparison_mut(&target, true)
                        .and_then(|page| page.policy_for_export())
                {
                    self.begin_text_export(
                        text_export::Subject::SshGroupHealthCheck,
                        move |file| {
                            comparison
                                .check(&limits)
                                .map_err(io::Error::other)?
                                .write(file)
                        },
                        ctx,
                    );
                }
            }
            Action::Watch(action) => self.group_health_watch_action(target, action, ctx),
        }
    }

    fn pick_group_health_policy(
        &mut self,
        target: Target,
        save: bool,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() {
            return;
        }
        let Some(owner) = self.keyboard.hwnd() else {
            return;
        };
        let Some(file) = self
            .group_comparison_mut(&target, true)
            .and_then(|page| page.begin_policy(save))
        else {
            return;
        };
        let owner = owner.0 as usize;
        let rejected = target.message(Action::PolicyLoaded(Err(
            "The policy picker is unavailable".into(),
        )));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let pick = || -> Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let purpose = match file {
                        PolicyFile::Open => file_picker::Purpose::OpenSshGroupHealthPolicy,
                        PolicyFile::Save(_) => file_picker::Purpose::SaveSshGroupHealthPolicy,
                    };
                    let Some(selected) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let policy = match file {
                        PolicyFile::Open => PolicyDefinition::load(&selected.path)?,
                        PolicyFile::Save(limits) => {
                            let policy = PolicyDefinition::named(&selected.path, limits)?;
                            w11term::transcript::save_with(
                                &selected.path,
                                selected.overwrite,
                                |file| limits.write_policy(file),
                            )?;
                            policy
                        }
                    };
                    Ok(Some(policy))
                };
                target.message(Action::PolicyLoaded(
                    pick().map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }
}

fn comparison_rows(
    comparison: Arc<Comparison>,
    verdicts: Option<Arc<[(Outcome, String)]>>,
    version: u64,
) -> ItemsRepeater {
    let row_count = comparison.hosts().len();
    ItemsRepeater::new().virtual_source(VirtualSource::new(
        version,
        row_count,
        |i| i,
        move |i| {
            let host = &comparison.hosts()[i];
            let verdict = verdicts.as_ref().and_then(|hosts| hosts.get(i));
            StackPanel::new()
                .margin(Thickness::new(0.0, 0.0, 0.0, 12.0))
                .spacing(4.0)
                .children((
                    caption(host.title()),
                    caption(host.detail()),
                    verdict.map_or_else(View::empty, |(outcome, checks)| {
                        View::fragment((
                            caption(format!("Policy result · {}", outcome.label())),
                            caption(checks.clone()),
                        ))
                    }),
                ))
        },
    ))
}

fn caption(text: String) -> TextBlock {
    TextBlock::new()
        .text(text)
        .text_wrapping(TextWrapping::Wrap)
}
