use super::*;

const PAGE_SIZE: usize = 6;
const MAX_NAMES: usize = 6;
const MAX_FILE_LINKS: usize = 24;

#[derive(Clone, Copy)]
pub enum Location {
    Directory(usize),
    File(usize, usize),
}

pub(super) struct Panel {
    pub visit: Arc<()>,
    project: String,
    requested: bool,
    snapshot: Option<ComposeConfiguration>,
    error: Option<String>,
    page: usize,
}

impl Panel {
    pub fn new(project: String) -> Self {
        Self {
            visit: Arc::new(()),
            project,
            requested: true,
            snapshot: None,
            error: None,
            page: 0,
        }
    }

    pub fn next_request(&mut self) -> Option<Request> {
        std::mem::take(&mut self.requested)
            .then(|| Request::ComposeConfiguration(self.project.clone()))
    }

    pub fn refresh(&mut self) {
        self.requested = true;
    }

    pub fn finish(&mut self, result: Result<Data, String>) {
        match result {
            Ok(Data::ComposeConfiguration(snapshot)) => {
                self.page = self
                    .page
                    .min(snapshot.sources.len().saturating_sub(1) / PAGE_SIZE);
                self.visit = Arc::new(());
                self.snapshot = Some(snapshot);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
            _ => {}
        }
    }

    pub fn set_page(&mut self, page: usize) {
        if let Some(snapshot) = &self.snapshot {
            let page = page.min(snapshot.sources.len().saturating_sub(1) / PAGE_SIZE);
            if self.page != page {
                self.page = page;
                self.visit = Arc::new(());
            }
        }
    }

    pub fn location(
        &self,
        visit: &Arc<()>,
        location: Location,
    ) -> Option<(String, Option<String>)> {
        if !Arc::ptr_eq(visit, &self.visit) || self.requested || self.error.is_some() {
            return None;
        }
        let sources = &self.snapshot.as_ref()?.sources;
        let index = match location {
            Location::Directory(index) | Location::File(index, _) => index,
        };
        if index / PAGE_SIZE != self.page {
            return None;
        }
        let source = sources.get(index)?;
        match location {
            Location::Directory(_) => {
                Some((directory_path(source.directory.as_deref()?)?.into(), None))
            }
            Location::File(_, file) if file < MAX_FILE_LINKS => {
                let path = *file_paths(source.files.as_deref()?)?.get(file)?;
                let (parent, name) = file_location(path)?;
                Some((parent.into(), Some(name.into())))
            }
            Location::File(..) => None,
        }
    }

    pub fn fields(
        &self,
        pending: bool,
        files_allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut fields = vec![KeyedView::new(
            "compose-config-project",
            detail(&self.project, "Compose project"),
        )];
        if self.requested || pending {
            fields.push(KeyedView::new(
                "compose-config-pending",
                caption("Reading Compose configuration…"),
            ));
        }
        if let Some(error) = &self.error {
            let previous = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "compose-config-error",
                caption(&format!("{previous}{}", triage::display_output(error))),
            ));
        }
        let Some(snapshot) = &self.snapshot else {
            return fields;
        };
        let count = snapshot.sources.len();
        fields.push(KeyedView::new(
            "compose-config-coverage",
            caption(&format!(
                "{} of {} containers checked · {} configuration {}",
                snapshot.inspected,
                snapshot.candidates,
                count,
                if count == 1 { "source" } else { "sources" },
            )),
        ));
        if count > 1 {
            fields.push(KeyedView::new(
                "compose-config-multiple",
                caption("Project containers report different configuration sources."),
            ));
        }
        if snapshot.unavailable > 0 {
            fields.push(KeyedView::new(
                "compose-config-unavailable",
                caption(&format!(
                    "Configuration labels unavailable on {} containers",
                    snapshot.unavailable
                )),
            ));
        }
        if snapshot.moved > 0 {
            fields.push(KeyedView::new(
                "compose-config-moved",
                caption(&format!(
                    "Project label did not match on {} inspected containers",
                    snapshot.moved
                )),
            ));
        }
        let pages = count.div_ceil(PAGE_SIZE);
        if pages > 1 {
            let page_button = |title, enabled, target| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(Action::ComposeConfigurationPage(visit.clone(), target))
                    }))
                    .content(title)
            };
            fields.push(KeyedView::new(
                "compose-config-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        page_button(
                            "Previous sources",
                            self.page > 0,
                            self.page.saturating_sub(1),
                        ),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        page_button("Next sources", self.page + 1 < pages, self.page + 1),
                    )),
            ));
        }
        let can_open = files_allowed && !pending && !self.requested && self.error.is_none();
        for (index, source) in snapshot
            .sources
            .iter()
            .enumerate()
            .skip(self.page * PAGE_SIZE)
            .take(PAGE_SIZE)
        {
            self.source_fields(&mut fields, index, source, can_open, ctx);
        }
        fields
    }

    fn source_fields(
        &self,
        fields: &mut Vec<KeyedView>,
        index: usize,
        source: &ComposeConfigurationSource,
        can_open: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let mut containers: Vec<_> = source
            .containers
            .iter()
            .take(MAX_NAMES)
            .map(|name| diagnostics::safe_text(name))
            .collect();
        if source.containers.len() > MAX_NAMES {
            containers.push(format!("{} more", source.containers.len() - MAX_NAMES));
        }
        fields.push(KeyedView::new(
            format!("compose-source-{index}"),
            detail(
                &format!("Reported by {} containers", source.containers.len()),
                &containers.join(", "),
            ),
        ));
        if let Some(directory) = &source.directory {
            let title = format!("Working directory · {}", diagnostics::safe_text(directory));
            let view = if directory_path(directory).is_some() {
                self.path_button(
                    &title,
                    &format!(
                        "Browse Compose working directory {}",
                        diagnostics::safe_text(directory)
                    ),
                    Location::Directory(index),
                    can_open,
                    ctx,
                )
            } else {
                caption(&title).into()
            };
            fields.push(KeyedView::new(format!("compose-workdir-{index}"), view));
        }
        if let Some(reported) = &source.files {
            let Some(paths) = file_paths(reported) else {
                fields.push(KeyedView::new(
                    format!("compose-raw-files-{index}"),
                    caption(&format!(
                        "Reported configuration files · {}",
                        diagnostics::safe_text(reported)
                    ))
                    .is_text_selection_enabled(true),
                ));
                return;
            };
            for (file, path) in paths.iter().take(MAX_FILE_LINKS).enumerate() {
                let path = diagnostics::safe_text(path);
                fields.push(KeyedView::new(
                    format!("compose-config-file-{index}-{file}"),
                    self.path_button(
                        &format!("{} · {path}", file + 1),
                        &format!("Open Compose configuration {path}"),
                        Location::File(index, file),
                        can_open,
                        ctx,
                    ),
                ));
            }
            if paths.len() > MAX_FILE_LINKS {
                fields.push(KeyedView::new(
                    format!("compose-config-extra-{index}"),
                    caption(&format!(
                        "{} additional configuration paths",
                        paths.len() - MAX_FILE_LINKS
                    )),
                ));
            }
        }
    }

    fn path_button(
        &self,
        title: &str,
        name: &str,
        location: Location,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = self.visit.clone();
        Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .automation_name(name)
            .is_enabled(enabled)
            .on_click(
                ctx.callback(move |_| {
                    message(Action::OpenComposeLocation(visit.clone(), location))
                }),
            )
            .content(caption(title))
    }
}

fn directory_path(path: &str) -> Option<&str> {
    if path.contains('\\') || diagnostics::safe_text(path) != path {
        return None;
    }
    w11term::profiles::bookmark_directory(path)
}

fn file_location(path: &str) -> Option<(&str, &str)> {
    if directory_path(path)? != path {
        return None;
    }
    let (parent, name) = path.rsplit_once('/')?;
    (!name.trim().is_empty()).then_some((if parent.is_empty() { "/" } else { parent }, name))
}

fn file_paths(reported: &str) -> Option<Vec<&str>> {
    let paths: Vec<_> = reported.split(',').collect();
    paths
        .iter()
        .all(|path| file_location(path).is_some())
        .then_some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_compose_file_order_and_only_offers_literal_linux_paths() {
        assert_eq!(
            file_paths("/srv/a b/base.yaml,/srv/a b/override.yaml"),
            Some(vec!["/srv/a b/base.yaml", "/srv/a b/override.yaml"])
        );
        assert_eq!(file_location("/compose.yaml"), Some(("/", "compose.yaml")));
        assert_eq!(directory_path("/srv/a b/"), Some("/srv/a b"));
        for report in [
            "/srv/a,b.yaml",
            "/srv/../compose.yaml",
            "https://example.test/compose.yaml",
            "-",
            "C:\\compose.yaml",
            "/srv/",
        ] {
            assert_eq!(file_paths(report), None, "{report}");
        }
    }
}
