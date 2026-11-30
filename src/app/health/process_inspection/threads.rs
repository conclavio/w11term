use super::*;
use w11term::ssh::health::process_threads::{LIMIT, ThreadReading};

const PAGE: usize = 20;

impl Browser {
    pub(super) fn thread_rows(
        &self,
        snapshot: &ThreadSnapshot,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let visit = self.visit.clone();
        let query = self.query.trim().to_lowercase();
        let tid = query.parse::<u32>().ok();
        let matches: Vec<_> = snapshot
            .threads
            .iter()
            .filter(|thread| {
                tid.map_or_else(
                    || thread.name.to_lowercase().contains(&query),
                    |tid| thread.tid.get() == tid,
                )
            })
            .collect();
        let mut rows = vec![
            KeyedView::new(
                "interval",
                caption(&format!(
                    "CPU over {:.2} s · 100% is one logical CPU",
                    snapshot.interval.as_secs_f64()
                )),
            ),
            KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Filter process threads")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by thread name or TID")
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |text| dispatch(Action::Filter(visit.clone(), text))),
                    ),
            ),
            KeyedView::new(
                "count",
                caption(&format!(
                    "{} of {} threads",
                    matches.len(),
                    snapshot.threads.len()
                )),
            ),
        ];
        if snapshot.partial {
            rows.push(KeyedView::new(
                "coverage",
                caption(&format!(
                    "Thread scan was partial · At most {LIMIT} threads sampled"
                )),
            ));
        }
        let pages = matches.len().div_ceil(PAGE);
        let page = self.page.min(pages.saturating_sub(1));
        if pages > 1 {
            let button = |label, enabled, to| {
                let visit = self.visit.clone();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| dispatch(Action::Page(visit.clone(), to))))
                    .content(label)
            };
            rows.push(KeyedView::new(
                "navigation",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((
                        button("Previous page", page > 0, page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", page + 1)),
                        button("Next page", page + 1 < pages, page + 1),
                    )),
            ));
        }
        rows.extend(
            matches
                .into_iter()
                .skip(page * PAGE)
                .take(PAGE)
                .map(thread_row),
        );
        rows
    }
}

fn thread_row(thread: &ThreadReading) -> KeyedView {
    let state = match thread.state {
        'R' => "Running",
        'S' => "Sleeping",
        'D' => "Uninterruptible sleep",
        'T' => "Stopped",
        't' => "Tracing stop",
        'I' => "Idle",
        'Z' => "Zombie",
        'X' | 'x' => "Dead",
        'P' => "Parked",
        _ => "Unknown state",
    };
    let cpu = thread.cpu_tenths_percent.map_or_else(
        || "CPU unavailable".to_owned(),
        |tenths| format!("CPU {}.{}%", tenths / 10, tenths % 10),
    );
    let mut values = format!("{cpu} · {state}");
    if let Some(cpu) = thread.last_cpu {
        values.push_str(&format!(" · Last CPU {cpu}"));
    }
    let name = diagnostics::safe_text(&thread.name);
    let title = if name.is_empty() {
        format!("TID {}", thread.tid)
    } else {
        format!("{name} · TID {}", thread.tid)
    };
    KeyedView::new(format!("thread-{}", thread.tid), detail(&title, &values))
}
