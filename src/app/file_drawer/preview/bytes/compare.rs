//! Compare captured pages locally, even when the two captures are from
//! different paths, offsets or SSH connections. Pins never reopen a file.
use super::*;

pub struct Pin {
    pub(in crate::app::file_drawer::preview) id: u64,
    label: String,
    page: BytePreview,
}

#[derive(Clone)]
pub enum Edit {
    Pin,
    Compare(u64),
    Clear(u64),
    ChangesOnly(bool),
    Back,
}

pub(super) struct Comparison {
    pub(super) id: u64,
    label: String,
    changes_only: bool,
}

#[derive(Default, PartialEq, Eq, Debug)]
struct Stats {
    changed: usize,
    added: usize,
    removed: usize,
}

impl Stats {
    fn between(before: &[u8], after: &[u8]) -> Self {
        Self {
            changed: before.iter().zip(after).filter(|(a, b)| a != b).count(),
            added: after.len().saturating_sub(before.len()),
            removed: before.len().saturating_sub(after.len()),
        }
    }

    fn label(&self) -> String {
        if self == &Self::default() {
            "Identical byte pages".into()
        } else {
            format!(
                "{} changed · {} added · {} removed",
                self.changed, self.added, self.removed
            )
        }
    }
}

fn paired_rows(
    before: &BytePreview,
    after: &BytePreview,
    changes_only: bool,
) -> Vec<RichTextInline> {
    let mut rows = Vec::new();
    let width = if before.file_size.max(after.file_size).saturating_sub(1) > u32::MAX as u64 {
        16
    } else {
        8
    };
    for index in (0..before.bytes.len().max(after.bytes.len())).step_by(8) {
        let group = |page: &BytePreview| -> [Option<u8>; 8] {
            std::array::from_fn(|i| page.bytes.get(index + i).copied())
        };
        let a = group(before);
        let b = group(after);
        if changes_only && a == b {
            continue;
        }
        for (tag, page, line, color) in [
            ("A", before, a, Color::rgb(255, 185, 145)),
            ("B", after, b, Color::rgb(144, 222, 185)),
        ] {
            if !rows.is_empty() {
                rows.push(RichTextInline::LineBreak);
            }
            let address = if index < page.bytes.len() {
                format!("{:0width$X}", page.offset + index as u64)
            } else {
                "-".repeat(width)
            };
            rows.push(RichTextInline::Run(RichTextRun {
                text: format!("{tag} {address}  "),
                is_bold: true,
                ..Default::default()
            }));
            let mut ascii = String::new();
            for (i, entry) in line.iter().enumerate() {
                let changed = a[i] != b[i];
                let byte = match entry {
                    Some(v) => {
                        ascii.push(if (32..=126).contains(v) {
                            *v as char
                        } else {
                            '.'
                        });
                        format!("{v:02X}")
                    }
                    None => {
                        ascii.push(' ');
                        if changed { "--" } else { "  " }.into()
                    }
                };
                let gap = if i == 4 { " " } else { "" };
                rows.push(RichTextInline::Run(RichTextRun {
                    text: format!("{gap}{byte} "),
                    is_bold: changed,
                    foreground: changed.then_some(color),
                    ..Default::default()
                }));
            }
            rows.push(RichTextInline::Run(RichTextRun {
                text: format!(" |{ascii}|"),
                ..Default::default()
            }));
        }
    }
    rows
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn edit_byte_pin(
        &mut self,
        serial: u64,
        revision: &Weak<()>,
        edit: Edit,
        peer: &BookmarkPeer,
        pin: &mut Option<Pin>,
    ) {
        if !self.open || self.pending.is_some() {
            return;
        }
        let Some(current) = self
            .preview
            .as_ref()
            .filter(|p| p.serial == serial && revision.as_ptr() == Arc::as_ptr(&p.view.revision))
        else {
            return;
        };
        let Ok(path) = self.checked_target_path(&current.target) else {
            return;
        };
        let preview = self.preview.as_mut().unwrap();
        let Contents::Bytes(viewer) = &mut preview.content else {
            return;
        };
        if viewer.loading {
            return;
        }
        let label = || {
            w11term::diagnostic_text::approval_text(&format!(
                "{} · {path}",
                peer.destination_label()
            ))
        };
        match edit {
            Edit::Pin if pin.is_none() && viewer.comparison.is_none() => {
                *pin = Some(Pin {
                    id: next_comparison_id(),
                    label: label(),
                    page: viewer.page.clone(),
                });
            }
            Edit::Compare(id)
                if viewer.comparison.is_none() && pin.as_ref().is_some_and(|p| p.id == id) =>
            {
                viewer.comparison = Some(Comparison {
                    id,
                    label: label(),
                    changes_only: pin
                        .as_ref()
                        .is_some_and(|p| p.page.bytes != viewer.page.bytes),
                });
            }
            Edit::Back => viewer.comparison = None,
            Edit::Clear(id) if pin.as_ref().is_some_and(|p| p.id == id) => {
                *pin = None;
                viewer.comparison = None;
            }
            Edit::ChangesOnly(value) => {
                let Some(diff) = &mut viewer.comparison else {
                    return;
                };
                if diff.changes_only == value {
                    return;
                }
                diff.changes_only = value;
            }
            _ => return,
        }
        preview.status = None;
        preview.view.take();
    }
}

impl Viewer {
    pub(super) fn pin_tools(
        &self,
        pin: Option<&Pin>,
        request: impl Fn(Edit) -> Message + Clone + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let button = |name: &'static str, label: &'static str, action: Edit| {
            let request = request.clone();
            Button::new()
                .automation_name(name)
                .style(ButtonStyle::Subtle)
                .padding(6.0)
                .is_enabled(!self.loading)
                .on_click(ctx.callback(move |_| request(action.clone())))
                .content(label)
        };
        let tools = if let Some(pin) = pin {
            let id = pin.id;
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .children((
                    button("Compare pinned bytes", "Compare", Edit::Compare(id)),
                    button("Clear pinned bytes", "Unpin", Edit::Clear(id)),
                ))
        } else {
            button("Pin byte page for this window", "Pin bytes", Edit::Pin)
        };
        let summary = if self.loading {
            format!("{} · Reading…", self.summary())
        } else if self.find.matched > 0 {
            format!("{} · Match at 0x{:X}", self.summary(), self.page.offset)
        } else {
            self.summary()
        };
        Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Auto])
            .children((
                TextBlock::new()
                    .text(summary)
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center),
                Border::new().grid_column(1).content(tools),
            ))
    }
}

impl Comparison {
    pub(super) fn view(
        &self,
        pin: &Pin,
        page: &BytePreview,
        request: impl Fn(Edit) -> Message + Clone + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let stats = Stats::between(&pin.page.bytes, &page.bytes);
        let fields = |tag: &str, label: &str, page: &BytePreview| {
            TextBlock::new()
                .text(format!(
                    "{tag} · {label} · {} bytes at 0x{:X}",
                    page.bytes.len(),
                    page.offset
                ))
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true)
        };
        let back = request.clone();
        let mut lines = vec![
            KeyedView::new("source", fields("A", &pin.label, &pin.page)),
            KeyedView::new("current", fields("B", &self.label, page)),
            KeyedView::new("counts", TextBlock::new().text(stats.label())),
            KeyedView::new(
                "controls",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(12.0)
                    .children((
                        Button::new()
                            .automation_name("Back to file bytes")
                            .on_click(ctx.callback(move |_| back(Edit::Back)))
                            .content("Back to bytes"),
                        CheckBox::new()
                            .automation_name("Changed byte rows only")
                            .is_enabled(stats != Stats::default())
                            .is_checked(self.changes_only)
                            .on_is_checked_changed(
                                ctx.callback(move |value| request(Edit::ChangesOnly(value))),
                            )
                            .content("Changes only"),
                    )),
            ),
        ];
        if !page.bytes.is_empty() || !pin.page.bytes.is_empty() {
            lines.push(KeyedView::new(
                if self.changes_only { "changes" } else { "all" },
                ScrollViewer::new()
                    .max_height(310.0)
                    .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(
                        RichTextBlock::new()
                            .automation_name("Compared byte pages")
                            .font_family("Consolas")
                            .font_size(13.0)
                            .text_wrapping(TextWrapping::NoWrap)
                            .is_text_selection_enabled(true)
                            .paragraphs(RichText::single_paragraph(paired_rows(
                                &pin.page,
                                page,
                                self.changes_only,
                            ))),
                    ),
            ));
        }
        StackPanel::new().spacing(6.0).keyed_children(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compared_byte_rows_keep_addresses_and_classify_missing_data() {
        let first = BytePreview {
            file_size: 10,
            offset: 0,
            bytes: vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
        };
        let next = BytePreview {
            file_size: 109,
            offset: 100,
            bytes: vec![0, 1, 2, 3, 4, 5, 6, 7, 0xff],
        };
        assert_eq!(
            Stats::between(&first.bytes, &next.bytes),
            Stats {
                changed: 1,
                added: 0,
                removed: 1
            }
        );
        assert_eq!(
            Stats::between(&next.bytes, &first.bytes),
            Stats {
                changed: 1,
                added: 1,
                removed: 0
            }
        );
        assert!(paired_rows(&first, &first, true).is_empty());
        let text = |changes| {
            paired_rows(&first, &next, changes)
                .into_iter()
                .map(|item| match item {
                    RichTextInline::Run(run) => run.text,
                    _ => "\n".into(),
                })
                .collect::<String>()
        };
        let diff = text(true);
        assert!(diff.contains("A 00000008  08 09"));
        assert!(diff.contains("B 0000006C  FF --"));
        assert_eq!(diff.lines().count(), 2);
        assert_eq!(text(false).lines().count(), 4);
    }
}
