use super::*;

pub enum Action {
    Filter(String),
    Page(usize),
    Inspect(ServiceUnit),
}

pub(super) struct Picker {
    pub unit: ServiceUnit,
    pub visit: Arc<()>,
    pub requested: bool,
    pub error: Option<String>,
    rows: Option<Vec<ServiceDependency>>,
    query: String,
    page: usize,
}

impl Picker {
    pub fn new(unit: ServiceUnit) -> Self {
        Self {
            unit,
            visit: Arc::new(()),
            requested: true,
            error: None,
            rows: None,
            query: String::new(),
            page: 0,
        }
    }

    pub fn loaded(&mut self, rows: Vec<ServiceDependency>) {
        self.rows = Some(rows);
        self.error = None;
        self.set_page(self.page);
    }

    pub fn prepare_for_sibling(&mut self, unit: &ServiceUnit) -> bool {
        if &self.unit != unit || self.requested || self.error.is_some() || self.rows.is_none() {
            return false;
        }
        self.visit = Arc::new(());
        true
    }

    pub fn set_filter(&mut self, query: String) {
        if self.query != query {
            self.query = query;
            self.page = 0;
        }
    }

    pub fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matches().len().saturating_sub(1) / PAGE);
    }

    pub fn can_inspect(&self, unit: &ServiceUnit) -> bool {
        !self.requested
            && self
                .rows
                .as_ref()
                .is_some_and(|rows| rows.iter().any(|row| row.service.as_ref() == Some(unit)))
    }

    pub fn has_filter(&self) -> bool {
        self.rows.as_ref().is_some_and(|rows| !rows.is_empty())
    }

    fn matches(&self) -> Vec<&ServiceDependency> {
        let query = self.query.trim().to_ascii_lowercase();
        self.rows
            .iter()
            .flatten()
            .filter(|row| {
                query.is_empty()
                    || row.name.to_ascii_lowercase().contains(&query)
                    || row
                        .relationships
                        .iter()
                        .any(|tag| tag.to_ascii_lowercase().contains(&query))
            })
            .collect()
    }

    pub fn fields(
        &self,
        pending: bool,
        can_navigate: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut body = Vec::new();
        let loading = self.requested || pending;
        if loading {
            body.push(KeyedView::new(
                "loading",
                caption("Reading service dependencies…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = diagnostics::safe_text(error);
            let label = if self.rows.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            body.push(KeyedView::new("error", caption(&label)));
        }
        let Some(rows) = &self.rows else { return body };
        if rows.is_empty() {
            body.push(KeyedView::new(
                "empty",
                caption("No direct dependencies reported"),
            ));
            return body;
        }
        let visit = self.visit.clone();
        body.push(KeyedView::new(
            "filter",
            TextBox::new()
                .automation_name("Filter service dependencies")
                .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                .placeholder_text("Filter by unit or relationship")
                .text(&self.query)
                .on_text_changed(ctx.callback(move |text| {
                    message(super::Action::ServiceDependencies(
                        visit.clone(),
                        Action::Filter(text),
                    ))
                })),
        ));
        let matches = self.matches();
        body.push(KeyedView::new(
            "count",
            caption(&format!(
                "{} of {} related units",
                matches.len(),
                rows.len()
            )),
        ));
        let pages = matches.len().div_ceil(PAGE);
        if pages > 1 {
            body.push(self.page_controls(pages, ctx));
        }
        if !can_navigate {
            body.push(KeyedView::new(
                "depth",
                caption("Go back before opening another related service"),
            ));
        }
        body.extend(
            matches
                .into_iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|row| {
                    let details = detail(&row.name, &row.relationships.join(" · "));
                    let view = if let Some(unit) = &row.service {
                        let unit = unit.clone();
                        let visit = self.visit.clone();
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Stretch)
                            .automation_name(format!("Inspect related service {}", row.name))
                            .is_enabled(!loading && can_navigate)
                            .on_click(ctx.callback(move |_| {
                                message(super::Action::ServiceDependencies(
                                    visit.clone(),
                                    Action::Inspect(unit.clone()),
                                ))
                            }))
                            .content(details)
                    } else {
                        details
                    };
                    KeyedView::new(format!("unit:{}", row.name), view)
                }),
        );
        body
    }

    fn page_controls(&self, pages: usize, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        let button = |name, enabled, page| {
            let visit = self.visit.clone();
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| {
                    message(super::Action::ServiceDependencies(
                        visit.clone(),
                        Action::Page(page),
                    ))
                }))
                .content(name)
        };
        KeyedView::new(
            "pages",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button("Previous", self.page > 0, self.page.saturating_sub(1)),
                    caption(&format!("{} / {pages}", self.page + 1)),
                    button("Next", self.page + 1 < pages, self.page + 1),
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loaded_dependencies_migrate_and_old_actions_expire() {
        let unit = ServiceUnit::parse_instance("api.service").unwrap();
        let other = ServiceUnit::parse_instance("db.service").unwrap();
        let mut picker = Picker::new(unit.clone());
        let original = picker.visit.clone();
        assert!(!picker.prepare_for_sibling(&unit));
        picker.requested = false;
        assert!(!picker.prepare_for_sibling(&unit));
        picker.loaded(
            (0..=PAGE)
                .map(|index| ServiceDependency {
                    name: format!("backend-{index}.target"),
                    relationships: vec!["After"],
                    service: None,
                })
                .collect(),
        );
        picker.set_filter("after".into());
        picker.set_page(1);
        assert!(!picker.prepare_for_sibling(&other));
        assert!(picker.prepare_for_sibling(&unit));
        assert!(!Arc::ptr_eq(&original, &picker.visit));
        assert_eq!(picker.query, "after");
        assert_eq!(picker.page, 1);
        picker.error = Some("refresh failed".into());
        assert!(!picker.prepare_for_sibling(&unit));
    }
}
