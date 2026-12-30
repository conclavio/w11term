//! Only a single new reading is staged. Its numeric locator stays in the
//! completed turn so discarded replies cannot supply live links.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) struct Selection {
    pub(in crate::app) scope: Scope,
    pub(in crate::app) index: usize,
    pub(in crate::app) interval: Option<usize>,
}

#[derive(Clone)]
pub(in crate::app::openrouter_assistance) struct Extra {
    pub(super) selection: Selection,
    pub(super) number: usize,
    digest: [u8; 32],
    pub(super) approved: bool,
}

impl Extra {
    fn capture(selection: Selection, number: usize, metric: &str) -> (Self, String) {
        let line = format!("[triage-extra:{number}] {metric}");
        let digest = Sha256::digest(line.as_bytes()).into();
        (
            Self {
                selection,
                number,
                digest,
                approved: false,
            },
            line,
        )
    }
}

impl Source {
    pub(in crate::app::openrouter_assistance) fn approve(&mut self, extra: &mut Extra, text: &str) {
        self.last_extra = extra.number;
        if self.columns {
            extra.approved = extra.digest == table_digest(text);
            return;
        }
        let tag = format!("[triage-extra:{}]", extra.number);
        let mut lines = text
            .split(['\r', '\n'])
            .filter(|line| line.starts_with(&tag));
        extra.approved = lines
            .next()
            .is_some_and(|line| extra.digest == <[u8; 32]>::from(Sha256::digest(line.as_bytes())))
            && lines.next().is_none();
    }

    fn includes(&self, selection: Selection) -> bool {
        self.scope == selection.scope
            && self
                .rows
                .iter()
                .any(|row| row.index == selection.index && row.interval == selection.interval)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    selection: Selection,
    number: usize,
    columns: bool,
}

impl Target {
    pub(in crate::app::openrouter_assistance) fn button(
        self,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let label = match (self.selection.interval, self.selection.scope) {
            (None, _) => "Attach selected triage change",
            (Some(_), Scope::Processes) => "Attach selected process interval",
            (Some(_), _) => "Attach selected measurement interval",
        };
        KeyedView::new(
            "attach-triage-change",
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| message(Action::AttachTriageChange(self))))
                .content(label),
        )
    }
}

impl PageState {
    pub(super) fn triage_extras(&self) -> impl Iterator<Item = &Extra> {
        self.turns.iter().filter_map(|turn| match &turn.output {
            Some(CapturedOutput::TriageChange(extra)) => Some(extra),
            _ => None,
        })
    }
}

impl TerminalApp {
    pub(in crate::app) fn can_review_triage_columns(&self) -> bool {
        !self.tabs.entries().iter().any(|tab| {
            matches!(&tab.value.page, Page::OpenRouter(page)
                if page.pending.is_some()
                || (self.tabs.active_id() == Some(tab.id) && page.linked_pair(self).is_some()))
        })
    }

    pub(in crate::app) fn triage_column_attachment(
        &self,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let target = self.change_target(true)?;
        Some(
            title_tools::button("Attach compared columns to follow-up")
                .grid_column(1)
                .on_click(ctx.callback(move |_| message(Action::AttachTriageChange(target))))
                .content(FontIcon::new().glyph("\u{e723}"))
                .tooltip_with(title_tools::below(
                    "Attach only these paired numeric measurements and changes to your follow-up",
                )),
        )
    }

    pub(in crate::app::openrouter_assistance) fn triage_change_target(&self) -> Option<Target> {
        self.change_target(false)
    }

    fn change_target(&self, columns: bool) -> Option<Target> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        if !page.can_attach() {
            return None;
        }
        let source = page.linked_pair(self)?;
        let selection = self.triage.selected_change()?;
        if source.columns != columns {
            return None;
        }
        if source.includes(selection)
            || page.triage_extras().any(|item| item.selection == selection)
        {
            return None;
        }
        Some(Target {
            tab: self.tabs.active_id()?,
            sequence: page.sequence,
            turns: page.turns.len(),
            selection,
            number: source.last_extra.checked_add(1)?,
            columns,
        })
    }

    pub(in crate::app::openrouter_assistance) fn attach_triage_change(&mut self, target: Target) {
        if self.change_target(target.columns) == Some(target)
            && let Some(metric) = (if target.columns {
                self.triage.column_measurements(target.selection)
            } else {
                self.triage.change_metric(target.selection)
            })
            && let Some(page) = self.openrouter_page(target.tab)
        {
            let (extra, triage_change) = Extra::capture(target.selection, target.number, &metric);
            page.stage_excerpt(Attachment::TriageChange { triage_change });
            page.staged_output = Some(CapturedOutput::TriageChange(extra));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deleted_or_edited_attachments_never_recycle_or_create_links() {
        let mut source = Source::new(&Arc::new(()), false, Scope::Processes);
        let selection = Selection {
            scope: Scope::Disks,
            index: 0,
            interval: None,
        };
        let (mut extra, line) = Extra::capture(selection, 1, "Before 88% · After 34%");
        source.approve(&mut extra, &line.replace("88%", "redacted"));
        assert!(!extra.approved && source.last_extra == 1);
        source.approve(&mut extra, &format!("{line}\r\n{line}"));
        assert!(!extra.approved);
        source.approve(&mut extra, &line);
        assert!(extra.approved);
        let mut preview = String::new();
        source.append(&mut preview, 0, None, "Peak");
        assert!(!source.includes(selection));
        assert!(source.includes(Selection {
            scope: Scope::Processes,
            ..selection
        }));
        assert!(!source.includes(Selection {
            scope: Scope::Processes,
            interval: Some(1),
            ..selection
        }));
    }

    #[test]
    fn a_follow_up_table_cannot_keep_a_link_after_an_edit() {
        let (_, mut source) =
            Source::columns(&Arc::new(()), false, Scope::Cpus, 0, None, "Summary\nCPU").unwrap();
        let selection = Selection {
            scope: Scope::Cpus,
            index: 1,
            interval: Some(2),
        };
        let (mut extra, text) =
            Extra::capture(selection, 1, "Interval 2\n| %usr | 5 | 6 | +1 pp |");
        source.approve(&mut extra, &text.replace('\n', "\r\n"));
        assert!(extra.approved);
        source.approve(&mut extra, &text.replace("+1", "+2"));
        assert!(!extra.approved);
    }
}
