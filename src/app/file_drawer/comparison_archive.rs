use super::*;
use crate::app::text_diff::Difference;
use w11term::sftp::ComparisonArchive;

#[derive(Clone)]
pub enum Action {
    Open,
    Loaded(Arc<()>, Result<Option<Arc<Review>>, String>),
    Context(Arc<()>, Option<usize>),
    Export(Arc<()>),
    Exported(Arc<()>, Result<Option<PathBuf>, String>),
    Close(Arc<()>),
}

pub struct Review {
    pub(super) archive: ComparisonArchive,
    difference: Difference,
}

impl Review {
    fn open(path: &Path) -> Result<Arc<Self>> {
        ComparisonArchive::open(path).map(Self::new)
    }

    pub(super) fn new(archive: ComparisonArchive) -> Arc<Self> {
        let difference = Difference::compare_files(archive.before().1, archive.after().1);
        Arc::new(Self {
            archive,
            difference,
        })
    }

    pub(super) fn accepts(&self, index: Option<usize>) -> bool {
        index.is_none_or(|i| i < self.difference.changes.len())
    }

    pub(super) fn contents(
        &self,
        identical: &str,
        index: Option<usize>,
        navigate: impl Fn(Option<usize>) -> Message + Clone + 'static,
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
        if self.difference.changes.is_empty() {
            return StackPanel::new()
                .spacing(6.0)
                .children((sources, label(identical)));
        }
        let show = navigate.clone();
        let toggle = Button::new()
            .style(ButtonStyle::Subtle)
            .on_click(context.callback(move |_| show(index.is_none().then_some(0))))
            .content(if index.is_some() {
                "All changes"
            } else {
                "Show context"
            });
        let header = Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Auto])
            .children((sources, Border::new().grid_column(1).content(toggle)));
        let changes = comparison_view::Snapshots {
            before: self.archive.before().1,
            after: self.archive.after().1,
            labels: ("Removed", "Added"),
            difference: &self.difference,
            wrap: true,
        }
        .changes(index, move |to| navigate(Some(to)), context);
        StackPanel::new().spacing(6.0).children((header, changes))
    }

    fn view(&self, panel: &Panel, context: &ViewContext<TerminalApp>) -> View {
        let ticket = panel.ticket.clone();
        let view_ticket = ticket.clone();
        StackPanel::new().spacing(6.0).children((
            self.contents(
                "The saved file snapshots are identical.",
                panel.context_index,
                move |index| {
                    Message::SavedFileComparison(Action::Context(view_ticket.clone(), index))
                },
                context,
            ),
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(!panel.saving)
                .on_click(context.callback(move |_| {
                    Message::SavedFileComparison(Action::Export(ticket.clone()))
                }))
                .content("Save full differences…"),
            panel.status.as_ref().map_or_else(View::empty, |status| {
                TextBlock::new()
                    .text(status)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            }),
        ))
    }
}

pub(in crate::app) struct Panel {
    ticket: Arc<()>,
    review: Option<Result<Arc<Review>, String>>,
    context_index: Option<usize>,
    saving: bool,
    status: Option<String>,
}

impl Panel {
    pub(in crate::app) fn dialog(&self, context: &ViewContext<TerminalApp>) -> Option<View> {
        let body = match self.review.as_ref()? {
            Ok(review) => review.view(self, context),
            Err(error) => TextBlock::new()
                .text(format!("Could not open the saved file comparison. {error}"))
                .text_wrapping(TextWrapping::Wrap)
                .into(),
        };
        let ticket = self.ticket.clone();
        Some(
            ContentDialog::new()
                .title("Saved file comparison")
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
    pub(in crate::app) fn saved_file_comparison_action(
        &mut self,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open if self.can_open_window_dialog() => {
                let ticket = Arc::new(());
                self.saved_file_comparison = Some(Panel {
                    ticket: ticket.clone(),
                    review: None,
                    context_index: None,
                    saving: false,
                    status: None,
                });
                self.keyboard.set_modal(true);
                let owner = crate::input::window().map(|window| window.0 as usize);
                let ready = move |result| {
                    Message::SavedFileComparison(Action::Loaded(ticket.clone(), result))
                };
                let rejected = ready(Err("The comparison reader is unavailable.".into()));
                context.spawn_background_with_rejection(
                    move |_| {
                        let result = (|| {
                            let owner = owner.context("The window is unavailable")?;
                            file_picker::pick(
                                owner,
                                file_picker::Purpose::FileComparisonArchive { save: false },
                            )?
                            .map(|file| Review::open(&file.path))
                            .transpose()
                        })();
                        ready(result.map_err(|error: anyhow::Error| format!("{error:#}")))
                    },
                    rejected,
                );
            }
            Action::Loaded(ticket, result) => {
                if let Some(panel) = self.saved_file_comparison.as_mut()
                    && Arc::ptr_eq(&panel.ticket, &ticket)
                {
                    panel.review = result.transpose();
                    if panel.review.is_none() {
                        self.close_saved_file_comparison();
                    }
                }
            }
            Action::Context(ticket, index) => {
                if let Some(panel) = self.saved_file_comparison.as_mut()
                    && Arc::ptr_eq(&panel.ticket, &ticket)
                    && !panel.saving
                    && let Some(Ok(review)) = &panel.review
                    && review.accepts(index)
                {
                    panel.context_index = index;
                }
            }
            Action::Export(ticket) => {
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
                                comparison_export::save(owner, |output| {
                                    comparison_export::write_preview_report(
                                        output,
                                        review.archive.before(),
                                        review.archive.after(),
                                    )
                                })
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
        self.keyboard.set_modal(false);
        if let Some(id) = self.tabs.active_id() {
            self.connection_ui(id);
        }
    }
}
