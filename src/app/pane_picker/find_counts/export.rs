//! Export precisely the filtered snapshot, independent of the page on screen.
use super::*;
use std::io::Write;
use w11term::clipboard;

pub enum Export {
    Request(Arc<()>, bool),
    Prepared(Arc<()>, Option<u32>, Result<String, &'static str>),
}

fn format_rows(
    table: &Table,
    indices: &[usize],
    limit: usize,
    cancelled: impl Fn() -> bool,
) -> Result<String, &'static str> {
    let too_large = if limit == clipboard::MAX_TEXT {
        "Rows exceed 1 MiB. Save them instead."
    } else {
        "Rows exceed 32 MiB. Filter the list first."
    };
    if indices.is_empty() {
        return Err("No rows to export");
    }
    let mut text = if table.comparison.is_some() {
        String::from("Before\tNow\tChange\tValue")
    } else {
        String::from("Count\tValue")
    };
    for &i in indices {
        if cancelled() {
            return Err("Export canceled");
        }
        let row = table.row(i);
        let prefix = if let Some(old) = row.before {
            format!(
                "\r\n{old}\t{}\t{:+}\t",
                row.count,
                row.count as i64 - old as i64
            )
        } else {
            format!("\r\n{}\t", row.count)
        };
        if prefix.len() + row.value.len() > limit.saturating_sub(text.len()) {
            return Err(too_large);
        }
        text.push_str(&prefix);
        text.push_str(row.value);
    }
    Ok(text)
}

// WinUI dismisses an open menu if it is remounted. Keep its callback
// stable across unrelated terminal repaints, but never across filters.
#[derive(Clone)]
struct Input {
    version: Arc<()>,
    changes: bool,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.version, &other.version)
            && self.changes == other.changes
            && self.enabled == other.enabled
    }
}

impl Counts {
    pub(super) fn export_button(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        View::component::<ExportMenu>(Input {
            version: self.version.clone(),
            changes: self.rows.comparison.is_some(),
            enabled: !self.visible.is_empty()
                && self.pending.is_none()
                && self.preparing.is_none()
                && app.export.pending.is_none(),
            sender: ctx.sender(),
        })
    }
}

struct ExportMenu;

impl Component for ExportMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let version = input.version.clone();
        let (copy, save) = if input.changes {
            ("Copy listed changes", "Save listed changes…")
        } else {
            ("Copy listed counts", "Save listed counts…")
        };
        title_tools::button("Export counted values")
            .grid_column(2)
            .is_enabled(input.enabled)
            .content(FontIcon::new().glyph("\u{e72d}"))
            .tooltip_with(title_tools::below("Copy or save all filtered rows"))
            .menu(Menu::new(
                [MenuItem::item("copy", copy), MenuItem::item("save", save)],
                input.sender.callback(move |label: String| {
                    let saving = if label == save {
                        true
                    } else if label == copy {
                        false
                    } else {
                        return Message::ControlIdle;
                    };
                    Message::FindCounts(Action::Export(Export::Request(version.clone(), saving)))
                }),
            ))
    }
}

impl TerminalApp {
    pub(super) fn count_export(&mut self, action: Export, ctx: &ComponentContext<Self>) {
        let origin = self.paste_origin();
        let available = self.can_open_window_dialog() && self.export.pending.is_none();
        let Some(counts) = self.picker.as_mut().and_then(|p| p.counts.as_mut()) else {
            return;
        };
        if origin != Some(counts.origin) {
            return;
        }
        match action {
            Export::Request(version, save) => {
                if !Arc::ptr_eq(&counts.version, &version)
                    || !available
                    || counts.visible.is_empty()
                    || counts.pending.is_some()
                    || counts.preparing.is_some()
                {
                    return;
                }
                let rows = counts.rows.clone();
                let indices = counts.visible.clone();
                let sequence = (!save).then(clipboard::sequence);
                let limit = if save {
                    w11term::terminal::TEXT_EXPORT_LIMIT
                } else {
                    clipboard::MAX_TEXT
                };
                let token = Arc::new(());
                counts.preparing = Some(token.clone());
                counts.notice = Some("Preparing rows…");
                let rejected = token.clone();
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let result =
                            format_rows(&rows, &indices, limit, || Arc::strong_count(&token) == 1);
                        Message::FindCounts(Action::Export(Export::Prepared(
                            token, sequence, result,
                        )))
                    },
                    Message::FindCounts(Action::Export(Export::Prepared(
                        rejected,
                        sequence,
                        Err("Export unavailable"),
                    ))),
                );
                self.restore_picker_focus_after_menu(ctx);
            }
            Export::Prepared(token, sequence, result) => {
                if !counts
                    .preparing
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &token))
                {
                    return;
                }
                counts.preparing = None;
                if !available {
                    counts.notice = Some("Finish the current export or dialog first");
                    return;
                }
                counts.notice = Some(match result {
                    Err(error) => error,
                    Ok(text) => {
                        if let Some(sequence) = sequence {
                            match clipboard::try_write_if_sequence(&text, sequence) {
                                Ok(true) => "Listed rows copied",
                                Ok(false) => "Clipboard changed during export",
                                Err(_) => "Could not copy listed rows",
                            }
                        } else {
                            let subject = text_export::Subject::CountTable {
                                pane: counts.origin.pane,
                                group: counts.group,
                                changes: counts.rows.comparison.is_some(),
                            };
                            counts.saving = Some(subject);
                            counts.notice = Some("Saving listed rows…");
                            self.begin_text_export(
                                subject,
                                move |file| file.write_all(text.as_bytes()),
                                ctx,
                            );
                            return;
                        }
                    }
                });
                self.focus_picker_input(0, ctx);
            }
        }
    }

    pub(in crate::app) fn finish_count_export(
        &mut self,
        subject: text_export::Subject,
        message: &'static str,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(counts) = self.picker.as_mut().and_then(|p| p.counts.as_mut())
            && counts.saving == Some(subject)
        {
            counts.saving = None;
            counts.notice = Some(message);
            self.focus_picker_input(0, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(data: &[(&str, usize)]) -> Arc<CountSnapshot> {
        Arc::new(CountSnapshot {
            label: String::new(),
            rows: data
                .iter()
                .map(|&(value, count)| ValueCount {
                    value: value.into(),
                    count,
                })
                .collect(),
            total: data.iter().map(|(_, n)| n).sum(),
        })
    }

    #[test]
    fn find_export_uses_the_requested_indices_and_full_utf8_bytes() {
        let table = Table {
            current: snapshot(&[("skip", 7), ("界", 2), (" x ", 1)]),
            comparison: None,
        };
        let expected = "Count\tValue\r\n2\t界\r\n1\t x ";
        assert_eq!(
            format_rows(&table, &[1, 2], expected.len(), || false).unwrap(),
            expected
        );
        assert!(format_rows(&table, &[1, 2], expected.len() - 1, || false).is_err());
        assert!(format_rows(&table, &[], 100, || false).is_err());
        assert!(format_rows(&table, &[1], 100, || true).is_err());
    }

    #[test]
    fn find_export_includes_disappeared_values_and_signed_changes() {
        let current = snapshot(&[("now", 6), ("same", 4), ("new", 1)]);
        let before = snapshot(&[("lost", 5), ("same", 4), ("now", 2)]);
        let comparison = Comparison::build(before, &current, || false).unwrap();
        let table = Table {
            current,
            comparison: Some(Arc::new(comparison)),
        };
        let expected =
            "Before\tNow\tChange\tValue\r\n5\t0\t-5\tlost\r\n2\t6\t+4\tnow\r\n0\t1\t+1\tnew";
        assert_eq!(
            format_rows(&table, &[0, 1, 2], expected.len(), || false).unwrap(),
            expected
        );
    }
}
