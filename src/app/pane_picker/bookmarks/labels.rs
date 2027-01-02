use super::*;
use w11term::session::BookmarkChange;
use w11term::tabs::TabTitle;

pub enum BookmarkLabel {
    Begin(BookmarkKey),
    Edit(Arc<()>, String),
    Save(Arc<()>),
    Remove(Arc<()>),
    Cancel(Arc<()>),
    Saved(Arc<()>, bool),
}

pub(super) struct Editor {
    token: Arc<()>,
    target: Target,
    key: BookmarkKey,
    excerpt: String,
    draft: String,
    pending: Option<BookmarkChange>,
}

fn valid_label(text: &str) -> Result<Option<TabTitle>, &'static str> {
    match text.trim() {
        "" => Ok(None),
        name => TabTitle::try_from(name.to_owned()).map(Some),
    }
}

impl Picker {
    pub(in crate::app::pane_picker) fn editing_bookmark(&self) -> bool {
        self.bookmarks.editor.is_some()
    }

    pub(in crate::app::pane_picker) fn bookmark_name_view(
        &self,
        width: f64,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let editor = self.bookmarks.editor.as_ref()?;
        let edit = editor.token.clone();
        let save = edit.clone();
        let cancel = edit.clone();
        let remove = edit.clone();
        let saving = editor.pending.is_some();
        let valid = valid_label(&editor.draft).is_ok();
        let hint = if saving {
            "Saving…"
        } else if !valid {
            "Use up to 128 characters on one line, without control characters."
        } else {
            "Leave blank to clear the name and keep the bookmark."
        };
        Some(Self::overlay(
            StackPanel::new().spacing(8.0).children((
                TextBlock::new()
                    .text(if editor.excerpt.is_empty() {
                        "Blank line"
                    } else {
                        &editor.excerpt
                    })
                    .text_trimming(TextTrimming::CharacterEllipsis),
                TextBox::new()
                    .element_ref(&self.input)
                    .automation_name("Bookmark name")
                    .placeholder_text("Bookmark name")
                    .text(&editor.draft)
                    .is_enabled(!saving)
                    .on_text_changed(ctx.callback(move |value| {
                        Message::BookmarkLabel(BookmarkLabel::Edit(edit.clone(), value))
                    })),
                TextBlock::new()
                    .text(hint)
                    .text_wrapping(TextWrapping::Wrap),
                Grid::new()
                    .columns([
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::STAR,
                        GridLength::Auto,
                    ])
                    .children((
                        Button::new()
                            .automation_name("Save bookmark name")
                            .is_enabled(valid && !saving)
                            .on_click(ctx.callback(move |_| {
                                Message::BookmarkLabel(BookmarkLabel::Save(save.clone()))
                            }))
                            .content("Save name"),
                        Button::new()
                            .grid_column(1)
                            .margin(Thickness::new(6.0, 0.0, 0.0, 0.0))
                            .automation_name("Cancel bookmark name")
                            .is_enabled(!saving)
                            .on_click(ctx.callback(move |_| {
                                Message::BookmarkLabel(BookmarkLabel::Cancel(cancel.clone()))
                            }))
                            .content("Cancel"),
                        title_tools::button("Remove scrollback bookmark")
                            .grid_column(3)
                            .is_enabled(!saving)
                            .on_click(ctx.callback(move |_| {
                                Message::BookmarkLabel(BookmarkLabel::Remove(remove.clone()))
                            }))
                            .content(FontIcon::new().glyph("\u{e74d}"))
                            .tooltip_with(title_tools::below("Remove this bookmark")),
                    )),
            )),
            (width - 32.0).clamp(1.0, 660.0),
        ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn begin_bookmark_name(
        &mut self,
        expected: Option<BookmarkKey>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref() else {
            return;
        };
        let Mode::Commands(Search::Bookmarks(scope)) = picker.mode else {
            return;
        };
        let Some(CommandId::OpenScrollbackBookmark(origin, screen, key)) =
            picker.commands.rows.get(picker.selected).map(|row| &row.id)
        else {
            return;
        };
        let target = Target {
            origin: *origin,
            screen: *screen,
        };
        if !picker.bookmark_search_ready()
            || expected.is_some_and(|expected| expected != *key)
            || self.bookmark_frame(scope, target).is_none()
        {
            return;
        }
        let Some(entry) = picker
            .bookmarks
            .report
            .as_ref()
            .and_then(|report| report.entry(target, *key))
        else {
            return;
        };
        let editor = Editor {
            token: Arc::new(()),
            target,
            key: *key,
            excerpt: entry.excerpt.clone(),
            draft: entry.label.clone().unwrap_or_default(),
            pending: None,
        };
        let state = &mut self.picker.as_mut().unwrap().bookmarks;
        state.reset_copy();
        state.range_start = None;
        state.editor = Some(editor);
        self.keyboard.set_picker(Some(PickerStage::BookmarkName));
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn bookmark_label(
        &mut self,
        action: BookmarkLabel,
        ctx: &ComponentContext<Self>,
    ) {
        let token = match &action {
            BookmarkLabel::Begin(key) => return self.begin_bookmark_name(Some(*key), ctx),
            BookmarkLabel::Edit(token, _)
            | BookmarkLabel::Save(token)
            | BookmarkLabel::Remove(token)
            | BookmarkLabel::Cancel(token)
            | BookmarkLabel::Saved(token, _) => token,
        };
        let Some(editor) = self
            .picker
            .as_mut()
            .and_then(|p| p.bookmarks.editor.as_mut())
            .filter(|e| Arc::ptr_eq(token, &e.token))
        else {
            return;
        };
        match action {
            BookmarkLabel::Edit(_, value) if editor.pending.is_none() => editor.draft = value,
            BookmarkLabel::Save(_) => self.save_bookmark_name(ctx),
            BookmarkLabel::Remove(_) => self.submit_bookmark_change(BookmarkChange::Remove, ctx),
            BookmarkLabel::Cancel(_) => self.cancel_bookmark_name(ctx),
            BookmarkLabel::Saved(_, accepted) if editor.pending.is_some() => {
                self.finish_name(Some(accepted), ctx)
            }
            _ => {}
        }
    }

    pub(in crate::app) fn save_bookmark_name(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(editor) = self
            .picker
            .as_ref()
            .and_then(|p| p.bookmarks.editor.as_ref())
            && let Ok(label) = valid_label(&editor.draft)
        {
            self.submit_bookmark_change(BookmarkChange::Rename(label), ctx);
        }
    }

    fn submit_bookmark_change(&mut self, change: BookmarkChange, ctx: &ComponentContext<Self>) {
        let Some(picker) = &self.picker else { return };
        let Mode::Commands(Search::Bookmarks(scope)) = picker.mode else {
            return;
        };
        let Some(editor) = picker
            .bookmarks
            .editor
            .as_ref()
            .filter(|e| e.pending.is_none())
        else {
            return;
        };
        let Some((_, live, _)) = self.bookmark_frame(scope, editor.target) else {
            return self.finish_name(Some(false), ctx);
        };
        let token = editor.token.clone();
        let (reply, receiver) = oneshot::channel();
        let rejected = Message::BookmarkLabel(BookmarkLabel::Saved(token.clone(), false));
        let task = ctx.spawn_background_with_rejection(
            move |_| {
                let accepted = text_search::wait_for_query(
                    text_search::reveal_confirmed(receiver, TIMEOUT),
                    None,
                )
                .unwrap_or(false);
                Message::BookmarkLabel(BookmarkLabel::Saved(token, accepted))
            },
            rejected,
        );
        if task.status() != ComponentTaskStatus::Rejected {
            let _ = live.session.input.send(Command::EditScrollbackBookmark {
                screen: editor.target.screen,
                key: editor.key,
                change: change.clone(),
                reply,
            });
        }
        self.picker
            .as_mut()
            .unwrap()
            .bookmarks
            .editor
            .as_mut()
            .unwrap()
            .pending = Some(change);
    }

    pub(in crate::app) fn cancel_bookmark_name(&mut self, ctx: &ComponentContext<Self>) {
        if self
            .picker
            .as_ref()
            .and_then(|p| p.bookmarks.editor.as_ref())
            .is_some_and(|e| e.pending.is_none())
        {
            self.finish_name(None, ctx);
        }
    }

    fn finish_name(&mut self, saved: Option<bool>, ctx: &ComponentContext<Self>) {
        let state = &mut self.picker.as_mut().unwrap().bookmarks;
        let Some(editor) = state.editor.take() else {
            return;
        };
        if saved == Some(true) {
            if let Some((_, entries)) = state
                .report
                .as_mut()
                .and_then(|report| report.panes.iter_mut().find(|(t, _)| *t == editor.target))
                && let Some(index) = entries.iter().position(|e| e.key == editor.key)
                && let Some(change) = editor.pending
            {
                match change {
                    BookmarkChange::Rename(label) => {
                        entries[index].label = label.map(|s| s.as_str().to_owned())
                    }
                    BookmarkChange::Remove => {
                        entries.remove(index);
                    }
                }
            }
        } else if saved == Some(false) {
            state.status = Some("Could not update this bookmark. Press F5 to refresh.");
        }
        self.keyboard.set_picker(Some(PickerStage::Bookmarks));
        self.refresh_open_commands();
        self.focus_picker_input(0, ctx);
    }
}

impl BookmarkReport {
    pub(super) fn entry(&self, target: Target, key: BookmarkKey) -> Option<&BookmarkEntry> {
        self.panes
            .iter()
            .find(|(t, _)| *t == target)?
            .1
            .iter()
            .find(|e| e.key == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_bounded_and_optional() {
        assert_eq!(
            valid_label("  Rollout  ").unwrap().unwrap().as_str(),
            "Rollout"
        );
        assert_eq!(valid_label("   "), Ok(None));
        assert!(valid_label("two\nlines").is_err());
        assert!(valid_label(&"λ".repeat(128)).is_ok());
        assert!(valid_label(&"λ".repeat(129)).is_err());
    }
}
