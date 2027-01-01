//! Copy visible previews immediately or copy and save complete matches on a worker.
use super::*;
use w11term::clipboard;

const FULL: &str = "Copy full entry";
const NUMBER: &str = "Copy line number";
const NUMBERED: &str = "Copy page with line numbers";
const MATCHES: &str = "Copy all matching lines";
const TIMED: &str = "Copy all matches with elapsed times";
const SAVE: &str = "Save all matching lines…";
const SAVE_TIMED: &str = "Save all matches with elapsed times…";

mod matches;

#[cfg(test)]
mod tests;

pub(super) enum Choice {
    Page,
    Menu(String),
}

impl Reader {
    fn page_text(&self, numbered: bool) -> String {
        use std::fmt::Write;
        let mut text = String::new();
        for (i, row) in self.page.rows.iter().enumerate() {
            if i != 0 {
                text.push_str("\r\n");
            }
            if numbered {
                let _ = write!(text, "{}\t", self.source.snapshot.first + row.line + 1);
            }
            text.push_str(&row.text);
        }
        text
    }

    pub(super) fn copy(&mut self, choice: Choice, ctx: &ComponentContext<Self>) {
        if self.page.rows.is_empty() {
            return;
        }
        self.live.pause();
        let (text, status) = match &choice {
            Choice::Menu(name) if matches!(name.as_str(), MATCHES | TIMED | SAVE | SAVE_TIMED) => {
                self.export_matches(name, ctx);
                return;
            }
            Choice::Menu(name) if name == FULL => {
                self.request_entry(entry::Request::Copy(clipboard::sequence()), ctx);
                return;
            }
            Choice::Menu(name) if name == NUMBER => {
                let Some(line) = self.active_line() else {
                    return;
                };
                let number = self.source.snapshot.first + line + 1;
                (number.to_string(), format!("Copied line number {number}"))
            }
            Choice::Menu(name) if name == NUMBERED => (
                self.page_text(true),
                "Copied the displayed page with line numbers".into(),
            ),
            Choice::Page => (
                self.page_text(false),
                if self.page.rows.len() == 1 {
                    "Copied the displayed line".into()
                } else {
                    format!("Copied {} displayed lines", self.page.rows.len())
                },
            ),
            _ => return,
        };
        self.notice = Some(match clipboard::write(&text) {
            Ok(()) => status,
            Err(error) => format!("Could not copy log text. {error:#}"),
        });
    }

    pub(super) fn finish_copy(
        &mut self,
        success: String,
        sequence: u32,
        text: Result<String, String>,
    ) {
        self.notice = Some(
            match text.and_then(|text| {
                clipboard::try_write_if_sequence(&text, sequence)
                    .map_err(|error| format!("{error:#}"))
            }) {
                Ok(true) => success,
                Ok(false) => "The clipboard changed. Kept its newer contents.".into(),
                Err(error) => format!("Could not copy log text. {error}"),
            },
        );
    }

    pub(super) fn copy_controls(&self, ctx: &ViewContext<Self>) -> View {
        let revision = self.revision;
        let enabled = self.ready() && !self.page.rows.is_empty();
        let mut items = Vec::new();
        if self.active_line().is_some() {
            items.push(MenuItem::item("entry", FULL));
            items.push(MenuItem::item("number", NUMBER));
        }
        items.push(MenuItem::item("numbered", NUMBERED));
        if self.page.filter.is_some() && !self.page.rows.is_empty() {
            items.push(MenuItem::separator("matches"));
            items.push(MenuItem::item("all", MATCHES));
            if self.reference.is_some() {
                items.push(MenuItem::item("timed", TIMED));
            }
            items.push(MenuItem::separator("save"));
            items.push(MenuItem::item("save-all", SAVE));
            if self.reference.is_some() {
                items.push(MenuItem::item("save-timed", SAVE_TIMED));
            }
        }
        StackPanel::new()
            .grid_column(3)
            .vertical_alignment(VerticalAlignment::Center)
            .orientation(Orientation::Horizontal)
            .spacing(2.0)
            .children((
                if self.active_line().is_some() {
                    title_tools::button("View full entry")
                        .is_enabled(enabled)
                        .on_click(ctx.callback(move |_| Edit::Inspect(revision)))
                        .content(
                            FontIcon::new()
                                .glyph("\u{e890}")
                                .tooltip_with(title_tools::below("View full entry")),
                        )
                } else {
                    View::empty()
                },
                Button::new()
                    .is_enabled(enabled)
                    .automation_name("Copy displayed log page")
                    .on_click(ctx.callback(move |_| Edit::Copy(Choice::Page, revision)))
                    .content(
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(7.0)
                            .children((
                                FontIcon::new().glyph("\u{e8c8}"),
                                TextBlock::new().text("Copy page").tooltip_with(
                                    title_tools::below("Copy displayed text without line numbers"),
                                ),
                            )),
                    ),
                title_tools::button("More log copy options")
                    .width(24.0)
                    .height(32.0)
                    .is_enabled(enabled)
                    .content(TextBlock::new().text("▾").tooltip_with(title_tools::below(
                        "Copy entries or line numbers, or save all matches",
                    )))
                    .menu(Menu::new(
                        items,
                        ctx.callback(move |name| Edit::Copy(Choice::Menu(name), revision)),
                    )),
            ))
    }
}
