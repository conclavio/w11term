//! One bounded Health sample shared by the SSH capture forms.
use super::*;
use flame_graph::Connection;
use std::num::NonZeroU32;
use w11term::diagnostic_text::{approval_text, bytes};
use w11term::ssh::health::{ProcessScope, Processes, Target};

pub enum Action {
    Toggle,
    Filter(Arc<()>, String),
    Page(Arc<()>, usize),
    Pick(Arc<()>, NonZeroU32),
}

struct Row {
    pid: NonZeroU32,
    name: String,
    started: u64,
    rss: u64,
}

pub struct Picker {
    source: Connection,
    ticket: Arc<()>,
    rows: Vec<Row>,
    partial: bool,
    query: String,
    page: usize,
}

impl Picker {
    pub(super) fn load(source: Connection, target: Target) -> anyhow::Result<Self> {
        let (_cancel, receiver) = tokio::sync::oneshot::channel();
        let snapshot = target.sample_blocking(ProcessScope::Basic, receiver)?;
        let Processes::Sample(sample) = snapshot.processes else {
            anyhow::bail!("Process list unavailable. Enter a PID manually.");
        };
        let mut rows: Vec<_> = sample
            .readings(None)
            .iter()
            .filter_map(|(process, _)| {
                Some(Row {
                    pid: NonZeroU32::new(process.pid)?,
                    name: approval_text(&process.name),
                    started: process.start_ticks(),
                    rss: process.resident_bytes,
                })
            })
            .collect();
        rows.sort_by_key(|row| (std::cmp::Reverse(row.rss), row.pid));
        Ok(Self {
            source,
            ticket: Arc::new(()),
            rows,
            partial: sample.partial,
            query: String::new(),
            page: 0,
        })
    }

    pub(super) fn current(&self, source: Option<Connection>) -> bool {
        source == Some(self.source)
    }

    fn matches(&self) -> Vec<&Row> {
        let query = self.query.trim().to_lowercase();
        let exact = query.parse::<NonZeroU32>().ok();
        let mut results = Vec::new();
        for row in &self.rows {
            if exact == Some(row.pid) {
                results.insert(0, row);
            } else if query.is_empty()
                || row.pid.to_string().contains(&query)
                || row.name.to_lowercase().contains(&query)
            {
                results.push(row);
            }
        }
        results
    }

    pub(super) fn apply(
        &mut self,
        source: Option<Connection>,
        action: Action,
    ) -> Option<(NonZeroU32, u64)> {
        if !self.current(source) {
            return None;
        }
        match action {
            Action::Filter(ticket, query)
                if Arc::ptr_eq(&ticket, &self.ticket) && self.query != query =>
            {
                self.query = query;
                self.page = 0;
                None
            }
            Action::Page(ticket, page) if Arc::ptr_eq(&ticket, &self.ticket) => {
                if self.page.abs_diff(page) == 1 && page < self.matches().len().div_ceil(LIMIT) {
                    self.page = page;
                }
                None
            }
            Action::Pick(ticket, pid) if Arc::ptr_eq(&ticket, &self.ticket) => self
                .matches()
                .into_iter()
                .skip(self.page * LIMIT)
                .take(LIMIT)
                .find(|row| row.pid == pid)
                .map(|row| (pid, row.started)),
            _ => None,
        }
    }
}

const LIMIT: usize = 6;

pub(super) fn editor(
    pid: &str,
    control: TextBox,
    picker: Option<&Picker>,
    enabled: bool,
    send: impl Fn(Action) -> Message + Clone + 'static,
    ctx: &ViewContext<TerminalApp>,
) -> KeyedView {
    let toggle = send.clone();
    let name = if picker.is_some() {
        "Close process search"
    } else {
        "Find Linux process"
    };
    let mut fields = vec![KeyedView::new(
        "pid-editor",
        StackPanel::new().spacing(4.0).children((
            TextBlock::new().text("Linux process ID"),
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(4.0)
                .children((
                    control.automation_name("Linux process ID").text(pid),
                    title_tools::button(name)
                        .grid_column(1)
                        .is_enabled(enabled)
                        .on_click(ctx.callback(move |_| toggle(Action::Toggle)))
                        .content(FontIcon::new().glyph(if picker.is_some() {
                            "\u{e711}"
                        } else {
                            "\u{e721}"
                        }))
                        .tooltip_with(title_tools::below(name)),
                )),
        )),
    )];
    if let Some(picker) = picker {
        let matches = picker.matches();
        let ticket = picker.ticket.clone();
        let filter = send.clone();
        fields.push(KeyedView::new(
            "filter",
            TextBox::new()
                .automation_name("Filter Linux processes")
                .placeholder_text("Process name or PID")
                .is_enabled(enabled)
                .text(&picker.query)
                .on_text_changed(
                    ctx.callback(move |text| filter(Action::Filter(ticket.clone(), text))),
                ),
        ));
        let count = matches.len();
        let start = picker.page * LIMIT;
        let end = (start + LIMIT).min(count);
        let hint = if count == 0 {
            "No matching processes".to_owned()
        } else {
            format!("{}–{end} of {count}", start + 1)
        };
        let suffix = if picker.partial {
            " · Partial sample"
        } else {
            ""
        };
        let summary = TextBlock::new()
            .text(format!("{hint}{suffix}"))
            .vertical_alignment(VerticalAlignment::Center)
            .text_wrapping(TextWrapping::Wrap);
        if count > LIMIT {
            let step = |name: &'static str, glyph: &'static str, column, page, available| {
                let ticket = picker.ticket.clone();
                let navigate = send.clone();
                title_tools::button(name)
                    .grid_column(column)
                    .width(32.0)
                    .height(32.0)
                    .is_enabled(enabled && available)
                    .on_click(ctx.callback(move |_| navigate(Action::Page(ticket.clone(), page))))
                    .content(FontIcon::new().glyph(glyph))
                    .tooltip_with(title_tools::below(name))
            };
            fields.push(KeyedView::new(
                "pages",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(4.0)
                    .children((
                        summary,
                        step(
                            "Previous Linux processes",
                            "\u{e76b}",
                            1,
                            picker.page.saturating_sub(1),
                            start > 0,
                        ),
                        step(
                            "Next Linux processes",
                            "\u{e76c}",
                            2,
                            picker.page + 1,
                            end < count,
                        ),
                    )),
            ));
        } else if count == 0 || picker.partial {
            fields.push(KeyedView::new("count", summary));
        }
        if count > 0 {
            fields.push(KeyedView::new(
                "columns",
                health::ranking_row("PID", "Name", "RSS", true),
            ));
        }
        for row in &matches[start..end] {
            let ticket = picker.ticket.clone();
            let pick = send.clone();
            let pid = row.pid;
            let label = format!("Select PID {pid} · {}", row.name);
            fields.push(KeyedView::new(
                pid.to_string(),
                health::process_button(
                    health::ranking_row(&pid.to_string(), &row.name, &bytes(row.rss), false),
                    label,
                    enabled,
                    ctx.callback(move |_| pick(Action::Pick(ticket.clone(), pid))),
                ),
            ));
        }
    }
    KeyedView::new("pid", StackPanel::new().spacing(4.0).keyed_children(fields))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_visible_rows_on_the_original_ssh_generation_are_selectable() {
        let source = Connection {
            pane: 8,
            generation: 42,
        };
        let ticket = Arc::new(());
        let mut picker = Picker {
            source,
            ticket: ticket.clone(),
            rows: (40..60)
                .map(|id| Row {
                    pid: NonZeroU32::new(id).unwrap(),
                    started: u64::from(id) + 10,
                    name: if id == 59 { "web worker" } else { "worker" }.into(),
                    rss: 128,
                })
                .collect(),
            query: String::new(),
            page: 0,
            partial: true,
        };
        let pid = NonZeroU32::new(59).unwrap();
        let choose = || Action::Pick(ticket.clone(), pid);
        assert_eq!(picker.apply(Some(source), choose()), None);
        for page in 1..=3 {
            picker.apply(Some(source), Action::Page(ticket.clone(), page));
        }
        assert_eq!(picker.apply(Some(source), choose()), Some((pid, 69)));
        let first = NonZeroU32::new(40).unwrap();
        assert_eq!(
            picker.apply(Some(source), Action::Pick(ticket.clone(), first)),
            None
        );
        picker.apply(Some(source), Action::Page(ticket.clone(), 4));
        picker.apply(Some(source), Action::Page(Arc::new(()), 2));
        picker.apply(None, Action::Page(ticket.clone(), 2));
        assert_eq!(picker.page, 3);
        picker.apply(Some(source), Action::Filter(ticket.clone(), "WEB".into()));
        assert_eq!(picker.page, 0);
        assert_eq!(picker.apply(Some(source), choose()), Some((pid, 69)));
        assert_eq!(
            picker.apply(
                Some(Connection {
                    generation: 43,
                    ..source
                }),
                choose()
            ),
            None
        );
        assert_eq!(
            picker.apply(Some(source), Action::Pick(Arc::new(()), pid)),
            None
        );
        picker.query = "59".into();
        assert_eq!(picker.matches()[0].pid, pid);
    }
}
