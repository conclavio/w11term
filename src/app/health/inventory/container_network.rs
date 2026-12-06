use super::*;
use w11term::ssh::health::DockerNetworkEndpoint;

pub enum Edit {
    Filter(String),
    Page(usize),
    Inspect(ContainerId),
}

pub(super) fn picker(
    details: &ContainerDetails,
    visit: &Arc<()>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> Option<KeyedView> {
    let mut choices: Vec<_> = details
        .networks
        .iter()
        .filter_map(|network| Some((diagnostics::safe_text(&network.name), network.id()?)))
        .collect();
    choices.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    let visit = visit.clone();
    let button = Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Left)
        .is_enabled(enabled);
    let view: View = match choices.as_slice() {
        [] => return None,
        [(_, id)] => {
            let id = id.clone();
            button
                .on_click(ctx.callback(move |_| {
                    message(Action::OpenContainerNetwork(visit.clone(), id.clone()))
                }))
                .content("Inspect network")
                .into()
        }
        _ => {
            let items = choices
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>();
            ComboBox::new()
                .automation_name("Inspect network")
                .placeholder_text("Inspect network…")
                .is_enabled(enabled)
                .items_source(items)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|index| choices.get(index))
                        .map_or(Message::ControlIdle, |(_, id)| {
                            message(Action::OpenContainerNetwork(visit.clone(), id.clone()))
                        })
                }))
                .into()
        }
    };
    Some(KeyedView::new("inspect-network", view))
}

pub(super) struct Panel {
    pub visit: Arc<()>,
    pub id: DockerNetworkId,
    pub requested: bool,
    name: String,
    container: ContainerId,
    snapshot: Option<DockerNetworkDetails>,
    error: Option<String>,
    query: String,
    page: usize,
}

impl Panel {
    pub fn new(id: DockerNetworkId, name: String, container: ContainerId) -> Self {
        Self {
            visit: Arc::new(()),
            id,
            requested: true,
            name,
            container,
            snapshot: None,
            error: None,
            query: String::new(),
            page: 0,
        }
    }

    pub fn finish(&mut self, result: Result<DockerNetworkDetails, String>) {
        match result {
            Ok(snapshot) => {
                self.snapshot = Some(snapshot);
                self.error = None;
                self.set_page(self.page);
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn has_filter(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|details| !details.endpoints.is_empty())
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

    pub fn peer_name(&self, id: &ContainerId) -> Option<String> {
        if id == &self.container || self.error.is_some() {
            return None;
        }
        self.matches()
            .into_iter()
            .skip(self.page * PAGE)
            .take(PAGE)
            .find(|row| row.id == id.full())
            .map(|row| endpoint_name(row).to_owned())
    }

    fn matches(&self) -> Vec<&DockerNetworkEndpoint> {
        let query = self.query.trim().to_lowercase();
        self.snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.endpoints)
            .filter(|row| {
                [
                    Some(row.id.as_str()),
                    row.name.as_deref(),
                    row.ipv4.as_deref(),
                    row.ipv6.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(|value| value.to_lowercase().contains(&query))
            })
            .collect()
    }

    pub fn fields(
        &self,
        pending: bool,
        can_navigate: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let name = self
            .snapshot
            .as_ref()
            .map_or(self.name.as_str(), |snapshot| snapshot.name.as_str());
        let mut fields = vec![KeyedView::new(
            "network-identity",
            detail(
                &diagnostics::safe_text(name),
                &format!("Network ID · {}", self.id.full()),
            ),
        )];
        if self.requested || pending {
            fields.push(KeyedView::new(
                "loading",
                caption("Reading Docker network…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = triage::display_output(error);
            let prefix = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "error",
                caption(&format!("{prefix}{error}")),
            ));
        }
        let Some(snapshot) = &self.snapshot else {
            return fields;
        };
        let mut configuration = vec![
            format!("Driver · {}", snapshot.driver),
            format!("Scope · {}", snapshot.scope),
        ];
        for (label, enabled) in [
            ("Internal", snapshot.internal),
            ("Attachable", snapshot.attachable),
            ("IPv4 enabled", snapshot.ipv4_enabled),
            ("IPv6 enabled", snapshot.ipv6_enabled),
        ] {
            if let Some(enabled) = enabled {
                configuration.push(format!("{label} · {}", if enabled { "Yes" } else { "No" }));
            }
        }
        let subnets = snapshot
            .subnets
            .iter()
            .filter_map(|row| {
                let parts: Vec<_> = [
                    ("Subnet", row.subnet.as_deref()),
                    ("Gateway", row.gateway.as_deref()),
                    ("Range", row.range.as_deref()),
                ]
                .into_iter()
                .filter_map(|(label, value)| {
                    Some(format!(
                        "{label} · {}",
                        value.filter(|value| !value.is_empty())?
                    ))
                })
                .collect();
                (!parts.is_empty()).then(|| parts.join(" · "))
            })
            .collect();
        fields.extend([
            inspection::group("docker-network", "Configuration", configuration, ""),
            inspection::group("docker-network", "Subnets", subnets, "No subnets reported"),
        ]);
        if !self.has_filter() {
            fields.push(KeyedView::new(
                "endpoints-empty",
                caption("Docker reports no endpoints."),
            ));
            return fields;
        }
        let search = self.visit.clone();
        let rows = self.matches();
        fields.extend([
            KeyedView::new(
                "endpoints-filter",
                TextBox::new()
                    .automation_name("Filter Docker network endpoints")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by name, address, or ID")
                    .text(&self.query)
                    .on_text_changed(ctx.callback(move |query| {
                        message(Action::ContainerNetwork(
                            search.clone(),
                            Edit::Filter(query),
                        ))
                    })),
            ),
            KeyedView::new(
                "endpoints-total",
                caption(&format!(
                    "{} of {} reported endpoints",
                    rows.len(),
                    snapshot.endpoints.len()
                )),
            ),
        ]);
        let pages = rows.len().div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(Action::ContainerNetwork(visit.clone(), Edit::Page(page)))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "endpoints-pages",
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
                    let name = diagnostics::safe_text(endpoint_name(row));
                    let current = row.id == self.container.full();
                    let subtitle = [
                        current.then_some("Current container"),
                        row.ipv4.as_deref(),
                        row.ipv6.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                    let endpoint = detail(&name, &diagnostics::safe_text(&subtitle));
                    let mut children = vec![KeyedView::new("endpoint", endpoint)];
                    if !current && let Some(id) = row.container_id() {
                        let visit = self.visit.clone();
                        children.push(KeyedView::new(
                            "inspect",
                            Button::new()
                                .style(ButtonStyle::Subtle)
                                .horizontal_alignment(HorizontalAlignment::Left)
                                .is_enabled(can_navigate && !pending && self.error.is_none())
                                .automation_name(format!("Inspect container {name}"))
                                .on_click(ctx.callback(move |_| {
                                    message(Action::ContainerNetwork(
                                        visit.clone(),
                                        Edit::Inspect(id.clone()),
                                    ))
                                }))
                                .content("Inspect container"),
                        ));
                    }
                    KeyedView::new(
                        format!("endpoint:{}", row.id),
                        StackPanel::new().keyed_children(children),
                    )
                }),
        );
        fields
    }
}

fn endpoint_name(row: &DockerNetworkEndpoint) -> &str {
    row.name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&row.id)
}
