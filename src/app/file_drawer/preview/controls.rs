use super::*;

impl Comparison {
    pub(super) fn actions(
        &self,
        pane: u64,
        files: &FileDrawer,
        serial: u64,
        review: View,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let id = self.id;
        let generation = files.generation;
        let picking = files.picking.is_some();
        let enabled = !picking && !self.saving && self.refresh.is_none();
        let button = |label: &'static str, available, event: FileAction| {
            Button::new()
                .is_enabled(available)
                .padding(8.0)
                .on_click(context.callback(move |_| Message::Files(event.clone())))
                .content(label)
        };
        let refresh = if self.compared_text().is_some() && self.captured_reference().is_some() {
            button(
                "Compare again",
                enabled,
                FileAction::RefreshComparison(pane, generation, serial, ComparisonRead::Again(id)),
            )
        } else {
            View::empty()
        };
        let since_last = if self.can_advance() {
            button(
                "Since last read",
                enabled,
                FileAction::RefreshComparison(
                    pane,
                    generation,
                    serial,
                    ComparisonRead::SinceLastRead(id),
                ),
            )
        } else {
            View::empty()
        };
        let row = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                refresh,
                since_last,
                button(
                    "Return to preview",
                    !picking,
                    FileAction::DismissComparison(pane, generation, serial, id),
                ),
                review,
            ));
        let export = if self.compared_text().is_some() {
            let draft = if let Some(source) = files.comparison_draft(serial, id) {
                // Reactor does not support tooltips inside a ContentDialog.
                Button::new()
                    .padding(8.0)
                    .automation_name(source.label)
                    .automation_help_text(
                        "Open the entire file in an unsaved draft for this remote path",
                    )
                    .on_click(context.callback(move |_| {
                        Message::Files(FileAction::DraftComparison(pane, generation, serial, id))
                    }))
                    .content("Edit copy")
            } else {
                View::empty()
            };
            let save = |label, kind| {
                button(
                    label,
                    enabled,
                    FileAction::PreviewComparisonExport(
                        pane,
                        generation,
                        serial,
                        ExportAction::Save(id, kind),
                    ),
                )
            };
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children((
                    save(
                        "Save full differences…",
                        comparison_export::Format::TextReport,
                    ),
                    save(
                        "Save reopenable comparison…",
                        comparison_export::Format::Archive,
                    ),
                    draft,
                ))
        } else {
            View::empty()
        };
        StackPanel::new().spacing(6.0).children((row, export))
    }
}

impl EntryPreview {
    pub(super) fn document_actions(
        &self,
        pane: u64,
        files: &FileDrawer,
        named_profile: bool,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let serial = self.serial;
        let generation = files.generation;
        let action = |name: &'static str, label: &'static str, enabled, event: FileAction| {
            Button::new()
                .automation_name(name)
                .style(if matches!(event, FileAction::StartTextEditor(..)) {
                    ButtonStyle::Accent
                } else {
                    ButtonStyle::Subtle
                })
                .padding(8.0)
                .is_enabled(enabled && files.picking.is_none())
                .on_click(context.callback(move |_| Message::Files(event.clone())))
                .content(label)
        };
        if let Some(target) = self.view.question {
            let choose = |label, choice| {
                action(
                    label,
                    label,
                    true,
                    FileAction::ReviewPreview(
                        pane,
                        generation,
                        serial,
                        self.view.revision.clone(),
                        choice,
                    ),
                )
            };
            return analysis::choices(target, choose);
        }
        let analyze = |label| {
            action(
                label,
                "Analyze…",
                true,
                FileAction::ReviewPreview(
                    pane,
                    generation,
                    serial,
                    self.view.revision.clone(),
                    ReviewChoice::Ask,
                ),
            )
        };
        if let Some(comparison) = &self.comparison {
            let review = if !self.saving_snapshot
                && comparison
                    .reviewable()
                    .is_some_and(|s| s.can_analyze(&comparison.review))
            {
                analyze("Analyze displayed differences…")
            } else {
                View::empty()
            };
            return comparison.actions(pane, files, serial, review, context);
        }
        let revision = self.view.revision.clone();
        let back = if self.source_visit.is_some() {
            self.comparison_source_button(pane, files, context)
        } else {
            View::empty()
        };
        let check = title_tools::button("Check for changes")
            .automation_help_text("Compare the entire preview with a fresh read of this file")
            .is_enabled(files.picking.is_none() && !self.saving_snapshot)
            .on_click(context.callback(move |_| {
                Message::Files(FileAction::RefreshComparison(
                    pane,
                    generation,
                    serial,
                    ComparisonRead::Check(revision.clone()),
                ))
            }))
            .content(FontIcon::new().glyph("\u{e72c}"));
        let edit = if files.editor.is_none() {
            action(
                "Edit",
                "Edit",
                true,
                FileAction::StartTextEditor(pane, generation, serial),
            )
        } else {
            View::empty()
        };
        let dotfiles = if named_profile && self.dotfile_text().is_some() {
            action(
                "Use in dotfiles editor",
                "Dotfiles",
                true,
                FileAction::UseDotfilePreview(pane, generation, serial),
            )
        } else {
            View::empty()
        };
        let review = if self.analysis_text().is_some() {
            let label = if self.current_matches().is_some() && !self.full_text {
                "Review displayed lines in analysis…"
            } else {
                "Review full text in analysis…"
            };
            analyze(label)
        } else {
            View::empty()
        };
        let local = if self.source_visit.is_some() {
            View::empty()
        } else {
            action(
                "Compare with local file…",
                "Local diff…",
                true,
                FileAction::Pick(
                    pane,
                    generation,
                    files.listing_revision,
                    TransferPicker::ComparePreview(serial),
                ),
            )
        };
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                back,
                edit,
                action(
                    "Save SSH snapshot",
                    "Snapshot",
                    !self.saving_snapshot,
                    FileAction::SavePreviewSnapshot(pane, generation, serial),
                ),
                dotfiles,
                if self.source_visit.is_some() {
                    View::empty()
                } else {
                    check
                },
                local,
                review,
            ))
    }

    pub(super) fn reference_rows(
        &self,
        pane: u64,
        files: &FileDrawer,
        window: Option<&Arc<WindowReference>>,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let serial = self.serial;
        let generation = files.generation;
        let button = |label: &'static str, name: &'static str, action: ReferenceAction| {
            Button::new()
                .automation_name(name)
                .is_enabled(files.picking.is_none())
                .style(ButtonStyle::Subtle)
                .padding(8.0)
                .on_click(context.callback(move |_| {
                    Message::Files(FileAction::TextReference(pane, generation, action.clone()))
                }))
                .content(label)
        };
        let row = |label: &'static str, set: View, compare: View, clear: View| {
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text(label)
                        .vertical_alignment(VerticalAlignment::Center),
                    Border::new().grid_column(1).content(
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(4.0)
                            .children((set, compare, clear)),
                    ),
                ))
        };
        let details = |name, path: &str| {
            TextBlock::new()
                .automation_name(format!("{name}  {path}"))
                .text(path)
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true)
                .into()
        };
        let empty = || (View::empty(), View::empty(), View::empty());
        let (pane_compare, pane_clear, pane_path) =
            files
                .text_reference
                .as_ref()
                .map_or_else(empty, |reference| {
                    (
                        button(
                            "Compare",
                            "Compare with reference",
                            ReferenceAction::Compare(serial, reference.id),
                        ),
                        button(
                            "Clear",
                            "Clear pane reference",
                            ReferenceAction::ClearFromPreview(serial, reference.id),
                        ),
                        details("Pane reference", &reference.path),
                    )
                });
        let (window_compare, window_clear, window_path) = window.map_or_else(empty, |reference| {
            (
                button(
                    "Compare",
                    "Compare with window reference",
                    ReferenceAction::CompareWindow(serial, Arc::downgrade(reference)),
                ),
                button(
                    "Clear",
                    "Clear window reference",
                    ReferenceAction::ClearWindow(Arc::downgrade(reference)),
                ),
                details("Window reference", &reference.label),
            )
        });
        StackPanel::new().children((
            row(
                "Pane reference",
                button(
                    "Set",
                    "Set as comparison reference",
                    ReferenceAction::Set(serial),
                ),
                pane_compare,
                pane_clear,
            ),
            pane_path,
            row(
                "Window reference",
                button(
                    "Set",
                    "Set as window reference",
                    ReferenceAction::SetWindow(serial),
                ),
                window_compare,
                window_clear,
            ),
            window_path,
        ))
    }
}
