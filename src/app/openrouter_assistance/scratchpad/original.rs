//! Inspect the live OSC 133 output beside a local edit. Never retain a second
//! copy of the capture or substitute its text for the edited result.
use super::*;

#[derive(Default)]
pub(super) struct Panel {
    pub(super) owner: Arc<()>,
    pub(super) page: usize,
}

impl PageState {
    pub(in crate::app) fn original_output_back(&self, id: TabId) -> Option<Message> {
        let panel = self.scratchpad.original.as_ref()?;
        (self.conversation_visible() && !self.direct.editing() && !self.needs_provider)
            .then(|| event(id, Edit::CloseOriginal(panel.owner.clone())))
    }
}

impl Panel {
    pub(super) fn view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        app: &TerminalApp,
        page: &PageState,
        result: &results::Entry,
    ) -> View {
        let lookup = || {
            let source = page
                .scratchpad
                .origin
                .filter(|&s| page.check_source() == Some(s))?;
            let (origin, frame) = app.analysis_source(source.0, source.1)?;
            let command = result.retained_shell(&frame.command_history)?;
            Some((origin, command))
        };
        let Some((origin, command)) = lookup() else {
            return TextBlock::new()
                .text("The original output is unavailable. The command may have left history or the SSH connection changed. Your edited result is still here.")
                .text_wrapping(TextWrapping::Wrap)
                .into();
        };
        let text = command.output.as_deref().unwrap_or_default();
        let preview = command_history::pages::Preview::new(text, None, Some(self.page));
        let owner = self.owner.clone();
        let output = if text.is_empty() {
            "No output".to_owned()
        } else {
            display_safe(preview.contents())
        };
        StackPanel::new().spacing(4.0).children((
            TextBlock::new()
                .text(format!(
                    "Original output · Pane {} · {} · Read only",
                    origin.pane,
                    command_history::command_status(&command)
                ))
                .font_weight(FontWeight::SEMI_BOLD)
                .text_wrapping(TextWrapping::Wrap),
            preview.controls_for(ctx, move |to| {
                event(id, Edit::OriginalPage(owner.clone(), to))
            }),
            ScrollViewer::new()
                .max_height(180.0)
                .content(selectable_text(&output, "scratchpad-original-output")),
            TextBlock::new()
                .font_size(12.0)
                .text("Only the edit below is used for saves and attachments.")
                .text_wrapping(TextWrapping::Wrap),
        ))
    }
}
