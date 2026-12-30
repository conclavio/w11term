//! Bounded, read-only inspection of arbitrary remote bytes. A page is a
//! fresh read of a regular file, never a promise that other pages are current.
use super::*;
use w11term::sftp::{BYTE_PAGE, BytePreview};
use windows_reactor::{RichText, RichTextBlock, RichTextInline, RichTextRun};

#[derive(Clone)]
pub enum Action {
    Input(String),
    Go,
    First,
    Previous,
    Next,
    Last,
    Refresh,
}

pub(super) struct Viewer {
    page: BytePreview,
    input: String,
    pub(super) loading: bool,
}

const INVALID: &str = "Enter a decimal or 0x hexadecimal offset within this file.";

fn parse_offset(input: &str) -> Option<u64> {
    let value = input.trim();
    let (digits, radix) = match value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        Some(hex) => (hex, 16),
        None => (value, 10),
    };
    if digits.starts_with('+') {
        return None;
    }
    u64::from_str_radix(digits, radix).ok()
}

fn dump_row(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(37);
    for i in 0..8 {
        if i == 4 {
            text.push(' ');
        }
        match bytes.get(i) {
            Some(byte) => {
                let _ = write!(text, "{byte:02X} ");
            }
            None => text.push_str("   "),
        }
    }
    text.push_str(" |");
    for &byte in bytes {
        text.push(if (32..=126).contains(&byte) {
            byte as char
        } else {
            '.'
        });
    }
    text.push('|');
    text
}

impl Viewer {
    pub(super) fn read(value: Value) -> Result<Self, String> {
        let page: BytePreview = serde_json::from_value(value)
            .map_err(|e| format!("Invalid file byte response. {e}"))?;
        if (page.offset != 0 && page.offset >= page.file_size)
            || (page.file_size - page.offset).min(BYTE_PAGE) != page.bytes.len() as u64
        {
            return Err("The file size and byte range disagree.".into());
        }
        Ok(Self {
            input: String::new(),
            page,
            loading: false,
        })
    }

    fn summary(&self) -> String {
        let BytePreview {
            offset,
            file_size,
            ref bytes,
        } = self.page;
        if bytes.is_empty() {
            "Empty file".to_owned()
        } else {
            let end = offset + (bytes.len() - 1) as u64;
            format!("Bytes {offset}–{end} of {file_size}")
        }
    }

    fn next(&self) -> Option<u64> {
        let next = self.page.offset.checked_add(BYTE_PAGE)?;
        (next < self.page.file_size).then_some(next)
    }

    fn dump(&self) -> View {
        let mut lines = Vec::new();
        let width = if self.page.file_size.saturating_sub(1) > u32::MAX as u64 {
            16
        } else {
            8
        };
        for (index, bytes) in self.page.bytes.chunks(8).enumerate() {
            if index > 0 {
                lines.push(RichTextInline::LineBreak);
            }
            let offset = self.page.offset + (index * 8) as u64;
            lines.push(RichTextInline::Run(RichTextRun {
                text: format!("{offset:0width$X}  "),
                is_bold: true,
                ..Default::default()
            }));
            lines.push(RichTextInline::Run(RichTextRun {
                text: dump_row(bytes),
                ..Default::default()
            }));
        }
        ScrollViewer::new()
            .max_height(344.0)
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(
                RichTextBlock::new()
                    .automation_id("sftp-byte-dump")
                    .automation_name("File bytes")
                    .font_family("Consolas")
                    .font_size(13.0)
                    .text_wrapping(TextWrapping::NoWrap)
                    .is_text_selection_enabled(true)
                    .paragraphs(RichText::single_paragraph(lines)),
            )
    }

    pub(super) fn view(
        &self,
        pane: u64,
        generation: u64,
        serial: u64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let request =
            move |action| Message::Files(FileAction::BytePreview(pane, generation, serial, action));
        // ContentDialog cannot contain Reactor tooltip attachments.
        let button = |label: &'static str, glyph: &'static str, enabled: bool, action: Action| {
            title_tools::button(label)
                .is_enabled(!self.loading && enabled)
                .on_click(ctx.callback(move |_| request(action.clone())))
                .content(FontIcon::new().glyph(glyph))
        };
        let previous = self.page.offset > 0;
        let next = self.next().is_some();
        let toolbar = Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Auto])
            .children((
                TextBox::new()
                    .automation_id(crate::input::FILE_PREVIEW_QUERY_TAG)
                    .automation_name("Byte offset")
                    .placeholder_text("Offset, e.g. 256 or 0x100")
                    .is_enabled(!self.loading && !self.page.bytes.is_empty())
                    .text(&self.input)
                    .on_text_changed(ctx.callback(move |value| request(Action::Input(value)))),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .grid_column(1)
                    .children((
                        title_tools::button("Go to byte offset")
                            .is_enabled(!self.loading && !self.input.is_empty())
                            .on_click(ctx.callback(move |_| request(Action::Go)))
                            .content("Go"),
                        button("First byte page", "\u{e892}", previous, Action::First),
                        button("Previous byte page", "\u{e76b}", previous, Action::Previous),
                        button("Next byte page", "\u{e76c}", next, Action::Next),
                        button("Last byte page", "\u{e893}", next, Action::Last),
                        button("Refresh byte page", "\u{e72c}", true, Action::Refresh),
                    )),
            ));
        let mut fields = vec![
            KeyedView::new("tools", toolbar),
            KeyedView::new(
                "range",
                TextBlock::new().text(if self.loading {
                    format!("{} · Reading…", self.summary())
                } else {
                    self.summary()
                }),
            ),
        ];
        if !self.page.bytes.is_empty() {
            fields.push(KeyedView::new(
                format!("bytes-{}", self.page.offset),
                self.dump(),
            ));
        }
        StackPanel::new().spacing(6.0).keyed_children(fields)
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn byte_preview_serial(&self) -> Option<u64> {
        let preview = self.preview.as_ref()?;
        matches!(preview.content, Contents::Bytes(_)).then_some(preview.serial)
    }

    pub(in crate::app::file_drawer) fn byte_action(
        &mut self,
        serial: u64,
        action: Action,
    ) -> Option<Operation> {
        if !self.open || self.pending.is_some() {
            return None;
        }
        let current = self.preview.as_ref().filter(|p| p.serial == serial)?;
        let path = self.checked_target_path(&current.target).ok()?;
        let preview = self.preview.as_mut()?;
        let Contents::Bytes(viewer) = &mut preview.content else {
            return None;
        };
        if viewer.loading {
            return None;
        }
        let start = viewer.page.offset;
        let offset = match action {
            Action::Input(value) => {
                if value != viewer.input {
                    viewer.input = value;
                    preview.status = None;
                    preview.view.take();
                }
                return None;
            }
            Action::Go => {
                let parsed = parse_offset(&viewer.input).filter(|n| *n < viewer.page.file_size);
                if parsed.is_none() {
                    preview.status = Some(INVALID.to_owned());
                    preview.view.take();
                    return None;
                }
                parsed
            }
            Action::First => Some(0),
            Action::Previous => Some(start.saturating_sub(BYTE_PAGE)),
            Action::Next => Some(viewer.next()?),
            Action::Last => None,
            Action::Refresh => Some(start),
        };
        viewer.loading = true;
        preview.status = None;
        preview.view.take();
        Some(Operation::PreviewBytes { path, offset })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_and_dump_preserve_all_binary_values_without_rendering_controls() {
        assert_eq!(parse_offset(" 0x10a "), Some(266));
        assert_eq!(parse_offset("0XFF"), Some(255));
        assert_eq!(parse_offset("0012"), Some(12));
        for input in [
            "+4",
            "-1",
            "+",
            "4.0",
            "0x+1",
            "0x",
            "0x10000000000000000",
            "",
        ] {
            assert_eq!(parse_offset(input), None, "{input}");
        }
        assert_eq!(
            dump_row(b"\0 \x1b~\x7f\x80\xffA"),
            "00 20 1B 7E  7F 80 FF 41  |. .~...A|"
        );
        assert_eq!(dump_row(b"x").find('|'), dump_row(b"12345678").find('|'));
    }

    #[test]
    fn byte_preview_rejects_inconsistent_pages_and_handles_large_offsets() {
        let read = |offset: u64, file_size: u64, len: usize| {
            Viewer::read(serde_json::json!({
                "offset":offset,"file_size":file_size,"bytes":vec![7u8;len]
            }))
        };
        assert!(read(1, 0, 0).is_err());
        assert!(read(10, 10, 0).is_err());
        assert!(read(0, 512, 255).is_err());
        assert!(read(0, 512, 257).is_err());
        let last = read(u64::MAX - 1, u64::MAX, 1).unwrap();
        assert_eq!(last.next(), None);
        assert_eq!(
            last.summary(),
            format!("Bytes {0}–{0} of {1}", u64::MAX - 1, u64::MAX)
        );
    }
}
