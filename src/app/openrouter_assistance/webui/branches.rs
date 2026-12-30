//! Inspect an alternate path locally. Changing branches replaces the reader,
//! invalidating queued controls and any selections from the previous path.
use super::*;

const PER_PAGE: usize = 8;

pub(super) struct Browser {
    history: api::Branches,
    selected: usize,
    page: Option<usize>,
    filter: Filter,
}

#[derive(Default)]
struct Filter {
    text: String,
    results: Option<Vec<(usize, Arc<str>)>>,
    error: Option<&'static str>,
    revision: Arc<()>,
}

fn role(message: &api::Message) -> &'static str {
    if message.user { "You" } else { "Assistant" }
}

fn preview(message: &api::Message, pattern: &regex::Regex) -> Option<Arc<str>> {
    let text = reader_text(&message.text);
    let start = pattern.find_iter(&text).last()?.start();
    Some(format!("{} · {}", role(message), match_preview(&text, start)).into())
}

impl Browser {
    fn filter(&mut self, text: String) {
        if self.filter.text == text {
            return;
        }
        self.filter = Filter {
            text,
            ..Default::default()
        };
        let phrase = self.filter.text.trim();
        if phrase.is_empty() {
            self.page = Some(self.selected / PER_PAGE);
            return;
        }
        self.page = Some(0);
        self.filter.results = Some(match literal_search(phrase) {
            Ok(pattern) => self
                .history
                .latest_matches(|message| preview(message, &pattern)),
            Err(error) => {
                self.filter.error = Some(error);
                Vec::new()
            }
        });
    }

    fn rows(&self) -> usize {
        self.filter
            .results
            .as_ref()
            .map_or(self.history.count(), Vec::len)
    }
}

impl Filter {
    fn row(&self, revision: &Arc<()>, position: usize) -> Option<(usize, Option<&str>)> {
        if !Arc::ptr_eq(revision, &self.revision) {
            return None;
        }
        if let Some(results) = &self.results {
            let (index, sample) = results.get(position)?;
            return Some((*index, Some(sample)));
        }
        Some((position, None))
    }
}

#[derive(Clone)]
pub enum Edit {
    Browse,
    Cancel,
    Filter(String),
    Page(Arc<()>, usize),
    Choose(Arc<()>, usize),
}

impl Reader {
    pub(super) fn from_history(title: String, history: api::Branches) -> Option<Self> {
        let mut reader = Self::new(title, history.branch(0)?);
        if history.count() > 1 {
            reader.browser = Some(Browser {
                history,
                selected: 0,
                page: None,
                filter: Filter::default(),
            });
        }
        Some(reader)
    }

    pub(super) fn active_path(&self) -> bool {
        self.browser
            .as_ref()
            .is_none_or(|browser| browser.selected == 0)
    }

    pub(super) fn choosing(&self) -> bool {
        self.browser.as_ref().is_some_and(|b| b.page.is_some())
    }

    pub(super) fn branch_action(&mut self, ticket: &Arc<()>, edit: Edit, limit: InputLimit) {
        if !Arc::ptr_eq(ticket, &self.ticket) || self.review_page.is_some() {
            return;
        }
        let Some(browser) = &mut self.browser else {
            return;
        };
        match (browser.page, edit) {
            (None, Edit::Browse) => browser.page = Some(browser.selected / PER_PAGE),
            (Some(_), Edit::Cancel) => {
                browser.page = None;
                browser.filter = Filter::default();
            }
            (Some(_), Edit::Filter(text)) => {
                // Keep the input ticket stable while typing. Actions on old
                // result rows carry their own revision and are rejected.
                browser.filter(text);
                return;
            }
            (Some(_), Edit::Page(revision, next))
                if Arc::ptr_eq(&revision, &browser.filter.revision)
                    && next < browser.rows().div_ceil(PER_PAGE) =>
            {
                browser.page = Some(next);
            }
            (Some(page), Edit::Choose(revision, row))
                if row < browser.rows() && row / PER_PAGE == page =>
            {
                let Some((index, _)) = browser.filter.row(&revision, row) else {
                    return;
                };
                let filter = std::mem::take(&mut browser.filter);
                browser.page = None;
                if browser.selected != index {
                    let Some(chat) = browser.history.branch(index) else {
                        return;
                    };
                    browser.selected = index;
                    let mut reader =
                        Self::new(std::mem::take(&mut self.title), chat).with_recent(limit);
                    reader.browser = self.browser.take();
                    *self = reader;
                }
                if filter.results.is_some() {
                    self.find_message(find::Edit::FromBranches(filter.text));
                }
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
        let callback = |edit: Edit| {
            let ticket = self.ticket.clone();
            ctx.callback(move |_| event(id, Action::Branch(ticket.clone(), edit.clone())))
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
        let ticket = self.ticket.clone();
        let filter = &browser.filter;
        let revision = &filter.revision;
        let rows = browser.rows();
        fields.push(KeyedView::new(
            "branch-filter",
            TextBox::new()
                .text(&filter.text)
                .is_enabled(idle)
                .automation_name("Find across branches")
                .placeholder_text("Find across branches · Local search")
                .on_text_changed(ctx.callback(move |text| {
                    event(id, Action::Branch(ticket.clone(), Edit::Filter(text)))
                })),
        ));
        if rows == 0 {
            fields.push(line(
                "branch-none",
                filter.error.unwrap_or("No matches in any branch"),
            ));
            return true;
        }
        let info = if filter.results.is_some() {
            format!("{rows} of {count} branches · Open a result at its latest match.")
        } else {
            "Switching branches checks up to two recent messages. The active branch on Open WebUI stays unchanged.".into()
        };
        fields.push(KeyedView::new("branch-info", view::label(&info)));
        if rows > PER_PAGE {
            let pages = rows.div_ceil(PER_PAGE);
            fields.push(KeyedView::new(
                "branch-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(idle && page > 0)
                            .on_click(callback(Edit::Page(
                                revision.clone(),
                                page.saturating_sub(1),
                            )))
                            .content("Previous branches"),
                        TextBlock::new()
                            .text(format!("{} of {pages}", page + 1))
                            .vertical_alignment(VerticalAlignment::Center),
                        Button::new()
                            .is_enabled(idle && page + 1 < pages)
                            .on_click(callback(Edit::Page(revision.clone(), page + 1)))
                            .content("Next branches"),
                    )),
            ));
        }
        for row in page * PER_PAGE..rows.min((page + 1) * PER_PAGE) {
            let Some((index, matched)) = filter.row(revision, row) else {
                continue;
            };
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
            let sample = matched.map(str::to_owned).unwrap_or_else(|| {
                format!(
                    "{} · {}",
                    role(summary.last),
                    approval_text_preview(&summary.last.text, 132)
                )
            });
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
                    .on_click(callback(Edit::Choose(revision.clone(), row)))
                    .content(
                        StackPanel::new().spacing(3.0).children((
                            TextBlock::new()
                                .text(caption)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .text_wrapping(TextWrapping::Wrap),
                            view::label(&sample),
                        )),
                    ),
            ));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_choices_cannot_resolve_to_a_different_branch_after_typing() {
        let before = Filter::default();
        let after = Filter {
            results: Some(vec![(7, "excerpt".into())]),
            ..Default::default()
        };
        assert_eq!(before.row(&before.revision, 0), Some((0, None)));
        assert_eq!(after.row(&after.revision, 0), Some((7, Some("excerpt"))));
        assert!(after.row(&before.revision, 0).is_none());
        assert!(before.row(&after.revision, 0).is_none());
        assert!(after.row(&after.revision, 1).is_none());
    }

    #[test]
    fn previews_use_the_last_literal_match_and_keep_controls_visible() {
        let message = api::Message {
            user: true,
            text: format!("old IO[1]\r\n{}\u{202e} new io[1] 雪", "a".repeat(50)),
        };
        let result = preview(&message, &literal_search("Io[1]").unwrap()).unwrap();
        assert!(result.starts_with("You · …"));
        assert!(result.contains(r"\\u{202e} new io[1] 雪"));
        assert!(!result.contains("old"));
        assert!(preview(&message, &literal_search("io1").unwrap()).is_none());
    }
}
