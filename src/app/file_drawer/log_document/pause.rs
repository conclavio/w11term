//! A one-shot local watch on completed rows of the SFTP capture.
use super::*;

#[derive(Default)]
pub(super) struct Watch {
    ticket: Arc<()>,
    pub(super) rule: Option<Arc<Rule>>,
    error: Option<String>,
}

pub(super) struct Rule {
    pattern: regex::Regex,
    timestamps: TimestampFormat,
    cancel: TransferCancel,
}

pub(super) struct Outcome {
    rule: Arc<Rule>,
    page: Result<Arc<Page>, String>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(rule) = &self.rule {
            rule.cancel.cancel();
        }
    }
}

impl Watch {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn toggle(&mut self, ticket: &Arc<()>, query: &Query, timestamps: TimestampFormat) {
        if !Arc::ptr_eq(&self.ticket, ticket) {
            return;
        }
        let armed = self.rule.is_some();
        self.clear();
        if !armed {
            match query.compile() {
                Ok(pattern) => {
                    self.rule = Some(Arc::new(Rule {
                        pattern,
                        timestamps,
                        cancel: TransferCancel::default(),
                    }))
                }
                Err(error) => self.error = Some(format!("Invalid log search. {error}")),
            }
        }
    }

    pub(super) fn label(&self) -> &str {
        if self.rule.is_some() {
            "Following until the next match"
        } else {
            self.error
                .as_deref()
                .unwrap_or("Read-only · Find searches the captured text")
        }
    }
}

impl Document {
    pub(super) fn query_view(
        &self,
        query: &str,
        following: bool,
        ready: bool,
        context: &ViewContext<TerminalApp>,
        dispatch: impl Fn(Action) -> Message + Copy + 'static,
    ) -> View {
        let mut controls = vec![KeyedView::new(
            "text",
            TextBox::new()
                .automation_name("Find in log snapshot")
                .min_width(0.0)
                .automation_id(crate::input::FILE_LOG_QUERY_TAG)
                .placeholder_text("Find in log snapshot")
                .text(query)
                .on_text_changed(context.callback(move |value| dispatch(Action::Query(value)))),
        )];
        if following {
            // The modal dialog cannot host a Reactor tooltip attachment.
            let armed = self.pause.rule.is_some();
            let label = if armed {
                "Cancel pause on match"
            } else {
                "Pause on next match"
            };
            let ticket = self.pause.ticket.clone();
            controls.push(KeyedView::new(
                "pause",
                Button::new()
                    .grid_column(1)
                    .is_enabled(armed || (ready && !query.is_empty()))
                    .on_click(
                        context.callback(move |_| dispatch(Action::TogglePause(ticket.clone()))),
                    )
                    .content(label),
            ));
        }
        controls.push(KeyedView::new(
            "find",
            Button::new()
                .grid_column(2)
                .is_enabled(ready && !query.is_empty())
                .on_click(context.callback(move |_| dispatch(Action::Find { previous: false })))
                .content("Find"),
        ));
        controls.push(KeyedView::new(
            "star",
            self.library
                .button(3, context, move |a| dispatch(Action::Library(a))),
        ));
        Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(4.0)
            .keyed_children(controls)
    }
}

impl Rule {
    pub(super) fn check(self: Arc<Self>, index: &Index, first: usize) -> Option<Outcome> {
        let page =
            match index.first_complete_match(first, &self.pattern, self.timestamps, &self.cancel) {
                Ok(None) => return None,
                Ok(Some(line)) => index
                    .matched_page(line, &self.pattern, self.timestamps, &self.cancel)
                    .map(Arc::new),
                Err(error) => Err(error),
            };
        Some(Outcome {
            rule: self,
            page: report(page),
        })
    }
}

impl Document {
    pub(super) fn apply_pause(&mut self, outcome: &Outcome) -> Option<usize> {
        if !self.following
            || !self
                .pause
                .rule
                .as_ref()
                .is_some_and(|rule| Arc::ptr_eq(rule, &outcome.rule))
        {
            return None;
        }
        // Accepting an append still advances the snapshot even if the
        // separate watch failed. Never re-append a committed suffix.
        match &outcome.page {
            Ok(page) => {
                self.pause_follow();
                self.page = Some(page.clone());
                self.selected_line = None;
                self.active_query = Some(self.query.clone());
                let number = page.matched.map(|line| line + 1);
                self.status = number.map(|line| format!("Paused on match · line {line}"));
                number
            }
            Err(error) => {
                self.pause.clear();
                self.pause.error = Some(format!("Could not check for a match. {error}"));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn arm(doc: &mut Document) {
        let ticket = doc.pause.ticket.clone();
        doc.pause.toggle(&ticket, &doc.query, doc.timestamps);
    }

    #[test]
    fn only_the_current_rule_can_pause_and_the_result_is_navigable() -> Result<()> {
        let (mut doc, _) = Document::open("server.log".into(), LogStart::Page(None));
        doc.following = true;
        doc.working = false;
        doc.query.text = "^ready$".into();
        doc.query.regex = true;
        let mut file = tempfile::tempfile()?;
        file.write_all(b"READY\nno\nREADY\nready\n")?;
        let index = Index::build(Arc::new(file), &TransferCancel::default())?;
        arm(&mut doc);
        let first = doc.pause.rule.clone().unwrap();
        let stale = first.clone().check(&index, 1).unwrap();
        arm(&mut doc);
        assert!(first.cancel.is_cancelled());
        arm(&mut doc);
        assert_eq!(doc.apply_pause(&stale), None);
        assert!(doc.following);
        let outcome = doc.pause.rule.clone().unwrap().check(&index, 1).unwrap();
        assert_eq!(doc.apply_pause(&outcome), Some(3));
        assert_eq!(doc.apply_pause(&outcome), None);
        assert!(!doc.following);
        assert!(doc.has_current_match());
        let (number, text) = doc.copyable_entry().unwrap();
        assert_eq!((number.get(), text), (3, "READY"));
        assert!(doc.pause.rule.is_none());
        Ok(())
    }

    #[test]
    fn invalid_or_stale_actions_do_not_arm_a_rule() {
        let (mut doc, _) = Document::open("server.log".into(), LogStart::Page(None));
        doc.query.regex = true;
        doc.query.text = "(".into();
        let ticket = doc.pause.ticket.clone();
        arm(&mut doc);
        assert!(doc.pause.rule.is_none());
        assert!(doc.pause.label().starts_with("Invalid log search"));
        doc.query.text = "ready".into();
        doc.pause.toggle(&ticket, &doc.query, doc.timestamps);
        assert!(doc.pause.rule.is_none());
        arm(&mut doc);
        assert!(doc.pause.rule.is_some());
    }
}
