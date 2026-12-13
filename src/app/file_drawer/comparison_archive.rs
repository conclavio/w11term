use super::*;
use crate::app::text_diff::FileChanges;
use w11term::sftp::ComparisonArchive;

#[derive(Clone)]
pub enum Action {
    Open,
    Loaded(Arc<()>, Result<Option<Arc<Review>>, String>),
    Inspect(Arc<()>, comparison_view::Action),
    Export(Arc<()>, comparison_export::Format),
    Exported(Arc<()>, Result<Option<PathBuf>, String>),
    Close(Arc<()>),
}

pub struct Review {
    pub(super) archive: ComparisonArchive,
    difference: FileChanges,
}

impl Review {
    fn open(path: &Path) -> Result<Arc<Self>> {
        ComparisonArchive::open(path).map(Self::new)
    }

    pub(super) fn new(archive: ComparisonArchive) -> Arc<Self> {
        let difference = FileChanges::compare(archive.before().1, archive.after().1);
        Arc::new(Self {
            archive,
            difference,
        })
    }

    pub(super) fn inspect(
        &self,
        state: &mut comparison_view::State,
        action: comparison_view::Action,
    ) {
        state.update(
            action,
            &self.difference,
            self.archive.before().1,
            self.archive.after().1,
        );
    }

    pub(super) fn keyboard_field(&self, state: &comparison_view::State) -> Option<SearchField> {
        state.keyboard_field(&self.difference)
    }

    pub(super) fn contents(
        &self,
        identical: &str,
        state: &comparison_view::State,
        inspect: impl Fn(comparison_view::Action) -> Message + Clone + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let label = |text: &str| {
            TextBlock::new()
                .text(text)
                .text_wrapping(TextWrapping::Wrap)
        };
        let sources = StackPanel::new().spacing(6.0).children((
            label(self.archive.before().0)
                .max_lines(3)
                .text_trimming(TextTrimming::CharacterEllipsis),
            label(self.archive.after().0)
                .max_lines(3)
                .text_trimming(TextTrimming::CharacterEllipsis),
        ));
        if self.difference.is_empty() {
            return StackPanel::new()
                .spacing(6.0)
                .children((sources, label(identical)));
        }
        let changes = comparison_view::Snapshots {
            before: self.archive.before().1,
            after: self.archive.after().1,
            labels: ("Removed", "Added"),
            difference: &self.difference,
            wrap: true,
        }
        .changes(state, inspect, context);
        StackPanel::new().spacing(6.0).children((sources, changes))
    }

    fn view(&self, panel: &Panel, context: &ViewContext<TerminalApp>) -> View {
        let ticket = panel.ticket.clone();
        let view_ticket = ticket.clone();
        let export = |label: &'static str, format| {
            let ticket = ticket.clone();
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(!panel.saving)
                .on_click(context.callback(move |_| {
                    Message::SavedFileComparison(Action::Export(ticket.clone(), format))
                }))
                .content(label)
        };
        StackPanel::new().spacing(6.0).children((
            self.contents(
                if self.archive.is_pane_text() {
                    "The captured text is identical."
                } else {
                    "The captured files are identical."
                },
                &panel.state,
                move |action| {
                    Message::SavedFileComparison(Action::Inspect(view_ticket.clone(), action))
                },
                context,
            ),
            export(
                "Save full differences…",
                comparison_export::Format::TextReport,
            ),
            if !matches!(panel.source, SourceKind::Archive) {
                export(
                    "Save reopenable comparison…",
                    comparison_export::Format::Archive,
                )
            } else {
                View::empty()
            },
            panel.status.as_ref().map_or_else(View::empty, |status| {
                TextBlock::new()
                    .text(status)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            }),
        ))
    }
}

enum SourceKind {
    Archive,
    HostGroup,
    Pane,
}

pub(in crate::app) struct Panel {
    source: SourceKind,
    ticket: Arc<()>,
    review: Option<Result<Arc<Review>, String>>,
    state: comparison_view::State,
    saving: bool,
    status: Option<String>,
}

impl Panel {
    pub(in crate::app) fn keyboard_field(&self) -> Option<SearchField> {
        self.review
            .as_ref()?
            .as_ref()
            .ok()?
            .keyboard_field(&self.state)
    }

    pub(in crate::app) fn dialog(&self, context: &ViewContext<TerminalApp>) -> Option<View> {
        let body = match self.review.as_ref()? {
            Ok(review) => review.view(self, context),
            Err(error) => TextBlock::new()
                .text(format!("Could not open the comparison. {error}"))
                .text_wrapping(TextWrapping::Wrap)
                .into(),
        };
        let ticket = self.ticket.clone();
        Some(
            ContentDialog::new()
                .title(match self.source {
                    SourceKind::Archive
                        if self
                            .review
                            .as_ref()?
                            .as_ref()
                            .is_ok_and(|r| r.archive.is_pane_text()) =>
                    {
                        "Saved pane text comparison"
                    }
                    SourceKind::Archive => "Saved file comparison",
                    SourceKind::HostGroup => "SSH file comparison",
                    SourceKind::Pane => "Pane text comparison",
                })
                .close_button_text("Close comparison")
                .is_open(true)
                .on_closed(
                    context.callback(move |_| {
                        Message::SavedFileComparison(Action::Close(ticket.clone()))
                    }),
                )
                .content(StackPanel::new().min_width(280.0).children((body,))),
        )
    }
}

impl TerminalApp {
    pub(in crate::app) fn step_file_changes(
        &mut self,
        id: u64,
        forward: bool,
        context: &ComponentContext<Self>,
    ) {
        let expected = Some(SearchField::FileChanges(id));
        if let Some(panel) = &self.saved_file_comparison {
            if panel.keyboard_field() == expected {
                let action = Action::Inspect(
                    panel.ticket.clone(),
                    comparison_view::Action::Step(id, forward),
                );
                self.saved_file_comparison_action(action, context);
            }
            return;
        }
        if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active()
            && tab.files.keyboard_search(tab.session.pane_id) == expected
            && let Some(action) = tab
                .files
                .preview_change_key(tab.session.pane_id, id, forward)
                .or_else(|| {
                    tab.files
                        .folder_change_key(tab.session.pane_id, id, forward)
                })
        {
            self.file_action(action, context);
        }
    }

    pub(in crate::app) fn inspect_group_snapshots(
        &mut self,
        [(left, before), (right, after)]: [(String, Arc<str>); 2],
        context: &ComponentContext<Self>,
    ) {
        self.start_file_comparison(
            SourceKind::HostGroup,
            move || {
                let archive =
                    ComparisonArchive::new((left, before.to_string()), (right, after.to_string()))?;
                Ok(Some(Review::new(archive)))
            },
            context,
        );
    }

    pub(in crate::app) fn inspect_pane_text(
        &mut self,
        load: impl FnOnce() -> Result<ComparisonArchive> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        self.start_file_comparison(
            SourceKind::Pane,
            move || load().map(Review::new).map(Some),
            context,
        );
    }

    fn start_file_comparison(
        &mut self,
        source: SourceKind,
        load: impl FnOnce() -> Result<Option<Arc<Review>>> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        if !self.can_open_window_dialog() {
            return;
        }
        let ticket = Arc::new(());
        self.saved_file_comparison = Some(Panel {
            source,
            ticket: ticket.clone(),
            review: None,
            state: comparison_view::State::default(),
            saving: false,
            status: None,
        });
        self.keyboard.set_modal(true);
        let ready =
            move |result| Message::SavedFileComparison(Action::Loaded(ticket.clone(), result));
        let rejected = ready(Err("The comparison reader is unavailable.".into()));
        context.spawn_background_with_rejection(
            move |_| ready(load().map_err(|error| format!("{error:#}"))),
            rejected,
        );
    }

    pub(in crate::app) fn saved_file_comparison_action(
        &mut self,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open => {
                let owner = crate::input::window().map(|window| window.0 as usize);
                self.start_file_comparison(
                    SourceKind::Archive,
                    move || {
                        let owner = owner.context("The window is unavailable")?;
                        file_picker::pick(
                            owner,
                            file_picker::Purpose::FileComparisonArchive { save: false },
                        )?
                        .map(|file| Review::open(&file.path))
                        .transpose()
                    },
                    context,
                );
            }
            Action::Loaded(ticket, result) => {
                if let Some(panel) = self.saved_file_comparison.as_mut()
                    && Arc::ptr_eq(&panel.ticket, &ticket)
                {
                    panel.review = result.transpose();
                    self.keyboard.watch_search_field(panel.keyboard_field());
                    if panel.review.is_none() {
                        self.close_saved_file_comparison();
                    }
                }
            }
            Action::Inspect(ticket, action) => {
                if let Some(panel) = self.saved_file_comparison.as_mut()
                    && Arc::ptr_eq(&panel.ticket, &ticket)
                    && !panel.saving
                    && let Some(Ok(review)) = &panel.review
                {
                    review.inspect(&mut panel.state, action);
                }
            }
            Action::Export(ticket, format) => {
                let Some(panel) = self
                    .saved_file_comparison
                    .as_mut()
                    .filter(|panel| Arc::ptr_eq(&panel.ticket, &ticket) && !panel.saving)
                else {
                    return;
                };
                let Some(Ok(review)) = panel.review.clone() else {
                    return;
                };
                panel.saving = true;
                panel.status = Some("Saving the comparison…".into());
                let owner = crate::input::window().map(|window| window.0 as usize);
                let ready = move |result| {
                    Message::SavedFileComparison(Action::Exported(ticket.clone(), result))
                };
                let rejected = ready(Err("The comparison writer is unavailable.".into()));
                context.spawn_background_with_rejection(
                    move |_| {
                        let result = owner
                            .context("The window is unavailable")
                            .and_then(|owner| {
                                comparison_export::save_review(owner, format, &review.archive)
                            });
                        ready(result.map_err(|error| format!("{error:#}")))
                    },
                    rejected,
                );
            }
            Action::Exported(ticket, result) => {
                if let Some(panel) = self.saved_file_comparison.as_mut()
                    && Arc::ptr_eq(&panel.ticket, &ticket)
                {
                    panel.saving = false;
                    panel.status = match result {
                        Ok(Some(path)) => Some(format!("Saved comparison to {}", path.display())),
                        Ok(None) => None,
                        Err(error) => Some(format!("Could not save the comparison. {error}")),
                    };
                }
            }
            Action::Close(ticket)
                if self
                    .saved_file_comparison
                    .as_ref()
                    .is_some_and(|panel| Arc::ptr_eq(&panel.ticket, &ticket)) =>
            {
                self.close_saved_file_comparison();
            }
            _ => {}
        }
    }

    fn close_saved_file_comparison(&mut self) {
        self.saved_file_comparison = None;
        self.keyboard.watch_search_field(None);
        self.keyboard.set_modal(false);
        if let Some(id) = self.tabs.active_id() {
            self.connection_ui(id);
        }
    }
}
