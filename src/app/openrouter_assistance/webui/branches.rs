//! Inspect an alternate path locally. Changing branches replaces the reader,
//! invalidating queued controls and any selections from the previous path.
use super::*;

const PER_PAGE: usize = 8;

pub(super) struct Browser {
    history: api::Branches,
    selected: usize,
    page: Option<usize>,
}

#[derive(Clone, Copy)]
pub enum Edit {
    Browse,
    Cancel,
    Page(usize),
    Choose(usize),
}

impl Reader {
    pub(super) fn from_history(title: String, history: api::Branches) -> Option<Self> {
        let mut reader = Self::new(title, history.branch(0)?);
        if history.count() > 1 {
            reader.browser = Some(Browser {
                history,
                selected: 0,
                page: None,
            });
        }
        Some(reader)
    }

    pub(super) fn choosing(&self) -> bool {
        self.browser.as_ref().is_some_and(|b| b.page.is_some())
    }

    pub(super) fn branch_action(&mut self, ticket: &Arc<()>, edit: Edit) {
        if !Arc::ptr_eq(ticket, &self.ticket) || self.review_page.is_some() {
            return;
        }
        let Some(browser) = &mut self.browser else {
            return;
        };
        match (browser.page, edit) {
            (None, Edit::Browse) => browser.page = Some(browser.selected / PER_PAGE),
            (Some(_), Edit::Cancel) => browser.page = None,
            (Some(_), Edit::Page(next)) if next < browser.history.count().div_ceil(PER_PAGE) => {
                browser.page = Some(next);
            }
            (Some(page), Edit::Choose(index)) if index / PER_PAGE == page => {
                if browser.selected != index {
                    let Some(chat) = browser.history.branch(index) else {
                        return;
                    };
                    browser.selected = index;
                    browser.page = None;
                    let mut reader = Self::new(std::mem::take(&mut self.title), chat);
                    reader.browser = self.browser.take();
                    *self = reader;
                    return;
                }
                browser.page = None;
            }
            _ => return,
        }
        self.ticket = Arc::new(());
    }

    pub(super) fn branch_header(
        &self,
        fields: &mut Vec<KeyedView>,
        id: TabId,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> bool {
        let title = approval_text_preview(&self.title, 180);
        let Some(browser) = &self.browser else {
            fields.push(line("title", title));
            return false;
        };
        let callback = |edit| {
            let ticket = self.ticket.clone();
            ctx.callback(move |_| event(id, Action::Branch(ticket.clone(), edit)))
        };
        let count = browser.history.count();
        let (action, name, caption) = if browser.page.is_some() {
            (
                Edit::Cancel,
                "Back to this branch",
                "Back to this branch".to_string(),
            )
        } else {
            let suffix = if browser.selected == 0 {
                " · Active"
            } else {
                ""
            };
            (
                Edit::Browse,
                "Browse chat branches",
                format!("Branch {} of {count}{suffix} ▾", browser.selected + 1),
            )
        };
        fields.push(KeyedView::new(
            "title",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .text(title)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    Button::new()
                        .grid_column(1)
                        .style(ButtonStyle::Subtle)
                        .is_enabled(idle && self.review_page.is_none())
                        .automation_name(name)
                        .on_click(callback(action))
                        .content(caption),
                )),
        ));
        let Some(page) = browser.page else {
            return false;
        };
        fields.push(line("branch-info", "Choose a conversation path on this PC. Switching resets search and checks up to two recent messages. The active branch on Open WebUI stays unchanged."));
        if count > PER_PAGE {
            let pages = count.div_ceil(PER_PAGE);
            fields.push(KeyedView::new(
                "branch-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(idle && page > 0)
                            .on_click(callback(Edit::Page(page.saturating_sub(1))))
                            .content("Previous branches"),
                        TextBlock::new()
                            .text(format!("{} of {pages}", page + 1))
                            .vertical_alignment(VerticalAlignment::Center),
                        Button::new()
                            .is_enabled(idle && page + 1 < pages)
                            .on_click(callback(Edit::Page(page + 1)))
                            .content("Next branches"),
                    )),
            ));
        }
        for index in page * PER_PAGE..count.min((page + 1) * PER_PAGE) {
            let Some(summary) = browser.history.summary(index) else {
                continue;
            };
            let mut name = format!("Branch {}", index + 1);
            if index == 0 {
                name.push_str(" · Active on Open WebUI");
            }
            if index == browser.selected {
                name.push_str(" · Reading");
            }
            let role = if summary.last.user {
                "You"
            } else {
                "Assistant"
            };
            let sample = approval_text_preview(&summary.last.text, 132);
            let mut caption = format!("{name} · {} messages", summary.messages);
            if let Some(date) = summary
                .timestamp
                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
            {
                let _ = write!(
                    caption,
                    " · {}",
                    date.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M %:z")
                );
            }
            fields.push(KeyedView::new(
                format!("branch-{index}"),
                Button::new()
                    .automation_name(format!("Open chat branch {}", index + 1))
                    .style(ButtonStyle::Subtle)
                    .is_enabled(idle)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Left)
                    .on_click(callback(Edit::Choose(index)))
                    .content(
                        StackPanel::new().spacing(3.0).children((
                            TextBlock::new()
                                .text(caption)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .text_wrapping(TextWrapping::Wrap),
                            view::label(&format!("{role} · {sample}")),
                        )),
                    ),
            ));
        }
        true
    }
}
