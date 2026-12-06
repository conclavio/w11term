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
    pub visit: Arc<()>,
    pub target: DockerVolumeTarget,
    pub requested: bool,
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
        Some(Self {
            visit: Arc::new(()),
            target: DockerVolumeTarget::new(name, container.clone(), driver),
            requested: true,
            bindings,
            snapshot: None,
            error: None,
            consumers: List::new(Some(container)),
        })
    }

    pub fn finish(&mut self, result: Result<DockerVolumeDetails, String>) {
        match result {
            Ok(snapshot) => {
                self.target.remember(&snapshot);
                self.consumers.clamp_page(&snapshot.containers);
                self.snapshot = Some(snapshot);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn has_filter(&self) -> bool {
        self.snapshot.is_some()
    }

    pub fn set_filter(&mut self, query: String) {
        self.consumers.set_filter(query);
    }

    pub fn set_page(&mut self, page: usize) {
        if let Some(snapshot) = &self.snapshot {
            self.consumers.set_page(page, &snapshot.containers);
        }
    }

    pub fn peer_name(&self, id: &ContainerId) -> Option<String> {
        if self.error.is_some() {
            return None;
        }
        self.consumers
            .peer_name(&self.snapshot.as_ref()?.containers, id)
    }

    pub fn fields(
        &self,
        pending: bool,
        can_navigate: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut fields = vec![
            KeyedView::new(
                "volume-name",
                detail(self.target.name.as_str(), "Docker volume"),
            ),
            inspection::group("docker-volume", "Attached here", self.bindings.clone(), ""),
        ];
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
