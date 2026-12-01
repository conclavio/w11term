use super::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Before,
    After,
}

impl Side {
    pub(super) const BOTH: [Self; 2] = [Self::Before, Self::After];

    pub(super) fn index(self) -> usize {
        self as usize
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Before => "Before",
            Self::After => "After",
        }
    }
}

#[derive(Clone, Copy)]
pub enum Edit {
    Open,
    Apply,
    Cancel,
    Recent,
}

#[derive(Default)]
pub(super) struct Window {
    range: Option<LogRange>,
    draft: Option<Rc<RefCell<history::Draft>>>,
}

impl Window {
    pub fn range(&self) -> Option<LogRange> {
        self.range
    }

    pub fn editing(&self) -> bool {
        self.draft.is_some()
    }

    pub fn update(&mut self, edit: Edit, initial: Option<LogRange>) {
        match edit {
            Edit::Open if self.draft.is_none() => {
                self.draft = Some(Rc::new(RefCell::new(history::Draft::new(
                    self.range.or(initial),
                ))));
            }
            Edit::Apply => {
                let range = self
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.borrow_mut().load(None));
                if let Some(range) = range {
                    self.range = Some(range);
                    self.draft = None;
                }
            }
            Edit::Cancel => self.draft = None,
            Edit::Recent if self.draft.is_none() => self.range = None,
            _ => {}
        }
    }

    pub fn view(
        &self,
        side: Side,
        available: bool,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let label = side.label();
        let button = |text: String, enabled, edit| {
            let visit = visit.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| {
                    message(Action::EditServiceRunComparison(
                        visit.clone(),
                        Change::Window(side, edit),
                    ))
                }))
                .content(text)
        };
        if let Some(draft) = &self.draft {
            return StackPanel::new().spacing(5.0).children((
                history::Draft::fields(
                    draft,
                    [
                        ("From (inclusive)", &format!("{label} window from")),
                        ("Until (exclusive)", &format!("{label} window until")),
                    ],
                ),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button(format!("Apply {label} window"), true, Edit::Apply),
                        button(format!("Cancel {label} window"), true, Edit::Cancel),
                    )),
            ));
        }
        StackPanel::new().spacing(4.0).children((
            self.range
                .map_or_else(View::empty, |range| history::range_caption(range).into()),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button(format!("{label} time window…"), available, Edit::Open),
                    self.range.map_or_else(View::empty, |_| {
                        button(
                            format!("Use recent {label} entries"),
                            available,
                            Edit::Recent,
                        )
                    }),
                )),
        ))
    }
}
