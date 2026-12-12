use super::*;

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
