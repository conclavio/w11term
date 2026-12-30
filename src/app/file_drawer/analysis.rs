//! Review destinations shared by the SFTP preview and comparison dialogs.
use super::*;
use openrouter_assistance::QuoteTarget;

// Navigation never links a conversation to an SSH session for command execution.
pub(in crate::app) enum Return {
    Saved(Box<folder_report::saved::Panel>),
    Comparison(Box<comparison_archive::Panel>),
    Live(LiveReview),
    Deployment(host_groups::DeploymentVisit),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveReview {
    tab: TabId,
    pane: u64,
    generation: u64,
    serial: u64,
}

pub(super) enum Snapshot {
    Folder(Box<folder_report::Panel>),
    Preview(Box<preview::EntryPreview>),
}

impl Snapshot {
    fn current(&self, files: &FileDrawer) -> bool {
        match self {
            Self::Folder(_) => true,
            Self::Preview(preview) => preview.target_is_current(files),
        }
    }
}

impl FileDrawer {
    pub(super) fn resume_analysis_snapshot(&mut self, generation: u64, available: bool) {
        if let Some(snapshot) = self.analysis_return.take()
            && available
            && self.open
            && generation == self.generation
            && !self.busy()
            && snapshot.current(self)
        {
            match snapshot {
                Snapshot::Folder(report) => self.folder_report = Some(*report),
                Snapshot::Preview(preview) => self.preview = Some(*preview),
            }
            self.cached.get_mut().take();
        }
    }

    pub(super) fn analysis_visit(&self, tab: TabId, pane: u64) -> Option<LiveReview> {
        (self.open && self.analysis_return.as_ref()?.current(self)).then_some(LiveReview {
            tab,
            pane,
            generation: self.generation,
            serial: self.dialog_serial,
        })
    }
}

impl Return {
    pub(in crate::app) fn back_message(&self, app: &TerminalApp) -> Option<Message> {
        match self {
            Self::Saved(report) => Some(report.resume_message()),
            Self::Comparison(panel) => Some(panel.resume_message()),
            Self::Deployment(visit) => visit.back_message(app),
            Self::Live(visit) => {
                let Page::Terminal(tab) = &app.tabs.get(visit.tab)?.page else {
                    return None;
                };
                (tab.files.analysis_visit(visit.tab, tab.session.pane_id) == Some(*visit)
                    && tab.session.ssh_connection_generation() == Some(visit.generation)
                    && tab.session.frames.load().connection_generation == visit.generation
                    && !tab.dialog_open()
                    && app.incoming.is_none()
                    && app.outgoing.is_none())
                .then_some(Message::ResumeFileReview(*visit))
            }
        }
    }
}

impl TerminalApp {
    pub(in crate::app) fn resume_file_review(
        &mut self,
        visit: LiveReview,
        context: &ComponentContext<Self>,
    ) {
        // Revalidate the active Analysis page and the original SSH transport
        // before selecting a tab. Activation restores its existing snapshot.
        if matches!(self.toolbar_back(), Some(Message::ResumeFileReview(current)) if current == visit)
            && self.tabs.select(visit.tab)
        {
            self.sync_selection(context);
            self.activate(context);
        }
    }
}

#[derive(Clone, Copy)]
pub enum ReviewChoice {
    Ask,
    New,
    Attach,
    Cancel,
}

pub(super) enum Decision {
    Review(Option<QuoteTarget>),
    Stay {
        offer: Option<QuoteTarget>,
        notice: Option<&'static str>,
    },
}

impl ReviewChoice {
    pub(super) fn resolve(
        self,
        offered: Option<QuoteTarget>,
        current: Option<QuoteTarget>,
        available: bool,
    ) -> Decision {
        match (self, offered, current) {
            (Self::Ask, None, Some(target)) if available => Decision::Stay {
                offer: Some(target),
                notice: None,
            },
            (Self::Cancel, Some(_), _) => Decision::Stay {
                offer: None,
                notice: None,
            },
            (Self::Attach, Some(previous), Some(target)) if previous == target && available => {
                Decision::Review(Some(target))
            }
            (Self::Ask, None, None) | (Self::New, Some(_), _) if available => {
                Decision::Review(None)
            }
            _ => Decision::Stay {
                offer: None,
                notice: Some(if available {
                    "The analysis changed. Choose where to review this text again."
                } else {
                    "Finish the current analysis or close its open panel before reviewing this text."
                }),
            },
        }
    }
}

pub(super) fn choices(
    target: QuoteTarget,
    choose: impl Fn(&'static str, ReviewChoice) -> View,
) -> View {
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(4.0)
        .children((
            choose("New analysis…", ReviewChoice::New),
            choose(target.file_action(), ReviewChoice::Attach),
            choose("Cancel", ReviewChoice::Cancel),
        ))
}

// Bind the destination chooser to the page or context that opened it.
// Retiring the revision also rejects clicks queued by a replaced view.
#[derive(Default)]
pub(in crate::app) struct Offer {
    revision: Arc<()>,
    question: Option<QuoteTarget>,
    notice: Option<&'static str>,
}

impl Offer {
    pub(in crate::app) fn revision(&self) -> Arc<()> {
        self.revision.clone()
    }

    pub(in crate::app) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(in crate::app) fn choose(
        &mut self,
        revision: &Arc<()>,
        choice: ReviewChoice,
        current: Option<QuoteTarget>,
        available: bool,
        text: impl FnOnce() -> Option<String>,
    ) -> Option<(Option<QuoteTarget>, String)> {
        if !Arc::ptr_eq(revision, &self.revision) {
            return None;
        }
        let decision = choice.resolve(self.question, current, available);
        self.reset();
        match decision {
            Decision::Review(target) => Some((target, text()?)),
            Decision::Stay { offer, notice } => {
                self.question = offer;
                self.notice = notice;
                None
            }
        }
    }

    pub(in crate::app) fn has_feedback(&self) -> bool {
        self.question.is_some() || self.notice.is_some()
    }

    pub(in crate::app) fn actions(
        &self,
        label: &'static str,
        message: impl Fn(Arc<()>, ReviewChoice) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let choose = |label: &'static str, choice| {
            let revision = self.revision.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .padding(8.0)
                .on_click(context.callback(move |_| message(revision.clone(), choice)))
                .content(label)
        };
        if let Some(target) = self.question {
            choices(target, choose)
        } else {
            StackPanel::new().spacing(4.0).children((
                choose(label, ReviewChoice::Ask),
                self.notice.map_or_else(View::empty, |notice| {
                    TextBlock::new()
                        .text(notice)
                        .text_wrapping(TextWrapping::Wrap)
                        .into()
                }),
            ))
        }
    }
}
