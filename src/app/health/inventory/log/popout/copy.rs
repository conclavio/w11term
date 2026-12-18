//! Copy the visible previews immediately, or request a single complete line.
use super::*;
use anyhow::{Context, ensure};
use w11term::clipboard;

const FULL: &str = "Copy full entry";
const NUMBER: &str = "Copy line number";
const NUMBERED: &str = "Copy page with line numbers";

#[cfg(test)]
mod tests;

pub(super) enum Choice {
    Page,
    Menu(String),
}

impl Source {
    fn entry(&self, line: usize, cancel: &TransferCancel) -> anyhow::Result<String> {
        ensure!(!cancel.is_cancelled(), "Copy cancelled");
        let disk;
        let text = match &self.snapshot.lines {
            Lines::InMemory(lines) => lines
                .get(line)
                .context("The log entry is unavailable")?
                .as_ref(),
            Lines::Indexed(index) => {
                disk = index.copy_line(line, cancel)?;
                &disk
            }
        };
        let text = self.timestamps.for_line(text);
        ensure!(
            text.len() <= clipboard::MAX_TEXT,
            "The log entry exceeds the 1 MiB clipboard limit"
        );
        Ok(text.into_owned())
    }
}

impl Reader {
    fn active_line(&self) -> Option<usize> {
        let line = self
            .page
            .context
            .map(|context| context.line)
            .or(self.focus)?;
        self.page
            .rows
            .iter()
            .any(|row| row.line == line)
            .then_some(line)
    }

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
            Choice::Menu(name) if name == FULL => {
                let Some(line) = self.active_line() else {
                    return;
                };
                let sequence = clipboard::sequence();
                let source = self.source.clone();
                let ticket = self.prepare();
                let Some(job) = &self.pending else { return };
                let cancel = job.cancel.clone();
                let rejected = Edit::EntryReady(
                    ticket.clone(),
                    line,
                    sequence,
                    Err("Reader unavailable. Try again.".into()),
                );
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let result = source
                            .entry(line, &cancel)
                            .map_err(|error| format!("{error:#}"));
                        Edit::EntryReady(ticket, line, sequence, result)
                    },
                    rejected,
                );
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

    pub(super) fn finish_copy(&mut self, line: usize, sequence: u32, text: Result<String, String>) {
        self.pending = None;
        if self.active_line() != Some(line) {
            return;
        }
        self.notice = Some(
            match text.and_then(|text| {
                clipboard::try_write_if_sequence(&text, sequence)
                    .map_err(|error| format!("{error:#}"))
            }) {
                Ok(true) => format!(
                    "Copied full entry at line {}",
                    self.source.snapshot.first + line + 1
                ),
                Ok(false) => "The clipboard changed. Kept its newer contents.".into(),
                Err(error) => format!("Could not copy this entry. {error}"),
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
        StackPanel::new()
            .grid_column(3)
            .vertical_alignment(VerticalAlignment::Center)
            .orientation(Orientation::Horizontal)
            .spacing(2.0)
            .children((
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
                        "Copy a highlighted entry or include line numbers",
                    )))
                    .menu(Menu::new(
                        items,
                        ctx.callback(move |name| Edit::Copy(Choice::Menu(name), revision)),
                    )),
            ))
    }
}
