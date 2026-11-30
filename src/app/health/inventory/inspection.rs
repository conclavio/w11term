use super::*;
use chrono::{DateTime, Local, Utc};

pub enum Details {
    Container(Box<ContainerDetails>),
    Service(Box<ServiceDetails>),
}

pub(super) struct Inspection {
    target: InventoryTarget,
    name: String,
    pub visit: Arc<()>,
    pub requested: bool,
    details: Option<Details>,
    error: Option<String>,
    usage: container_details::Usage,
}

impl Inspection {
    pub fn new(target: InventoryTarget, name: String) -> Self {
        Self {
            target,
            name,
            visit: Arc::new(()),
            requested: true,
            details: None,
            error: None,
            usage: container_details::Usage::default(),
        }
    }

    pub fn title(&self) -> &'static str {
        match self.target {
            InventoryTarget::Service(_) => "Service details",
            InventoryTarget::Container(_) => "Container details",
        }
    }

    pub fn next_request(&mut self) -> Option<Request> {
        if std::mem::take(&mut self.requested) {
            return Some(Request::Inspect(self.target.clone()));
        }
        if let InventoryTarget::Container(id) = &self.target
            && self.usage.due()
        {
            return Some(Request::ContainerUsage(id.clone()));
        }
        None
    }

    pub fn monitor_usage(&mut self, enabled: bool) {
        self.usage.monitor(enabled);
    }

    pub fn configuration_location<'a>(&self, path: &'a str) -> Option<(&'a str, &'a str)> {
        if self.requested || self.error.is_some() {
            return None;
        }
        let Details::Service(details) = self.details.as_ref()? else {
            return None;
        };
        details.configuration_location(path)
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        match (request, result) {
            (Request::Inspect(_), Ok(Data::Details(details))) => {
                self.details = Some(details);
                self.error = None;
            }
            (Request::Inspect(_), Err(error)) => self.error = Some(error),
            (Request::ContainerUsage(_), Ok(Data::ContainerUsage(usage))) => {
                self.usage.finish(Ok(usage));
            }
            (Request::ContainerUsage(_), Err(error)) => self.usage.finish(Err(error)),
            _ => {}
        }
    }

    pub fn fields(
        &self,
        pending: Option<&Request>,
        files_allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut fields = vec![KeyedView::new("identity", self.identity())];
        if matches!(pending, Some(Request::Inspect(_))) || self.requested {
            fields.push(KeyedView::new(
                "loading",
                caption(&format!("Reading {} details…", self.target.noun())),
            ));
        }
        if let Some(error) = &self.error {
            let error = diagnostics::safe_text(error);
            let text = if self.details.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            fields.push(KeyedView::new("error", caption(&text)));
        }
        match &self.details {
            Some(Details::Container(details)) => {
                self.usage.fields(&mut fields, &self.visit, ctx);
                fields.extend(container_details::fields(details));
            }
            Some(Details::Service(details)) => {
                let can_open_files = files_allowed && pending.is_none();
                if let Some(path) = details.unit_file.as_deref()
                    && self.configuration_location(path).is_some()
                {
                    let visit = self.visit.clone();
                    let path = path.to_owned();
                    fields.push(KeyedView::new(
                        "unit-file",
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(can_open_files)
                            .on_click(ctx.callback(move |_| {
                                message(Action::OpenUnitFile(visit.clone(), path.clone()))
                            }))
                            .content("Open unit file in Files"),
                    ));
                }
                match &details.drop_in_paths {
                    Some(paths) if !paths.is_empty() => {
                        fields.push(self.drop_in_menu(paths, can_open_files, ctx))
                    }
                    None => fields.push(KeyedView::new(
                        "drop-ins",
                        caption("Could not read systemd drop-in paths"),
                    )),
                    _ => {}
                }
                fields.extend(service_details::fields(details));
            }
            None => {}
        }
        fields
    }

    fn drop_in_menu(
        &self,
        paths: &[String],
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let choices: Vec<_> = paths
            .iter()
            .map(|path| {
                (
                    diagnostics::safe_text(path),
                    (enabled && self.configuration_location(path).is_some()).then(|| path.clone()),
                )
            })
            .collect();
        let items = choices
            .iter()
            .enumerate()
            .map(|(index, (label, path))| {
                if path.is_some() {
                    MenuItem::item(index, label.clone())
                } else {
                    MenuItem::disabled(index, label.clone())
                }
            })
            .collect::<Vec<_>>();
        let visit = self.visit.clone();
        let menu = Menu::new(
            items,
            ctx.callback(move |label: String| {
                choices
                    .iter()
                    .find_map(|(name, path)| (name == &label).then_some(path.as_ref()).flatten())
                    .map_or(Message::ControlIdle, |path| {
                        message(Action::OpenUnitFile(visit.clone(), path.clone()))
                    })
            }),
        );
        KeyedView::new(
            "drop-ins",
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .content("Drop-ins")
                .menu(menu),
        )
    }

    fn identity(&self) -> View {
        let mut name = self.name.as_str();
        let subtitle = match (&self.target, &self.details) {
            (InventoryTarget::Container(id), details) => {
                if let Some(Details::Container(details)) = details {
                    name = details.name.trim_start_matches('/');
                    if name.is_empty() {
                        name = &self.name;
                    }
                }
                format!("ID {}", id.full())
            }
            (InventoryTarget::Service(unit), Some(Details::Service(details)))
                if *unit != details.unit =>
            {
                format!("Canonical unit · {}", details.unit.name())
            }
            (_, Some(Details::Service(details))) => {
                diagnostics::safe_text(details.description.as_deref().unwrap_or_default())
            }
            _ => String::new(),
        };
        detail(&diagnostics::safe_text(name), &subtitle)
    }
}

pub(super) fn local_time(instant: DateTime<Utc>) -> String {
    instant
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S %:z")
        .to_string()
}

pub(super) fn group(
    scope: &str,
    label: &'static str,
    lines: Vec<String>,
    empty: &str,
) -> KeyedView {
    let value = if lines.is_empty() {
        empty.into()
    } else {
        lines
            .iter()
            .map(|line| diagnostics::safe_text(line))
            .collect::<Vec<_>>()
            .join("\n")
    };
    KeyedView::new(
        label,
        StackPanel::new().spacing(2.0).children((
            TextBlock::new().text(label),
            TextBlock::new()
                .automation_id(format!("{scope}-details-{}", label.to_ascii_lowercase()))
                .text(value)
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true),
        )),
    )
}
