//! Review destinations shared by the SFTP preview and comparison dialogs.
use super::*;
use openrouter_assistance::QuoteTarget;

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
pub(super) struct Offer {
    revision: Arc<()>,
    question: Option<QuoteTarget>,
    notice: Option<&'static str>,
}

impl Offer {
    #[cfg(test)]
    pub(super) fn revision(&self) -> Arc<()> {
        self.revision.clone()
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn choose(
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

    pub(super) fn actions(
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
