//! Search ranges are expressed in candidate starting offsets. A match may
//! extend beyond the last offset searched, including across page boundaries.
use super::*;
use w11term::sftp::{BYTE_PATTERN_LIMIT, ByteSearch};

#[derive(Default)]
pub(super) struct Find {
    pub(super) visible: bool,
    pub(super) text: bool,
    pub(super) query: String,
    pub(super) matched: usize,
    // Remember exhaustion too. Another Enter must not restart a long scan.
    continuation: Option<(bool, Option<u64>)>,
    pub(super) pending: Option<(bool, Vec<u8>)>,
}

fn pattern(query: &str, text: bool) -> Result<Vec<u8>, &'static str> {
    let invalid = "Enter pairs of hexadecimal digits, e.g. 7F 45 4C 46.";
    let too_long = "Search for 1 to 64 bytes at a time.";
    let mut out = Vec::new();
    if text {
        if query.len() > BYTE_PATTERN_LIMIT {
            return Err(too_long);
        }
        out.extend_from_slice(query.as_bytes());
    } else {
        for word in query.split_ascii_whitespace() {
            if !word.len().is_multiple_of(2) || !word.is_ascii() {
                return Err(invalid);
            }
            for &[high, low] in word.as_bytes().as_chunks::<2>().0 {
                if out.len() == BYTE_PATTERN_LIMIT {
                    return Err(too_long);
                }
                let nibble = |ch: u8| (ch as char).to_digit(16).ok_or(invalid);
                out.push(((nibble(high)? << 4) | nibble(low)?) as u8);
            }
        }
    }
    if out.is_empty() {
        return Err(too_long);
    }
    Ok(out)
}

fn exhausted(forward: bool) -> &'static str {
    if forward {
        "No match through the end of the file."
    } else {
        "No match back to the start of the file."
    }
}

impl Find {
    pub(super) fn reset(&mut self) {
        self.matched = 0;
        self.continuation = None;
    }

    pub(super) fn begin(
        &mut self,
        path: String,
        page: &BytePreview,
        forward: bool,
    ) -> Result<Operation, &'static str> {
        let needle = pattern(&self.query, self.text)?;
        let start = if let Some((_, next)) = self.continuation.filter(|(dir, _)| *dir == forward) {
            next.ok_or_else(|| exhausted(forward))?
        } else if self.matched > 0 {
            // Moving by one preserves overlapping matches.
            (if forward {
                page.offset.checked_add(1)
            } else {
                page.offset.checked_sub(1)
            })
            .filter(|&offset| offset < page.file_size)
            .ok_or_else(|| exhausted(forward))?
        } else if !forward && page.offset == 0 {
            page.file_size.saturating_sub(1)
        } else {
            page.offset
        };
        self.pending = Some((forward, needle.clone()));
        Ok(Operation::SearchBytes {
            path,
            start,
            forward,
            needle,
            expected_size: page.file_size,
        })
    }

    pub(super) fn take_result(
        &mut self,
        page: &mut BytePreview,
        reply: Result<Value, String>,
    ) -> Option<String> {
        let (forward, needle) = self.pending.take()?;
        let result = reply.and_then(|value| {
            serde_json::from_value::<ByteSearch>(value).map_err(|e| e.to_string())
        });
        let result = match result {
            Ok(value) => value,
            Err(error) => return Some(format!("Byte search stopped. {error}")),
        };
        if let Some(hit) = result.page {
            if hit.file_size != page.file_size || !hit.bytes.starts_with(&needle) {
                return Some("The file changed. Refresh the page before searching again.".into());
            }
            *page = hit;
            self.matched = needle.len();
            self.continuation = None;
            return None;
        }
        self.continuation = Some((forward, result.next));
        Some(match result.next {
            Some(offset) => {
                let step = if forward { "Next" } else { "Previous" };
                format!("No match in 1 MiB. Choose {step} to continue at byte {offset}.")
            }
            None => exhausted(forward).into(),
        })
    }
}

impl Viewer {
    pub(super) fn find_bar(
        &self,
        pane: u64,
        generation: u64,
        serial: u64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let request =
            move |action| Message::Files(FileAction::BytePreview(pane, generation, serial, action));
        let step = |name: &'static str, glyph: &'static str, forward| {
            title_tools::button(name)
                .is_enabled(!self.loading && !self.find.query.is_empty())
                .on_click(ctx.callback(move |_| request(Action::Submit(forward))))
                .content(FontIcon::new().glyph(glyph))
        };
        Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Auto])
            .children((
                TextBox::new()
                    .automation_name("Find bytes")
                    .automation_id(crate::input::FILE_PREVIEW_QUERY_TAG)
                    .placeholder_text(if self.find.text {
                        "Exact UTF-8 text"
                    } else {
                        "Hex pairs, e.g. 7F 45 4C 46"
                    })
                    .is_enabled(!self.loading)
                    .text(&self.find.query)
                    .on_text_changed(ctx.callback(move |value| request(Action::Query(value)))),
                StackPanel::new()
                    .grid_column(1)
                    .orientation(Orientation::Horizontal)
                    .spacing(3.0)
                    .children((
                        CheckBox::new()
                            .automation_name("Find UTF-8 text")
                            .is_enabled(!self.loading)
                            .is_checked(self.find.text)
                            .on_is_checked_changed(
                                ctx.callback(move |text| request(Action::Text(text))),
                            )
                            .content("UTF-8"),
                        step("Previous byte match", "\u{e70e}", false),
                        step("Next byte match", "\u{e70d}", true),
                        title_tools::button("Back to byte offsets")
                            .is_enabled(!self.loading)
                            .on_click(ctx.callback(move |_| request(Action::ShowFind(false))))
                            .content(FontIcon::new().glyph("\u{e711}")),
                    )),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_search_continues_from_the_server_boundary_and_stops_at_eof() {
        let mut find = Find {
            query: "00".into(),
            ..Default::default()
        };
        let mut page = BytePreview {
            file_size: 2_000_000,
            offset: 0,
            bytes: vec![1; 256],
        };
        assert!(matches!(
            find.begin("a".into(), &page, true),
            Ok(Operation::SearchBytes { start: 0, .. })
        ));
        let reply = |next: Option<u64>| Ok(serde_json::json!({"page":null,"next":next}));
        assert!(
            find.take_result(&mut page, reply(Some(1_048_576)))
                .unwrap()
                .contains("1048576")
        );
        assert!(matches!(
            find.begin("a".into(), &page, true),
            Ok(Operation::SearchBytes {
                start: 1_048_576,
                ..
            })
        ));
        assert_eq!(
            find.take_result(&mut page, reply(None)).as_deref(),
            Some(exhausted(true))
        );
        assert!(find.begin("a".into(), &page, true).is_err());
        assert!(matches!(
            find.begin("a".into(), &page, false),
            Ok(Operation::SearchBytes {
                start: 1_999_999,
                forward: false,
                ..
            })
        ));
        assert_eq!(page.offset, 0);
    }

    #[test]
    fn byte_search_steps_by_one_and_keeps_the_last_hit_if_a_read_fails() {
        let mut find = Find {
            query: "0000".into(),
            ..Default::default()
        };
        let mut page = BytePreview {
            file_size: 4,
            offset: 0,
            bytes: vec![0; 4],
        };
        find.begin("a".into(), &page, true).unwrap();
        let reply = serde_json::json!({"page":page,"next":null});
        assert!(find.take_result(&mut page, Ok(reply)).is_none());
        assert_eq!(find.matched, 2);
        assert!(find.begin("a".into(), &page, false).is_err());
        assert!(matches!(
            find.begin("a".into(), &page, true),
            Ok(Operation::SearchBytes { start: 1, .. })
        ));
        assert!(
            find.take_result(&mut page, Err("disconnected".into()))
                .unwrap()
                .contains("disconnected")
        );
        assert_eq!(find.matched, 2);
        assert_eq!(page.offset, 0);
        find.reset();
        assert_eq!(find.matched, 0);
    }

    #[test]
    fn byte_preview_requires_hex_pairs_or_explicit_literal_utf8() {
        assert_eq!(pattern(" 00FF 20  aA ", false).unwrap(), [0, 255, 32, 170]);
        for bad in ["", " ", "1", "0x00", "+F", "A B", "é", "FG"] {
            assert!(pattern(bad, false).is_err());
        }
        assert_eq!(pattern(" é ", true).unwrap(), " é ".as_bytes());
        assert!(pattern(&"a".repeat(BYTE_PATTERN_LIMIT * 2), false).is_ok());
        assert!(pattern(&"xx".repeat(BYTE_PATTERN_LIMIT), true).is_err());
        assert!(pattern(&"ff".repeat(BYTE_PATTERN_LIMIT + 1), false).is_err());
    }
}
