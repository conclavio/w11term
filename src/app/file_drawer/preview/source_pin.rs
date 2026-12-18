//! Pin the visible source match, keeping profile I/O out of rendering.
use super::*;
use w11term::profiles::{ProfileStore, SftpFilePin, SftpPinList};

pub(super) enum Feedback {
    Saved,
    Replace { profile: String, old: SftpFilePin },
    Error(String),
}

impl EntryPreview {
    pub(super) fn source_pin_controls(
        &self,
        pane: u64,
        generation: u64,
        position: SourcePosition,
        picking: bool,
        context: &ViewContext<TerminalApp>,
    ) -> (View, Option<View>) {
        let serial = self.serial;
        let pin = |expected| {
            context.callback(move |_| {
                Message::Files(FileAction::PinSourceLocation(
                    pane, generation, serial, position, expected,
                ))
            })
        };
        // ContentDialog does not support Reactor tooltip attachments.
        let save = Button::new()
            .automation_name("Pin source location")
            .style(ButtonStyle::Subtle)
            .padding(4.0)
            .is_enabled(!picking)
            .on_click(pin(None))
            .content(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((
                        FontIcon::new().glyph("\u{e718}"),
                        TextBlock::new().text("Pin"),
                    )),
            );
        let feedback = match &self.source_pin {
            None => return (save, None),
            Some(Feedback::Saved) => TextBlock::new()
                .text(format!("Pinned {position} to profile"))
                .into(),
            Some(Feedback::Error(error)) => TextBlock::new()
                .text(error)
                .text_wrapping(TextWrapping::Wrap)
                .into(),
            Some(Feedback::Replace { old, .. }) => {
                let label = match old {
                    SftpFilePin::Text {
                        line: Some(line),
                        column,
                    } => {
                        let from = SourcePosition {
                            line: *line,
                            column: *column,
                        };
                        format!("Move pin from {from} to {position}")
                    }
                    _ => format!("Replace file pin with {position}"),
                };
                Button::new()
                    .automation_name("Replace pinned location")
                    .is_enabled(!picking)
                    .on_click(pin(Some(*old)))
                    .content(label)
            }
        };
        (save, Some(feedback))
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn pin_source_location(
        &mut self,
        serial: u64,
        position: SourcePosition,
        expected: Option<SftpFilePin>,
        store: &ProfileStore,
        profile: &str,
        peer: &BookmarkPeer,
    ) {
        let Some(path) = self.selected_source_path(serial, position) else {
            return;
        };
        let preview = self.preview.as_mut().unwrap();
        if let Some(expected) = expected
            && !matches!(&preview.source_pin, Some(Feedback::Replace { profile: saved, old })
                if *old == expected && saved == profile)
        {
            return;
        }
        let save = || -> Result<Feedback> {
            let new = SftpFilePin::Text {
                line: Some(position.line),
                column: position.column,
            };
            if expected.is_none()
                && let Some(&old) = store
                    .sftp_pins(profile, peer, SftpPinList::Files)?
                    .get(&path)
            {
                return Ok(if old == new {
                    Feedback::Saved
                } else {
                    Feedback::Replace {
                        profile: profile.to_owned(),
                        old,
                    }
                });
            }
            store.edit_sftp_file_pin(profile, peer, &path, expected, Some(new))?;
            Ok(Feedback::Saved)
        };
        preview.source_pin = Some(
            save().unwrap_or_else(|e| Feedback::Error(format!("Could not pin location. {e:#}"))),
        );
        preview.view.take();
    }
}
