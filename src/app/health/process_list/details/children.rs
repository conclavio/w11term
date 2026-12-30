//! Direct children in the same sample, independent of the outer list filter.
use super::*;

const PER_PAGE: usize = 6;

#[derive(Default)]
pub(super) struct List {
    expanded: bool,
    query: String,
    page: usize,
}

pub enum Edit {
    Expand(bool),
    Filter(String),
    Page(usize),
    Inspect(u32, u64),
}

fn action(visit: &Arc<()>, edit: Edit) -> Message {
    dispatch(Action::Children(visit.clone(), edit))
}

struct Sample<'a> {
    rows: Vec<&'a Row>,
    total: usize,
    partial: bool,
}

impl<'a> Sample<'a> {
    fn new(parent: &Inspection, rows: &'a [Row], partial: bool) -> Option<Self> {
        let pid = parent.target.pid.get();
        let supervisor = rows
            .iter()
            .find(|row| row.pid == pid && row.started == parent.target.started)?;
        let mut children: Vec<_> = rows
            .iter()
            .filter(|row| {
                row.parent_pid == Some(pid)
                    && row.pid != pid
                    && row.pid != 0
                    && row.started >= supervisor.started
                    && supervisor.parent_pid != Some(row.pid)
            })
            .collect();
        let total = children.len();
        if total == 0 {
            return None;
        }
        if parent.children.expanded {
            let query = parent.children.query.trim().to_lowercase();
            if let Ok(id) = query.parse::<u32>() {
                children.retain(|row| row.pid == id);
            } else if !query.is_empty() {
                children.retain(|row| row.folded.contains(&query));
            }
            children.sort_unstable_by_key(|row| row.pid);
        }
        Some(Self {
            rows: children,
            total,
            partial,
        })
    }

    fn last(&self) -> usize {
        self.rows.len().saturating_sub(1) / PER_PAGE
    }

    fn page(&self, page: usize) -> impl Iterator<Item = &'a Row> + '_ {
        self.rows
            .iter()
            .copied()
            .skip(page.min(self.last()) * PER_PAGE)
            .take(PER_PAGE)
    }

    fn for_panel(panel: &'a Panel, current: &Inspection) -> Option<Self> {
        let ranks = panel.reading.as_ref()?.rankings.as_ref()?;
        Self::new(current, &ranks.process_rows, ranks.memory_partial)
    }
}

fn can_open(path: &[Inspection], row: &Row) -> bool {
    path.len() < MAX_RELATED && !path.iter().any(|prior| prior.target.pid.get() == row.pid)
}

impl TerminalApp {
    pub(super) fn child_action(
        &mut self,
        visit: &Arc<()>,
        edit: Edit,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(current) = self.health.active_details(visit) else {
            return;
        };
        if !matches!(current.state, State::Ready(_)) {
            return;
        }
        let Some(children) = Sample::for_panel(&self.health, current) else {
            return;
        };
        let expanded = current.children.expanded;
        if let Edit::Inspect(pid, started) = edit {
            let Some(list) = self.health.processes.as_ref() else {
                return;
            };
            let Some(row) = children
                .page(current.children.page)
                .find(|r| r.pid == pid && r.started == started)
            else {
                return;
            };
            if expanded
                && can_open(&list.inspection_path, row)
                && let Some(pid) = NonZeroU32::new(pid)
            {
                let target = ProcessTarget {
                    source: current.source(),
                    pid,
                    started,
                    name: row.name.clone(),
                };
                self.inspect_health_process(target, Open::Related, ctx);
            }
            return;
        }
        let last = children.last();
        let Some(list) = self
            .health
            .processes
            .as_mut()
            .and_then(|list| list.inspection.as_mut())
        else {
            return;
        };
        let state = &mut list.children;
        match edit {
            Edit::Expand(open) => state.expanded = open,
            Edit::Page(page) if expanded => state.page = page.min(last),
            Edit::Filter(query) if expanded && query != state.query => {
                state.query = query;
                state.page = 0;
            }
            _ => {}
        }
    }
}

pub(super) fn view(
    panel: &Panel,
    current: &Inspection,
    ctx: &ViewContext<TerminalApp>,
) -> Option<KeyedView> {
    let sample = Sample::for_panel(panel, current)?;
    let mut header = format!("Child processes · {}", sample.total);
    if sample.partial {
        header.push_str(" · Partial scan");
    }
    let expanded = current.children.expanded;
    let content = if expanded {
        let path = &panel.processes.as_ref()?.inspection_path;
        sample.content(current, path, ctx)
    } else {
        View::empty()
    };
    let visit = current.visit.clone();
    Some(KeyedView::new(
        "children",
        Expander::new()
            .automation_name("Child processes")
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(expanded)
            .on_is_expanded_changed(ctx.callback(move |open| action(&visit, Edit::Expand(open))))
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(header)),
                SlotView::new(ExpanderSlot::Content, content),
            ]),
    ))
}

impl Sample<'_> {
    fn content(
        &self,
        current: &Inspection,
        path: &[Inspection],
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let filter = current.visit.clone();
        let state = &current.children;
        let page = state.page.min(self.last());
        let mut body = vec![
            KeyedView::new(
                "source",
                caption("Direct children at sample time · Open a row to check the live PID."),
            ),
            KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Filter child processes")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Child name or PID")
                    .text(&state.query)
                    .on_text_changed(ctx.callback(move |q| action(&filter, Edit::Filter(q)))),
            ),
        ];
        if self.rows.is_empty() {
            body.push(KeyedView::new(
                "empty",
                caption("No matching child processes"),
            ));
        } else {
            let columns = || {
                Grid::new()
                    .columns([
                        GridLength::Pixel(58.),
                        GridLength::STAR,
                        GridLength::Pixel(72.),
                    ])
                    .column_spacing(4.)
            };
            body.push(KeyedView::new(
                "header",
                columns().margin(Thickness::new(6., 0., 6., 0.)).children((
                    caption("PID"),
                    caption("Name").grid_column(1),
                    caption("RSS")
                        .grid_column(2)
                        .horizontal_alignment(HorizontalAlignment::Right),
                )),
            ));
            for row in self.page(page) {
                let visit = current.visit.clone();
                let (pid, started) = (row.pid, row.started);
                let available = can_open(path, row);
                let hint = if available {
                    row.name.clone()
                } else if path.len() >= MAX_RELATED {
                    "Go back before opening more processes".into()
                } else {
                    format!("{} · Already in the Back history", row.name)
                };
                body.push(KeyedView::new(
                    format!("child-{pid}"),
                    Button::new()
                        .automation_name(format!("Inspect child PID {pid}"))
                        .style(ButtonStyle::Subtle)
                        .padding(Thickness::new(6., 4., 6., 4.))
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Stretch)
                        .is_enabled(available)
                        .on_click(
                            ctx.callback(move |_| action(&visit, Edit::Inspect(pid, started))),
                        )
                        .content(
                            columns().children((
                                TextBlock::new().text(pid.to_string()),
                                TextBlock::new()
                                    .grid_column(1)
                                    .text(&row.name)
                                    .text_trimming(TextTrimming::CharacterEllipsis),
                                caption(&bytes(row.resident))
                                    .grid_column(2)
                                    .horizontal_alignment(HorizontalAlignment::Right),
                            )),
                        )
                        .tooltip_with(title_tools::below(hint)),
                ));
            }
        }
        if self.last() > 0 {
            let nav = |label: &'static str, glyph: &'static str, next: usize| {
                let visit = current.visit.clone();
                title_tools::button(label)
                    .width(32.)
                    .height(28.)
                    .is_enabled(next != page && next <= self.last())
                    .on_click(ctx.callback(move |_| action(&visit, Edit::Page(next))))
                    .content(
                        FontIcon::new()
                            .glyph(glyph)
                            .tooltip_with(title_tools::below(label)),
                    )
            };
            body.push(KeyedView::new(
                "page",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.)
                    .children((
                        nav(
                            "Previous child processes",
                            "\u{e76b}",
                            page.saturating_sub(1),
                        ),
                        caption(&format!("{} / {}", page + 1, self.last() + 1))
                            .vertical_alignment(VerticalAlignment::Center),
                        nav("Next child processes", "\u{e76c}", page + 1),
                    )),
            ));
        }
        StackPanel::new().spacing(3.).keyed_children(body)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::row;
    use super::super::tests::loading_details;
    use super::*;

    fn linked(pid: u32, ppid: u32, start: u64) -> Row {
        Row {
            parent_pid: Some(ppid),
            started: start,
            ..row(pid, "Worker", 1, None)
        }
    }

    #[test]
    fn sampled_links_need_the_supervisor_identity_and_plausible_birth_order() {
        let supervisor = loading_details(false);
        let rows = [
            linked(42, 1, 7),
            linked(1, 42, 7),
            linked(0, 42, 7),
            linked(10, 42, 6),
            linked(11, 42, 7),
            linked(12, 11, 8),
        ];
        let sample = Sample::new(&supervisor, &rows, true).unwrap();
        assert!(sample.partial);
        assert_eq!(sample.total, 1);
        assert_eq!(sample.rows[0].pid, 11);
        assert!(Sample::new(&supervisor, &rows[1..], false).is_none());
        assert!(Sample::new(&supervisor, &[linked(42, 1, 6), linked(11, 42, 7)], false).is_none());
        let mut prior = loading_details(false);
        prior.target.pid = NonZeroU32::new(11).unwrap();
        assert!(!can_open(&[prior], sample.rows[0]));
        assert!(can_open(&[], sample.rows[0]));
    }

    #[test]
    fn children_are_paged_by_pid_and_can_be_found_without_changing_the_outer_list() {
        let mut supervisor = loading_details(false);
        supervisor.children.expanded = true;
        let mut rows = vec![linked(42, 1, 7)];
        rows.extend((100..113).rev().map(|id| linked(id, 42, 9)));
        supervisor.children.query = "woRK".into();
        let sample = Sample::new(&supervisor, &rows, false).unwrap();
        assert_eq!(sample.page(0).count(), PER_PAGE);
        assert_eq!(sample.last(), 2);
        assert_eq!(sample.page(2).next().unwrap().pid, 112);
        supervisor.children.query = " 101 ".into();
        let result = Sample::new(&supervisor, &rows, false).unwrap();
        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.rows[0].pid, 101);
        supervisor.children.query = "999".into();
        let empty = Sample::new(&supervisor, &rows, false).unwrap();
        assert_eq!(empty.page(1).count(), 0);
    }
}
