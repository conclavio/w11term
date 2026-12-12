use super::*;

pub(super) fn change_navigation(
    source: String,
    index: usize,
    total: usize,
    go: impl Fn(usize) -> Message + Copy + 'static,
    context: &ViewContext<TerminalApp>,
) -> View {
    let step = |name: &'static str, glyph: &'static str, target: Option<usize>| {
        title_tools::button(name)
            .is_enabled(target.is_some())
            .on_click(context.callback(move |_| go(target.unwrap_or(index))))
            .content(FontIcon::new().glyph(glyph))
    };
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(6.0)
        .children((
            step("Previous change", "\u{e70e}", index.checked_sub(1)),
            step(
                "Next change",
                "\u{e70d}",
                (index + 1 < total).then_some(index + 1),
            ),
            TextBlock::new()
                .vertical_alignment(VerticalAlignment::Center)
                .text(format!("{} of {total} · {source}", index + 1)),
        ))
}

impl Comparison {
    pub(super) fn actions(
        &self,
        pane: u64,
        generation: u64,
        serial: u64,
        picking: bool,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let id = self.id;
        let enabled = !picking && !self.saving && !self.refreshing;
        let button = |label: &'static str, available, event: FileAction| {
            Button::new()
                .is_enabled(available)
                .padding(8.0)
                .on_click(context.callback(move |_| Message::Files(event.clone())))
                .content(label)
        };
        let refresh = if self.captured_reference().is_some() {
            button(
                "Compare again",
                enabled,
                FileAction::RefreshComparison(pane, generation, serial, id),
            )
        } else {
            View::empty()
        };
        let toggle = if self
            .compared_text()
            .is_some_and(|text| !text.difference.changes.is_empty())
        {
            let (label, index) = if self.context_index.is_some() {
                ("All changes", None)
            } else {
                ("Show context", Some(0))
            };
            button(
                label,
                enabled,
                FileAction::ChangeContext(pane, generation, serial, id, index),
            )
        } else {
            View::empty()
        };
        let row = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                refresh,
                toggle,
                button(
                    "Return to preview",
                    !picking,
                    FileAction::DismissComparison(pane, generation, serial),
                ),
            ));
        let export = if self.compared_text().is_some() {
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
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                edit,
                action(
                    "Save SSH snapshot",
                    "Snapshot",
                    !self.saving_snapshot,
                    FileAction::SavePreviewSnapshot(pane, generation, serial),
                ),
                dotfiles,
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
                ),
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
