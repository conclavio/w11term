use super::{Action, TabId, message};
use crate::app::TerminalApp;
use std::sync::Arc;
use w11term::ssh::health::{
    group::comparison::{Comparison, Limits},
    saved::Outcome,
};
use windows_reactor::*;

mod editor;
use editor::Draft;
pub(super) use editor::Edit;

pub(super) enum PolicyRequest {
    Open,
    Save,
}

#[derive(Clone, Copy)]
pub(super) enum PolicyFile {
    Open,
    Save(Limits),
}

pub(super) struct Page {
    comparison: Arc<Comparison>,
    policy: Option<AppliedPolicy>,
    draft: Option<Draft>,
    policy_file: Option<PolicyFile>,
    policy_error: Option<String>,
}

struct AppliedPolicy {
    name: String,
    limits: Limits,
    outcome: Outcome,
    hosts: Vec<(Outcome, String)>,
}

impl Page {
    pub(super) fn new(comparison: Arc<Comparison>) -> Self {
        Self {
            comparison,
            policy: None,
            draft: None,
            policy_file: None,
            policy_error: None,
        }
    }

    pub(super) fn edit_policy(&mut self, edit: Edit) {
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

    pub(super) fn begin_policy(&mut self, request: PolicyRequest) -> Option<PolicyFile> {
        if self.policy_loading() {
            return None;
        }
        let file = match request {
            PolicyRequest::Open if self.draft.is_none() => PolicyFile::Open,
            PolicyRequest::Open => return None,
            PolicyRequest::Save => match self.draft.as_ref()?.limits() {
                Ok(limits) => PolicyFile::Save(limits),
                Err(error) => {
                    self.policy_error = Some(format!("{error:#}"));
                    return None;
                }
            },
        };
        self.policy_error = None;
        self.policy_file = Some(file);
        Some(file)
    }

    pub(super) fn finish_policy(&mut self, result: Result<Option<(String, Limits)>, String>) {
        let Some(file) = self.policy_file.take() else {
            return;
        };
        let result = result.and_then(|selected| {
            selected
                .map(|(name, limits)| {
                    let report = self
                        .comparison
                        .check(&limits)
                        .map_err(|error| format!("{error:#}"))?;
                    Ok(AppliedPolicy {
                        name,
                        limits,
                        outcome: report.outcome,
                        hosts: report.host_results().collect(),
                    })
                })
                .transpose()
        });
        match result {
            Ok(Some(policy)) => {
                self.policy = Some(policy);
                self.draft = None;
            }
            Ok(None) => {}
            Err(error) => {
                let verb = match file {
                    PolicyFile::Open => "open",
                    PolicyFile::Save(_) => "save",
                };
                self.policy_error = Some(format!("Could not {verb} Health policy. {error}"));
            }
        }
    }

    pub(super) fn clear_policy(&mut self) {
        if !self.policy_loading() && self.draft.is_none() {
            self.policy = None;
            self.policy_error = None;
        }
    }

    pub(super) fn policy_loading(&self) -> bool {
        self.policy_file.is_some()
    }

    pub(super) fn policy_for_export(&self) -> Option<(Arc<Comparison>, Limits)> {
        self.policy
            .as_ref()
            .filter(|_| !self.policy_loading() && self.draft.is_none())
            .map(|policy| (Arc::clone(&self.comparison), policy.limits))
    }

    pub(super) fn view(
        &self,
        id: TabId,
        revision: u64,
        export_busy: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let policy = self.policy.as_ref();
        let can_open_picker = !self.policy_loading() && !export_busy;
        if let Some(draft) = &self.draft {
            return draft.view(
                id,
                revision,
                policy.is_some(),
                !can_open_picker,
                self.policy_error.as_deref(),
                ctx,
            );
        }
        Grid::new()
            .margin(16.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new()
                        .text("SSH group Health comparison")
                        .font_size(24.0),
                    caption(self.comparison.baseline_caption()),
                    caption(self.comparison.current_caption()),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(!self.policy_loading())
                                .on_click(ctx.callback(move |_| {
                                    message(id, Action::CloseComparison(revision))
                                }))
                                .content("Back to Health report"),
                            Button::new()
                                .is_enabled(can_open_picker)
                                .on_click(
                                    ctx.callback(move |_| {
                                        message(id, Action::ChoosePolicy(revision))
                                    }),
                                )
                                .content(if policy.is_some() {
                                    "Change policy…"
                                } else {
                                    "Open policy…"
                                }),
                            Button::new()
                                .is_enabled(can_open_picker)
                                .on_click(ctx.callback(move |_| {
                                    message(id, Action::EditPolicy(revision, Edit::Begin))
                                }))
                                .content(if policy.is_some() {
                                    "Edit policy…"
                                } else {
                                    "New policy…"
                                }),
                            policy.map_or_else(View::empty, |_| {
                                Button::new()
                                    .is_enabled(!self.policy_loading())
                                    .on_click(ctx.callback(move |_| {
                                        message(id, Action::ClearPolicy(revision))
                                    }))
                                    .content("Clear policy")
                            }),
                        )),
                    policy.map_or_else(View::empty, |policy| {
                        Grid::new()
                            .column_spacing(12.0)
                            .columns([GridLength::STAR, GridLength::Auto])
                            .children((
                                caption(format!("{} · {}", policy.name, policy.outcome.label()))
                                    .vertical_alignment(VerticalAlignment::Center),
                                Button::new()
                                    .grid_column(1)
                                    .is_enabled(can_open_picker)
                                    .on_click(ctx.callback(move |_| {
                                        message(id, Action::SavePolicyCheck(revision))
                                    }))
                                    .content("Save check report…"),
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
                    .content(StackPanel::new().spacing(12.0).keyed_children(
                        self.comparison.hosts().iter().enumerate().map(|(i, host)| {
                            let verdict = policy.and_then(|policy| policy.hosts.get(i));
                            KeyedView::new(
                                i,
                                StackPanel::new().spacing(4.0).children((
                                    caption(host.title()),
                                    caption(host.detail()),
                                    verdict.map_or_else(View::empty, |(outcome, checks)| {
                                        View::fragment((
                                            caption(format!("Policy result · {}", outcome.label())),
                                            caption(checks.clone()),
                                        ))
                                    }),
                                )),
                            )
                        }),
                    )),
            ))
    }
}

fn caption(text: String) -> TextBlock {
    TextBlock::new()
        .text(text)
        .text_wrapping(TextWrapping::Wrap)
}
