use super::*;

pub(super) const TITLE: &str = "Docker disk usage";

pub(super) struct Panel {
    pub requested: bool,
    pub error: Option<String>,
    snapshot: Option<DockerDiskUsage>,
}

impl Panel {
    pub fn new() -> Self {
        Self {
            requested: true,
            error: None,
            snapshot: None,
        }
    }

    pub fn finish(&mut self, result: Result<Data, String>) {
        match result {
            Ok(Data::DockerDiskUsage(snapshot)) => {
                self.snapshot = Some(snapshot);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
            _ => {}
        }
    }

    pub fn fields(&self, pending: bool) -> Vec<KeyedView> {
        let mut fields = Vec::new();
        if self.requested || pending {
            fields.push(KeyedView::new(
                "docker-disk-loading",
                caption("Reading Docker disk usage…"),
            ));
        }
        if let Some(error) = &self.error {
            let prefix = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "docker-disk-error",
                caption(&format!("{prefix}{}", triage::display_output(error))),
            ));
        }
        if let Some(snapshot) = &self.snapshot {
            let sampled = inspection::local_time(snapshot.sampled);
            fields.push(KeyedView::new(
                "docker-disk-time",
                caption(&format!("Sampled · {sampled}")),
            ));
            fields.extend(snapshot.rows.iter().map(|row| {
                let counts = format!("{} total · {} active", row.total, row.active);
                let size = format!("{} used · {} reclaimable", row.size, row.reclaimable);
                KeyedView::new(
                    row.category.as_str(),
                    detail(&row.category, &format!("{counts}\n{size}")),
                )
            }));
        }
        fields
    }
}
