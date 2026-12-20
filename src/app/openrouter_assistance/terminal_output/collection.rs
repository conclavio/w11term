//! Keep only the reviewed evidence, never a raw snapshot or a live row index.
//! The connection owns the run identities. A list refresh can reorder its rows.
use super::*;
use openrouter::{InputLimit, webui::terminal::RunId};

const SEPARATOR: &str = "\n\n";

struct Entry<K> {
    key: K,
    text: String,
    selected: bool,
}

fn pair<K>(entries: &[Entry<K>]) -> Option<[(usize, &str); 2]> {
    let mut selected = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.selected)
        .map(|(index, e)| (index + 1, e.text.as_str()));
    let pair = [selected.next()?, selected.next()?];
    selected.next().is_none().then_some(pair)
}

pub(super) struct Collection<K = RunId> {
    entries: Vec<Entry<K>>,
    pub(super) reviewing: bool,
    pub(super) comparison: Option<comparison::Preview>,
}

impl<K> Default for Collection<K> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            reviewing: false,
            comparison: None,
        }
    }
}

impl<K: Eq> Collection<K> {
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn contains(&self, key: &K) -> bool {
        self.entries.iter().any(|entry| &entry.key == key)
    }

    // Keeping a copy consumes the same local allowance even when unchecked.
    // Only the checked copies and the separators between them enter a draft.
    fn bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| entry.text.len())
            .sum::<usize>()
            + SEPARATOR.len() * self.entries.len().saturating_sub(1)
    }

    fn selection(&self) -> (usize, usize) {
        let mut count = 0usize;
        let mut bytes = 0;
        for entry in self.entries.iter().filter(|e| e.selected) {
            count += 1;
            bytes += entry.text.len();
        }
        (count, bytes + SEPARATOR.len() * count.saturating_sub(1))
    }

    fn select(&mut self, index: Option<usize>, selected: bool) -> bool {
        if let Some(index) = index {
            let Some(entry) = self.entries.get_mut(index) else {
                return false;
            };
            return std::mem::replace(&mut entry.selected, selected) != selected;
        }
        let mut changed = false;
        for entry in &mut self.entries {
            changed |= std::mem::replace(&mut entry.selected, selected) != selected;
        }
        changed
    }

    pub(super) fn reserved(&self) -> usize {
        self.bytes() + if self.is_empty() { 0 } else { SEPARATOR.len() }
    }

    pub(super) fn room(&self, limit: InputLimit) -> usize {
        limit.bytes().saturating_sub(self.reserved())
    }

    pub(super) fn keep(&mut self, key: K, text: String, limit: InputLimit) -> bool {
        if text.is_empty() || text.len() > self.room(limit) || self.contains(&key) {
            return false;
        }
        let selected = self.entries.iter().all(|e| e.selected);
        self.entries.push(Entry {
            key,
            text,
            selected,
        });
        true
    }

    fn swap_neighbors(&mut self, first: usize) -> bool {
        if first >= self.entries.len().saturating_sub(1) {
            return false;
        }
        self.entries.swap(first, first + 1);
        true
    }

    fn remove(&mut self, index: usize) -> bool {
        if index >= self.entries.len() {
            return false;
        }
        self.entries.remove(index);
        self.reviewing = !self.is_empty();
        true
    }

    pub(super) fn save_label(&self) -> (&'static str, bool) {
        match &self.comparison {
            Some(diff) => (
                if diff.local_files {
                    "Save diagnostic text differences…"
                } else {
                    "Save Open Terminal differences…"
                },
                diff.export_text().is_some(),
            ),
            None => (
                "Save selected Open Terminal outputs…",
                self.selection().0 > 0,
            ),
        }
    }

    pub(super) fn snapshot(&self) -> Option<(text_export::Subject, String)> {
        match &self.comparison {
            Some(diff) => Some((
                if diff.local_files {
                    text_export::Subject::DiagnosticTextDifferences
                } else {
                    text_export::Subject::OpenTerminalDifferences
                },
                diff.export_text()?.to_owned(),
            )),
            None => Some((
                text_export::Subject::OpenTerminalOutputs,
                self.selected_text()?,
            )),
        }
    }

    fn combined(&self, limit: InputLimit) -> Option<String> {
        self.selected_text()
            .filter(|text| text.len() <= limit.bytes())
    }

    fn selected_text(&self) -> Option<String> {
        let (count, bytes) = self.selection();
        if count == 0 {
            return None;
        }
        let mut text = String::with_capacity(bytes);
        for entry in self.entries.iter().filter(|e| e.selected) {
            if !text.is_empty() {
                text.push_str(SEPARATOR);
            }
            text.push_str(&entry.text);
        }
        Some(text)
    }

    fn comparison_preview(&self) -> Option<comparison::Preview> {
        Some(comparison::Preview::numbered(pair(&self.entries)?))
    }
}

impl Panel {
    pub(super) fn return_to_list(&mut self) {
        self.ticket = Arc::new(());
        self.reset_staging();
        self.finder = None;
        self.preview = None;
        self.second_file = None;
        self.collection.comparison = None;
        self.collection.reviewing = false;
    }

    pub(super) fn collection_edit(&mut self, edit: Edit, limit: InputLimit) -> Option<String> {
        if let Some(preview) = &mut self.collection.comparison {
            match edit {
                Edit::Back => {
                    self.collection.comparison = None;
                    self.ticket = Arc::new(());
                    self.reset_staging();
                }
                Edit::ComparisonQuery(query) => {
                    if preview.edit(query) {
                        self.reset_staging();
                    }
                }
                Edit::UpdateComparison(version, change) if Arc::ptr_eq(&version, &self.staging) => {
                    let (first, second) = if preview.local_files {
                        (
                            self.preview.as_ref()?.text.as_str(),
                            self.second_file.as_deref()?,
                        )
                    } else {
                        let [(_, first), (_, second)] = pair(&self.collection.entries)?;
                        (first, second)
                    };
                    if !preview.update(first, second, change) {
                        return None;
                    }
                    // Retire queued text changes alongside the old stage action.
                    self.ticket = Arc::new(());
                    self.reset_staging();
                }
                Edit::UseChanges(version) if Arc::ptr_eq(&version, &self.staging) => {
                    return preview.attachment(limit).map(str::to_owned);
                }
                _ => {}
            }
            return None;
        }
        match edit {
            Edit::Back => self.return_to_list(),
            Edit::SelectOutput(version, index, selected)
                if Arc::ptr_eq(&version, &self.staging)
                    && self.collection.select(index, selected) =>
            {
                self.reset_staging();
            }
            Edit::CompareOutputs(version)
                if Arc::ptr_eq(&version, &self.staging)
                    && let Some(preview) = self.collection.comparison_preview() =>
            {
                self.collection.comparison = Some(preview);
                self.ticket = Arc::new(());
                self.reset_staging();
            }
            Edit::SwapOutputs(version, first)
                if Arc::ptr_eq(&version, &self.staging)
                    && self.collection.swap_neighbors(first) =>
            {
                // A queued remove or attach must refer to the order the user saw.
                self.ticket = Arc::new(());
                self.reset_staging();
            }
            Edit::RemoveOutput(version, index)
                if Arc::ptr_eq(&version, &self.staging) && self.collection.remove(index) =>
            {
                self.ticket = Arc::new(());
                self.reset_staging();
            }
            Edit::UseOutputs(version) if Arc::ptr_eq(&version, &self.staging) => {
                return self.collection.combined(limit);
            }
            _ => {}
        }
        None
    }

    pub(super) fn collection_fields(
        &self,
        id: TabId,
        page: &PageState,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        header: &mut Vec<KeyedView>,
        fields: &mut Vec<KeyedView>,
    ) {
        let kept = &self.collection;
        let count = kept.entries.len();
        if let Some(preview) = &kept.comparison {
            header.push(KeyedView::new(
                "input-limit",
                page.input_limit_control(id, ctx, idle),
            ));
            header.push(KeyedView::new(
                "review-changes",
                preview.controls(self, id, page.input_limit, idle, ctx),
            ));
            if !preview.text.is_empty() {
                fields.push(KeyedView::new(
                    "changed-lines",
                    selectable_text(&preview.text, "open-terminal-changes"),
                ));
            }
            return;
        }
        if count == 0 {
            return;
        }
        let limit = page.input_limit.bytes();
        let (selected, bytes) = if kept.reviewing {
            kept.selection()
        } else {
            (count, kept.bytes())
        };
        let ticket = self.ticket.clone();
        let version = self.staging.clone();
        let summary = if kept.reviewing {
            format!("{selected} of {count} selected · {bytes} of {limit} bytes")
        } else {
            format!("Kept outputs · {count} · {bytes} of {limit} bytes")
        };
        if self.preview.is_some() {
            header.push(line(
                "kept-outputs",
                format!(
                    "{summary} · {} bytes available for this run{}",
                    kept.room(page.input_limit),
                    if kept.entries.iter().all(|entry| entry.selected) {
                        ""
                    } else {
                        " · New copies start unchecked"
                    }
                ),
            ));
            return;
        }
        let compare = if kept.reviewing && count >= 2 {
            let ticket = ticket.clone();
            let version = version.clone();
            Button::new()
                .grid_column(1)
                .is_enabled(idle && selected == 2)
                .on_click(ctx.callback(move |_| {
                    event(id, ticket.clone(), Edit::CompareOutputs(version.clone()))
                }))
                .content("Compare outputs")
                .tooltip_with(title_tools::below("Select two outputs to compare"))
        } else {
            View::empty()
        };
        header.push(KeyedView::new(
            "collection",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .text(summary)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    compare,
                    Button::new()
                        .grid_column(2)
                        .is_enabled(idle && (!kept.reviewing || (selected > 0 && bytes <= limit)))
                        .on_click(ctx.callback({
                            let reviewing = kept.reviewing;
                            move |_| {
                                event(
                                    id,
                                    ticket.clone(),
                                    if reviewing {
                                        Edit::UseOutputs(version.clone())
                                    } else {
                                        Edit::ReviewOutputs
                                    },
                                )
                            }
                        }))
                        .content(if kept.reviewing && selected < count {
                            "Use selected outputs"
                        } else if kept.reviewing {
                            "Use kept outputs"
                        } else {
                            "Review kept outputs"
                        }),
                )),
        ));
        if bytes > limit {
            header.push(line(
                "over-limit",
                if kept.reviewing {
                    "Uncheck an output or raise the limit to use the selection. You can still compare two outputs."
                } else {
                    "Review your kept outputs to select fewer, or raise the input limit."
                },
            ));
        }
        if !kept.reviewing {
            return;
        }
        header.push(KeyedView::new(
            "input-limit",
            page.input_limit_control(id, ctx, idle),
        ));
        let destination = match page.quote_target() {
            Some(target) => format!("Add checked outputs to your {target} in the order shown."),
            None => "Start a new analysis with the checked outputs in the order shown. Earlier edits stay in Recent analyses.".into(),
        };
        let choose = if count > 2 {
            let ticket = self.ticket.clone();
            let version = self.staging.clone();
            let all = selected == 0;
            let label = if all {
                "Select all kept outputs"
            } else {
                "Clear output selection"
            };
            title_tools::button(label)
                .grid_column(1)
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| {
                    event(
                        id,
                        ticket.clone(),
                        Edit::SelectOutput(version.clone(), None, all),
                    )
                }))
                .content(FontIcon::new().glyph(if all { "\u{e8b3}" } else { "\u{e894}" }))
                .tooltip_with(title_tools::below(label))
        } else {
            View::empty()
        };
        fields.push(KeyedView::new(
            "destination",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .text(if count > 2 {
                            format!("{destination} Select two to compare.")
                        } else {
                            destination
                        })
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    choose,
                )),
        ));
        for (i, entry) in kept.entries.iter().enumerate() {
            let text = &entry.text;
            let ticket = self.ticket.clone();
            let version = self.staging.clone();
            let n = i + 1;
            let remove = format!("Remove kept output {n}");
            let move_button = |up: bool| -> View {
                if count < 2 {
                    return View::empty();
                }
                let direction = if up { "up" } else { "down" };
                let label = format!("Move kept output {n} {direction}");
                let ticket = self.ticket.clone();
                let version = self.staging.clone();
                let first = if up {
                    i.checked_sub(1)
                } else {
                    (n < count).then_some(i)
                };
                title_tools::button(&label)
                    .grid_column(if up { 1 } else { 2 })
                    .is_enabled(idle && first.is_some())
                    .on_click(ctx.callback(move |_| {
                        first.map_or(Message::ControlIdle, |index| {
                            event(
                                id,
                                ticket.clone(),
                                Edit::SwapOutputs(version.clone(), index),
                            )
                        })
                    }))
                    .content(FontIcon::new().glyph(if up { "\u{e74a}" } else { "\u{e74b}" }))
                    .tooltip_with(title_tools::below(label))
            };
            fields.push(KeyedView::new(
                format!("kept-heading-{n}"),
                Grid::new()
                    .columns([
                        GridLength::STAR,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .children((
                        CheckBox::new()
                            .automation_name(format!("Include kept output {n}"))
                            .is_enabled(idle)
                            .is_checked(entry.selected)
                            .on_is_checked_changed(ctx.callback({
                                let ticket = ticket.clone();
                                let version = version.clone();
                                move |selected| {
                                    event(
                                        id,
                                        ticket.clone(),
                                        Edit::SelectOutput(version.clone(), Some(i), selected),
                                    )
                                }
                            }))
                            .content(format!("Output {n} · {} bytes", text.len())),
                        move_button(true),
                        move_button(false),
                        title_tools::button(&remove)
                            .grid_column(3)
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| {
                                event(id, ticket.clone(), Edit::RemoveOutput(version.clone(), i))
                            }))
                            .content(FontIcon::new().glyph("\u{e74d}"))
                            .tooltip_with(title_tools::below(remove)),
                    )),
            ));
            fields.push(KeyedView::new(
                format!("kept-text-{n}"),
                selectable_text(text, ""),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reviewed_outputs_in_order_with_exact_separators_and_no_duplicate_runs() {
        let mut kept = Collection::default();
        let limit = InputLimit::CHOICES[0];
        assert!(kept.combined(limit).is_none());
        assert!(kept.keep(8, "redacted".into(), limit));
        assert!(!kept.keep(8, "unreviewed replacement".into(), limit));
        assert!(kept.keep(2, "redacted".into(), limit));
        assert!(kept.keep(6, "雪".into(), limit));
        assert_eq!(kept.combined(limit).unwrap(), "redacted\n\nredacted\n\n雪");
        assert!(kept.remove(1));
        assert!(!kept.remove(2));
        assert!(kept.keep(2, "changed".into(), limit));
        assert_eq!(kept.combined(limit).unwrap(), "redacted\n\n雪\n\nchanged");
        let room = kept.room(limit);
        assert!(!kept.keep(10, "x".repeat(room + 1), limit));
        assert!(kept.keep(10, "x".repeat(room), limit));
        assert_eq!(kept.combined(limit).unwrap().len(), limit.bytes());
        assert_eq!(kept.room(limit), 0);
    }

    #[test]
    fn reordering_moves_the_identity_with_the_text_and_preserves_the_allowance() {
        let mut kept = Collection::default();
        let limit = InputLimit::CHOICES[0];
        assert!(!kept.swap_neighbors(0));
        assert!(kept.keep(4, "latest".into(), limit));
        assert!(!kept.swap_neighbors(0));
        assert!(kept.keep(8, "baseline".into(), limit));
        assert!(kept.keep(9, "other".into(), limit));
        let room = kept.room(limit);
        assert!(!kept.swap_neighbors(usize::MAX));
        assert!(!kept.swap_neighbors(2));
        assert!(kept.swap_neighbors(0));
        assert_eq!(kept.room(limit), room);
        assert_eq!(kept.combined(limit).unwrap(), "baseline\n\nlatest\n\nother");
        assert!(kept.remove(1));
        assert!(!kept.contains(&4));
        assert!(kept.contains(&8));
    }

    #[test]
    fn non_adjacent_comparison_follows_the_checked_copies_and_their_current_numbers() {
        let limit = InputLimit::default();
        let mut kept = Collection::default();
        for (key, text) in [(1, "old"), (2, "private"), (3, "new")] {
            assert!(kept.keep(key, text.into(), limit));
        }
        assert!(kept.comparison_preview().is_none());
        assert!(kept.select(Some(1), false));
        assert!(!kept.select(Some(1), false));
        assert!(!kept.select(Some(3), true));
        assert_eq!(kept.selection(), (2, 8));
        assert_eq!(kept.combined(limit).as_deref(), Some("old\n\nnew"));
        let mut diff = kept.comparison_preview().unwrap();
        assert!(diff.text.contains("− output 1 · + output 3"));
        assert!(!diff.text.contains("private"));
        let [(_, left), (_, right)] = pair(&kept.entries).unwrap();
        assert!(diff.update(left, right, ComparisonEdit::Swap));
        assert!(diff.text.contains("− output 3 · + output 1"));
        assert!(kept.swap_neighbors(0));
        assert!(
            kept.comparison_preview()
                .unwrap()
                .text
                .contains("− output 2 · + output 3")
        );
        assert_eq!(kept.combined(limit).as_deref(), Some("old\n\nnew"));
        assert!(kept.remove(1));
        assert!(kept.comparison_preview().is_none());
        assert_eq!(kept.combined(limit).as_deref(), Some("new"));
    }

    #[test]
    fn unchecked_outputs_keep_their_space_but_do_not_enter_a_smaller_draft() {
        let large = InputLimit::default();
        let small = InputLimit::CHOICES[0];
        let mut kept = Collection::default();
        assert!(kept.keep(1, "x".repeat(small.bytes()), large));
        assert!(kept.keep(2, "雪".into(), large));
        let remaining = kept.room(large);
        assert!(kept.select(Some(0), false));
        assert_eq!(kept.room(large), remaining);
        assert_eq!(kept.selection(), (1, 3));
        assert_eq!(kept.combined(small).as_deref(), Some("雪"));
        assert!(kept.keep(3, "next".into(), large));
        assert_eq!(kept.combined(small).as_deref(), Some("雪"));
        assert!(kept.select(None, false));
        assert_eq!(kept.selection(), (0, 0));
        assert!(kept.combined(large).is_none());
        assert!(kept.select(None, true));
        assert!(!kept.select(None, true));
        assert!(kept.combined(small).is_none());
        assert!(kept.combined(large).unwrap().ends_with("\n\n雪\n\nnext"));
    }

    #[test]
    fn save_freezes_checked_copies_in_display_order_and_never_falls_back_from_a_diff() {
        let mut kept = Collection::default();
        let limit = InputLimit::default();
        for (n, text) in ["one", "private", "雪"].into_iter().enumerate() {
            assert!(kept.keep(n, text.into(), limit));
        }
        assert!(kept.select(Some(1), false));
        assert!(kept.swap_neighbors(1));
        assert!(kept.swap_neighbors(0));
        let (subject, text) = kept.snapshot().unwrap();
        assert!(matches!(subject, text_export::Subject::OpenTerminalOutputs));
        kept.comparison = kept.comparison_preview();
        assert!(kept.comparison.as_mut().unwrap().edit("pending".into()));
        assert!(!kept.save_label().1);
        assert!(kept.snapshot().is_none());
        kept.comparison = Some(comparison::Preview::default());
        assert!(kept.snapshot().is_none());
        kept.comparison = None;
        assert!(kept.select(None, false));
        assert!(kept.snapshot().is_none());
        assert_eq!(text, "雪\n\none");
    }

    #[test]
    fn unchanged_comparison_saves_only_its_result_and_rejects_stale_clicks() {
        let mut panel = Panel::default();
        panel.collection.reviewing = true;
        let diff = comparison::Preview::numbered([(1, "private"), (2, "private")]);
        assert!(diff.attachment(InputLimit::default()).is_none());
        panel.collection.comparison = Some(diff);
        let owner = panel.ticket.clone();
        let version = panel.staging.clone();
        let limit = InputLimit::default();
        let (subject, text) = panel.save_snapshot(&owner, &version, limit).unwrap();
        assert!(matches!(
            subject,
            text_export::Subject::OpenTerminalDifferences
        ));
        assert_eq!(text, "The two kept outputs are identical.");
        assert!(
            panel
                .save_snapshot(&Arc::new(()), &version, limit)
                .is_none()
        );
        panel.reset_staging();
        assert!(panel.save_snapshot(&owner, &version, limit).is_none());
        panel.return_to_list();
        assert!(
            panel
                .save_snapshot(&panel.ticket, &panel.staging, limit)
                .is_none()
        );
    }

    #[test]
    fn lowering_the_allowance_never_clips_the_reviewed_snapshots() {
        let mut kept = Collection::default();
        let limit = InputLimit::CHOICES[0];
        let large = InputLimit::default();
        let text = "x".repeat(limit.bytes());
        assert!(kept.keep(1, text.clone(), large));
        assert!(kept.keep(2, "end".into(), large));
        assert!(kept.combined(limit).is_none());
        assert_eq!(kept.combined(large).unwrap(), format!("{text}\n\nend"));
        assert_eq!(kept.snapshot().unwrap().1, format!("{text}\n\nend"));
        assert!(kept.remove(1));
        assert_eq!(kept.combined(limit).unwrap(), text);
        assert!(kept.remove(0));
        assert!(!kept.reviewing);
    }
}
