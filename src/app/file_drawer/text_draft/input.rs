use super::{super::*, TextDraft};
use std::cell::OnceCell;

#[derive(Clone)]
pub(crate) enum InputAction {
    Mounted,
    Text(String),
}

#[derive(Default)]
pub(in crate::app::file_drawer) struct DraftInput {
    ready: bool,
    native_text: Cell<Option<String>>,
    cached: OnceCell<View>,
}

impl DraftInput {
    pub(in crate::app::file_drawer) fn ready(&self) -> bool {
        self.ready
    }

    pub(in crate::app::file_drawer) fn mounted(&mut self) {
        if !self.ready {
            self.ready = true;
            self.invalidate();
        }
    }

    pub(in crate::app::file_drawer) fn edit(&mut self, draft: &mut TextDraft, text: String) {
        draft.edit(&text);
        // Reuse the native spelling next render so WinUI keeps the caret.
        self.native_text.set(Some(text));
        self.invalidate();
    }

    pub(in crate::app::file_drawer) fn invalidate(&mut self) {
        self.cached.take();
    }

    pub(in crate::app::file_drawer) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(in crate::app::file_drawer) fn view(
        &self,
        draft: &TextDraft,
        identity: (&str, &str),
        available: bool,
        message: impl Fn(InputAction) -> Message + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        self.cached
            .get_or_init(|| {
                // Reactor applies Text before AcceptsReturn on mount. Seed the
                // multiline field on the next render to retain every line.
                if !self.ready {
                    context.sender().send(message(InputAction::Mounted));
                }
                StackPanel::new().keyed_children([KeyedView::new(
                    "input",
                    TextBox::new()
                        .automation_name(identity.0)
                        .automation_id(identity.1)
                        .accepts_return(true)
                        .text_wrapping(TextWrapping::Wrap)
                        .min_height(100.0)
                        .max_height(320.0)
                        .is_enabled(self.ready && available)
                        .text_optional(self.ready.then(|| {
                            self.native_text
                                .take()
                                .unwrap_or_else(|| draft.visible().replace('\n', "\r"))
                        }))
                        .on_text_changed(
                            context.callback(move |text| message(InputAction::Text(text))),
                        ),
                )])
            })
            .clone()
    }
}
