use super::*;

#[derive(Default)]
pub(super) struct Catalog {
    state: State,
    query: String,
    page: usize,
    matches: Vec<usize>,
}

#[derive(Default)]
enum State {
    #[default]
    Closed,
    Requested,
    Loading,
    Ready(Vec<Row>),
    Failed(String),
}

pub struct Update {
    pub(super) connection: Connection,
    pub(super) edit: Edit,
}

pub(super) enum Edit {
    Filter(String),
    Page(usize),
    Choose(ServiceUnit),
    Close,
}

impl Catalog {
    pub fn request(&mut self) {
        *self = Self {
            state: State::Requested,
            ..Self::default()
        };
    }

    pub fn queued(&self) -> bool {
        matches!(self.state, State::Requested)
    }

    pub fn start(&mut self) -> bool {
        if !self.queued() {
            return false;
        }
        self.state = State::Loading;
        true
    }

    pub fn finish(&mut self, result: Result<Data, String>) {
        if !matches!(self.state, State::Loading) {
            return;
        }
        self.state = match result {
            Ok(Data::List(mut rows)) => {
                rows.retain(|row| matches!(&row.target, InventoryTarget::Service(unit) if unit.has_journal()));
                self.matches = (0..rows.len()).collect();
                State::Ready(rows)
            }
            Err(error) => State::Failed(error),
            _ => State::Closed,
        }
    }

    pub fn has_filter(&self) -> bool {
        matches!(&self.state, State::Ready(rows) if !rows.is_empty())
    }

    pub fn edit(&mut self, edit: Edit) -> Option<ServiceUnit> {
        match (&self.state, edit) {
            (_, Edit::Close) => *self = Self::default(),
            (State::Ready(rows), Edit::Filter(query)) if self.query != query => {
                let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
                self.matches = rows
                    .iter()
                    .enumerate()
                    .filter_map(|(index, row)| row.matches_terms(&terms).then_some(index))
                    .collect();
                self.query = query;
                self.page = 0;
            }
            (State::Ready(_), Edit::Page(page)) => {
                self.page = page.min(self.matches.len().saturating_sub(1) / PAGE);
            }
            (State::Ready(rows), Edit::Choose(unit))
                if rows.iter().any(|row| {
                    matches!(&row.target, InventoryTarget::Service(candidate) if candidate == &unit)
                }) =>
            {
                *self = Self::default();
                return Some(unit);
            }
            _ => {}
        }
        None
    }

    pub fn view(
        &self,
        visit: &Arc<()>,
        connection: Connection,
        current: bool,
        busy: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if matches!(self.state, State::Closed) {
            return View::empty();
        }
        let visit = visit.clone();
        let dispatch = move |edit| {
            message(Action::EditServiceRunComparison(
                visit.clone(),
                Change::Catalog(Update { connection, edit }),
            ))
        };
        let close = dispatch.clone();
        let mut body = vec![KeyedView::new(
            "close",
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(!busy)
                .on_click(ctx.callback(move |_| close(Edit::Close)))
                .content("Close peer service list"),
        )];
        match &self.state {
            State::Requested | State::Loading => body.push(KeyedView::new(
                "status",
                caption("Reading peer systemd services…"),
            )),
            State::Failed(error) => body.push(KeyedView::new(
                "status",
                caption(&diagnostics::safe_text(error)),
            )),
            State::Ready(_) if !current => body.push(KeyedView::new(
                "status",
                caption("Find services again to use the replacement SSH connection."),
            )),
            State::Ready(rows) if rows.is_empty() => body.push(KeyedView::new(
                "status",
                caption("No systemd service instances found on the peer"),
            )),
            State::Ready(rows) => {
                let filter = dispatch.clone();
                body.push(KeyedView::new(
                    "filter",
                    TextBox::new()
                        .automation_name("Filter peer services")
                        .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                        .placeholder_text("Filter by unit, state, or description")
                        .text(&self.query)
                        .is_enabled(!busy)
                        .on_text_changed(ctx.callback(move |query| filter(Edit::Filter(query)))),
                ));
                body.push(KeyedView::new(
                    "count",
                    caption(&format!(
                        "{} of {} peer services",
                        self.matches.len(),
                        rows.len()
                    )),
                ));
                let pages = self.matches.len().div_ceil(PAGE);
                if pages > 1 {
                    let page_button = |label, enabled, page| {
                        let dispatch = dispatch.clone();
                        Button::new()
                            .is_enabled(!busy && enabled)
                            .on_click(ctx.callback(move |_| dispatch(Edit::Page(page))))
                            .content(label)
                    };
                    body.push(KeyedView::new(
                        "pages",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .children((
                                page_button(
                                    "Previous peer services",
                                    self.page > 0,
                                    self.page.saturating_sub(1),
                                ),
                                caption(&format!("{} / {pages}", self.page + 1)),
                                page_button(
                                    "Next peer services",
                                    self.page + 1 < pages,
                                    self.page + 1,
                                ),
                            )),
                    ));
                }
                body.extend(
                    self.matches
                        .iter()
                        .skip(self.page * PAGE)
                        .take(PAGE)
                        .filter_map(|&index| {
                            let row = &rows[index];
                            let InventoryTarget::Service(unit) = &row.target else {
                                return None;
                            };
                            let unit = unit.clone();
                            let name = unit.name().to_owned();
                            let dispatch = dispatch.clone();
                            let info = if row.description.is_empty() {
                                &row.status
                            } else {
                                &row.description
                            };
                            Some(KeyedView::new(
                                name.as_str(),
                                Button::new()
                                    .style(ButtonStyle::Subtle)
                                    .horizontal_alignment(HorizontalAlignment::Stretch)
                                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                                    .automation_name(format!("Use peer service {name}"))
                                    .is_enabled(!busy)
                                    .on_click(
                                        ctx.callback(move |_| dispatch(Edit::Choose(unit.clone()))),
                                    )
                                    .content(detail(&name, &diagnostics::safe_text(info))),
                            ))
                        }),
                );
            }
            State::Closed => {}
        }
        StackPanel::new().spacing(4.0).keyed_children(body).into()
    }
}
