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
