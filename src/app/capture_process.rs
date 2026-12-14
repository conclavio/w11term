//! One bounded Health sample shared by the SSH capture forms.
use super::*;
use flame_graph::Connection;
use std::num::NonZeroU32;
use w11term::diagnostic_text::{approval_text, bytes};
use w11term::ssh::health::{ProcessScope, Processes, Target};

pub enum Action {
    Toggle,
    Filter(Arc<()>, String),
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
            Action::Filter(ticket, query) if Arc::ptr_eq(&ticket, &self.ticket) => {
                self.query = query;
                None
            }
            Action::Pick(ticket, pid) if Arc::ptr_eq(&ticket, &self.ticket) => self
                .matches()
                .into_iter()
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
        let hint = if count == 0 {
            "No matching processes".into()
        } else if count > LIMIT {
            format!("Showing {LIMIT} of {count} · Type to narrow")
        } else {
            "PID · Process · Memory".into()
        };
        let suffix = if picker.partial {
            " · Partial sample"
        } else {
            ""
        };
        fields.push(KeyedView::new(
            "count",
            TextBlock::new()
                .text(format!("{hint}{suffix}"))
                .text_wrapping(TextWrapping::Wrap),
        ));
        for row in matches.into_iter().take(LIMIT) {
            let ticket = picker.ticket.clone();
            let pick = send.clone();
            let pid = row.pid;
            let label = format!("Select PID {pid} · {}", row.name);
            fields.push(KeyedView::new(
                pid.to_string(),
                Button::new()
                    .automation_name(&label)
                    .is_enabled(enabled)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .padding(Thickness::xy(6., 3.))
                    .on_click(ctx.callback(move |_| pick(Action::Pick(ticket.clone(), pid))))
                    .content(
                        Grid::new()
                            .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                            .column_spacing(8.0)
                            .children((
                                TextBlock::new().text(pid.to_string()),
                                TextBlock::new()
                                    .grid_column(1)
                                    .text(&row.name)
                                    .text_trimming(TextTrimming::CharacterEllipsis),
                                TextBlock::new()
                                    .grid_column(2)
                                    .text(bytes(row.rss))
                                    .font_size(12.0),
                            )),
                    )
                    .tooltip_with(title_tools::below(&label)),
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
            partial: true,
        };
        let pid = NonZeroU32::new(59).unwrap();
        let choose = || Action::Pick(ticket.clone(), pid);
        assert_eq!(picker.apply(Some(source), choose()), None);
        picker.apply(Some(source), Action::Filter(ticket.clone(), "WEB".into()));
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
