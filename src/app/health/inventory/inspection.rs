use super::super::process_arguments::Listing as ArgumentListing;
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
    requested: bool,
    details: Option<Details>,
    pub(super) changes: changes::History,
    // The allocation identifies this exact reading, even when a later refresh
    // returns the same values. It never holds edits made in the analysis tab.
    snapshot: std::sync::OnceLock<Option<Arc<str>>>,
    error: Option<String>,
    usage: container_details::Usage,
    view: Section,
}

enum Section {
    Details,
    ContainerRestart(container_restart::Draft),
    ContainerHealth(container_health::History),
    ContainerEvents(container_events::History),
    ContainerFilesystemChanges(container_filesystem_changes::Panel),
    ContainerProcesses(container_processes::Panel),
    ContainerNetwork(container_network::Panel),
    ContainerVolume(container_volume::Panel),
    ContainerImage(container_image::Panel),
    Process(MainProcess),
    Runs(service_runs::Picker),
    Dependencies(service_dependencies::Picker),
}

struct MainProcess {
    visit: Arc<()>,
    arguments: ArgumentListing,
    target: ServiceMainProcess,
    requested: bool,
    result: Option<Result<Box<ProcessDetails>, String>>,
}

impl Inspection {
    pub fn new(target: InventoryTarget, name: String) -> Self {
        Self {
            target,
            name,
            visit: Arc::new(()),
            requested: true,
            details: None,
            changes: Default::default(),
            snapshot: Default::default(),
            error: None,
            usage: container_details::Usage::default(),
            view: Section::Details,
        }
    }

    pub fn historical_events(id: ContainerId, name: String, range: LogRange) -> Self {
        Self {
            requested: false,
            view: Section::ContainerEvents(container_events::History::historical(range)),
            ..Self::new(InventoryTarget::Container(id), name)
        }
    }

    pub fn showing_historical_events(&self) -> bool {
        matches!(&self.view, Section::ContainerEvents(history) if history.is_recording())
    }

    pub fn title(&self) -> &'static str {
        match (&self.view, &self.target) {
            (Section::ContainerRestart(_), _) => "Container restart policy",
            (Section::ContainerHealth(_), _) => "Docker health checks",
            (Section::ContainerEvents(_), _) => "Docker container events",
            (Section::ContainerFilesystemChanges(_), _) => "Container filesystem changes",
            (Section::ContainerProcesses(_), _) => "Docker container processes",
            (Section::ContainerNetwork(_), _) => "Docker network details",
            (Section::ContainerVolume(_), _) => "Docker volume details",
            (Section::ContainerImage(panel), _) => panel.title(),
            (Section::Process(_), _) => "Main process",
            (Section::Runs(_), _) => "Service runs",
            (Section::Dependencies(_), _) => "Service dependencies",
            (Section::Details, InventoryTarget::Service(_)) => "Service details",
            (Section::Details, InventoryTarget::Container(_)) => "Container details",
        }
    }

    pub fn refresh_label(&self) -> &'static str {
        match (&self.view, &self.target) {
            (Section::ContainerRestart(_), _) => "Refresh container details",
            (Section::ContainerHealth(_), _) => "Refresh health checks",
            (Section::ContainerEvents(_), _) => "Refresh container events",
            (Section::ContainerFilesystemChanges(_), _) => "Refresh filesystem changes",
            (Section::ContainerProcesses(_), _) => "Refresh container processes",
            (Section::ContainerNetwork(_), _) => "Refresh Docker network",
            (Section::ContainerVolume(_), _) => "Refresh Docker volume",
            (Section::ContainerImage(panel), _) => panel.refresh_label(),
            (Section::Process(_), _) => "Refresh main process",
            (Section::Runs(_), _) => "Refresh service runs",
            (Section::Dependencies(_), _) => "Refresh service dependencies",
            (Section::Details, InventoryTarget::Service(_)) => "Refresh service details",
            (Section::Details, InventoryTarget::Container(_)) => "Refresh container details",
        }
    }

    pub fn refresh(&mut self) {
        match &mut self.view {
            Section::Details => self.requested = true,
            Section::ContainerRestart(_) => {
                self.back_to_details();
                self.requested = true;
            }
            Section::ContainerHealth(history) => history.requested = true,
            Section::ContainerEvents(history) => history.requested = true,
            Section::ContainerFilesystemChanges(panel) => panel.requested = true,
            Section::ContainerProcesses(panel) => panel.requested = true,
            Section::ContainerNetwork(panel) => panel.requested = true,
            Section::ContainerVolume(panel) => panel.refresh(),
            Section::ContainerImage(panel) => panel.refresh(),
            Section::Process(process) => {
                // A queued action from an older command line cannot target
                // the new snapshot, even if the service kept the same PID.
                process.visit = Arc::new(());
                process.arguments = ArgumentListing::default();
                process.requested = true;
                process.result = None;
            }
            Section::Runs(runs) => runs.requested = true,
            Section::Dependencies(dependencies) => dependencies.requested = true,
        }
    }

    pub fn showing_details(&self) -> bool {
        matches!(self.view, Section::Details)
    }

    pub(super) fn toggle_baseline(&mut self, ticket: &Arc<()>) {
        if self.showing_details() && !self.requested && self.error.is_none() {
            self.changes.toggle_pin(ticket);
        }
    }

    fn comparison_target(&self) -> Option<InventoryTarget> {
        if !self.showing_details() {
            return None;
        }
        if let Some(service) = self.current_service() {
            // A restart can span multiple invocations. Use the canonical unit
            // that both readings resolved to, never the requested alias.
            return service
                .unit
                .has_journal()
                .then(|| InventoryTarget::Service(service.unit.clone()));
        }
        Some(InventoryTarget::Container(
            self.current_container()?.0.clone(),
        ))
    }

    pub(super) fn comparison_log(&self, visit: &Arc<()>, ticket: &Arc<()>) -> Option<Browser> {
        if !Arc::ptr_eq(&self.visit, visit) {
            return None;
        }
        let range = self.changes.log_range(ticket)?;
        let target = self.comparison_target()?;
        let (label, name) = match &target {
            InventoryTarget::Service(unit) => ("Back to service details", unit.name().to_owned()),
            InventoryTarget::Container(_) => ("Back to container details", self.name.clone()),
        };
        let mut log = Browser {
            return_label: label,
            start_range: Some(range),
            comparison_ticket: Some(ticket.clone()),
            direct: true,
            ..Browser::new(target.kind())
        };
        log.select_target_log(target, name);
        Some(log)
    }

    // Only completed read-only views can move. The panel checks a process
    // tool against both the previous owner and the new visit.
    pub(super) fn prepare_service_for_sibling(&mut self) -> bool {
        let (InventoryTarget::Service(_), Some(Details::Service(details))) =
            (&self.target, &self.details)
        else {
            return false;
        };
        if self.requested || self.error.is_some() {
            return false;
        }
        match &mut self.view {
            Section::Details => {}
            Section::Process(process)
                if !process.requested
                    && matches!(process.result, Some(Ok(_)))
                    && details.main_process().as_ref() == Some(&process.target) =>
            {
                process.visit = Arc::new(());
            }
            Section::Dependencies(picker) => {
                if !picker.prepare_for_sibling(&details.unit) {
                    return false;
                }
            }
            _ => return false,
        }
        self.visit = Arc::new(());
        true
    }

    pub(super) fn prepare_for_sibling(&mut self, pending: Option<&Request>) -> bool {
        let (InventoryTarget::Container(id), Some(Details::Container(_))) =
            (&self.target, &self.details)
        else {
            return false;
        };
        if !self.showing_details() || self.requested {
            return false;
        }
        match pending {
            None => {}
            Some(Request::ContainerUsage(current)) if current == id => self.usage.cancel_poll(),
            _ => return false,
        }
        // Retire even actions on the same full ID, including shell launch
        // and restart policy changes from the previous pane.
        self.visit = Arc::new(());
        true
    }

    pub fn editing_container_restart_policy(&self) -> bool {
        matches!(self.view, Section::ContainerRestart(_))
    }

    pub fn showing_container_diagnostics(&self) -> bool {
        matches!(
            self.view,
            Section::ContainerHealth(_)
                | Section::ContainerEvents(_)
                | Section::ContainerFilesystemChanges(_)
                | Section::ContainerProcesses(_)
                | Section::ContainerNetwork(_)
                | Section::ContainerVolume(_)
                | Section::ContainerImage(_)
        )
    }

    pub fn back_to_details(&mut self) {
        self.view = Section::Details;
    }

    pub fn attachment_back_label(&self) -> Option<&'static str> {
        match self.view {
            Section::ContainerNetwork(_) => Some("Back to network details"),
            Section::ContainerVolume(_) => Some("Back to volume details"),
            Section::ContainerImage(_) if self.showing_image_consumers() => {
                Some("Back to image containers")
            }
            _ => None,
        }
    }

    pub fn showing_image_consumers(&self) -> bool {
        matches!(&self.view, Section::ContainerImage(panel) if panel.showing_consumers())
    }

    pub fn close_image_consumers(&mut self) -> bool {
        if let Section::ContainerImage(panel) = &mut self.view {
            panel.close_consumers()
        } else {
            false
        }
    }

    pub fn showing_service_runs(&self) -> bool {
        matches!(self.view, Section::Runs(_))
    }

    pub fn editing_service_run_window(&self) -> bool {
        matches!(&self.view, Section::Runs(runs) if runs.editing_window())
    }

    pub fn open_service_runs(&mut self) {
        if let Some(details) = self.current_service() {
            self.view = Section::Runs(service_runs::Picker::new(
                details.unit.clone(),
                details.invocation_id.clone(),
            ));
        }
    }

    pub fn edit_service_run_comparison(&mut self, visit: &Arc<()>, change: service_runs::Change) {
        if let Section::Runs(picker) = &mut self.view
            && Arc::ptr_eq(&picker.visit, visit)
        {
            picker.change(change);
        }
    }

    pub fn service_run_comparison(
        &self,
        visit: &Arc<()>,
    ) -> Option<service_runs::ComparisonSelection> {
        let Section::Runs(picker) = &self.view else {
            return None;
        };
        if !Arc::ptr_eq(&picker.visit, visit) {
            return None;
        }
        picker.comparison()
    }

    pub fn open_service_dependencies(&mut self) {
        if let Some(details) = self.current_service() {
            self.view =
                Section::Dependencies(service_dependencies::Picker::new(details.unit.clone()));
        }
    }

    pub fn dependencies(&mut self, visit: &Arc<()>) -> Option<&mut service_dependencies::Picker> {
        match &mut self.view {
            Section::Dependencies(picker) if Arc::ptr_eq(&picker.visit, visit) => Some(picker),
            _ => None,
        }
    }

    pub fn has_search_field(&self, app: &TerminalApp) -> bool {
        matches!(&self.view, Section::Process(process) if matches!(&process.result, Some(Ok(details)) if super::super::process_arguments::has_filter(details)))
            || matches!(&self.view, Section::Dependencies(picker) if picker.has_filter())
            || matches!(&self.view, Section::Runs(picker) if picker.has_peer_service_filter(app))
            || matches!(&self.view, Section::ContainerProcesses(panel) if panel.has_filter())
            || matches!(&self.view, Section::ContainerFilesystemChanges(_))
            || matches!(&self.view, Section::ContainerNetwork(panel) if panel.has_filter())
            || matches!(&self.view, Section::ContainerVolume(panel) if panel.has_filter())
            || matches!(&self.view, Section::ContainerImage(panel) if panel.has_filter())
    }

    pub fn open_main_process(&mut self, target: ServiceMainProcess) {
        if self.service_main_process().as_ref() == Some(&target) {
            self.view = Section::Process(MainProcess {
                visit: Arc::new(()),
                arguments: ArgumentListing::default(),
                target,
                requested: true,
                result: None,
            });
        }
    }

    pub(super) fn current_service(&self) -> Option<&ServiceDetails> {
        if self.requested || self.error.is_some() || !self.showing_details() {
            return None;
        }
        let Details::Service(details) = self.details.as_ref()? else {
            return None;
        };
        Some(details)
    }

    pub(super) fn analysis_comparison(&self) -> Option<(InventoryTarget, Arc<str>)> {
        let text = self.changes.review()?;
        let (target, _) = self.analysis_snapshot()?;
        Some((target, text))
    }

    pub(super) fn analysis_snapshot(&self) -> Option<(InventoryTarget, Arc<str>)> {
        if self.showing_details()
            && let Some((id, details)) = self.current_container()
        {
            let text = self.snapshot.get_or_init(|| {
                let mut text = details.analysis_excerpt()?;
                if let Some(sample) = self.usage.paused_excerpt() {
                    text.push_str("\n\n");
                    text.push_str(&sample);
                }
                Some(text.into())
            });
            return Some((InventoryTarget::Container(id.clone()), text.clone()?));
        }
        let service = self.current_service()?;
        let text = self
            .snapshot
            .get_or_init(|| service.analysis_excerpt().map(Arc::from));
        Some((
            InventoryTarget::Service(service.unit.clone()),
            text.clone()?,
        ))
    }

    pub fn service_unit(&self, visit: &Arc<()>) -> Option<ServiceUnit> {
        if !Arc::ptr_eq(&self.visit, visit) {
            return None;
        }
        Some(self.current_service()?.unit.clone())
    }

    pub fn service_enablement(&self, visit: &Arc<()>) -> Option<ServiceEnablement> {
        let InventoryTarget::Service(requested) = &self.target else {
            return None;
        };
        if !Arc::ptr_eq(&self.visit, visit) {
            return None;
        }
        self.current_service()?.enablement(requested)
    }

    pub fn open_container_restart_policy(&mut self, visit: &Arc<()>) {
        if Arc::ptr_eq(&self.visit, visit)
            && self.showing_details()
            && let Some((_, _, current)) = self.container_restart_policy()
        {
            self.view = Section::ContainerRestart(container_restart::Draft::new(current));
        }
    }

    fn can_open_container_health_checks(&self) -> bool {
        self.showing_details()
            && self.current_container().is_some_and(|(_, details)| {
                details.healthcheck_configured
                    || details
                        .health
                        .as_deref()
                        .is_some_and(|state| !state.is_empty() && state != "none")
            })
    }

    pub fn open_container_health_checks(&mut self, visit: &Arc<()>) {
        if Arc::ptr_eq(&self.visit, visit) && self.can_open_container_health_checks() {
            self.view = Section::ContainerHealth(container_health::History::new());
        }
    }

    pub fn select_container_health_check(&mut self, choice: &container_events::Choice) {
        if let Section::ContainerHealth(history) = &mut self.view {
            history.select(choice);
        }
    }

    pub fn open_container_events(&mut self, visit: &Arc<()>, ticket: &Arc<()>) {
        if Arc::ptr_eq(&self.visit, visit)
            && Arc::ptr_eq(ticket, self.changes.ticket())
            && self.showing_details()
            && self.current_container().is_some()
        {
            self.view = Section::ContainerEvents(container_events::History::for_inspection(
                self.changes.event_window(),
            ));
        }
    }

    pub fn select_container_events_window(
        &mut self,
        visit: &Arc<()>,
        window: container_events::Query,
    ) {
        if let Section::ContainerEvents(history) = &mut self.view {
            history.select(visit, window);
        }
    }

    pub fn open_container_filesystem_changes(&mut self, visit: &Arc<()>) {
        if Arc::ptr_eq(&self.visit, visit)
            && self.showing_details()
            && self.current_container().is_some()
        {
            self.view =
                Section::ContainerFilesystemChanges(container_filesystem_changes::Panel::new());
        }
    }

    pub fn edit_container_filesystem_changes(
        &mut self,
        visit: &Arc<()>,
        edit: container_filesystem_changes::Edit,
    ) {
        if let Section::ContainerFilesystemChanges(panel) = &mut self.view {
            panel.edit(visit, edit);
        }
    }

    pub fn container_file_target(
        &self,
        visit: &Arc<()>,
        path: &str,
    ) -> Option<(&ContainerId, &str)> {
        let Section::ContainerFilesystemChanges(panel) = &self.view else {
            return None;
        };
        let name = panel.export_name(visit, path)?;
        Some((self.current_container()?.0, name))
    }

    pub fn edit_container_restart_policy(
        &mut self,
        visit: &Arc<()>,
        edit: container_restart::Edit,
    ) {
        if let Section::ContainerRestart(draft) = &mut self.view
            && Arc::ptr_eq(&draft.visit, visit)
        {
            draft.edit(edit);
        }
    }

    pub fn open_container_processes(&mut self, visit: &Arc<()>) {
        if Arc::ptr_eq(&self.visit, visit)
            && self.showing_details()
            && self.current_container().is_some()
        {
            self.view = Section::ContainerProcesses(container_processes::Panel::new());
        }
    }

    pub fn open_container_network(&mut self, visit: &Arc<()>, id: DockerNetworkId) {
        if Arc::ptr_eq(&self.visit, visit)
            && self.showing_details()
            && let Some((container, details)) = self.current_container()
            && let Some(network) = details
                .networks
                .iter()
                .find(|network| network.id().as_ref() == Some(&id))
        {
            self.view = Section::ContainerNetwork(container_network::Panel::new(
                id,
                network.name.clone(),
                Some(container.clone()),
            ));
        }
    }

    pub fn container_network(&mut self, visit: &Arc<()>) -> Option<&mut container_network::Panel> {
        match &mut self.view {
            Section::ContainerNetwork(panel) if Arc::ptr_eq(&panel.visit, visit) => Some(panel),
            _ => None,
        }
    }

    pub fn open_container_volume(&mut self, visit: &Arc<()>, name: DockerVolumeName) {
        if Arc::ptr_eq(&self.visit, visit)
            && self.showing_details()
            && let Some((id, details)) = self.current_container()
            && let Some(panel) = container_volume::Panel::new(name, id.clone(), details)
        {
            self.view = Section::ContainerVolume(panel);
        }
    }

    pub fn open_container_image(&mut self, visit: &Arc<()>, image: DockerImageId) {
        if Arc::ptr_eq(&self.visit, visit)
            && self.showing_details()
            && let Some((id, details)) = self.current_container()
            && details.pinned_image().as_ref() == Some(&image)
        {
            self.view = Section::ContainerImage(container_image::Panel::new(
                image,
                Some(id.clone()),
                details.image.as_deref(),
            ));
        }
    }

    pub fn open_image_consumers(&mut self, visit: &Arc<()>) {
        if let Section::ContainerImage(panel) = &mut self.view {
            panel.open_consumers(visit);
        }
    }

    pub fn edit_container_consumers(
        &mut self,
        visit: &Arc<()>,
        edit: container_consumers::Edit,
        can_open: bool,
    ) -> Option<(ContainerId, String)> {
        match &mut self.view {
            Section::ContainerVolume(panel) => panel.edit_consumers(visit, edit, can_open),
            Section::ContainerImage(panel) => panel.edit_consumers(visit, edit, can_open),
            _ => None,
        }
    }

    pub fn edit_container_processes(&mut self, visit: &Arc<()>, edit: container_processes::Edit) {
        if let Section::ContainerProcesses(panel) = &mut self.view {
            panel.edit(visit, edit);
        }
    }

    pub fn reviewed_container_restart_policy(
        &self,
        visit: &Arc<()>,
    ) -> Option<(ContainerRestartChange, &str)> {
        let Section::ContainerRestart(draft) = &self.view else {
            return None;
        };
        if !Arc::ptr_eq(&draft.visit, visit) {
            return None;
        }
        let (id, details, current) = self.container_restart_policy()?;
        let name = details.name.trim_start_matches('/');
        let name = if name.is_empty() { &self.name } else { name };
        Some((draft.change(id, current)?, name))
    }

    fn container_restart_policy(
        &self,
    ) -> Option<(&ContainerId, &ContainerDetails, ContainerRestartPolicy)> {
        let (id, details) = self.current_container()?;
        Some((id, details, details.editable_restart_policy()?))
    }

    pub(super) fn current_container(&self) -> Option<(&ContainerId, &ContainerDetails)> {
        if self.requested || self.error.is_some() {
            return None;
        }
        let (InventoryTarget::Container(id), Some(Details::Container(details))) =
            (&self.target, &self.details)
        else {
            return None;
        };
        Some((id, details))
    }

    pub fn container_shell_target(&self, visit: &Arc<()>) -> Option<(&ContainerId, &str)> {
        if !Arc::ptr_eq(&self.visit, visit) || !self.showing_details() {
            return None;
        }
        let (id, details) = self.current_container()?;
        let name = details.name.trim_start_matches('/');
        let name = if name.is_empty() {
            &id.full()[..12]
        } else {
            name
        };
        (details.status == "running").then_some((id, name))
    }

    pub fn refresh_container_after_restart_policy(
        &mut self,
        change: &ContainerRestartChange,
        visit: &Arc<()>,
    ) {
        if !matches!(&self.target, InventoryTarget::Container(id) if id == change.id()) {
            return;
        }
        if let Section::ContainerRestart(draft) = &self.view
            && Arc::ptr_eq(&draft.visit, visit)
        {
            self.back_to_details();
        }
        self.requested = true;
    }

    pub fn refresh_service_after_enablement(
        &mut self,
        change: &ServiceEnablement,
        completed: bool,
    ) {
        let Some(Details::Service(details)) = &self.details else {
            return;
        };
        if &details.unit != change.unit() {
            return;
        }
        self.requested = true;
        // Disable can remove the very alias used to open this inspection.
        if completed
            && change.requested() != change.unit()
            && matches!(&self.target, InventoryTarget::Service(requested) if requested == change.requested())
        {
            self.target = InventoryTarget::Service(change.unit().clone());
            self.name = change.unit().name().to_owned();
            self.visit = Arc::new(());
        }
    }

    fn service_main_process(&self) -> Option<ServiceMainProcess> {
        self.current_service()?.main_process()
    }

    pub(super) fn recent_journal_unit(&self) -> Option<&ServiceUnit> {
        let details = self.current_service()?;
        (details.invocation_id.is_none() && details.unit.has_journal()).then_some(&details.unit)
    }

    pub fn invocation_unit(&self, id: &InvocationId) -> Option<&ServiceUnit> {
        if let Section::Runs(runs) = &self.view {
            return runs.contains(id).then_some(&runs.unit);
        }
        let details = self.current_service()?;
        (details.invocation_id.as_ref() == Some(id)).then_some(&details.unit)
    }

    pub fn main_process_details(&self, visit: &Arc<()>) -> Option<&ProcessDetails> {
        let Section::Process(process) = &self.view else {
            return None;
        };
        if !Arc::ptr_eq(&process.visit, visit) {
            return None;
        }
        process.result.as_ref()?.as_deref().ok()
    }

    pub(super) fn main_process_arguments(
        &mut self,
        visit: &Arc<()>,
    ) -> Option<(&ProcessDetails, &mut ArgumentListing)> {
        let Section::Process(process) = &mut self.view else {
            return None;
        };
        if !Arc::ptr_eq(&process.visit, visit) {
            return None;
        }
        Some((
            process.result.as_ref()?.as_deref().ok()?,
            &mut process.arguments,
        ))
    }

    pub(super) fn main_process_visit(&self) -> Option<Arc<()>> {
        let Section::Process(process) = &self.view else {
            return None;
        };
        Some(process.visit.clone())
    }

    pub(super) fn handle_identity(&self, owner: &Arc<()>) -> Option<(NonZeroU32, u64)> {
        if let Section::Process(process) = &self.view
            && Arc::ptr_eq(&process.visit, owner)
        {
            let details = process.result.as_ref()?.as_ref().ok()?;
            return Some((process.target.pid, details.started));
        }
        None
    }

    pub fn next_request(&mut self) -> Option<Request> {
        match &mut self.view {
            Section::Details => {}
            Section::ContainerRestart(_) => return None,
            Section::ContainerHealth(history) => {
                let InventoryTarget::Container(id) = &self.target else {
                    return None;
                };
                return std::mem::take(&mut history.requested)
                    .then(|| Request::ContainerHealthChecks(id.clone()));
            }
            Section::ContainerEvents(history) => {
                let InventoryTarget::Container(id) = &self.target else {
                    return None;
                };
                return std::mem::take(&mut history.requested)
                    .then(|| Request::ContainerEvents(id.clone(), history.query));
            }
            Section::ContainerFilesystemChanges(panel) => {
                let InventoryTarget::Container(id) = &self.target else {
                    return None;
                };
                return std::mem::take(&mut panel.requested)
                    .then(|| Request::ContainerFilesystemChanges(id.clone()));
            }
            Section::ContainerNetwork(panel) => {
                return std::mem::take(&mut panel.requested)
                    .then(|| Request::ContainerNetwork(panel.id.clone()));
            }
            Section::ContainerVolume(panel) => return panel.next_request(),
            Section::ContainerImage(panel) => return panel.next_request(),
            Section::ContainerProcesses(panel) => {
                let InventoryTarget::Container(id) = &self.target else {
                    return None;
                };
                return std::mem::take(&mut panel.requested)
                    .then(|| Request::ContainerProcesses(id.clone()));
            }
            Section::Runs(runs) => return runs.next_request(),
            Section::Process(process) => {
                return std::mem::take(&mut process.requested)
                    .then(|| Request::MainProcess(process.target.clone()));
            }
            Section::Dependencies(dependencies) => {
                return std::mem::take(&mut dependencies.requested)
                    .then(|| Request::ServiceDependencies(dependencies.unit.clone()));
            }
        }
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
        self.snapshot.take();
        self.usage.monitor(enabled);
    }

    pub fn choose_container_event(&mut self, choice: &container_events::Choice) {
        if let Section::ContainerEvents(history) = &mut self.view {
            history.choose(choice);
        }
    }

    pub fn event_log(
        &self,
        choice: &container_events::Choice,
        scope: Option<HostJournal>,
    ) -> Option<Browser> {
        let InventoryTarget::Container(id) = &self.target else {
            return None;
        };
        let (event, back) = match &self.view {
            Section::ContainerEvents(history) => {
                (history.selected_event(choice)?, "Back to container events")
            }
            Section::ContainerHealth(history) => {
                (history.selected_event(choice)?, "Back to health checks")
            }
            _ => return None,
        };
        Some(match scope {
            Some(scope) => {
                Browser::historical_host_journal(scope, event.range, back, JournalFilter::default())
                    .with_event(Some(event.at))
            }
            None => Browser::historical_container_log(id.clone(), self.name.clone(), event, back),
        })
    }

    pub fn container_usage_log_target(
        &self,
        visit: &Arc<()>,
        metric: container_details::UsageMetric,
    ) -> Option<(ContainerId, String, LogEvent)> {
        let InventoryTarget::Container(id) = &self.target else {
            return None;
        };
        (self.showing_details() && Arc::ptr_eq(&self.visit, visit)).then_some(())?;
        Some((
            id.clone(),
            self.name.clone(),
            self.usage.peak_log_event(metric)?,
        ))
    }

    pub fn configured_directory(&self) -> Option<&str> {
        self.current_service()?.configured_directory()
    }

    pub fn configuration_location<'a>(&self, path: &'a str) -> Option<(&'a str, &'a str)> {
        self.current_service()?.configuration_location(path)
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        if matches!(request, Request::Inspect(_) | Request::ContainerUsage(_)) {
            self.snapshot.take();
        }
        match (request, result) {
            (Request::Inspect(_), Ok(Data::Details(details))) => {
                self.changes.record(&details);
                self.details = Some(details);
                self.error = None;
            }
            (Request::Inspect(_), Err(error)) => self.error = Some(error),
            (Request::ContainerUsage(_), Ok(Data::ContainerUsage(usage))) => {
                self.usage.finish(Ok(usage));
            }
            (Request::ContainerUsage(_), Err(error)) => self.usage.finish(Err(error)),
            (Request::ContainerHealthChecks(_), result)
                if let Section::ContainerHealth(history) = &mut self.view =>
            {
                match result {
                    Ok(Data::ContainerHealthChecks(checks)) => history.finish(Ok(*checks)),
                    Err(error) => history.finish(Err(error)),
                    _ => {}
                }
            }
            (Request::ContainerEvents(_, query), result)
                if let Section::ContainerEvents(history) = &mut self.view =>
            {
                match result {
                    Ok(Data::ContainerEvents(events)) => history.finish(*query, Ok(events)),
                    Err(error) => history.finish(*query, Err(error)),
                    _ => {}
                }
            }
            (Request::ContainerProcesses(_), result)
                if let Section::ContainerProcesses(panel) = &mut self.view =>
            {
                match result {
                    Ok(Data::ContainerProcesses(snapshot)) => panel.finish(Ok(*snapshot)),
                    Err(error) => panel.finish(Err(error)),
                    _ => {}
                }
            }
            (Request::ContainerFilesystemChanges(_), result)
                if let Section::ContainerFilesystemChanges(panel) = &mut self.view =>
            {
                match result {
                    Ok(Data::ContainerFilesystemChanges(changes)) => panel.finish(Ok(changes)),
                    Err(error) => panel.finish(Err(error)),
                    _ => {}
                }
            }
            (Request::ContainerNetwork(id), result)
                if let Section::ContainerNetwork(panel) = &mut self.view
                    && &panel.id == id =>
            {
                match result {
                    Ok(Data::ContainerNetwork(snapshot)) => panel.finish(Ok(*snapshot)),
                    Err(error) => panel.finish(Err(error)),
                    _ => {}
                }
            }
            (request @ Request::ContainerVolume(_), result)
                if let Section::ContainerVolume(panel) = &mut self.view =>
            {
                panel.finish(request, result);
            }
            (request @ (Request::ContainerImage(_) | Request::ImageConsumers(_)), result)
                if let Section::ContainerImage(panel) = &mut self.view =>
            {
                panel.finish(request, result);
            }
            (Request::MainProcess(_), result) if let Section::Process(process) = &mut self.view => {
                match result {
                    Ok(Data::MainProcess(details)) => process.result = Some(Ok(details)),
                    Err(error) => process.result = Some(Err(error)),
                    _ => {}
                }
            }
            (Request::ServiceRuns(_), result) if let Section::Runs(runs) = &mut self.view => {
                match result {
                    Ok(Data::ServiceRuns(list)) => runs.loaded(list),
                    Err(error) => runs.error = Some(error),
                    _ => {}
                }
            }
            (Request::PeerServiceRuns(connection, unit), result)
                if let Section::Runs(runs) = &mut self.view =>
            {
                runs.finish_peer(*connection, unit, result);
            }
            (Request::PeerServices(connection), result)
                if let Section::Runs(runs) = &mut self.view =>
            {
                runs.finish_peer_services(*connection, result);
            }
            (Request::ServiceDependencies(_), result)
                if let Section::Dependencies(dependencies) = &mut self.view =>
            {
                match result {
                    Ok(Data::ServiceDependencies(rows)) => dependencies.loaded(rows),
                    Err(error) => dependencies.error = Some(error),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    pub fn fields(
        &self,
        pending: Option<&Request>,
        files_allowed: bool,
        change_allowed: bool,
        can_navigate: bool,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut identity = self.identity();
        if self.showing_details()
            && self.details.is_some()
            && self.error.is_none()
            && !self.requested
            && !matches!(pending, Some(Request::Inspect(_)))
        {
            let logs = app
                .health
                .inventory
                .as_ref()
                .filter(|browser| browser.can_open_inspection_logs())
                .and_then(|_| self.comparison_target())
                .map(|target| {
                    let label = match target {
                        InventoryTarget::Service(_) => "Service journal between inspections",
                        InventoryTarget::Container(_) => "Container logs between inspections",
                    };
                    (&self.visit, label)
                });
            identity = self.changes.heading(identity, logs, ctx);
        }
        let mut fields = vec![KeyedView::new("identity", identity)];
        let allow_logs = app
            .health
            .inventory
            .as_ref()
            .is_some_and(Browser::can_open_inspection_logs);
        let section = match &self.view {
            Section::Details => None,
            Section::ContainerRestart(draft) => self
                .container_restart_policy()
                .map(|(id, _, _)| draft.fields(id, change_allowed && pending.is_none(), ctx)),
            Section::ContainerHealth(history) => {
                Some(history.fields(pending.is_some(), allow_logs, ctx))
            }
            Section::ContainerEvents(history) => {
                Some(history.fields(pending.is_some(), allow_logs, ctx))
            }
            Section::ContainerFilesystemChanges(panel) => {
                Some(panel.fields(pending.is_some(), app.export.pending.is_none(), ctx))
            }
            Section::ContainerProcesses(panel) => Some(panel.fields(pending.is_some(), ctx)),
            Section::ContainerNetwork(panel) => {
                Some(panel.fields(pending.is_some(), can_navigate, ctx))
            }
            Section::ContainerVolume(panel) => {
                Some(panel.fields(pending.is_some(), can_navigate, ctx))
            }
            Section::ContainerImage(panel) => {
                Some(panel.fields(pending.is_some(), can_navigate, ctx))
            }
            Section::Runs(runs) => Some(runs.fields(&self.visit, pending, app, ctx)),
            Section::Process(process) => Some(process.fields(files_allowed, app, ctx)),
            Section::Dependencies(dependencies) => {
                Some(dependencies.fields(pending.is_some(), can_navigate, ctx))
            }
        };
        if let Some(section) = section {
            fields.extend(section);
            return fields;
        }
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
        } else if !self.requested
            && !matches!(pending, Some(Request::Inspect(_)))
            && let Some(changes) =
                self.changes
                    .view(self.comparison_input(app, pending.is_none(), ctx))
        {
            fields.push(changes);
        }
        match &self.details {
            Some(Details::Container(details)) => {
                if self.showing_details()
                    && let Some((id, _)) = self.current_container()
                {
                    let shell = if self.container_shell_target(&self.visit).is_some() {
                        let visit = self.visit.clone();
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .is_enabled(pending.is_none() && app.container_shell_source().is_some())
                            .on_click(ctx.callback(move |_| {
                                message(Action::OpenContainerShell(visit.clone()))
                            }))
                            .content("Open container shell")
                    } else {
                        View::empty()
                    };
                    let visit = self.visit.clone();
                    let id = id.clone();
                    let checks = process_tools::checks_button(
                        app,
                        ctx,
                        "Review container checks in SSH scratchpad",
                        "Review Docker state and one resource sample",
                        pending.is_none(),
                        move |origin| {
                            message(Action::ReviewChecks(
                                visit.clone(),
                                origin,
                                CheckSubject::Container(id.clone()),
                            ))
                        },
                    );
                    fields.push(KeyedView::new(
                        "inspect-container-tools",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(4.0)
                            .children((
                                shell,
                                checks,
                                self.snapshot_button(app, pending.is_none(), ctx),
                            )),
                    ));
                }
                if self.can_open_container_health_checks() {
                    let visit = self.visit.clone();
                    fields.push(KeyedView::new(
                        "inspect-health-checks",
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(pending.is_none())
                            .on_click(ctx.callback(move |_| {
                                message(Action::OpenContainerHealthChecks(visit.clone()))
                            }))
                            .content("Health checks"),
                    ));
                }
                if self.showing_details() && self.current_container().is_some() {
                    let events = self.visit.clone();
                    let ticket = self.changes.ticket().clone();
                    let processes = self.visit.clone();
                    let filesystem = self.visit.clone();
                    fields.push(KeyedView::new(
                        "container-diagnostics",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .children((
                                Button::new()
                                    .style(ButtonStyle::Subtle)
                                    .automation_name("Container events")
                                    .is_enabled(pending.is_none())
                                    .on_click(ctx.callback(move |_| {
                                        message(Action::OpenContainerEvents(
                                            events.clone(),
                                            ticket.clone(),
                                        ))
                                    }))
                                    .content("Events"),
                                Button::new()
                                    .style(ButtonStyle::Subtle)
                                    .automation_name("Container processes")
                                    .is_enabled(pending.is_none())
                                    .on_click(ctx.callback(move |_| {
                                        message(Action::OpenContainerProcesses(processes.clone()))
                                    }))
                                    .content("Processes"),
                                Button::new()
                                    .style(ButtonStyle::Subtle)
                                    .automation_name("Container filesystem changes")
                                    .is_enabled(pending.is_none())
                                    .on_click(ctx.callback(move |_| {
                                        message(Action::OpenContainerFilesystemChanges(
                                            filesystem.clone(),
                                        ))
                                    }))
                                    .content("Files changed"),
                            )),
                    ));
                }
                if self.showing_details() && self.container_restart_policy().is_some() {
                    let visit = self.visit.clone();
                    fields.push(KeyedView::new(
                        "edit-restart-policy",
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .automation_name("Change restart policy")
                            .is_enabled(change_allowed && pending.is_none())
                            .on_click(ctx.callback(move |_| {
                                message(Action::OpenContainerRestartPolicy(visit.clone()))
                            }))
                            .content("Change restart policy…"),
                    ));
                }
                self.usage.fields(
                    &mut fields,
                    &self.visit,
                    pending.is_none_or(|request| matches!(request, Request::ContainerUsage(_))),
                    ctx,
                );
                let image_picker = self.current_container().and_then(|_| {
                    container_image::picker(details, &self.visit, pending.is_none(), ctx)
                });
                let network_picker = self.current_container().and_then(|_| {
                    container_network::picker(details, &self.visit, pending.is_none(), ctx)
                });
                let volume_picker = self.current_container().and_then(|_| {
                    container_volume::picker(details, &self.visit, pending.is_none(), ctx)
                });
                fields.extend(container_details::fields(
                    details,
                    image_picker,
                    network_picker,
                    volume_picker,
                ));
            }
            Some(Details::Service(details)) => {
                let can_open_files = files_allowed && pending.is_none();
                if let Some(change) = self.service_enablement(&self.visit) {
                    fields.push(KeyedView::new(
                        "service-enablement",
                        inventory_control::service_enablement_button(
                            &self.visit,
                            change,
                            change_allowed && pending.is_none(),
                            ctx,
                        ),
                    ));
                }
                if let Some(process) = self.service_main_process() {
                    let visit = self.visit.clone();
                    fields.push(KeyedView::new(
                        "main-process",
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(pending.is_none())
                            .on_click(ctx.callback(move |_| {
                                message(Action::InspectMainProcess(visit.clone(), process.clone()))
                            }))
                            .content("Inspect main process"),
                    ));
                }
                let journal = self
                    .current_service()
                    .and_then(|details| details.invocation_id.as_ref())
                    .map(|id| {
                        (
                            "Journal for this invocation",
                            ServiceJournal::Invocation(id.clone()),
                        )
                    })
                    .or_else(|| {
                        let unit = self.recent_journal_unit()?;
                        app.health
                            .inventory
                            .as_ref()?
                            .offers_recent_journal()
                            .then(|| {
                                (
                                    "Recent service journal",
                                    ServiceJournal::Recent(unit.clone()),
                                )
                            })
                    });
                if let Some((label, journal)) = journal {
                    let visit = self.visit.clone();
                    fields.push(KeyedView::new(
                        "service-journal",
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(pending.is_none())
                            .on_click(ctx.callback(move |_| {
                                message(Action::OpenServiceJournal(visit.clone(), journal.clone()))
                            }))
                            .content(label),
                    ));
                }
                if let Some(current) = self.current_service() {
                    let visit = self.visit.clone();
                    let runs = Button::new()
                        .style(ButtonStyle::Subtle)
                        .is_enabled(pending.is_none())
                        .on_click(
                            ctx.callback(move |_| message(Action::OpenServiceRuns(visit.clone()))),
                        )
                        .content("Recent service runs");
                    let logs =
                        service_events::menu(current, &self.visit, pending.is_none(), ctx.sender());
                    let visit = self.visit.clone();
                    let unit = current.unit.clone();
                    let checks = if unit.has_journal() {
                        process_tools::checks_button(
                            app,
                            ctx,
                            "Review service checks in SSH scratchpad",
                            "Review systemd state and the last 60 journal entries",
                            pending.is_none(),
                            move |origin| {
                                message(Action::ReviewChecks(
                                    visit.clone(),
                                    origin,
                                    CheckSubject::Service(unit.clone()),
                                ))
                            },
                        )
                    } else {
                        View::empty()
                    };
                    fields.push(KeyedView::new(
                        "service-runs",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(4.0)
                            .children((
                                runs,
                                logs,
                                checks,
                                self.snapshot_button(app, pending.is_none(), ctx),
                            )),
                    ));
                    let visit = self.visit.clone();
                    fields.push(KeyedView::new(
                        "service-dependencies",
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(pending.is_none())
                            .on_click(ctx.callback(move |_| {
                                message(Action::OpenServiceDependencies(visit.clone()))
                            }))
                            .content("Dependencies"),
                    ));
                    let visit = self.visit.clone();
                    fields.push(KeyedView::new(
                        "service-timers",
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(pending.is_none())
                            .on_click(ctx.callback(move |_| {
                                message(Action::OpenServiceTimers(visit.clone()))
                            }))
                            .content("Activating timers"),
                    ));
                }
                if let Some(value) = &details.working_directory {
                    fields.push(service_details::working_directory(
                        app,
                        &self.visit,
                        value,
                        self.configured_directory(),
                        can_open_files,
                        ctx,
                    ));
                }
                fields.extend(configuration_actions(
                    &self.visit,
                    details.unit_file.as_deref(),
                    details.drop_in_paths.as_deref(),
                    can_open_files,
                    |path| self.configuration_location(path).is_some(),
                    ctx,
                ));
                fields.extend(service_details::fields(details));
            }
            None => {}
        }
        fields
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

impl MainProcess {
    fn fields(
        &self,
        files_allowed: bool,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut fields = vec![KeyedView::new(
            "main-pid",
            super::super::process_tools::heading(
                format!("Main PID · {}", self.target.pid),
                &self.visit,
                app,
                ctx,
            ),
        )];
        match &self.result {
            Some(Ok(details)) => {
                let visit = self.visit.clone();
                fields.extend(super::super::process_list::details::ready_fields(
                    details,
                    &self.visit,
                    &self.arguments,
                    None,
                    (
                        files_allowed,
                        ctx.callback(move |_| {
                            message(Action::BrowseMainProcessDirectory(visit.clone()))
                        }),
                    ),
                    app,
                    ctx,
                ));
            }
            Some(Err(error)) => fields.push(KeyedView::new(
                "process-error",
                caption(&diagnostics::safe_text(error)),
            )),
            None => fields.push(KeyedView::new(
                "process-loading",
                caption("Reading process details…"),
            )),
        }
        fields
    }
}

pub(super) fn local_time(instant: DateTime<Utc>) -> String {
    instant
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S %:z")
        .to_string()
}

pub(super) fn configuration_actions(
    visit: &Arc<()>,
    unit_file: Option<&str>,
    drop_in_paths: Option<&[String]>,
    enabled: bool,
    can_open: impl Fn(&str) -> bool,
    ctx: &ViewContext<TerminalApp>,
) -> Vec<KeyedView> {
    let mut fields = Vec::new();
    if let Some(path) = unit_file.filter(|path| can_open(path)) {
        let visit = visit.clone();
        let path = path.to_owned();
        fields.push(KeyedView::new(
            "unit-file",
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(enabled)
                .on_click(
                    ctx.callback(move |_| {
                        message(Action::OpenUnitFile(visit.clone(), path.clone()))
                    }),
                )
                .content("Open unit file in Files"),
        ));
    }
    match drop_in_paths {
        Some(paths) if !paths.is_empty() => {
            let choices = paths
                .iter()
                .map(|path| {
                    (
                        diagnostics::safe_text(path),
                        (enabled && can_open(path)).then(|| path.clone()),
                    )
                })
                .collect();
            fields.push(KeyedView::new(
                "drop-ins",
                service_details::drop_in_menu(visit.clone(), choices, ctx.sender()),
            ));
        }
        None => fields.push(KeyedView::new(
            "drop-ins",
            caption("Could not read systemd drop-in paths"),
        )),
        _ => {}
    }
    fields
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
