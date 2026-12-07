use super::*;

const KINDS: [(Option<FilesystemChangeKind>, &str); 4] = [
    (None, "All changes"),
    (Some(FilesystemChangeKind::Added), "Added"),
    (Some(FilesystemChangeKind::Modified), "Modified"),
    (Some(FilesystemChangeKind::Deleted), "Deleted"),
];

pub enum Edit {
    Filter(String),
    Kind(usize),
    Page(usize),
}

pub(super) struct Panel {
    visit: Arc<()>,
    pub requested: bool,
    snapshot: Option<Vec<ContainerFilesystemChange>>,
    error: Option<String>,
    filter: String,
    kind: usize,
    page: usize,
}

impl Panel {
    pub fn new() -> Self {
        Self {
            visit: Arc::new(()),
            requested: true,
            snapshot: None,
            error: None,
            filter: String::new(),
            kind: 0,
            page: 0,
        }
    }

    pub fn finish(&mut self, result: Result<Vec<ContainerFilesystemChange>, String>) {
        match result {
            Ok(snapshot) => {
                self.snapshot = Some(snapshot);
                self.error = None;
                self.set_page(self.page);
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn edit(&mut self, visit: &Arc<()>, edit: Edit) {
        if !Arc::ptr_eq(visit, &self.visit) {
            return;
        }
        match edit {
            Edit::Filter(filter) if self.filter != filter => {
                self.filter = filter;
                self.page = 0;
            }
            Edit::Kind(kind) if kind < KINDS.len() && kind != self.kind => {
                self.kind = kind;
                self.page = 0;
            }
            Edit::Page(page) => self.set_page(page),
            _ => {}
        }
    }

    fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matching().count().saturating_sub(1) / PAGE);
    }

    fn matching(&self) -> impl Iterator<Item = (usize, &ContainerFilesystemChange)> {
        let kind = KINDS[self.kind].0;
        let query = self.filter.trim().to_lowercase();
        self.snapshot
            .iter()
            .flatten()
            .enumerate()
            .filter(move |(_, row)| {
                kind.is_none_or(|kind| row.kind == kind)
                    && (query.is_empty()
                        || row.path.to_lowercase().contains(&query)
                        || (query.contains('\\')
                            && row
                                .path
                                .escape_debug()
                                .to_string()
                                .to_lowercase()
                                .contains(&query)))
            })
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let filter = self.visit.clone();
        let kind = self.visit.clone();
        let mut fields = vec![
            KeyedView::new(
                "container-filesystem-filter",
                TextBox::new()
                    .automation_name("Filter container filesystem changes")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by path")
                    .text(&self.filter)
                    .on_text_changed(ctx.callback(move |query| {
                        message(Action::ContainerFilesystemChanges(
                            filter.clone(),
                            Edit::Filter(query),
                        ))
                    })),
            ),
            KeyedView::new(
                "container-filesystem-kind",
                ComboBox::new()
                    .automation_name("Filesystem change type")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .items_source(KINDS.map(|(_, label)| label))
                    .selected_index(Some(self.kind))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            message(Action::ContainerFilesystemChanges(
                                kind.clone(),
                                Edit::Kind(index),
                            ))
                        })
                    })),
            ),
        ];
        if pending || self.requested {
            fields.push(KeyedView::new(
                "container-filesystem-loading",
                caption("Reading Docker filesystem changes…"),
            ));
        }
        if let Some(error) = &self.error {
            let prefix = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "container-filesystem-error",
                caption(&format!("{prefix}{}", triage::display_output(error))),
            ));
        }
        let Some(snapshot) = &self.snapshot else {
            return fields;
        };
        let rows = self.matching().collect::<Vec<_>>();
        fields.push(KeyedView::new(
            "container-filesystem-count",
            caption(&format!(
                "{} of {} filesystem changes",
                rows.len(),
                snapshot.len()
            )),
        ));
        let pages = rows.len().div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(Action::ContainerFilesystemChanges(
                            visit.clone(),
                            Edit::Page(page),
                        ))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "container-filesystem-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button("Previous paths", self.page > 0, self.page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        button("Next paths", self.page + 1 < pages, self.page + 1),
                    )),
            ));
        }
        fields.extend(
            rows.into_iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|(index, row)| {
                    KeyedView::new(
                        format!("container-filesystem-change:{index}"),
                        detail(&row.path.escape_debug().to_string(), row.kind.label()),
                    )
                }),
        );
        fields
    }
}
