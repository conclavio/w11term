//! Keep only the reviewed evidence, never a raw snapshot or a live row index.
//! The connection owns the run identities. A list refresh can reorder its rows.
use super::*;
use openrouter::{InputLimit, webui::terminal::RunId};

const SEPARATOR: &str = "\n\n";

pub(super) struct Collection<K = RunId> {
    entries: Vec<(K, String)>,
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
        self.entries.iter().any(|(id, _)| id == key)
    }

    fn bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|(_, text)| text.len())
            .sum::<usize>()
            + SEPARATOR.len() * self.entries.len().saturating_sub(1)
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
        self.entries.push((key, text));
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

    fn combined(&self, limit: InputLimit) -> Option<String> {
        if self.is_empty() || self.bytes() > limit.bytes() {
            return None;
        }
        let mut text = String::with_capacity(self.bytes());
        for (_, part) in &self.entries {
            if !text.is_empty() {
                text.push_str(SEPARATOR);
            }
            text.push_str(part);
        }
        Some(text)
    }

    fn comparison_preview(&self) -> Option<comparison::Preview> {
        let [(_, first), (_, second)] = self.entries.as_slice() else {
            return None;
        };
        Some(comparison::Preview::new(first, second))
    }
}

impl Panel {
    pub(super) fn return_to_list(&mut self) {
        self.ticket = Arc::new(());
        self.reset_staging();
        self.finder = None;
        self.preview = None;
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
                    let [(_, first), (_, second)] = self.collection.entries.as_slice() else {
                        return None;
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
        if count == 0 {
            return;
        }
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
        let limit = page.input_limit.bytes();
        let bytes = kept.bytes();
        let ticket = self.ticket.clone();
        let version = self.staging.clone();
        let summary = format!("Kept outputs · {count} · {bytes} of {limit} bytes");
        if self.preview.is_some() {
            header.push(line(
                "kept-outputs",
                format!(
                    "{summary} · {} bytes available for this run",
                    kept.room(page.input_limit)
                ),
            ));
            return;
        }
        let compare = if kept.reviewing && count == 2 {
            let ticket = ticket.clone();
            let version = version.clone();
            Button::new()
                .grid_column(1)
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| {
                    event(id, ticket.clone(), Edit::CompareOutputs(version.clone()))
                }))
                .content("Compare outputs")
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
                        .is_enabled(idle && (!kept.reviewing || bytes <= limit))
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
                        .content(if kept.reviewing {
                            "Use kept outputs"
                        } else {
                            "Review kept outputs"
                        }),
                )),
        ));
        if bytes > limit {
            header.push(line(
                "over-limit",
                "Raise the input limit or remove a kept output. Your collection is unchanged.",
            ));
        }
        if !kept.reviewing {
            return;
        }
        header.push(KeyedView::new(
            "input-limit",
            page.input_limit_control(id, ctx, idle),
        ));
        fields.push(line("destination", match page.quote_target() {
            Some(target) => format!("Attach these outputs to your {target} in the order shown, separated by a blank line."),
            None => "Start a new analysis with these outputs in the order shown, separated by a blank line. Your previous edits stay in Recent analyses.".into(),
        }));
        for (i, (_, text)) in kept.entries.iter().enumerate() {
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
                        TextBlock::new()
                            .text(format!("Output {n} · {} bytes", text.len()))
                            .font_weight(FontWeight::SEMI_BOLD)
                            .vertical_alignment(VerticalAlignment::Center),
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
    fn lowering_the_allowance_never_clips_the_reviewed_snapshots() {
        let mut kept = Collection::default();
        let limit = InputLimit::CHOICES[0];
        let large = InputLimit::default();
        let text = "x".repeat(limit.bytes());
        assert!(kept.keep(1, text.clone(), large));
        assert!(kept.keep(2, "end".into(), large));
        assert!(kept.combined(limit).is_none());
        assert_eq!(kept.combined(large).unwrap(), format!("{text}\n\nend"));
        assert!(kept.remove(1));
        assert_eq!(kept.combined(limit).unwrap(), text);
        assert!(kept.remove(0));
        assert!(!kept.reviewing);
    }
}
