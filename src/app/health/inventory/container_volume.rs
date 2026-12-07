use super::*;
use std::collections::BTreeMap;

use super::container_consumers::{Labels, List};

pub(super) fn picker(
    details: &ContainerDetails,
    visit: &Arc<()>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> Option<KeyedView> {
    let choices: BTreeMap<_, _> = details
        .mounts
        .iter()
        .filter_map(|mount| {
            let name = mount.volume_name()?;
            Some((name.as_str().to_owned(), name))
        })
        .collect();
    let visit = visit.clone();
    container_details::attachment_picker(
        "inspect-volume",
        "Inspect volume",
        choices.into_iter().collect(),
        enabled,
        move |name| Action::OpenContainerVolume(visit.clone(), name),
        ctx,
    )
}

pub(super) struct Panel {
    visit: Arc<()>,
    target: DockerVolumeTarget,
    requested: bool,
    bindings: Vec<String>,
    snapshot: Option<DockerVolumeDetails>,
    error: Option<String>,
    consumers: List,
}

impl Panel {
    pub fn new(
        name: DockerVolumeName,
        container: ContainerId,
        details: &ContainerDetails,
    ) -> Option<Self> {
        let matching = details
            .mounts
            .iter()
            .filter(|mount| mount.volume_name().as_ref() == Some(&name));
        let driver = matching.clone().find_map(|mount| mount.driver.as_deref());
        let bindings: Vec<_> = matching
            .map(|mount| {
                format!(
                    "{} · {}",
                    mount.destination,
                    container_details::mount_mode(mount.read_write)
                )
            })
            .collect();
        if bindings.is_empty() {
            return None;
        }
        let target = DockerVolumeTarget::new(name, Some(container.clone()), driver);
        Some(Self::from_target(target, bindings, Some(container)))
    }

    pub fn from_inventory(name: DockerVolumeName, driver: &str) -> Self {
        Self::from_target(
            DockerVolumeTarget::new(name, None, Some(driver)),
            Vec::new(),
            None,
        )
    }

    pub fn from_catalog(volume: &DockerVolumeRow) -> Self {
        Self::from_target(volume.target(), Vec::new(), None)
    }

    fn from_target(
        target: DockerVolumeTarget,
        bindings: Vec<String>,
        container: Option<ContainerId>,
    ) -> Self {
        Self {
            visit: Arc::new(()),
            target,
            requested: true,
            bindings,
            snapshot: None,
            error: None,
            consumers: List::new(container),
        }
    }

    pub fn refresh(&mut self) {
        self.requested = true;
    }

    pub fn next_request(&mut self) -> Option<Request> {
        std::mem::take(&mut self.requested).then(|| Request::ContainerVolume(self.target.clone()))
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        if !matches!(request, Request::ContainerVolume(target) if target == &self.target) {
            return;
        }
        match result {
            Ok(Data::ContainerVolume(snapshot)) => {
                self.target.remember(&snapshot);
                self.consumers.clamp_page(&snapshot.containers);
                self.snapshot = Some(*snapshot);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
            _ => {}
        }
    }

    pub fn has_filter(&self) -> bool {
        self.snapshot.is_some()
    }

    pub fn edit_consumers(
        &mut self,
        visit: &Arc<()>,
        edit: container_consumers::Edit,
        can_open: bool,
    ) -> Option<(ContainerId, String)> {
        if !Arc::ptr_eq(&self.visit, visit) {
            return None;
        }
        let consumers = &self.snapshot.as_ref()?.containers;
        use container_consumers::Edit;
        match edit {
            Edit::Filter(query) => self.consumers.set_filter(query),
            Edit::Page(page) => self.consumers.set_page(page, consumers),
            Edit::Inspect(id) if can_open && self.error.is_none() => {
                return self
                    .consumers
                    .peer_name(consumers, &id)
                    .map(|name| (id, name));
            }
            Edit::Inspect(_) => {}
        }
        None
    }

    pub fn fields(
        &self,
        pending: bool,
        can_navigate: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut fields = vec![KeyedView::new(
            "volume-name",
            detail(self.target.name.as_str(), "Docker volume"),
        )];
        if !self.bindings.is_empty() {
            fields.push(inspection::group(
                "docker-volume",
                "Attached here",
                self.bindings.clone(),
                "",
            ));
        }
        if self.requested || pending {
            fields.push(KeyedView::new(
                "volume-loading",
                caption("Reading Docker volume…"),
            ));
        }
        if let Some(error) = &self.error {
            let prefix = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "volume-error",
                caption(&format!("{prefix}{}", triage::display_output(error),)),
            ));
        }
        let Some(snapshot) = &self.snapshot else {
            return fields;
        };
        let mut configuration = vec![format!("Driver · {}", snapshot.driver)];
        for (label, value) in [
            ("Scope", &snapshot.scope),
            ("Mountpoint", &snapshot.mountpoint),
        ] {
            if let Some(value) = value.as_deref().filter(|value| !value.is_empty()) {
                configuration.push(format!("{label} · {value}"));
            }
        }
        if let Some(created) = snapshot.created_at() {
            configuration.push(format!("Created · {}", inspection::local_time(created)));
        }
        fields.push(inspection::group(
            "docker-volume",
            "Configuration",
            configuration,
            "",
        ));
        let visit = self.visit.clone();
        fields.extend(self.consumers.fields(
            &snapshot.containers,
            can_navigate && !pending && self.error.is_none(),
            Labels {
                filter: "Filter Docker volume consumers",
                rows: "attached containers",
            },
            move |edit| Action::ContainerConsumers(visit.clone(), edit),
            ctx,
        ));
        fields
    }
}
