use super::*;
use std::path::PathBuf;

pub enum Action {
    Export,
    Import,
    Finished(TabId, Arc<()>, Result<Option<Outcome>, String>),
}

pub enum Outcome {
    Export(PathBuf),
    Import(review::Review),
}

impl TerminalApp {
    pub(in crate::app) fn keyboard_file_pending(&self) -> bool {
        self.tabs.entries().iter().any(|tab| {
            matches!(&tab.value.page, Page::Settings(Some(SettingsEditor::Keyboard(page))) if page.file_ticket.is_some())
        })
    }

    pub(in crate::app) fn keyboard_file(
        &mut self,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        if let Action::Finished(id, ticket, result) = action {
            let Some(AppTab {
                page: Page::Settings(Some(SettingsEditor::Keyboard(page))),
                ..
            }) = self.tabs.get_mut(id)
            else {
                return;
            };
            if !page
                .file_ticket
                .as_ref()
                .is_some_and(|live| Arc::ptr_eq(live, &ticket))
            {
                return;
            }
            page.file_ticket = None;
            page.file_status = None;
            match result {
                Ok(Some(Outcome::Export(path))) => {
                    page.file_status =
                        Some(format!("Exported keyboard shortcuts to {}", path.display()))
                }
                Ok(Some(Outcome::Import(review))) => {
                    if review.changes().is_empty() {
                        page.file_status =
                            Some("The imported shortcuts already match this window.".into());
                    } else {
                        page.review = Some(Arc::new(review));
                    }
                }
                Ok(None) => (),
                Err(error) => page.error = Some(error),
            }
            return;
        }
        if !self.can_open_window_dialog() || self.picker.is_some() {
            return;
        }
        let (Some(id), Some(owner)) = (self.tabs.active_id(), self.keyboard.hwnd()) else {
            return;
        };
        let owner = owner.0 as usize;
        let Some(AppTab {
            page: Page::Settings(Some(SettingsEditor::Keyboard(page))),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        if page.draft.is_some()
            || page.lookup.is_some()
            || page.review.is_some()
            || page.recording.is_some()
        {
            return;
        }
        let keys = self.appearance.read().unwrap().shortcuts.clone();
        let ticket = Arc::new(());
        page.file_ticket = Some(ticket.clone());
        page.error = None;
        let save = matches!(action, Action::Export);
        page.file_status = Some(
            if save {
                "Choosing where to save keyboard shortcuts…"
            } else {
                "Choosing keyboard shortcuts to review…"
            }
            .into(),
        );
        let rejected = Message::KeyboardFile(Action::Finished(
            id,
            ticket.clone(),
            Err("Could not open the keyboard shortcuts dialog. Try again.".into()),
        ));
        context.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let Some(file) =
                        file_picker::pick(owner, file_picker::Purpose::KeyboardShortcuts { save })?
                    else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    if save {
                        keys.export_file(&file.path)?;
                        Ok(Some(Outcome::Export(file.path)))
                    } else {
                        let proposed = keys.preview_import(&file.path)?;
                        Ok(Some(Outcome::Import(review::Review::import(
                            keys, proposed, file.path,
                        ))))
                    }
                })();
                Message::KeyboardFile(Action::Finished(
                    id,
                    ticket,
                    result.map_err(|e| format!("{e:#}")),
                ))
            },
            rejected,
        );
    }
}
