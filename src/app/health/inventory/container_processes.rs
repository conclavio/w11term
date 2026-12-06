use super::*;

#[derive(Clone, Copy)]
enum Sort {
    Cpu,
    Memory,
    Pid,
}

impl Sort {
    const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Cpu, "CPU (lifetime)"),
        (Self::Memory, "Resident memory"),
        (Self::Pid, "PID"),
    ];
}

pub enum Edit {
    Filter(String),
    Sort(usize),
    Page(usize),
}

pub(super) struct Panel {
    visit: Arc<()>,
    pub requested: bool,
    snapshot: Option<ContainerProcesses>,
    error: Option<String>,
    query: String,
    sort: usize,
    page: usize,
}

impl Panel {
    pub fn new() -> Self {
        Self {
            visit: Arc::new(()),
            requested: true,
            snapshot: None,
            error: None,
            query: String::new(),
            sort: 0,
            page: 0,
        }
    }

    pub fn edit(&mut self, visit: &Arc<()>, edit: Edit) {
        if !Arc::ptr_eq(visit, &self.visit) {
            return;
        }
        match edit {
            Edit::Filter(query) if query != self.query => {
                self.query = query;
                self.page = 0;
            }
            Edit::Sort(index) if index < Sort::OPTIONS.len() && index != self.sort => {
                self.sort = index;
                self.page = 0;
            }
            Edit::Page(page) => self.page = page.min(self.matches().len().saturating_sub(1) / PAGE),
            _ => {}
        }
    }

    pub fn finish(&mut self, result: Result<ContainerProcesses, String>) {
        match result {
            Ok(snapshot) => {
                self.snapshot = Some(snapshot);
                self.error = None;
                self.page = self.page.min(self.matches().len().saturating_sub(1) / PAGE);
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn has_filter(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.processes.is_empty())
    }

    fn matches(&self) -> Vec<&ContainerProcess> {
        let query = self.query.trim().to_lowercase();
        let pid = query.parse::<u32>().ok();
        let mut rows: Vec<_> = self
            .snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.processes)
            .filter(|row| {
                query.is_empty()
                    || pid.is_some_and(|pid| row.pid == pid || row.parent_pid == pid)
                    || row.name.to_lowercase().contains(&query)
            })
            .collect();
        rows.sort_unstable_by(|left, right| {
            match Sort::OPTIONS[self.sort].0 {
                Sort::Cpu => right
                    .cpu_percent
                    .unwrap_or(-1.0)
                    .total_cmp(&left.cpu_percent.unwrap_or(-1.0)),
                Sort::Memory => right.resident_bytes.cmp(&left.resident_bytes),
                Sort::Pid => std::cmp::Ordering::Equal,
            }
            .then_with(|| left.pid.cmp(&right.pid))
        });
        rows
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let mut fields = Vec::new();
        if self.requested || pending {
            fields.push(KeyedView::new(
                "loading",
                caption("Reading Docker processes…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = triage::display_output(error);
            let text = if self.snapshot.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            fields.push(KeyedView::new("error", caption(&text)));
        }
        let Some(snapshot) = &self.snapshot else {
            return fields;
        };
        if snapshot.processes.is_empty() {
            fields.push(KeyedView::new(
                "state",
                caption(&format!("Container state · {}", snapshot.state)),
            ));
            fields.push(KeyedView::new(
                "empty",
                caption("Docker reports no running processes."),
            ));
            return fields;
        }
        let filter = self.visit.clone();
        let sort = self.visit.clone();
        fields.extend([
            KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Filter container processes")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by name, PID, or parent PID")
                    .text(&self.query)
                    .on_text_changed(ctx.callback(move |query| {
                        message(Action::ContainerProcesses(
                            filter.clone(),
                            Edit::Filter(query),
                        ))
                    })),
            ),
            KeyedView::new(
                "sort",
                ComboBox::new()
                    .automation_name("Sort container processes")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .items_source(Sort::OPTIONS.map(|(_, label)| label))
                    .selected_index(Some(self.sort))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            message(Action::ContainerProcesses(sort.clone(), Edit::Sort(index)))
                        })
                    })),
            ),
        ]);
        let rows = self.matches();
        fields.push(KeyedView::new(
            "total",
            caption(&format!(
                "{} of {} processes",
                rows.len(),
                snapshot.processes.len()
            )),
        ));
        let pages = rows.len().div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(Action::ContainerProcesses(visit.clone(), Edit::Page(page)))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button("Previous", self.page > 0, self.page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        button("Next", self.page + 1 < pages, self.page + 1),
                    )),
            ));
        }
        fields.extend(
            rows.into_iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|row| {
                    let name = if row.name.is_empty() {
                        "Unnamed process".into()
                    } else {
                        diagnostics::safe_text(&row.name)
                    };
                    let cpu = row
                        .cpu_percent
                        .map_or_else(|| "Unavailable".into(), |cpu| format!("{cpu:.1}%"));
                    let rss = row
                        .resident_bytes
                        .map_or_else(|| "Unavailable".into(), bytes);
                    KeyedView::new(
                        format!("process:{}", row.pid),
                        detail(
                            &name,
                            &format!(
                                "PID {} · Parent {} · {}\nCPU {cpu} · RSS {rss}",
                                row.pid,
                                row.parent_pid,
                                diagnostics::safe_text(&row.state),
                            ),
                        ),
                    )
                }),
        );
        fields
    }
}
