use super::*;
use std::num::NonZeroU32;
use w11term::ssh::health::{
    COMPOSE_LOG_CONTAINERS, COMPOSE_LOG_LINES, CONTAINER_LOG_LINES, CONTAINER_USAGE_LIMIT,
    ComposeActivityScope, ComposeConfiguration, ComposeConfigurationSource, ComposeLogFailure,
    ComposeLogSource, ComposeResourceUse, ComposeResources, Container, ContainerDetails,
    ContainerEvent, ContainerEventsWindow, ContainerHealthCheck, ContainerHealthChecks,
    ContainerId, ContainerProcess, ContainerProcesses, ContainerRestartChange,
    ContainerRestartPolicy, ContainerUsage, ContainerUsageSnapshot, DockerBuildCacheDiskUsage,
    DockerContainerDiskUsage, DockerDiskUsage, DockerEvent, DockerEventResource,
    DockerImageConsumers, DockerImageDetails, DockerImageDiskUsage, DockerImageId, DockerImageRow,
    DockerNetworkDetails, DockerNetworkId, DockerNetworkRow, DockerVolumeDetails,
    DockerVolumeDiskUsage, DockerVolumeName, DockerVolumeRow, DockerVolumeTarget, HostJournal,
    InvocationId, JOURNAL_LINES, Journal, JournalBoot, JournalBootId, JournalFilter,
    JournalServices, JournalSeverity, LogFollow, LogFollowState, LogRange, ProcessDetails, Service,
    ServiceDependency, ServiceDetails, ServiceEnablement, ServiceMainProcess, ServiceRunList,
    ServiceUnit, SystemdTimer, SystemdTimerDetails, SystemdTimerList, Target, TimerControlTarget,
    TimerUnit,
};
use w11term::ssh::health::{
    ComposeDependencies, ComposeDependency, ComposeDependencyReplica, ComposeReplicaSummary,
};
use w11term::ssh::health::{ContainerFilesystemChange, ContainerFilterState, FilesystemChangeKind};

mod boots;
mod changes;
mod compose_configuration;
mod compose_dependencies;
mod compose_projects;
mod compose_source;
mod container_consumers;
mod container_details;
mod container_events;
mod container_filesystem_changes;
mod container_health;
mod container_image;
mod container_network;
mod container_processes;
mod container_restart;
mod container_volume;
mod docker_activity;
mod docker_catalog;
mod docker_disk_usage;
mod docker_usage_poll;
mod docker_usage_ranking;
mod filter;
mod history;
mod inspection;
mod log;
mod related;
mod service_changes;
mod service_dependencies;
mod service_details;
mod service_events;
mod service_runs;
mod shared;
pub(in crate::app) mod snapshot;
mod timers;
pub(super) use history::{range_caption, range_label};
pub(super) use log::SftpReview;
pub(super) use log::offline as saved_log;
pub(super) use shared::SharedView;
use w11term::ssh::health::log_snapshot::{
    KERNEL_JOURNAL_SOURCE as KERNEL_JOURNAL, SYSTEM_JOURNAL_SOURCE as SYSTEM_JOURNAL,
};

const PAGE: usize = 20;
const MAX_INSPECTION_DEPTH: usize = 8;

#[derive(Clone, Copy)]
enum DockerRow {
    ComposeProject,
    DiskUsageCategory,
}

impl DockerRow {
    fn key(self, name: &str) -> Key {
        let namespace = match self {
            Self::ComposeProject => "compose-project",
            Self::DiskUsageCategory => "docker-disk-category",
        };
        format!("{namespace}:{name}").into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn start_request(browser: &mut Browser) -> (Arc<()>, oneshot::Receiver<()>) {
        let request = browser.next_request().expect("a request is ready");
        let refresh = browser.inventory_refresh_ticket(&request);
        let ticket = Arc::new(());
        let (cancel, canceled) = oneshot::channel();
        browser.pending = Some(Pending {
            ticket: ticket.clone(),
            _cancel: cancel,
            request,
            refresh,
        });
        (ticket, canceled)
    }

    fn open_journal(browser: &mut Browser, scope: HostJournal) {
        browser.select_log(
            LogSource::Host(scope, JournalFilter::default()),
            scope.label().into(),
        );
    }

    #[test]
    fn interval_logs_open_at_the_sample_even_after_selecting_another_source() {
        let at = "2026-01-01T00:07:30.700Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();
        let range = LogRange::around_sample(at).unwrap();
        let open = |source: LogDestination| source.interval_browser(range, "Back", None);
        let check = |browser: &mut Browser| {
            let Some(Request::Log(_, Some(bounds), Some(time))) = browser.next_request() else {
                panic!("missing sample time")
            };
            assert_eq!(bounds, range);
            assert_eq!(time, at);
        };
        let host = LogDestination::Host(HostJournal::Kernel);
        check(&mut open(host).with_event(Some(at)));
        for (destination, target) in [
            (
                LogDestination::Service,
                InventoryTarget::Service(ServiceUnit::parse_instance("ssh.service").unwrap()),
            ),
            (
                LogDestination::Docker,
                InventoryTarget::Container(ContainerId::parse("a".repeat(64)).unwrap()),
            ),
        ] {
            let mut picker = open(destination).with_event(Some(at));
            for _ in 0..2 {
                picker.select_target_log(target.clone(), String::new());
                check(&mut picker);
                picker.return_to_listing();
            }
        }
        for time in [None, Some(range.bounds().1)] {
            assert!(matches!(
                open(host).with_event(time).next_request(),
                Some(Request::Log(_, Some(_), None))
            ));
        }
    }

    #[test]
    fn timed_log_actions_submit_the_original_instant_alongside_whole_second_bounds() {
        let at = "2026-11-01T01:30:00.875-08:00"
            .parse::<chrono::DateTime<chrono::FixedOffset>>()
            .unwrap();
        let event = LogEvent::new(at).unwrap();
        let source = LogSource::Host(HostJournal::System, JournalFilter::default());
        for mut browser in [
            Browser::direct_journal(source.clone(), String::new(), "Back", Some(event)),
            Browser::historical_container_log(
                ContainerId::parse("a".repeat(64)).unwrap(),
                "web".into(),
                event,
                "Back",
            ),
        ] {
            let Some(Request::Log(_, Some(range), Some(time))) = browser.next_request() else {
                panic!("missing log event")
            };
            assert_eq!(range, LogRange::around_sample(at).unwrap());
            assert_eq!(time, at.to_utc());
        }
        let mut recent = Browser::direct_journal(source, String::new(), "Back", None);
        assert!(matches!(
            recent.next_request(),
            Some(Request::Log(_, None, None))
        ));
    }

    fn filtered_services(prefs: &mut Preferences) -> Browser {
        let mut browser = prefs.open(Kind::Systemd);
        for edit in [
            Action::Filter(browser.filter_ticket.clone(), "worker".into()),
            Action::ServiceStatus(browser.visit.clone(), ServiceStatus::Running),
            Action::ServiceOrder(browser.visit.clone(), ServiceOrder::Recent),
        ] {
            browser.edit_listing(edit, prefs);
        }
        browser
    }

    #[test]
    fn shared_journals_wait_for_transport_identity_and_retire_old_callbacks() {
        let mut panel = Panel::default();
        let first = Connection {
            pane: 1,
            generation: 1,
        };
        let sibling = Connection { pane: 2, ..first };
        panel.select_live(first, "dev@host:22".into(), 12);
        let mut browser = filtered_services(&mut panel.inventory_preferences);
        open_journal(&mut browser, HostJournal::Kernel);
        browser.started = true;
        browser.list_loaded = true;
        browser.log = Some(log::Document::new(log::Snapshot::new("driver")));
        let old_visit = browser.visit.clone();
        let old_document = browser.log.as_ref().unwrap().visit();
        panel.inventory = Some(browser);
        panel.suspend_live();
        assert!(panel.inventory.as_ref().unwrap().log.is_none());
        assert!(panel.suspended_view.is_some());
        panel.select_live(sibling, "dev@host:22".into(), 12);
        let restored = panel.inventory.as_mut().unwrap();
        assert!(matches!(restored.host_journal(), Some(HostJournal::Kernel)));
        assert!(!Arc::ptr_eq(&old_visit, &restored.visit));
        assert!(!restored.log.as_ref().unwrap().matches_visit(&old_document));
        assert!(restored.next_request().is_none());
        assert_eq!(restored.query, "worker");
        panel.suspend_live();
        panel.select_live(first, "dev@host:22".into(), 13);
        assert!(panel.suspended_view.is_none());
        let independent = panel.inventory.as_ref().unwrap();
        assert!(independent.listing() && independent.log.is_none() && independent.query.is_empty());
    }

    #[test]
    fn completed_history_moves_only_on_the_same_transport_and_retires_old_controls() {
        let mut panel = Panel::default();
        let first = Connection {
            pane: 1,
            generation: 1,
        };
        let second = Connection { pane: 2, ..first };
        panel.select_live(first, "dev@host:22".into(), 12);
        let mut browser = filtered_services(&mut panel.inventory_preferences);
        let filter = JournalFilter {
            boot: Some(
                JournalBootId::from_kernel_id("9bad41f7-3825-4cc5-b7e9-28eba53a1615").unwrap(),
            ),
            severity: JournalSeverity::Warning,
        };
        browser.select_log(
            LogSource::Host(HostJournal::System, filter.clone()),
            "System journal".into(),
        );
        let range = LogRange::around_sample(chrono::Utc::now()).unwrap();
        browser.history.requested = Some(range);
        browser.history.loaded = Some(range);
        browser.loaded_filter = filter.clone();
        browser.started = true;
        browser.log = Some(log::Document::new(log::Snapshot::new("warning")));
        let stale = browser.log.as_ref().unwrap().visit();
        panel.inventory = Some(browser);
        panel.suspend_live();
        panel.select_live(second, "dev@host:22".into(), 12);
        let browser = panel.inventory.as_mut().unwrap();
        assert_eq!(browser.loaded_filter, filter);
        assert_eq!(browser.history.requested, Some(range));
        assert_eq!(browser.history.loaded, Some(range));
        assert!(!browser.log.as_ref().unwrap().matches_visit(&stale));
        assert!(!browser.permits_follow());
        assert!(browser.next_request().is_none());
        panel.select_live(first, "dev@host:22".into(), 13);
        let other = panel.inventory.as_ref().unwrap();
        assert!(other.log.is_none());
        assert!(other.history.loaded.is_none());
    }

    #[test]
    fn unfinished_or_changed_captures_never_transfer_to_siblings() {
        let mut browser = Browser::new(Kind::Systemd);
        open_journal(&mut browser, HostJournal::System);
        browser.started = true;
        let range = LogRange::around_sample(chrono::Utc::now()).unwrap();
        browser.history.loaded = Some(range);
        browser.history.requested = range.previous_window();
        browser.log = Some(log::Document::new(log::Snapshot::new("journal")));
        assert!(browser.take_shared_view().is_none());
        browser.history.requested = Some(range);
        browser.error = Some("failed refresh".into());
        assert!(browser.take_shared_view().is_none());
        browser.error = None;
        browser.history.update(history::Action::Open(None));
        assert!(browser.take_shared_view().is_none());
        browser.history.update(history::Action::Cancel);
        browser.loaded_filter.severity = JournalSeverity::Error;
        assert!(browser.take_shared_view().is_none());
        browser.loaded_filter.severity = JournalSeverity::All;
        assert!(browser.take_shared_view().is_some());
    }

    #[test]
    fn shared_target_logs_reload_the_list_on_back_and_exclude_pane_specific_views() {
        for (kind, target) in [
            (
                Kind::Systemd,
                InventoryTarget::Service(ServiceUnit::parse_instance("ssh.service").unwrap()),
            ),
            (
                Kind::Docker,
                InventoryTarget::Container(ContainerId::parse("a".repeat(64)).unwrap()),
            ),
        ] {
            let mut browser = Browser::new(kind);
            browser.select_target_log(target, "source".into());
            browser.started = true;
            browser.log = Some(log::Document::new(log::Snapshot::new("tail")));
            browser.direct = true;
            assert!(browser.take_shared_view().is_none());
            browser.direct = false;
            browser.history.loaded = LogRange::around_sample(chrono::Utc::now());
            assert!(browser.take_shared_view().is_none());
            browser.history.loaded = None;
            let mut sibling = Browser::new(kind);
            sibling.restore_shared_view(browser.take_shared_view().unwrap());
            assert!(sibling.log.is_some() && sibling.next_request().is_none());
            sibling.return_to_listing();
            assert!(matches!(sibling.next_request(), Some(Request::Inventory(k)) if k == kind));
        }
    }

    #[test]
    fn live_service_controls_reopen_with_a_fresh_read_and_ignore_old_events() {
        let mut prefs = Preferences::default();
        let mut first = filtered_services(&mut prefs);
        let (_, mut canceled) = start_request(&mut first);
        let stale_query = Action::Filter(first.filter_ticket.clone(), "stale".into());
        let stale_order = Action::ServiceOrder(first.visit.clone(), ServiceOrder::Name);
        drop(first);
        assert!(matches!(
            canceled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        let mut next = prefs.open(Kind::Systemd);
        next.edit_listing(stale_query, &mut prefs);
        next.edit_listing(stale_order, &mut prefs);
        assert_eq!(next.query, "worker");
        assert!(next.service_status == ServiceStatus::Running);
        assert!(next.service_order == ServiceOrder::Recent);
        assert!(matches!(
            next.next_request(),
            Some(Request::Inventory(Kind::Systemd))
        ));
    }

    #[test]
    fn terminal_lookups_docker_and_interval_queries_do_not_replace_live_service_filters() {
        let mut prefs = Preferences::default();
        let mut jump = filtered_services(&mut prefs);
        jump.filter_selection("unit:other.service".into());
        assert!(jump.service_status == ServiceStatus::All);
        jump.edit_listing(
            Action::ServiceOrder(jump.visit.clone(), ServiceOrder::Name),
            &mut prefs,
        );
        let mut docker = prefs.open(Kind::Docker);
        let range = LogRange::around_sample(chrono::Utc::now()).unwrap();
        let mut history = LogDestination::Service.interval_browser(range, "Back to interval", None);
        for other in [&mut docker, &mut history] {
            assert!(other.query.is_empty());
            other.edit_listing(
                Action::Filter(other.filter_ticket.clone(), "different".into()),
                &mut prefs,
            );
            assert_eq!(other.query, "different");
        }
        let next = prefs.open(Kind::Systemd);
        assert_eq!(next.query, "worker");
        assert!(next.service_status == ServiceStatus::Running);
        assert!(next.service_order == ServiceOrder::Name);
    }

    #[test]
    fn service_list_navigation_survives_only_verified_siblings_and_refreshes_the_rows() {
        let mut panel = Panel::default();
        let first = Connection {
            pane: 1,
            generation: 1,
        };
        let sibling = Connection {
            pane: 2,
            generation: 1,
        };
        let login = |panel: &mut Panel, pane, transport| {
            panel.select_live(pane, "dev@host:22".into(), transport);
        };
        login(&mut panel, first, 10);
        let mut browser = filtered_services(&mut panel.inventory_preferences);
        browser.matches = (0..3 * PAGE).collect();
        let visit = browser.visit.clone();
        browser.edit_listing(
            Action::Page(visit.clone(), 1),
            &mut panel.inventory_preferences,
        );
        let (_, mut canceled) = start_request(&mut browser);
        panel.inventory = Some(browser);
        panel.suspend_live();
        let waiting = panel.inventory.as_ref().unwrap();
        assert!(waiting.query.is_empty());
        assert_eq!(waiting.page, 0);
        assert!(matches!(
            canceled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));

        login(&mut panel, sibling, 10);
        let restored = panel.inventory.as_mut().unwrap();
        assert!(restored.rows.is_empty() && restored.pending.is_none());
        assert!(matches!(
            restored.next_request(),
            Some(Request::Inventory(Kind::Systemd))
        ));
        assert_eq!(restored.query, "worker");
        assert!(restored.service_status == ServiceStatus::Running);
        assert!(restored.service_order == ServiceOrder::Recent);
        restored.edit_listing(Action::Page(visit, 0), &mut panel.inventory_preferences);
        assert_eq!(restored.page, 1);
        login(&mut panel, first, 10);
        let current = panel.inventory.as_mut().unwrap();
        assert_eq!(current.query, "worker");
        assert_eq!(current.page, 1);
        current.update_matches();
        assert_eq!(current.page, 0);
        login(&mut panel, sibling, 20);
        let separate = panel.inventory.as_ref().unwrap();
        assert_eq!(separate.page, 0);
        assert!(separate.query.is_empty());
        assert!(separate.service_status == ServiceStatus::All);
        assert!(separate.service_order == ServiceOrder::Failures);
    }

    #[test]
    fn container_list_keeps_its_own_filter_and_page_only_on_the_same_connection() {
        let mut panel = Panel::default();
        let first = Connection {
            pane: 1,
            generation: 1,
        };
        let sibling = Connection { pane: 2, ..first };
        panel.select_live(first, "dev@host:22".into(), 10);
        let prefs = &mut panel.inventory_preferences;
        let mut services = filtered_services(prefs);
        services.matches = (0..3 * PAGE).collect();
        services.edit_listing(Action::Page(services.visit.clone(), 2), prefs);
        let mut docker = prefs.open(Kind::Docker);
        let ticket = docker.filter_ticket.clone();
        docker.edit_listing(
            Action::Filter(ticket.clone(), "state:running".into()),
            prefs,
        );
        docker.matches = (0..2 * PAGE).collect();
        docker.edit_listing(Action::Page(docker.visit.clone(), 1), prefs);
        panel.inventory = Some(docker);
        panel.suspend_live();
        assert!(panel.inventory.as_ref().unwrap().query.is_empty());
        panel.select_live(sibling, "dev@host:22".into(), 10);
        let docker = panel.inventory.as_mut().unwrap();
        docker.edit_listing(
            Action::Filter(ticket, "stale".into()),
            &mut panel.inventory_preferences,
        );
        assert_eq!(docker.query, "state:running");
        assert_eq!(docker.page, 1);
        assert!(docker.matches.is_empty());
        assert!(matches!(
            docker.next_request(),
            Some(Request::Inventory(Kind::Docker))
        ));
        docker.set_rows(vec![]);
        assert_eq!(docker.page, 0);
        let services = panel.inventory_preferences.open(Kind::Systemd);
        assert_eq!(services.query, "worker");
        assert_eq!(services.page, 2);
        panel.select_live(first, "dev@host:22".into(), 20);
        let docker = panel.inventory.as_ref().unwrap();
        assert!(docker.query.is_empty());
        assert_eq!(docker.page, 0);
    }

    #[test]
    fn compose_and_selection_lookups_do_not_replace_the_container_list_position() {
        let mut prefs = Preferences::default();
        let mut docker = prefs.open(Kind::Docker);
        docker.edit_listing(
            Action::Filter(docker.filter_ticket.clone(), "web".into()),
            &mut prefs,
        );
        docker.matches = (0..2 * PAGE).collect();
        docker.edit_listing(Action::Page(docker.visit.clone(), 1), &mut prefs);
        docker.filter_selection("id:a1b2".into());
        docker.edit_listing(Action::Page(docker.visit.clone(), 0), &mut prefs);
        let mut projects = compose_projects::Projects::default();
        projects.select("example".into(), docker.query.clone(), 0);
        docker.compose_projects = Some(projects);
        docker.edit_listing(
            Action::Filter(docker.filter_ticket.clone(), "project".into()),
            &mut prefs,
        );
        assert_eq!(docker.query, "project");
        let mut reopened = prefs.open(Kind::Docker);
        assert_eq!(reopened.query, "web");
        assert_eq!(reopened.page, 1);
        reopened.edit_listing(
            Action::Filter(reopened.filter_ticket.clone(), String::new()),
            &mut prefs,
        );
        assert_eq!(prefs.open(Kind::Docker).page, 0);
        assert!(prefs.open(Kind::Docker).query.is_empty());
    }

    #[test]
    fn temporary_service_lookups_do_not_change_the_remembered_page() {
        let mut prefs = Preferences::default();
        let mut browser = filtered_services(&mut prefs);
        browser.matches = (0..2 * PAGE).collect();
        browser.edit_listing(Action::Page(browser.visit.clone(), 1), &mut prefs);
        browser.filter_selection("unit:other.service".into());
        browser.edit_listing(Action::Page(browser.visit.clone(), 0), &mut prefs);
        assert_eq!(prefs.open(Kind::Systemd).page, 1);
        assert_eq!(prefs.open(Kind::Docker).page, 0);
        let mut next = prefs.open(Kind::Systemd);
        next.edit_listing(
            Action::Filter(next.filter_ticket.clone(), "fresh".into()),
            &mut prefs,
        );
        assert_eq!(prefs.open(Kind::Systemd).page, 0);
    }

    #[test]
    fn leaving_the_connection_or_closing_health_forgets_service_controls() {
        let source = Connection {
            pane: 1,
            generation: 2,
        };
        for destination in [
            Some(Connection { pane: 2, ..source }),
            Some(Connection {
                generation: 3,
                ..source
            }),
            None,
        ] {
            let mut panel = Panel::default();
            panel.select(Some(source), None);
            panel.inventory = Some(filtered_services(&mut panel.inventory_preferences));
            if destination.is_none() {
                panel.close(&mut diagnostics::ControlOpen::default());
                panel.select(Some(source), None);
            } else {
                panel.select(destination, None);
                assert!(panel.inventory.as_ref().unwrap().query.is_empty());
            }
            let next = panel.inventory_preferences.open(Kind::Systemd);
            assert!(next.query.is_empty());
            assert!(next.service_status == ServiceStatus::All);
            assert!(next.service_order == ServiceOrder::Failures);
        }
    }

    #[test]
    fn selected_timer_skips_the_services_read_and_preserves_the_list_on_back() {
        let mut browser = Browser::new(Kind::Systemd);
        browser.filter_selection("worker".into());
        browser.filter_timer_selection("unit:backup.timer".into());
        assert!(matches!(
            browser.next_request(),
            Some(Request::Timers {
                include_installed: true
            })
        ));
        browser.timers = None;
        assert_eq!(browser.query, "worker");
        let (list, mut canceled) = start_request(&mut browser);
        assert!(matches!(
            browser.pending.as_ref().unwrap().request,
            Request::Inventory(Kind::Systemd)
        ));
        browser.filter_timer_selection("unit:other.timer".into());
        assert!(matches!(
            canceled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        let (timers, _receiver) = start_request(&mut browser);
        assert!(browser.finish_request(&list, true).is_none());
        assert!(browser.finish_request(&timers, true).is_some());
        browser.timers = None;
        assert!(matches!(
            browser.next_request(),
            Some(Request::Inventory(Kind::Systemd))
        ));
    }

    #[test]
    fn inventory_refresh_survives_back_to_list_and_switching_logs() {
        let mut browser = Browser::new(Kind::Systemd);
        browser.set_rows(Vec::new());
        open_journal(&mut browser, HostJournal::System);
        let (log, _canceled) = start_request(&mut browser);
        assert!(browser.finish_request(&log, true).is_some());

        browser.refresh_inventory_state(Kind::Systemd);
        let (first_refresh, mut canceled) = start_request(&mut browser);
        browser.return_to_listing();
        assert!(matches!(
            canceled.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        assert!(browser.finish_request(&first_refresh, true).is_some());
        assert!(browser.next_request().is_none());

        open_journal(&mut browser, HostJournal::System);
        let (log, _canceled) = start_request(&mut browser);
        assert!(browser.finish_request(&log, true).is_some());
        browser.refresh_inventory_state(Kind::Systemd);
        let (outdated, mut canceled) = start_request(&mut browser);
        open_journal(&mut browser, HostJournal::Kernel);
        assert!(matches!(
            canceled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        let (new_log, _canceled) = start_request(&mut browser);
        assert!(matches!(
            browser.pending.as_ref().unwrap().request,
            Request::Log(LogSource::Host(HostJournal::Kernel, _), ..)
        ));
        assert!(browser.finish_request(&outdated, true).is_none());
        assert!(browser.finish_request(&new_log, true).is_some());
        let (reissued, _canceled) = start_request(&mut browser);
        let pending = browser.finish_request(&reissued, true).unwrap();
        assert!(pending.request.reads_inventory_list());
        assert!(pending.refresh.is_some());
        assert!(browser.next_request().is_none());
    }

    #[test]
    fn inventory_refresh_receipts_are_scoped_to_one_attempt_and_failed_reads_wait() {
        let mut browser = Browser::new(Kind::Systemd);
        let (initial, _canceled) = start_request(&mut browser);
        browser.refresh_inventory_state(Kind::Systemd);
        assert!(
            browser
                .finish_request(&initial, true)
                .unwrap()
                .refresh
                .is_none()
        );
        browser.set_rows(Vec::new());
        let (old, _canceled) = start_request(&mut browser);

        browser.refresh_inventory_state(Kind::Systemd);
        assert!(
            browser
                .finish_request(&old, true)
                .unwrap()
                .refresh
                .is_some()
        );
        let (latest, _canceled) = start_request(&mut browser);
        assert!(
            browser
                .finish_request(&latest, false)
                .unwrap()
                .refresh
                .is_some()
        );
        assert!(browser.next_request().is_none());
        assert!(browser.next_request().is_none());

        browser.return_to_listing();
        let attempt = browser.next_request().unwrap();
        let refresh = browser.inventory_refresh_ticket(&attempt).unwrap();
        // Target lookup can fail before a worker ticket is allocated.
        browser.inventory_refresh.finish(&refresh, false);
        assert!(browser.next_request().is_none());

        browser.return_to_listing();
        let (retry, _canceled) = start_request(&mut browser);
        assert!(
            browser
                .finish_request(&retry, true)
                .unwrap()
                .refresh
                .is_some()
        );
        assert!(browser.next_request().is_none());
    }

    #[test]
    fn inventory_refresh_reaches_the_listing_owner_under_a_direct_log() {
        let mut parent = Browser::new(Kind::Docker);
        parent.set_rows(Vec::new());
        parent.started = true;
        let mut child = Browser {
            direct: true,
            return_browser: Some(Box::new(parent)),
            ..Browser::new(Kind::Docker)
        };

        child.refresh_inventory_state(Kind::Docker);
        assert!(matches!(child.inventory_refresh, InventoryRefresh::Idle));
        let parent = child.return_browser.as_deref_mut().unwrap();
        let (ticket, _canceled) = start_request(parent);
        let pending = parent.finish_request(&ticket, true).unwrap();
        assert!(matches!(pending.request, Request::Inventory(Kind::Docker)));
        assert!(pending.refresh.is_some());
    }

    #[test]
    fn docker_row_keys_are_stable_and_distinct_from_controls() {
        let controls = [
            "back",
            "pending",
            "error",
            "starting-range",
            "compose-filter",
            "compose-empty",
            "compose-count",
            "compose-pages",
            "docker-disk-loading",
            "docker-disk-error",
            "docker-disk-time",
        ];
        let mut keys: HashSet<_> = controls.into_iter().map(Key::from).collect();
        for kind in [DockerRow::ComposeProject, DockerRow::DiskUsageCategory] {
            for name in controls {
                let key = kind.key(name);
                assert_eq!(key, kind.key(name));
                assert!(keys.insert(key), "Duplicate row key for {name}");
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Systemd,
    Docker,
}

struct Labels {
    title: &'static str,
    plural: &'static str,
    filter: &'static str,
    refresh_list: &'static str,
    log_action: &'static str,
    loading_list: &'static str,
    log: LogLabels,
}

struct LogLabels {
    name: &'static str,
    refresh: &'static str,
    loading: &'static str,
    empty: &'static str,
    lines: usize,
}

const SYSTEM_LOG_LABELS: LogLabels = LogLabels {
    name: SYSTEM_JOURNAL,
    refresh: "Refresh system journal",
    loading: "Reading system journal…",
    empty: "No system journal entries available to this SSH account",
    lines: JOURNAL_LINES,
};

const KERNEL_LOG_LABELS: LogLabels = LogLabels {
    name: KERNEL_JOURNAL,
    refresh: "Refresh kernel journal",
    loading: "Reading kernel journal…",
    empty: "No kernel journal entries available to this SSH account",
    lines: JOURNAL_LINES,
};

const TIMER_LOG_LABELS: LogLabels = LogLabels {
    name: "Timer journal",
    refresh: "Refresh timer journal",
    loading: "Reading timer journal…",
    empty: "No journal entries available for this timer",
    lines: JOURNAL_LINES,
};

const INVOCATION_LOG_LABELS: LogLabels = LogLabels {
    name: "Invocation journal",
    refresh: "Refresh invocation journal",
    loading: "Reading invocation journal…",
    empty: "No journal entries for this service invocation",
    lines: JOURNAL_LINES,
};

const COMPOSE_LOG_LABELS: LogLabels = LogLabels {
    name: "Compose project logs",
    refresh: "Refresh Compose logs",
    loading: "Reading Compose project logs…",
    empty: "No logs reported by the selected project containers",
    lines: COMPOSE_LOG_LINES,
};

const COMPOSE_SERVICE_LOG_LABELS: LogLabels = LogLabels {
    name: "Compose service logs",
    loading: "Reading Compose service logs…",
    empty: "No logs reported by the selected service containers",
    ..COMPOSE_LOG_LABELS
};

impl Kind {
    fn labels(self) -> &'static Labels {
        match self {
            Self::Systemd => &Labels {
                title: "Services",
                plural: "services",
                filter: "Filter systemd services",
                refresh_list: "Refresh systemd services",
                log_action: "Journal for",
                loading_list: "Reading systemd services…",
                log: LogLabels {
                    name: "Service journal",
                    refresh: "Refresh service journal",
                    loading: "Reading service journal…",
                    empty: "No journal entries available for this service",
                    lines: JOURNAL_LINES,
                },
            },
            Self::Docker => &Labels {
                title: "Containers",
                plural: "containers",
                filter: "Filter Docker containers",
                refresh_list: "Refresh Docker containers",
                log_action: "Logs for",
                loading_list: "Reading Docker containers…",
                log: LogLabels {
                    name: "Container logs",
                    refresh: "Refresh container logs",
                    loading: "Reading container logs…",
                    empty: "No logs available for this container",
                    lines: CONTAINER_LOG_LINES,
                },
            },
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum InventoryTarget {
    Service(ServiceUnit),
    Container(ContainerId),
}

impl InventoryTarget {
    pub(super) fn kind(&self) -> Kind {
        match self {
            Self::Service(_) => Kind::Systemd,
            Self::Container(_) => Kind::Docker,
        }
    }

    pub(super) fn noun(&self) -> &'static str {
        match self {
            Self::Service(_) => "service",
            Self::Container(_) => "container",
        }
    }

    pub(super) fn id(&self) -> &str {
        match self {
            Self::Service(unit) => unit.name(),
            Self::Container(id) => id.full(),
        }
    }

    fn available(&self) -> bool {
        match self {
            Self::Service(unit) => unit.has_journal(),
            Self::Container(_) => true,
        }
    }
}

#[derive(Clone)]
enum LogSource {
    Host(HostJournal, JournalFilter),
    Target(InventoryTarget, JournalFilter),
    Timer(TimerUnit, JournalFilter),
    Invocation(ServiceUnit, InvocationId, JournalFilter),
    Compose(Arc<[ComposeLogSource]>),
}

impl LogSource {
    fn journal_filter(&self) -> Option<&JournalFilter> {
        match self {
            Self::Host(_, filter)
            | Self::Target(InventoryTarget::Service(_), filter)
            | Self::Timer(_, filter)
            | Self::Invocation(_, _, filter) => Some(filter),
            Self::Target(InventoryTarget::Container(_), _) | Self::Compose(_) => None,
        }
    }

    fn follow(&self, target: Target) -> anyhow::Result<LogFollow> {
        match self {
            Self::Host(scope, filter) => target.follow_journal(scope.journal(filter)),
            Self::Timer(unit, filter) => target.follow_journal(Journal::Timer(unit, filter)),
            Self::Invocation(unit, id, filter) => {
                target.follow_journal(Journal::Invocation(unit, id, filter))
            }
            Self::Target(InventoryTarget::Service(unit), filter) => {
                target.follow_journal(Journal::Service(unit, filter))
            }
            Self::Target(InventoryTarget::Container(id), _) => {
                Ok(target.follow_container_logs(id.clone()))
            }
            Self::Compose(sources) => target.follow_compose_logs(sources),
        }
    }

    fn log_snapshot(
        self,
        target: Target,
        range: Option<LogRange>,
        event: Option<chrono::DateTime<chrono::Utc>>,
        mut cancel: oneshot::Receiver<()>,
    ) -> anyhow::Result<(log::Capture, Vec<ComposeLogFailure>)> {
        if let Self::Compose(sources) = self {
            let batch = target.compose_logs_blocking(&sources, range, cancel)?;
            return Ok((
                log::Capture::compose(&batch.text, batch.shortened, event),
                batch.failures,
            ));
        }
        if let Some(range) = range {
            let file = match self {
                Self::Host(scope, filter) => {
                    target.journal_range_blocking(scope.journal(&filter), range, &mut cancel)
                }
                Self::Timer(unit, filter) => target.journal_range_blocking(
                    Journal::Timer(&unit, &filter),
                    range,
                    &mut cancel,
                ),
                Self::Invocation(unit, id, filter) => target.journal_range_blocking(
                    Journal::Invocation(&unit, &id, &filter),
                    range,
                    &mut cancel,
                ),
                Self::Target(InventoryTarget::Service(unit), filter) => target
                    .journal_range_blocking(Journal::Service(&unit, &filter), range, &mut cancel),
                Self::Target(InventoryTarget::Container(id), _) => {
                    target.container_log_range_blocking(id, range, &mut cancel)
                }
                Self::Compose(_) => unreachable!("Compose sources have their own bounded reader"),
            }?;
            Ok((
                log::Capture::from_file(file, &mut cancel, event)?,
                Vec::new(),
            ))
        } else {
            let snapshot = match self {
                Self::Host(scope, filter) => target
                    .journal_snapshot_blocking(scope.journal(&filter), cancel)
                    .map(log::Snapshot::from_recent),
                Self::Timer(unit, filter) => target
                    .journal_snapshot_blocking(Journal::Timer(&unit, &filter), cancel)
                    .map(log::Snapshot::from_recent),
                Self::Invocation(unit, id, filter) => target
                    .journal_snapshot_blocking(Journal::Invocation(&unit, &id, &filter), cancel)
                    .map(log::Snapshot::from_recent),
                Self::Target(InventoryTarget::Service(unit), filter) => target
                    .journal_snapshot_blocking(Journal::Service(&unit, &filter), cancel)
                    .map(log::Snapshot::from_recent),
                Self::Target(InventoryTarget::Container(id), _) => target
                    .container_log_snapshot_blocking(id, cancel)
                    .map(log::Snapshot::from_recent),
                Self::Compose(_) => unreachable!("Compose sources have their own bounded reader"),
            }?;
            Ok((log::Capture::recent(snapshot), Vec::new()))
        }
    }
}

#[derive(Clone)]
pub enum ServiceJournal {
    Invocation(InvocationId),
    Recent(ServiceUnit),
    Event(service_events::Selection),
}

pub enum Action {
    Open(Kind),
    Back,
    Refresh,
    Filter(Arc<()>, String),
    Page(Arc<()>, usize),
    ComposeProjects(Arc<()>, compose_projects::Action),
    OpenComposeConfiguration(Arc<()>),
    OpenComposeDependencies(Arc<()>),
    ComposeDependencies(Arc<()>, compose_dependencies::Edit),
    OpenComposeResources(Arc<()>),
    ComposeConfigurationPage(Arc<()>, usize),
    OpenComposeLocation(Arc<()>, compose_configuration::Location),
    OpenDockerDiskUsage(Arc<()>),
    DockerDiskUsage(Arc<()>, docker_disk_usage::Edit),
    OpenDockerUsageRanking(Arc<()>),
    SortDockerUsage(Arc<()>, usize),
    MonitorDockerUsage(Arc<()>, bool),
    SaveDockerUsageSnapshot(Arc<()>),
    OpenDockerCatalog(Arc<()>, docker_catalog::Kind),
    DockerCatalog(Arc<()>, docker_catalog::Edit),
    OpenDockerActivity(Arc<()>),
    OpenComposeActivity(Arc<()>),
    DockerActivity(Arc<()>, docker_activity::Edit),
    FollowDockerActivity(Arc<()>),
    OpenActivityLog(docker_activity::Row, Option<HostJournal>),
    OpenComposeLogs(Arc<()>, String),
    OpenComposeSource(compose_source::Origin, ContainerId),
    ExpandComposeSources(Arc<()>, bool),
    Log(Arc<()>, InventoryTarget),
    Inspect(Arc<()>, InventoryTarget),
    OpenUnitFile(Arc<()>, String),
    OpenServiceDirectory(
        Arc<()>,
        String,
        Option<(
            directory_split::SharedSshOrigin,
            directory_split::Destination,
        )>,
    ),
    OpenServiceJournal(Arc<()>, ServiceJournal),
    OpenServiceRuns(Arc<()>),
    EditServiceRunComparison(Arc<()>, service_runs::Change),
    CompareServiceRuns(Arc<()>),
    OpenServiceDependencies(Arc<()>),
    ServiceDependencies(Arc<()>, service_dependencies::Action),
    InspectMainProcess(Arc<()>, ServiceMainProcess),
    BrowseMainProcessDirectory(Arc<()>),
    MonitorContainerUsage(Arc<()>, bool),
    ToggleInspectionBaseline(Arc<()>),
    OpenInspectionLogs(Arc<()>, Arc<()>),
    OpenContainerUsageLogs(Arc<()>, container_details::UsageMetric),
    OpenContainerHealthChecks(Arc<()>),
    SelectContainerHealthCheck(container_events::Choice),
    OpenContainerEvents(Arc<()>, Arc<()>),
    OpenContainerShell(Arc<()>),
    ContainerEventsWindow(Arc<()>, container_events::Query),
    ChooseContainerEvent(container_events::Choice),
    OpenContainerEventLog(container_events::Choice, Option<HostJournal>),
    OpenContainerFilesystemChanges(Arc<()>),
    SaveContainerFile(Arc<()>, String),
    ContainerFilesystemChanges(Arc<()>, container_filesystem_changes::Edit),
    OpenContainerProcesses(Arc<()>),
    ContainerProcesses(Arc<()>, container_processes::Edit),
    OpenContainerNetwork(Arc<()>, DockerNetworkId),
    ContainerNetwork(Arc<()>, container_network::Edit),
    OpenContainerVolume(Arc<()>, DockerVolumeName),
    OpenContainerImage(Arc<()>, DockerImageId),
    OpenImageConsumers(Arc<()>),
    ContainerConsumers(Arc<()>, container_consumers::Edit),
    OpenContainerRestartPolicy(Arc<()>),
    EditContainerRestartPolicy(Arc<()>, container_restart::Edit),
    ServiceListing(Arc<()>, bool),
    ServiceStatus(Arc<()>, ServiceStatus),
    ServiceComparison(Arc<()>, Arc<()>, service_changes::Edit),
    CopyServiceTable(Arc<()>, Arc<()>),
    ServiceInterval(Arc<()>, Arc<()>, ServiceUnit),
    ServiceOrder(Arc<()>, ServiceOrder),
    HostJournal(Arc<()>, HostJournal),
    OpenTimers(Arc<()>),
    OpenServiceTimers(Arc<()>),
    ReviewChecks(Arc<()>, clipboard_paste::Origin, CheckSubject),
    ReviewSnapshot(snapshot::Source, snapshot::Route, bool),
    OpenTimerUnitJournal(Arc<()>),
    TimerList(Arc<()>, timers::Action),
    TimerCalendar(Arc<()>, timers::CalendarAction),
    OpenTimerJournal {
        visit: Arc<()>,
        timer: String,
        unit: ServiceUnit,
        trigger: Option<chrono::DateTime<chrono::Utc>>,
    },
    JournalSeverity(Arc<()>, JournalSeverity),
    JournalBoots(Arc<()>, boots::Action),
    History(Arc<()>, history::Action),
    RelatedJournal(Arc<()>, HostJournal),
    SaveOomEvidence(Arc<()>),
    Document(Arc<()>, log::Action),
    Finished(Arc<()>, Result<Data, String>),
}

pub enum Data {
    List(Vec<Row>),
    JournalServices(JournalServices),
    Log(
        log::Capture,
        Option<LogRange>,
        JournalFilter,
        Vec<ComposeLogFailure>,
    ),
    JournalBoots(Vec<JournalBoot>),
    Timers(SystemdTimerList),
    TimerDetails(Box<SystemdTimerDetails>),
    CalendarOccurrences(Vec<chrono::DateTime<chrono::Utc>>),
    DockerDiskUsage(DockerDiskUsage),
    DockerNetworks(Vec<DockerNetworkRow>),
    DockerVolumes(Vec<DockerVolumeRow>),
    DockerImages(Vec<DockerImageRow>),
    DockerActivity(Vec<DockerEvent>),
    DockerContainerDiskUsage(DockerContainerDiskUsage),
    DockerImageDiskUsage(DockerImageDiskUsage),
    DockerVolumeDiskUsage(DockerVolumeDiskUsage),
    DockerBuildCacheDiskUsage(DockerBuildCacheDiskUsage),
    ComposeConfiguration(ComposeConfiguration),
    ComposeDependencies(ComposeDependencies),
    ComposeResources(ComposeResources),
    ProcessService(ServiceUnit),
    Details(inspection::Details),
    MainProcess(Box<ProcessDetails>),
    ServiceRuns(ServiceRunList),
    ServiceDependencies(Vec<ServiceDependency>),
    ContainerUsage(Option<Box<ContainerUsage>>),
    ContainerUsageSnapshot(ContainerUsageSnapshot),
    ContainerHealthChecks(Box<ContainerHealthChecks>),
    ContainerEvents(Vec<ContainerEvent>),
    ContainerFilesystemChanges(Vec<ContainerFilesystemChange>),
    ContainerProcesses(Box<ContainerProcesses>),
    ContainerNetwork(Box<DockerNetworkDetails>),
    ContainerVolume(Box<DockerVolumeDetails>),
    ContainerImage(Box<DockerImageDetails>),
    ImageConsumers(Box<DockerImageConsumers>),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ServiceStatus {
    #[default]
    All,
    Running,
    Active,
    Failed,
    Inactive,
    NotLoaded,
    Other,
}

impl ServiceStatus {
    const FILTERS: [Self; 7] = [
        Self::All,
        Self::Running,
        Self::Active,
        Self::Failed,
        Self::Inactive,
        Self::NotLoaded,
        Self::Other,
    ];

    fn includes(self, state: Self) -> bool {
        self == Self::All || self == state || (self == Self::Active && state == Self::Running)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ServiceOrder {
    #[default]
    Failures,
    Recent,
    Name,
}

#[derive(Default)]
struct ListPosition {
    query: String,
    page: usize,
}

// Each list keeps its own position on the current SSH connection.
// Reopening either list starts a fresh read with new callbacks.
#[derive(Default)]
pub(super) struct Preferences {
    comparison: service_changes::Settings,
    status: ServiceStatus,
    order: ServiceOrder,
    services: ListPosition,
    containers: ListPosition,
}

impl Preferences {
    fn open(&self, kind: Kind) -> Browser {
        let mut browser = Browser::new(kind);
        let list = match kind {
            Kind::Systemd => {
                browser.service_status = self.status;
                browser.service_order = self.order;
                browser.service_diff.settings = self.comparison.clone();
                &self.services
            }
            Kind::Docker => &self.containers,
        };
        browser.query.clone_from(&list.query);
        // update_matches clamps this page when the new rows arrive.
        browser.page = list.page;
        browser
    }
}

pub struct Row {
    service: Option<Arc<Service>>,
    container_state: ContainerFilterState,
    service_status: ServiceStatus,
    started_us: Option<u64>,
    target: InventoryTarget,
    name: String,
    status: String,
    description: String,
    compose: Option<compose_projects::Member>,
}

impl Row {
    fn matches_terms(&self, terms: &[String]) -> bool {
        terms.is_empty() || {
            let fields = [
                self.name.as_str(),
                self.target.id(),
                &self.status,
                &self.description,
                self.compose
                    .as_ref()
                    .map_or("", |member| member.project.as_str()),
            ];
            let haystack = fields.join(" ").to_lowercase();
            terms.iter().all(|term| haystack.contains(term))
        }
    }
}

struct Pending {
    ticket: Arc<()>,
    _cancel: oneshot::Sender<()>,
    request: Request,
    refresh: Option<Arc<()>>,
}

#[derive(Default)]
enum InventoryRefresh {
    #[default]
    Idle,
    // Only the matching list result can satisfy a request made after a change.
    Requested(Arc<()>),
    Failed,
}

impl InventoryRefresh {
    fn request(&mut self) {
        *self = Self::Requested(Arc::new(()));
    }

    fn retry(&mut self) {
        if matches!(self, Self::Failed) {
            self.request();
        }
    }

    fn finish(&mut self, ticket: &Arc<()>, succeeded: bool) {
        if matches!(self, Self::Requested(current) if Arc::ptr_eq(current, ticket)) {
            *self = if succeeded { Self::Idle } else { Self::Failed };
        }
    }
}

#[derive(Clone)]
enum Request {
    Inventory(Kind),
    DockerDiskUsage,
    DockerNetworks,
    DockerVolumes,
    DockerImages,
    DockerActivity(ContainerEventsWindow, Option<ComposeActivityScope>),
    DockerContainerDiskUsage,
    DockerImageDiskUsage,
    DockerVolumeDiskUsage,
    DockerBuildCacheDiskUsage,
    ComposeConfiguration(String),
    ComposeDependencies(String),
    ComposeResources(String),
    JournalServices(LogRange, Option<JournalBootId>),
    Log(
        LogSource,
        Option<LogRange>,
        Option<chrono::DateTime<chrono::Utc>>,
    ),
    JournalBoots,
    Timers {
        include_installed: bool,
    },
    InspectTimer(String),
    CalendarOccurrences(String),
    ProcessService(NonZeroU32, u64),
    Inspect(InventoryTarget),
    MainProcess(ServiceMainProcess),
    ServiceRuns(ServiceUnit),
    PeerServiceRuns(Connection, ServiceUnit),
    PeerServices(Connection),
    ServiceDependencies(ServiceUnit),
    ContainerUsage(ContainerId),
    ContainerUsageSnapshot(Vec<ContainerId>),
    ContainerHealthChecks(ContainerId),
    ContainerEvents(ContainerId, container_events::Query),
    ContainerFilesystemChanges(ContainerId),
    ContainerProcesses(ContainerId),
    ContainerNetwork(DockerNetworkId),
    ContainerVolume(DockerVolumeTarget),
    ContainerImage(DockerImageId),
    ImageConsumers(DockerImageId),
}

impl Request {
    fn reads_inventory_list(&self) -> bool {
        matches!(self, Self::Inventory(_) | Self::JournalServices(..))
    }

    fn run(self, target: Target, canceled: oneshot::Receiver<()>) -> anyhow::Result<Data> {
        match self {
            Self::Log(source, range, event) => {
                let filter = source.journal_filter().cloned().unwrap_or_default();
                let (capture, failures) = source.log_snapshot(target, range, event, canceled)?;
                Ok(Data::Log(capture, range, filter, failures))
            }
            Self::Inventory(Kind::Systemd) | Self::PeerServices(_) => target
                .services_blocking(canceled)
                .map(|rows| Data::List(rows.into_iter().map(Row::from).collect())),
            Self::Inventory(Kind::Docker) => target
                .containers_blocking(canceled)
                .map(|rows| Data::List(rows.into_iter().map(Row::from).collect())),
            Self::DockerDiskUsage => target
                .docker_disk_usage_blocking(canceled)
                .map(Data::DockerDiskUsage),
            Self::DockerNetworks => target
                .docker_networks_blocking(canceled)
                .map(Data::DockerNetworks),
            Self::DockerVolumes => target
                .docker_volumes_blocking(canceled)
                .map(Data::DockerVolumes),
            Self::DockerImages => target
                .docker_images_blocking(canceled)
                .map(Data::DockerImages),
            Self::DockerActivity(window, scope) => target
                .activity_blocking(window, scope.as_ref(), canceled)
                .map(Data::DockerActivity),
            Self::DockerContainerDiskUsage => target
                .docker_container_disk_usage_blocking(canceled)
                .map(Data::DockerContainerDiskUsage),
            Self::DockerImageDiskUsage => target
                .docker_image_disk_usage_blocking(canceled)
                .map(Data::DockerImageDiskUsage),
            Self::DockerVolumeDiskUsage => target
                .docker_volume_disk_usage_blocking(canceled)
                .map(Data::DockerVolumeDiskUsage),
            Self::DockerBuildCacheDiskUsage => target
                .docker_build_cache_disk_usage_blocking(canceled)
                .map(Data::DockerBuildCacheDiskUsage),
            Self::ComposeConfiguration(project) => target
                .compose_configuration_blocking(&project, canceled)
                .map(Data::ComposeConfiguration),
            Self::ComposeDependencies(project) => target
                .compose_dependencies_blocking(&project, canceled)
                .map(Data::ComposeDependencies),
            Self::ComposeResources(project) => target
                .compose_resources_blocking(&project, canceled)
                .map(Data::ComposeResources),
            Self::JournalServices(range, boot) => target
                .journal_services_blocking(range, boot, canceled)
                .map(Data::JournalServices),
            Self::JournalBoots => target
                .journal_boots_blocking(canceled)
                .map(Data::JournalBoots),
            Self::Timers { include_installed } => target
                .systemd_timers_blocking(include_installed, canceled)
                .map(Data::Timers),
            Self::InspectTimer(name) => target
                .systemd_timer_details_blocking(&name, canceled)
                .map(|details| Data::TimerDetails(Box::new(details))),
            Self::CalendarOccurrences(expression) => target
                .systemd_calendar_blocking(&expression, canceled)
                .map(Data::CalendarOccurrences),
            Self::ProcessService(pid, started) => target
                .process_service_blocking(pid, started, canceled)
                .map(Data::ProcessService),
            Self::Inspect(InventoryTarget::Container(id)) => target
                .container_details_blocking(id, canceled)
                .map(|details| Data::Details(inspection::Details::Container(Box::new(details)))),
            Self::Inspect(InventoryTarget::Service(unit)) => target
                .service_details_blocking(unit, canceled)
                .map(|details| Data::Details(inspection::Details::Service(Box::new(details)))),
            Self::MainProcess(process) => target
                .service_main_process_blocking(process, canceled)
                .map(|details| Data::MainProcess(Box::new(details))),
            Self::ServiceRuns(unit) | Self::PeerServiceRuns(_, unit) => target
                .service_runs_blocking(unit, canceled)
                .map(Data::ServiceRuns),
            Self::ServiceDependencies(unit) => target
                .service_dependencies_blocking(unit, canceled)
                .map(Data::ServiceDependencies),
            Self::ContainerUsage(id) => target
                .container_usage_blocking(id, canceled)
                .map(|usage| Data::ContainerUsage(usage.map(Box::new))),
            Self::ContainerUsageSnapshot(ids) => target
                .container_usage_snapshot_blocking(&ids, canceled)
                .map(Data::ContainerUsageSnapshot),
            Self::ContainerHealthChecks(id) => target
                .container_health_checks_blocking(id, canceled)
                .map(|checks| Data::ContainerHealthChecks(Box::new(checks))),
            Self::ContainerEvents(id, query) => match query {
                container_events::Query::Recent(window) => {
                    target.container_events_blocking(id, window, canceled)
                }
                container_events::Query::Historical(range) => {
                    target.container_event_range_blocking(id, range, canceled)
                }
            }
            .map(Data::ContainerEvents),
            Self::ContainerFilesystemChanges(id) => target
                .container_filesystem_changes_blocking(id, canceled)
                .map(Data::ContainerFilesystemChanges),
            Self::ContainerProcesses(id) => target
                .container_processes_blocking(id, canceled)
                .map(|snapshot| Data::ContainerProcesses(Box::new(snapshot))),
            Self::ContainerNetwork(id) => target
                .docker_network_blocking(id, canceled)
                .map(|snapshot| Data::ContainerNetwork(Box::new(snapshot))),
            Self::ContainerVolume(volume) => target
                .docker_volume_blocking(volume, canceled)
                .map(|snapshot| Data::ContainerVolume(Box::new(snapshot))),
            Self::ContainerImage(id) => target
                .docker_image_blocking(id, canceled)
                .map(|snapshot| Data::ContainerImage(Box::new(snapshot))),
            Self::ImageConsumers(id) => target
                .docker_image_consumers_blocking(id, canceled)
                .map(|snapshot| Data::ImageConsumers(Box::new(snapshot))),
        }
    }
}

impl From<Service> for Row {
    fn from(service: Service) -> Self {
        Self::from(Arc::new(service))
    }
}

impl From<Arc<Service>> for Row {
    fn from(service: Arc<Service>) -> Self {
        let started_us = service.runtime.as_ref().and_then(|s| s.started_us);
        let service_status = match service
            .runtime
            .as_ref()
            .map(|s| (s.active.as_str(), s.sub.as_str()))
        {
            Some(("active", "running")) => ServiceStatus::Running,
            Some(("active", _)) => ServiceStatus::Active,
            Some(("inactive", _)) => ServiceStatus::Inactive,
            Some(("failed", _)) => ServiceStatus::Failed,
            None => ServiceStatus::NotLoaded,
            _ => ServiceStatus::Other,
        };
        let (mut status, description) = service.runtime.as_ref().map_or_else(
            || ("Not loaded".into(), String::new()),
            |state| {
                (
                    format!("{} · {} ({})", state.active, state.sub, state.load),
                    state.description.clone(),
                )
            },
        );
        if let Some(installed) = &service.installed {
            status.push_str(" · ");
            status.push_str(installed);
        }
        Self {
            container_state: Default::default(),
            service_status,
            started_us,
            name: service.unit.name().into(),
            target: InventoryTarget::Service(service.unit.clone()),
            service: Some(service),
            status,
            description,
            compose: None,
        }
    }
}

impl From<Container> for Row {
    fn from(container: Container) -> Self {
        let container_state = ContainerFilterState::from(&container);
        let running = container.state == "running";
        let needs_attention = container.needs_attention();
        let (status, description) = container.inventory_labels();
        let compose = container
            .compose
            .map(|membership| compose_projects::Member {
                project: membership.project,
                service: membership.service,
                one_off: membership.one_off,
                running,
                needs_attention,
            });
        Self {
            container_state,
            service: None,
            service_status: ServiceStatus::default(),
            started_us: None,
            name: container.name,
            target: InventoryTarget::Container(container.id),
            status,
            description,
            compose,
        }
    }
}

enum IntervalServices {
    Journal(Option<JournalScan>),
    Current,
}

struct JournalScan {
    entries: usize,
    capped: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcessDestination {
    Journal,
    Details,
}

#[derive(Clone, Copy)]
struct ProcessSource {
    pid: NonZeroU32,
    started: u64,
    destination: ProcessDestination,
}

struct JournalReturn {
    reading: triage::JournalReading,
    borrowed_health: bool,
}

pub(super) struct Browser {
    service_diff: Box<service_changes::Comparison>,
    service_status: ServiceStatus,
    service_order: ServiceOrder,
    kind: Kind,
    visit: Arc<()>,
    filter_ticket: Arc<()>,
    query: String,
    page: usize,
    rows: Vec<Row>,
    compose_projects: Option<compose_projects::Projects>,
    compose_configuration: Option<compose_configuration::Panel>,
    compose_dependencies: Option<compose_dependencies::Panel>,
    docker_disk_usage: Option<docker_disk_usage::Panel>,
    docker_usage_ranking: Option<docker_usage_ranking::Panel>,
    docker_catalog: Option<docker_catalog::Panel>,
    docker_activity: Option<docker_activity::History>,
    compose_log_failures: Vec<ComposeLogFailure>,
    compose_sources_expanded: bool,
    matches: Vec<usize>,
    selected: Option<(LogSource, String)>,
    log: Option<log::Document>,
    loaded_filter: JournalFilter,
    boots: boots::Picker,
    resume_follow_on_load: bool,
    deferred_follow: Option<Arc<()>>,
    start_range: Option<LogRange>,
    comparison_ticket: Option<Arc<()>>,
    start_event: Option<chrono::DateTime<chrono::Utc>>,
    start_boot: Option<JournalBootId>,
    interval_services: Option<IntervalServices>,
    return_label: &'static str,
    direct: bool,
    process: Option<ProcessSource>,
    inspection: Option<inspection::Inspection>,
    inspection_path: Vec<inspection::Inspection>,
    timers: Option<timers::Picker>,
    return_browser: Option<Box<Browser>>,
    triage_return: Option<JournalReturn>,
    history: history::History,
    pending: Option<Pending>,
    started: bool,
    list_loaded: bool,
    error: Option<String>,
    action_review: Option<Arc<inventory_control::Review>>,
    oom_evidence: Option<oom::Evidence>,
    inventory_refresh: InventoryRefresh,
}

pub(super) fn message(action: Action) -> Message {
    Message::Health(super::Action::Inventory(action))
}

/// Bound the remote query in whole seconds but retain the exact observation
/// for positioning the viewer, including subsecond Docker usage samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LogEvent {
    at: chrono::DateTime<chrono::Utc>,
    pub(super) range: LogRange,
}

impl LogEvent {
    pub(super) fn new(time: chrono::DateTime<impl chrono::TimeZone>) -> Option<Self> {
        let at = time.to_utc();
        Some(Self {
            at,
            range: LogRange::around_sample(at)?,
        })
    }
}

#[derive(Clone, Copy)]
pub enum LogDestination {
    Host(HostJournal),
    Service,
    Docker,
}

impl LogDestination {
    pub(in crate::app) fn menu(
        sender: LocalSender<Message>,
        select: impl Fn(Self) -> Message + 'static,
    ) -> Menu {
        Menu::new(
            [
                MenuItem::item("system", SYSTEM_JOURNAL),
                MenuItem::item("kernel", KERNEL_JOURNAL),
                MenuItem::item("service", "Service journal"),
                MenuItem::item("docker", "Docker logs"),
            ],
            sender.callback(move |label: String| match label.as_str() {
                SYSTEM_JOURNAL => select(Self::Host(HostJournal::System)),
                KERNEL_JOURNAL => select(Self::Host(HostJournal::Kernel)),
                "Service journal" => select(Self::Service),
                "Docker logs" => select(Self::Docker),
                _ => Message::ControlIdle,
            }),
        )
    }

    pub(super) fn browser(
        self,
        range: LogRange,
        return_label: &'static str,
        boot: Option<JournalBootId>,
    ) -> Browser {
        let (kind, start_boot) = match self {
            Self::Host(scope) => {
                return Browser::historical_host_journal(
                    scope,
                    range,
                    return_label,
                    JournalFilter {
                        boot,
                        ..JournalFilter::default()
                    },
                );
            }
            Self::Service => (Kind::Systemd, boot),
            Self::Docker => (Kind::Docker, None),
        };
        Browser {
            start_range: Some(range),
            start_boot,
            return_label,
            ..Browser::new(kind)
        }
    }

    pub(super) fn interval_browser(
        self,
        range: LogRange,
        return_label: &'static str,
        boot: Option<JournalBootId>,
    ) -> Browser {
        let mut browser = self.browser(range, return_label, boot);
        if matches!(self, Self::Service) {
            browser.interval_services = Some(IntervalServices::Journal(None));
        }
        browser
    }
}

impl Browser {
    pub(super) fn historical_container_events(
        id: ContainerId,
        name: String,
        range: LogRange,
        return_label: &'static str,
    ) -> Self {
        Self {
            inspection: Some(inspection::Inspection::historical_events(id, name, range)),
            return_label,
            direct: true,
            ..Self::new(Kind::Docker)
        }
    }

    fn direct_journal(
        source: LogSource,
        name: String,
        return_label: &'static str,
        event: Option<LogEvent>,
    ) -> Self {
        let mut browser = Self {
            return_label,
            start_range: event.map(|event| event.range),
            start_event: event.map(|event| event.at),
            direct: true,
            ..Self::new(Kind::Systemd)
        };
        browser.select_log(source, name);
        browser
    }

    pub(super) fn historical_container_log(
        id: ContainerId,
        name: String,
        event: LogEvent,
        return_label: &'static str,
    ) -> Self {
        let mut browser = Self {
            return_label,
            start_range: Some(event.range),
            start_event: Some(event.at),
            direct: true,
            ..Self::new(Kind::Docker)
        };
        browser.select_target_log(InventoryTarget::Container(id), name);
        browser
    }

    fn historical_host_journal(
        scope: HostJournal,
        range: LogRange,
        return_label: &'static str,
        filter: JournalFilter,
    ) -> Self {
        let mut browser = Self {
            start_range: Some(range),
            return_label,
            direct: true,
            ..Self::new(Kind::Systemd)
        };
        browser.select_log(LogSource::Host(scope, filter), scope.label().into());
        browser
    }

    pub(super) fn new(kind: Kind) -> Self {
        Self {
            service_diff: Box::default(),
            service_status: ServiceStatus::default(),
            service_order: ServiceOrder::default(),
            kind,
            visit: Arc::new(()),
            filter_ticket: Arc::new(()),
            query: String::new(),
            page: 0,
            rows: Vec::new(),
            compose_projects: None,
            compose_configuration: None,
            compose_dependencies: None,
            docker_disk_usage: None,
            docker_usage_ranking: None,
            docker_catalog: None,
            docker_activity: None,
            compose_log_failures: Vec::new(),
            compose_sources_expanded: false,
            matches: Vec::new(),
            selected: None,
            log: None,
            loaded_filter: JournalFilter::default(),
            boots: boots::Picker::default(),
            resume_follow_on_load: false,
            deferred_follow: None,
            start_range: None,
            comparison_ticket: None,
            start_event: None,
            start_boot: None,
            interval_services: None,
            return_label: "Back to Health",
            direct: false,
            process: None,
            inspection: None,
            inspection_path: Vec::new(),
            timers: None,
            return_browser: None,
            triage_return: None,
            history: history::History::default(),
            pending: None,
            started: false,
            list_loaded: false,
            error: None,
            action_review: None,
            oom_evidence: None,
            inventory_refresh: InventoryRefresh::default(),
        }
    }

    pub(super) fn for_process(
        pid: NonZeroU32,
        started: u64,
        destination: ProcessDestination,
        return_label: &'static str,
    ) -> Self {
        Self {
            return_label,
            direct: true,
            process: Some(ProcessSource {
                pid,
                started,
                destination,
            }),
            ..Self::new(Kind::Systemd)
        }
    }

    // A host journal already has a source. Service and container pickers
    // need the same time again after returning to the list and choosing a row.
    pub(super) fn with_event(mut self, at: Option<chrono::DateTime<chrono::Utc>>) -> Self {
        self.start_event = self.start_range.and_then(|range| {
            let (from, before) = range.bounds();
            at.filter(|time| (from..before).contains(time))
        });
        self.history.event = self.start_event;
        self
    }

    pub(super) fn with_oom_evidence(mut self, evidence: Option<oom::Evidence>) -> Self {
        self.oom_evidence = evidence;
        self
    }

    pub(super) fn is_process_service(&self) -> bool {
        self.process.is_some()
    }

    fn process_details_root(&self) -> bool {
        self.process
            .is_some_and(|source| source.destination == ProcessDestination::Details)
            && self.inspection_path.is_empty()
            && self
                .inspection
                .as_ref()
                .is_some_and(inspection::Inspection::showing_details)
    }

    fn select_log(&mut self, source: LogSource, name: String) {
        self.pending = None;
        self.inventory_refresh.retry();
        self.deferred_follow = None;
        self.selected = Some((source, name));
        self.compose_sources_expanded = false;
        self.compose_log_failures.clear();
        self.history.requested = self.start_range;
        self.history.event = self.start_event;
        self.started = false;
        self.error = None;
    }

    fn return_to_listing(&mut self) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| !pending.request.reads_inventory_list())
        {
            self.pending = None;
        }
        self.selected = None;
        self.visit = Arc::new(());
        self.log = None;
        self.compose_log_failures.clear();
        self.loaded_filter = JournalFilter::default();
        self.boots = boots::Picker::default();
        self.resume_follow_on_load = false;
        self.deferred_follow = None;
        self.history = history::History::default();
        self.error = None;
        self.started = self.list_loaded || self.pending();
        self.action_review = None;
        self.inventory_refresh.retry();
    }

    fn select_target_log(&mut self, target: InventoryTarget, name: String) {
        let boot = match &target {
            InventoryTarget::Service(_) => self.start_boot.clone(),
            InventoryTarget::Container(_) => None,
        };
        self.select_log(
            LogSource::Target(
                target,
                JournalFilter {
                    boot,
                    ..JournalFilter::default()
                },
            ),
            name,
        );
    }

    fn change_journal_filter(&mut self, change: impl FnOnce(&mut JournalFilter)) {
        let Some((
            LogSource::Host(_, current)
            | LogSource::Target(InventoryTarget::Service(_), current)
            | LogSource::Timer(_, current)
            | LogSource::Invocation(_, _, current),
            _,
        )) = &mut self.selected
        else {
            return;
        };
        let previous = current.clone();
        change(current);
        if *current != previous {
            let was_following = self.log.as_mut().is_some_and(log::Document::pause_follow);
            self.resume_follow_on_load = was_following && current.boot.is_none();
            self.started = false;
            self.error = None;
        }
    }

    fn requesting_boots(&self) -> bool {
        matches!(&self.pending, Some(pending) if matches!(pending.request, Request::JournalBoots))
    }

    fn lists_journal_services(&self) -> bool {
        matches!(self.interval_services, Some(IntervalServices::Journal(_)))
    }

    fn set_rows(&mut self, rows: Vec<Row>) {
        // Service actions can refresh the underlying inventory while its
        // journal is still open. Keep the comparison on the same reading.
        if self.kind == Kind::Systemd && self.interval_services.is_none() && !self.direct {
            self.service_diff.loaded(&rows);
        }
        self.rows = rows;
        self.list_loaded = true;
        self.update_matches();
    }

    fn inventory_refresh_ticket(&self, request: &Request) -> Option<Arc<()>> {
        if request.reads_inventory_list()
            && let InventoryRefresh::Requested(ticket) = &self.inventory_refresh
        {
            Some(ticket.clone())
        } else {
            None
        }
    }

    fn finish_request(&mut self, ticket: &Arc<()>, succeeded: bool) -> Option<Pending> {
        let pending = self
            .pending
            .take_if(|current| Arc::ptr_eq(&current.ticket, ticket))?;
        if let Some(refresh) = &pending.refresh {
            self.inventory_refresh.finish(refresh, succeeded);
        }
        Some(pending)
    }

    fn next_request(&mut self) -> Option<Request> {
        if self.pending() {
            return None;
        }
        if let Some(inspection) = &mut self.inspection {
            return inspection.next_request();
        }
        if let Some(timers) = &mut self.timers {
            return timers.next_request();
        }
        if let Some(disk_usage) = &mut self.docker_disk_usage {
            return disk_usage.next_request();
        }
        if let Some(usage) = &mut self.docker_usage_ranking {
            return usage.next_request();
        }
        if let Some(catalog) = &mut self.docker_catalog {
            return catalog.next_request();
        }
        if let Some(activity) = &mut self.docker_activity {
            return activity.next_request();
        }
        if let Some(configuration) = &mut self.compose_configuration {
            return configuration.next_request();
        }
        if let Some(dependencies) = &mut self.compose_dependencies {
            return dependencies.next_request();
        }
        if !self.started || matches!(self.inventory_refresh, InventoryRefresh::Requested(_)) {
            let request = if !self.started
                && let Some((source, _)) = &self.selected
            {
                Request::Log(source.clone(), self.history.requested, self.history.event)
            } else if let Some(source) = self.process {
                Request::ProcessService(source.pid, source.started)
            } else if self.lists_journal_services()
                && let Some(range) = self.start_range
            {
                Request::JournalServices(range, self.start_boot.clone())
            } else {
                Request::Inventory(self.kind)
            };
            if matches!(request, Request::Inventory(Kind::Systemd)) {
                self.service_diff.begin_refresh();
            }
            self.started = true;
            Some(request)
        } else if std::mem::take(&mut self.boots.requested) {
            Some(Request::JournalBoots)
        } else {
            None
        }
    }

    pub(super) fn reset(&mut self, preferences: Option<&Preferences>) {
        *self = match preferences {
            Some(prefs) => prefs.open(self.kind),
            None => Self::new(self.kind),
        };
    }

    pub(super) fn filter_timer_selection(&mut self, query: String) {
        if self.section() != Some(Section::Services) || self.action_review.is_some() {
            return;
        }
        // The timer picker owns the next reply. Retire an in-flight list
        // request and let Back reload it without losing the service filter.
        if self.pending.take().is_some() {
            self.started = false;
        }
        let mut picker = timers::Picker::new();
        picker.update(timers::Action::Filter(query), false);
        self.timers = Some(picker);
    }

    pub(super) fn filter_selection(&mut self, query: String) {
        // Retain the current sort and any in-flight list read. A delayed edit
        // from the previous search must not overwrite the new selection.
        self.filter_ticket = Arc::new(());
        self.service_status = ServiceStatus::All;
        self.service_diff.settings.changes_only = false;
        self.page = 0;
        self.query = query;
        self.update_matches();
    }

    fn edit_listing(&mut self, action: Action, preferences: &mut Preferences) {
        if !self.listing() || self.inspection.is_some() || self.timers.is_some() {
            return;
        }
        // Remember only the edited control. A jump from terminal selection
        // temporarily shows all states and an exact unit, even if the operator
        // changes the sort there. Historical service searches stay independent.
        let mut position = match self.section() {
            Some(Section::Services) if self.interval_services.is_none() => {
                Some(&mut preferences.services)
            }
            Some(Section::Containers) => Some(&mut preferences.containers),
            _ => None,
        };
        let services = self.kind == Kind::Systemd && !self.lists_journal_services();
        match action {
            Action::Page(visit, page)
                if Arc::ptr_eq(&visit, &self.visit)
                    && !self.shows_compose_services()
                    && !self.shows_compose_index() =>
            {
                self.page = page.min(self.matches.len().saturating_sub(1) / PAGE);
                // A one-off lookup from selected terminal text can have its
                // own query and status. Do not remember a page from it.
                if let Some(list) = position
                    && self.query == list.query
                    && (!services
                        || (self.service_status == preferences.status
                            && self.service_order == preferences.order
                            && self.service_diff.settings.changes_only
                                == preferences.comparison.changes_only))
                {
                    list.page = self.page;
                }
                return;
            }
            Action::Filter(ticket, query)
                if Arc::ptr_eq(&self.filter_ticket, &ticket)
                    && !self.shows_compose_index()
                    && !self.shows_compose_services()
                    && self.query != query =>
            {
                self.query = query;
                if let Some(list) = &mut position {
                    list.query.clone_from(&self.query);
                }
            }
            Action::ServiceStatus(visit, state)
                if services && Arc::ptr_eq(&visit, &self.visit) && state != self.service_status =>
            {
                self.service_status = state;
                if position.is_some() {
                    preferences.status = state;
                }
            }
            Action::ServiceOrder(visit, order)
                if services && Arc::ptr_eq(&visit, &self.visit) && order != self.service_order =>
            {
                self.service_order = order;
                if position.is_some() {
                    preferences.order = order;
                }
            }
            Action::ServiceComparison(visit, ticket, edit) => {
                if !self.edit_comparison(&visit, &ticket, edit) {
                    return;
                }
                preferences.comparison = self.service_diff.settings.clone();
            }
            _ => return,
        }
        if let Some(list) = position {
            list.page = 0;
        }
        self.page = 0;
        self.update_matches();
    }

    fn update_matches(&mut self) {
        let current = self.kind == Kind::Systemd && !self.lists_journal_services();
        if current {
            self.service_diff.invalidate_copy();
        }
        let filter = filter::Filter::new(self.kind, &self.query);
        self.matches = self
            .rows
            .iter()
            .chain(&self.service_diff.missing)
            .enumerate()
            .filter(|(_, row)| self.includes_row(row) && filter.matches(row))
            .filter(|(_, row)| !current || self.service_status.includes(row.service_status))
            .filter(|(index, row)| {
                !self.service_diff.settings.changes_only
                    || *index >= self.rows.len()
                    || self.service_diff.note(row).is_some()
            })
            .map(|(index, _)| index)
            .collect();
        if current && self.service_order != ServiceOrder::Failures {
            self.matches.sort_unstable_by_key(|&index| {
                let row = self.service_diff.display_row(&self.rows, index);
                let stamp = if self.service_order == ServiceOrder::Recent {
                    row.started_us
                } else {
                    None
                };
                (std::cmp::Reverse(stamp), row.name.as_str())
            });
        }
        self.page = self.page.min(self.matches.len().saturating_sub(1) / PAGE);
    }

    fn compose_project(&self) -> Option<&str> {
        self.compose_projects
            .as_ref()
            .and_then(compose_projects::Projects::project)
    }

    fn shows_compose_index(&self) -> bool {
        self.compose_projects.is_some() && self.compose_project().is_none()
    }

    fn compose_project_panel_source(&self) -> Option<&str> {
        if self.listing()
            && self.inspection.is_none()
            && !self.pending()
            && !self.shows_compose_services()
            && self.compose_service().is_none()
        {
            self.compose_project()
        } else {
            None
        }
    }

    fn shows_compose_services(&self) -> bool {
        self.compose_projects
            .as_ref()
            .is_some_and(compose_projects::Projects::shows_services)
    }

    fn compose_service(&self) -> Option<&str> {
        self.compose_projects
            .as_ref()
            .and_then(compose_projects::Projects::service)
    }

    fn compose_containers_back_label(&self) -> &'static str {
        if self.compose_service().is_some() {
            "Back to service containers"
        } else {
            "Back to project containers"
        }
    }

    fn includes_row(&self, row: &Row) -> bool {
        self.compose_projects
            .as_ref()
            .is_none_or(|projects| projects.includes(row.compose.as_ref()))
    }

    fn edit_compose_projects(&mut self, action: compose_projects::Action) {
        if matches!(action, compose_projects::Action::Open) {
            if self.compose_projects.is_none() && !self.pending() && self.list_loaded {
                self.compose_projects = Some(compose_projects::Projects::default());
            }
            return;
        }
        let pending = self.pending();
        if matches!(
            action,
            compose_projects::Action::OpenServices | compose_projects::Action::Services(_)
        ) {
            if let Some(projects) = &mut self.compose_projects
                && projects.edit_services(
                    &self.rows,
                    action,
                    &mut self.query,
                    &mut self.page,
                    pending,
                )
            {
                self.visit = Arc::new(());
                self.update_matches();
            }
            return;
        }
        if let Some(projects) = &mut self.compose_projects
            && let Some(project) = projects.edit(&self.rows, action, pending)
        {
            projects.select(
                project,
                std::mem::take(&mut self.query),
                std::mem::take(&mut self.page),
            );
            self.visit = Arc::new(());
            self.update_matches();
        }
    }

    fn leave_compose_view(&mut self) {
        if self
            .compose_projects
            .as_mut()
            .is_some_and(|projects| projects.back(&mut self.query, &mut self.page))
        {
            self.update_matches();
        } else {
            self.compose_projects = None;
        }
        self.visit = Arc::new(());
    }

    fn open_compose_logs(&mut self, project: String) {
        if self.shows_compose_services()
            || self.compose_project() != Some(project.as_str())
            || !(1..=COMPOSE_LOG_CONTAINERS).contains(&self.matches.len())
        {
            return;
        }
        let sources = self
            .matches
            .iter()
            .filter_map(|&index| {
                let row = &self.rows[index];
                match &row.target {
                    InventoryTarget::Container(id) if self.includes_row(row) => {
                        Some(ComposeLogSource::new(id.clone(), &row.name))
                    }
                    _ => None,
                }
            })
            .collect::<Vec<_>>();
        if !sources.is_empty() {
            let name = self.compose_service().map_or_else(
                || project.clone(),
                |service| format!("{project} · {service}"),
            );
            self.select_log(LogSource::Compose(sources.into()), name);
        }
    }

    pub(super) fn title(&self) -> &'static str {
        if matches!(
            self.selected,
            Some((
                LogSource::Invocation(..) | LogSource::Timer(..) | LogSource::Compose(_),
                _
            ))
        ) {
            self.log_labels().name
        } else if let Some(inspection) = &self.inspection {
            inspection.title()
        } else if let Some(timers) = &self.timers {
            if timers.showing_calendar() {
                "Timer calendar"
            } else if timers.showing_details() {
                "Systemd timer details"
            } else {
                "Systemd timers"
            }
        } else if let Some(scope) = self.host_journal() {
            scope.label()
        } else if let Some(disk_usage) = &self.docker_disk_usage {
            disk_usage.title()
        } else if self.docker_usage_ranking.is_some() {
            docker_usage_ranking::TITLE
        } else if let Some(catalog) = &self.docker_catalog {
            catalog.title()
        } else if let Some(activity) = &self.docker_activity {
            activity.title()
        } else if self.compose_configuration.is_some() {
            "Compose configuration"
        } else if let Some(dependencies) = &self.compose_dependencies {
            dependencies.title()
        } else if self.is_process_service() {
            "Process service"
        } else if self.listing() && self.shows_compose_index() {
            "Compose projects"
        } else if self.listing() && self.shows_compose_services() {
            "Compose services"
        } else if self.listing() && self.compose_service().is_some() {
            "Compose service containers"
        } else if self.listing() && self.compose_project().is_some() {
            "Compose project containers"
        } else {
            self.kind.labels().title
        }
    }

    pub(super) fn refresh_label(&self) -> &'static str {
        let labels = self.kind.labels();
        if let Some(inspection) = &self.inspection {
            inspection.refresh_label()
        } else if let Some(timers) = &self.timers {
            if timers.showing_calendar() {
                "Refresh calendar preview"
            } else if timers.showing_details() {
                "Refresh timer details"
            } else {
                "Refresh systemd timers"
            }
        } else if let Some(disk_usage) = &self.docker_disk_usage {
            disk_usage.refresh_label()
        } else if self.docker_usage_ranking.is_some() {
            "Refresh Docker usage"
        } else if let Some(catalog) = &self.docker_catalog {
            catalog.refresh_label()
        } else if self.docker_activity.is_some() {
            "Refresh Docker activity"
        } else if self.compose_configuration.is_some() {
            "Refresh Compose configuration"
        } else if self.compose_dependencies.is_some() {
            "Refresh Compose dependencies"
        } else if self.listing() {
            if self.lists_journal_services() {
                "Refresh services in interval"
            } else if self.shows_compose_index() {
                "Refresh Compose projects"
            } else if self.shows_compose_services() {
                "Refresh Compose services"
            } else if self.compose_service().is_some() {
                "Refresh service containers"
            } else if self.compose_project().is_some() {
                "Refresh project containers"
            } else {
                labels.refresh_list
            }
        } else if self.is_process_service() && self.selected.is_none() {
            "Find process service"
        } else {
            self.log_labels().refresh
        }
    }

    pub(super) fn section(&self) -> Option<Section> {
        (self.listing()
            && !self.direct
            && self.start_range.is_none()
            && self.inspection.is_none()
            && self.timers.is_none()
            && self.compose_projects.is_none()
            && self.return_browser.is_none()
            && self.return_label == "Back to Health")
            .then_some(match self.kind {
                Kind::Systemd => Section::Services,
                Kind::Docker => Section::Containers,
            })
    }

    pub(super) fn listing(&self) -> bool {
        self.docker_usage_ranking.is_none() && self.list_or_usage_ranking()
    }

    fn list_or_usage_ranking(&self) -> bool {
        self.selected.is_none()
            && self.docker_disk_usage.is_none()
            && self.docker_catalog.is_none()
            && self.docker_activity.is_none()
            && self.compose_configuration.is_none()
            && self.compose_dependencies.is_none()
            && !self.is_process_service()
    }

    fn can_open_docker_views(&self) -> bool {
        self.kind == Kind::Docker
            && self.list_loaded
            && self.listing()
            && self.start_range.is_none()
            && self.compose_projects.is_none()
            && self.inspection.is_none()
            && !self.pending()
    }

    fn can_compare_docker_usage(&self) -> bool {
        self.kind == Kind::Docker
            && self.listing()
            && self.list_loaded
            && self.inspection.is_none()
            && !self.matches.is_empty()
            && !self.pending()
            && self.start_range.is_none()
            && !self.shows_compose_index()
            && !self.shows_compose_services()
    }

    fn compare_docker_usage_button(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = self.visit.clone();
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name("Compare Docker usage")
            .is_enabled(self.can_compare_docker_usage())
            .on_click(ctx.callback(move |_| message(Action::OpenDockerUsageRanking(visit.clone()))))
            .content("Usage")
    }

    fn host_journal(&self) -> Option<HostJournal> {
        match &self.selected {
            Some((LogSource::Host(scope, _), _)) => Some(*scope),
            _ => None,
        }
    }

    fn invocation_journal(&self) -> bool {
        matches!(self.selected, Some((LogSource::Invocation(..), _)))
    }

    fn hides_target_inspector(&self) -> bool {
        // Back from a log opened by an inspection already restores that
        // inspector. Never build a cycle of log and inspection browsers.
        if self.kind == Kind::Docker {
            return self.direct;
        }
        let Some((LogSource::Target(InventoryTarget::Service(unit), _), _)) = &self.selected else {
            return false;
        };
        if self.comparison_ticket.is_some()
            && self.return_browser.as_ref().is_some_and(|parent| {
                parent
                    .service_diff
                    .missing
                    .iter()
                    .any(|row| row.target.id() == unit.name())
            })
        {
            return true;
        }
        self.return_browser
            .as_ref()
            .and_then(|parent| parent.inspection.as_ref())
            .and_then(inspection::Inspection::current_service)
            .map(|details| &details.unit)
            == Some(unit)
    }

    fn offers_recent_journal(&self) -> bool {
        self.kind == Kind::Systemd && self.selected.is_none() && self.return_browser.is_none()
    }

    fn can_open_inspection_logs(&self) -> bool {
        self.action_review.is_none()
            && self.return_browser.is_none()
            && !self.invocation_journal()
            && self
                .pending
                .as_ref()
                .is_none_or(|p| matches!(p.request, Request::ContainerUsage(_)))
    }

    fn showing_historical_events(&self) -> bool {
        self.inspection
            .as_ref()
            .is_some_and(inspection::Inspection::showing_historical_events)
    }

    fn log_labels(&self) -> &LogLabels {
        match &self.selected {
            Some((LogSource::Compose(_), _)) if self.compose_service().is_some() => {
                &COMPOSE_SERVICE_LOG_LABELS
            }
            Some((LogSource::Compose(_), _)) => &COMPOSE_LOG_LABELS,
            Some((LogSource::Invocation(..), _)) => &INVOCATION_LOG_LABELS,
            Some((LogSource::Timer(..), _)) => &TIMER_LOG_LABELS,
            Some((LogSource::Host(HostJournal::System, _), _)) => &SYSTEM_LOG_LABELS,
            Some((LogSource::Host(HostJournal::Kernel, _), _)) => &KERNEL_LOG_LABELS,
            _ => &self.kind.labels().log,
        }
    }

    pub(super) fn has_search_field(&self, app: &TerminalApp) -> bool {
        if let Some(inspection) = &self.inspection {
            inspection.has_search_field(app)
        } else if let Some(timers) = &self.timers {
            !timers.showing_details()
        } else if let Some(disk_usage) = &self.docker_disk_usage {
            disk_usage.has_filter()
        } else if let Some(catalog) = &self.docker_catalog {
            catalog.has_filter()
        } else {
            self.docker_activity.is_some()
                || self.listing()
                || self.log.as_ref().is_some_and(log::Document::can_search)
        }
    }

    pub(super) fn follow_button(&self, ctx: &ViewContext<TerminalApp>) -> View {
        if self.inspection.is_some() {
            return View::empty();
        }
        self.log.as_ref().map_or_else(View::empty, |log| {
            log.follow_button(self.permits_follow(), ctx)
        })
    }

    fn permits_follow(&self) -> bool {
        self.inspection.is_none()
            && !self.pending()
            && self.action_review.is_none()
            && self.history.permits_follow()
            && self.selected.as_ref().is_some_and(|(source, _)| {
                source
                    .journal_filter()
                    .is_none_or(|filter| filter.boot.is_none() && filter == &self.loaded_filter)
            })
    }

    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    fn reading_docker_usage(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| matches!(pending.request, Request::ContainerUsageSnapshot(_)))
    }

    fn can_inspect_target(&self) -> bool {
        self.can_refresh() || self.reading_docker_usage()
    }

    pub(super) fn scratchpad_inspection(&self) -> Option<CheckSubject> {
        if self.pending() || self.action_review.is_some() || self.selected.is_some() {
            return None;
        }
        let inspection = self.inspection.as_ref()?;
        if let Some(service) = inspection.current_service() {
            return Some(CheckSubject::Service(service.unit.clone()));
        }
        if inspection.showing_details()
            && let Some((id, _)) = inspection.current_container()
        {
            return Some(CheckSubject::Container(id.clone()));
        }
        let (pid, started) = inspection.handle_identity(&inspection.main_process_visit()?)?;
        Some(CheckSubject::Process(pid, started))
    }

    pub(super) fn main_process_visit(&self) -> Option<Arc<()>> {
        self.inspection.as_ref()?.main_process_visit()
    }

    pub(super) fn configured_directory(&self, visit: &Arc<()>) -> Option<&str> {
        if self.pending() || self.action_review.is_some() {
            return None;
        }
        let inspection = self
            .inspection
            .as_ref()
            .filter(|i| Arc::ptr_eq(&i.visit, visit))?;
        inspection.configured_directory()
    }

    pub(super) fn main_process_directory(&self, visit: &Arc<()>) -> Option<&str> {
        self.main_process_details(visit)?.files_directory()
    }

    pub(super) fn main_process_details(&self, visit: &Arc<()>) -> Option<&ProcessDetails> {
        if self.pending() || self.action_review.is_some() {
            return None;
        }
        self.inspection.as_ref()?.main_process_details(visit)
    }

    pub(super) fn main_process_arguments(
        &mut self,
        visit: &Arc<()>,
    ) -> Option<(&ProcessDetails, &mut super::process_arguments::Listing)> {
        if self.pending() || self.action_review.is_some() {
            return None;
        }
        self.inspection.as_mut()?.main_process_arguments(visit)
    }

    pub(super) fn handle_identity(&self, owner: &Arc<()>) -> Option<(NonZeroU32, u64)> {
        self.inspection.as_ref()?.handle_identity(owner)
    }

    pub(super) fn can_refresh(&self) -> bool {
        !self.pending()
            && !self.history.editing()
            && !self
                .inspection
                .as_ref()
                .is_some_and(inspection::Inspection::editing_service_run_window)
    }

    fn can_filter_journal(&self) -> bool {
        self.can_refresh() && self.inspection.is_none() && self.action_review.is_none()
    }

    fn service_dependencies(&mut self, visit: &Arc<()>, action: service_dependencies::Action) {
        use service_dependencies::Action;
        let can_open = !self.pending() && self.inspection_path.len() < MAX_INSPECTION_DEPTH;
        let Some(picker) = self
            .inspection
            .as_mut()
            .and_then(|inspection| inspection.dependencies(visit))
        else {
            return;
        };

        match action {
            Action::Filter(text) => picker.set_filter(text),
            Action::Page(page) => picker.set_page(page),
            Action::Inspect(unit) if can_open && picker.can_inspect(&unit) => {
                let name = unit.name().to_owned();
                let related = inspection::Inspection::new(InventoryTarget::Service(unit), name);
                self.inspection_path
                    .extend(self.inspection.replace(related));
            }
            Action::Inspect(_) => {}
        }
    }

    fn container_network(&mut self, visit: &Arc<()>, edit: container_network::Edit) {
        let can_open = !self.pending() && self.inspection_path.len() < MAX_INSPECTION_DEPTH;
        let panel = if let Some(inspection) = &mut self.inspection {
            inspection.container_network(visit)
        } else {
            self.docker_catalog
                .as_mut()
                .and_then(|catalog| catalog.network(visit))
        };
        let Some(panel) = panel else {
            return;
        };
        match edit {
            container_network::Edit::Filter(query) => panel.set_filter(query),
            container_network::Edit::Page(page) => panel.set_page(page),
            container_network::Edit::Inspect(id) if can_open => {
                if let Some(name) = panel.peer_name(&id) {
                    self.inspect_peer(id, name);
                }
            }
            container_network::Edit::Inspect(_) => {}
        }
    }

    fn container_consumers(&mut self, visit: &Arc<()>, edit: container_consumers::Edit) {
        let can_open = !self.pending() && self.inspection_path.len() < MAX_INSPECTION_DEPTH;
        let selection = if let Some(inspection) = &mut self.inspection {
            inspection.edit_container_consumers(visit, edit, can_open)
        } else if let Some(disk_usage) = &mut self.docker_disk_usage {
            disk_usage.edit_consumers(visit, edit, can_open)
        } else if let Some(catalog) = &mut self.docker_catalog {
            catalog.edit_consumers(visit, edit, can_open)
        } else {
            None
        };
        if let Some((id, name)) = selection {
            self.inspect_peer(id, name);
        }
    }

    fn inspect_peer(&mut self, id: ContainerId, name: String) {
        let peer = inspection::Inspection::new(InventoryTarget::Container(id), name);
        self.inspection_path.extend(self.inspection.replace(peer));
    }

    fn selected_row(&self, target: &InventoryTarget) -> Option<&Row> {
        let (LogSource::Target(selected, _), _) = self.selected.as_ref()? else {
            return None;
        };
        if selected != target || !target.available() {
            return None;
        }
        self.rows.iter().find(|row| &row.target == target)
    }

    pub(super) fn review_name(&self, visit: &Arc<()>, target: &InventoryTarget) -> Option<&str> {
        if !Arc::ptr_eq(visit, &self.visit)
            || self.pending()
            || self.inspection.is_some()
            || self.action_review.is_some()
            || self.history.editing()
        {
            return None;
        }
        self.selected_row(target).map(|row| row.name.as_str())
    }

    pub(super) fn review_timer(&self, visit: &Arc<()>) -> Option<TimerControlTarget> {
        if self.pending() || self.action_review.is_some() {
            return None;
        }
        self.timers.as_ref()?.control_target(visit)
    }

    pub(super) fn review_service_enablement(&self, visit: &Arc<()>) -> Option<ServiceEnablement> {
        if self.pending() || self.action_review.is_some() {
            return None;
        }
        self.inspection.as_ref()?.service_enablement(visit)
    }

    pub(super) fn review_container_restart_policy(
        &self,
        visit: &Arc<()>,
    ) -> Option<(ContainerRestartChange, &str)> {
        if self.pending() || self.action_review.is_some() {
            return None;
        }
        self.inspection
            .as_ref()?
            .reviewed_container_restart_policy(visit)
    }

    pub(super) fn show_review(&mut self, review: inventory_control::Review) {
        if let Some(log) = &mut self.log {
            log.pause_follow();
        }
        self.action_review = Some(Arc::new(review));
    }

    pub(super) fn take_action_review(&mut self, review: &Arc<inventory_control::Review>) -> bool {
        self.action_review
            .take_if(|current| Arc::ptr_eq(current, review))
            .is_some()
    }

    pub(super) fn refresh_inventory_state(&mut self, kind: Kind) {
        let mut browser = self;
        while let Some(parent) = browser.return_browser.as_deref_mut() {
            browser = parent;
        }
        if browser.kind == kind && !browser.direct {
            browser.action_review = None;
            browser.inventory_refresh.request();
        }
    }

    pub(super) fn refresh_timer_after_change(&mut self, timer: &str) {
        let mut browser = self;
        loop {
            if let Some(timers) = &mut browser.timers {
                timers.refresh_after_change(timer);
            }
            let Some(previous) = browser.return_browser.as_deref_mut() else {
                return;
            };
            browser = previous;
        }
    }

    pub(super) fn refresh_service_after_enablement(
        &mut self,
        change: &ServiceEnablement,
        completed: bool,
    ) {
        self.refresh_inventory_state(Kind::Systemd);
        let mut browser = self;
        loop {
            for inspection in browser
                .inspection
                .iter_mut()
                .chain(&mut browser.inspection_path)
            {
                inspection.refresh_service_after_enablement(change, completed);
            }
            let Some(previous) = browser.return_browser.as_deref_mut() else {
                return;
            };
            browser = previous;
        }
    }

    pub(super) fn refresh_container_after_restart_policy(
        &mut self,
        change: &ContainerRestartChange,
        visit: &Arc<()>,
    ) {
        self.refresh_inventory_state(Kind::Docker);
        if let Some(inspection) = &mut self.inspection {
            inspection.refresh_container_after_restart_policy(change, visit);
        }
    }

    pub(super) fn view(
        &self,
        app: &TerminalApp,
        eligible: bool,
        change_allowed: bool,
        save_allowed: bool,
        files_allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let labels = self.kind.labels();
        let log_labels = self.log_labels();
        let can_save = save_allowed
            && !self.pending()
            && !self.history.editing()
            && self.action_review.is_none();
        let back = if self.showing_historical_events() {
            self.return_label.into()
        } else if let Some(inspection) = &self.inspection {
            if inspection.editing_container_restart_policy() {
                if self.action_review.is_some() {
                    "Back to restart policy".into()
                } else {
                    "Back to container details".into()
                }
            } else if inspection.showing_image_consumers() {
                "Back to image details".into()
            } else if inspection.showing_container_diagnostics() {
                "Back to container details".into()
            } else if self.action_review.is_some() || !inspection.showing_details() {
                "Back to service details".into()
            } else if let Some(label) = self
                .inspection_path
                .last()
                .and_then(inspection::Inspection::attachment_back_label)
            {
                label.into()
            } else if !self.inspection_path.is_empty() {
                "Back to dependencies".into()
            } else if self.process_details_root() {
                self.return_label.into()
            } else if self.docker_usage_ranking.is_some() {
                "Back to Docker usage".into()
            } else if let Some(disk_usage) = &self.docker_disk_usage {
                disk_usage.inspection_back_label().into()
            } else if let Some(catalog) = &self.docker_catalog {
                catalog.inspection_back_label().into()
            } else if let Some(activity) = &self.docker_activity {
                activity.inspection_back_label().into()
            } else if self.compose_dependencies.is_some() {
                "Back to dependency replicas".into()
            } else if self.listing() {
                if self.compose_project().is_some() {
                    self.compose_containers_back_label().into()
                } else {
                    format!("Back to {}", labels.plural)
                }
            } else {
                match self.kind {
                    Kind::Systemd => "Back to service journal".into(),
                    Kind::Docker => "Back to container logs".into(),
                }
            }
        } else if let Some(timers) = &self.timers {
            if self.action_review.is_some() {
                "Back to timer details".into()
            } else {
                timers.back_label().into()
            }
        } else if let Some(disk_usage) = &self.docker_disk_usage {
            disk_usage.back_label().into()
        } else if self.docker_usage_ranking.is_some() {
            if self.compose_project().is_some() {
                self.compose_containers_back_label().into()
            } else {
                "Back to containers".into()
            }
        } else if let Some(catalog) = &self.docker_catalog {
            catalog.back_label().into()
        } else if let Some(activity) = &self.docker_activity {
            activity.back_label().into()
        } else if self.compose_configuration.is_some() {
            "Back to project containers".into()
        } else if let Some(dependencies) = &self.compose_dependencies {
            dependencies.back_label().into()
        } else if self.listing() && self.shows_compose_index() {
            "Back to containers".into()
        } else if self.listing() && self.shows_compose_services() {
            "Back to project containers".into()
        } else if self.listing() && self.compose_service().is_some() {
            "Back to Compose services".into()
        } else if self.listing() && self.compose_project().is_some() {
            "Back to Compose projects".into()
        } else if !self.direct && self.compose_project().is_some() {
            self.compose_containers_back_label().into()
        } else if self.listing() || self.direct {
            self.return_label.into()
        } else {
            format!("Back to {}", labels.plural)
        };
        let mut body = Vec::new();
        if self.section().is_none() || app.health.section().is_none() {
            body.push(KeyedView::new(
                "back",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .on_click(ctx.callback(|_| message(Action::Back)))
                    .content(back),
            ));
        }
        if !eligible {
            return body;
        }
        if self.process_details_root()
            && let Some(source) = self.process
        {
            body.push(KeyedView::new(
                "process",
                caption(&format!("From PID {}", source.pid)),
            ));
        }
        if let Some(inspection) = &self.inspection {
            if let Some(review) = &self.action_review {
                body.push(KeyedView::new(
                    "inspection-action-review",
                    review.view(change_allowed && !self.pending(), ctx),
                ));
            } else {
                let pending = self.pending.as_ref().map(|pending| &pending.request);
                body.extend(inspection.fields(
                    pending,
                    files_allowed,
                    change_allowed,
                    self.inspection_path.len() < MAX_INSPECTION_DEPTH,
                    app,
                    ctx,
                ));
            }
            return body;
        }
        if let Some(timers) = &self.timers {
            if let Some(review) = &self.action_review {
                body.push(KeyedView::new(
                    "timer-control-review",
                    review.view(change_allowed && !self.pending(), ctx),
                ));
            } else {
                body.extend(timers.fields(self.pending(), files_allowed, change_allowed, ctx));
            }
            return body;
        }
        if let Some(disk_usage) = &self.docker_disk_usage {
            body.extend(disk_usage.fields(
                self.pending(),
                self.inspection_path.len() < MAX_INSPECTION_DEPTH,
                ctx,
            ));
            return body;
        }
        if let Some(usage) = &self.docker_usage_ranking {
            body.extend(usage.fields(self, can_save, ctx));
            return body;
        }
        if let Some(catalog) = &self.docker_catalog {
            body.extend(catalog.fields(self.pending(), ctx));
            return body;
        }
        if let Some(activity) = &self.docker_activity {
            body.extend(activity.fields(self.pending(), ctx));
            return body;
        }
        if let Some(configuration) = &self.compose_configuration {
            body.extend(configuration.fields(self.pending(), files_allowed, ctx));
            return body;
        }
        if let Some(dependencies) = &self.compose_dependencies {
            body.extend(dependencies.fields(self.pending(), ctx));
            return body;
        }
        if let Some(ProcessSource { pid, .. }) = self.process {
            body.push(KeyedView::new(
                "process",
                caption(&format!("From PID {pid}")),
            ));
        }
        if let Some((source, name)) = &self.selected {
            let name = diagnostics::safe_text(name);
            let scope = if let LogSource::Compose(sources) = source {
                format!(
                    "{} containers · Up to {} entries each",
                    sources.len(),
                    log_labels.lines
                )
            } else if self.history.loaded.is_some()
                || (self.log.is_none() && self.history.requested.is_some())
            {
                "historical range".to_owned()
            } else {
                format!("up to {} recent entries", log_labels.lines)
            };
            let count = format!("{} · {scope}", log_labels.name);
            let host_journal = self.host_journal().is_some();
            let heading = if host_journal {
                caption(&count).into()
            } else {
                detail(&name, &count)
            };
            body.push(KeyedView::new("selected", heading));
            if let Some(filter) = source.journal_filter() {
                body.push(KeyedView::new(
                    "journal-severity",
                    self.severity_control(filter.severity, ctx),
                ));
                if host_journal {
                    body.push(KeyedView::new(
                        "journal-boots",
                        self.boots.view(
                            filter.boot.as_ref(),
                            &self.visit,
                            self.requesting_boots(),
                            self.can_refresh(),
                            ctx,
                        ),
                    ));
                } else if let Some(boot) = &filter.boot {
                    body.push(KeyedView::new(
                        "service-journal-boot",
                        caption(&self.boots.label(Some(boot))),
                    ));
                }
                if self.log.is_some() && filter != &self.loaded_filter {
                    let mut label =
                        format!("Displayed result · {}", self.loaded_filter.severity.label());
                    if filter.boot != self.loaded_filter.boot {
                        label.push_str(" · ");
                        label.push_str(&self.boots.label(self.loaded_filter.boot.as_ref()));
                    }
                    body.push(KeyedView::new("displayed-filters", caption(&label)));
                }
            }
            match source {
                LogSource::Host(..) | LogSource::Timer(..) => {}
                LogSource::Compose(sources) => {
                    body.extend(self.compose_log_source_fields(sources, ctx));
                }
                LogSource::Target(target, _) => {
                    self.selected_target_view(&mut body, target, change_allowed, ctx);
                    if target.available()
                        && self.action_review.is_none()
                        && !self.hides_target_inspector()
                        && !self.lists_journal_services()
                    {
                        body.push(KeyedView::new(
                            "inspect-target",
                            self.inspect_button(target, &name, false, ctx),
                        ));
                    }
                }
                LogSource::Invocation(_, id, _) => {
                    body.push(KeyedView::new(
                        "invocation-id",
                        caption(&format!("Invocation ID {}", id.as_str()))
                            .is_text_selection_enabled(true),
                    ));
                }
            }
            if self.action_review.is_none() {
                if self.log.is_none()
                    && let Some(range) = self.history.requested
                {
                    body.push(KeyedView::new(
                        "requested-range",
                        history::range_caption(range),
                    ));
                }
                let save = StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((
                        self.log.as_ref().map_or_else(View::empty, |log| {
                            log.save_button(log::SaveKind::Snapshot, can_save, ctx)
                        }),
                        self.oom_evidence_button(can_save, ctx),
                    ));
                body.push(KeyedView::new(
                    "log-history",
                    self.history.view(self, save, ctx),
                ));
            }
            if let Some(log) = &self.log {
                let empty = match (
                    self.loaded_filter.boot.is_some(),
                    self.loaded_filter.severity != JournalSeverity::All,
                ) {
                    (true, true) => "No journal entries match this boot and severity",
                    (true, false) => "No journal entries match this boot",
                    (false, true) => "No journal entries match this severity",
                    (false, false) => log_labels.empty,
                };
                body.extend(log.view(
                    log_labels.name,
                    empty,
                    can_save,
                    Some(app),
                    app.log_anchors(),
                    ctx,
                ));
            }
        }
        if let Some(pending) = &self.pending {
            let status = match pending.request {
                Request::Inventory(_) => Some(labels.loading_list),
                Request::JournalServices(..) => Some("Finding services in the journal…"),
                Request::Log(..) => Some(log_labels.loading),
                Request::JournalBoots
                | Request::DockerDiskUsage
                | Request::ContainerUsageSnapshot(_)
                | Request::DockerNetworks
                | Request::DockerVolumes
                | Request::DockerImages
                | Request::DockerActivity(..)
                | Request::DockerContainerDiskUsage
                | Request::DockerImageDiskUsage
                | Request::DockerVolumeDiskUsage
                | Request::DockerBuildCacheDiskUsage
                | Request::ComposeConfiguration(_)
                | Request::ComposeDependencies(_)
                | Request::ComposeResources(_)
                | Request::Timers { .. }
                | Request::InspectTimer(_)
                | Request::CalendarOccurrences(_) => None,
                Request::ProcessService(..) => Some("Finding the systemd service…"),
                Request::Inspect(_)
                | Request::ContainerUsage(_)
                | Request::ContainerHealthChecks(_)
                | Request::ContainerEvents(..)
                | Request::ContainerFilesystemChanges(_)
                | Request::ContainerProcesses(_)
                | Request::ContainerNetwork(_)
                | Request::ContainerVolume(_)
                | Request::ContainerImage(_)
                | Request::ImageConsumers(_)
                | Request::MainProcess(_)
                | Request::ServiceRuns(_)
                | Request::PeerServiceRuns(..)
                | Request::PeerServices(_)
                | Request::ServiceDependencies(_) => None,
            };
            if let Some(status) = status {
                body.push(KeyedView::new("pending", caption(status)));
            }
        }
        if let Some(error) = &self.error {
            let prefix = if self.log.is_some() || (self.list_loaded && self.listing()) {
                "Previous result · "
            } else {
                ""
            };
            body.push(KeyedView::new(
                "error",
                caption(&format!("{prefix}{}", triage::display_output(error))),
            ));
        }
        // Keep the diagnostic above any stale rows. Only a successful Docker
        // list can tell us there are zero containers.
        if self.listing() && (self.kind != Kind::Docker || self.list_loaded) {
            self.listing_view(&mut body, labels, ctx);
        }
        body
    }

    fn compose_log_source_fields(
        &self,
        sources: &[ComposeLogSource],
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut fields = Vec::new();
        let visit = self.visit.clone();
        let origin = self.compose_source_origin();
        let follow = self.log.as_ref().and_then(log::Document::follow_sources);
        if let Some((states, active)) = follow {
            if active {
                let following = states
                    .iter()
                    .filter(|state| **state == LogFollowState::Following)
                    .count();
                fields.push(KeyedView::new(
                    "compose-follow-coverage",
                    caption(&format!(
                        "Following {following} of {} containers",
                        sources.len()
                    )),
                ));
            }
            for (source, state) in sources.iter().zip(states) {
                if let LogFollowState::Failed(error) = state {
                    fields.push(KeyedView::new(
                        format!("compose-follow-failed:{}", source.id.full()),
                        caption(&format!(
                            "{} · {}",
                            source.name(),
                            triage::display_output(error)
                        )),
                    ));
                }
            }
        } else if self.log.is_some() && !self.compose_log_failures.is_empty() {
            fields.push(KeyedView::new(
                "compose-log-coverage",
                caption(&format!(
                    "Received logs from {} of {} containers",
                    sources.len() - self.compose_log_failures.len(),
                    sources.len(),
                )),
            ));
            fields.extend(self.compose_log_failures.iter().filter_map(|failure| {
                let source = sources.iter().find(|source| source.id == failure.id)?;
                Some(KeyedView::new(
                    format!("compose-log-failed:{}", source.id.full()),
                    caption(&format!(
                        "{} · {}",
                        source.name(),
                        triage::display_output(&failure.diagnostic)
                    )),
                ))
            }));
        }
        fields.push(KeyedView::new(
            "compose-log-sources",
            Expander::new()
                .automation_name("Project log sources")
                .is_expanded(self.compose_sources_expanded)
                .on_is_expanded_changed(ctx.callback(move |expanded| {
                    message(Action::ExpandComposeSources(visit.clone(), expanded))
                }))
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .slots([
                    SlotView::new(ExpanderSlot::Header, caption("Project log sources")),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(4.0).keyed_children(
                            sources.iter().enumerate().map(|(index, source)| {
                                let status = follow
                                    .and_then(|(states, active)| {
                                        Some(match states.get(index)? {
                                            LogFollowState::Starting => " · Starting",
                                            LogFollowState::Following if active => " · Following",
                                            LogFollowState::Following => " · Paused",
                                            LogFollowState::Ended => " · Ended",
                                            LogFollowState::Failed(_) => " · Failed",
                                        })
                                    })
                                    .unwrap_or_default();
                                KeyedView::new(
                                    source.id.full(),
                                    compose_source::row(source, status, origin.as_ref(), ctx),
                                )
                            }),
                        ),
                    ),
                ]),
        ));
        fields
    }

    fn severity_control(&self, severity: JournalSeverity, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = self.visit.clone();
        journal_severity_combo(severity)
            .automation_name("Journal severity")
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_enabled(self.can_filter_journal())
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index
                    .and_then(|index| JournalSeverity::OPTIONS.get(index).copied())
                    .map_or(Message::ControlIdle, |severity| {
                        message(Action::JournalSeverity(visit.clone(), severity))
                    })
            }))
            .into()
    }

    fn selected_target_view(
        &self,
        body: &mut Vec<KeyedView>,
        target: &InventoryTarget,
        change_allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        if self.action_review.is_none() && matches!(target, InventoryTarget::Container(_)) {
            body.push(KeyedView::new(
                "identity",
                caption(&format!("ID {}", target.id())).is_text_selection_enabled(true),
            ));
        }
        if let Some(row) = self.selected_row(target) {
            if !row.status.is_empty() {
                body.push(KeyedView::new(
                    "inventory-state",
                    caption(&diagnostics::safe_text(&row.status)),
                ));
            }
            if self.start_range.is_none() {
                let enabled = change_allowed && !self.pending() && !self.history.editing();
                let actions = self.action_review.as_ref().map_or_else(
                    || inventory_control::inventory_buttons(&self.visit, target, enabled, ctx),
                    |review| review.view(enabled, ctx),
                );
                body.push(KeyedView::new("inventory-action", actions));
            }
        }
    }

    fn listing_view(
        &self,
        body: &mut Vec<KeyedView>,
        labels: &Labels,
        ctx: &ViewContext<TerminalApp>,
    ) {
        if let Some(range) = self.start_range {
            body.push(KeyedView::new(
                "starting-range",
                history::range_caption(range),
            ));
        }
        if self.shows_compose_index()
            && let Some(projects) = &self.compose_projects
        {
            body.extend(projects.fields(&self.rows, self.pending(), &self.visit, ctx));
            return;
        }
        if self.shows_compose_services()
            && let Some(projects) = &self.compose_projects
        {
            body.extend(projects.services_fields(&self.rows, self.pending(), &self.visit, ctx));
            return;
        }
        let project = self.compose_project();
        let service = self.compose_service();
        if let Some(project) = project {
            body.push(KeyedView::new(
                "project-name",
                detail(project, "Compose project"),
            ));
            if let Some(service) = service {
                body.push(KeyedView::new(
                    "service-name",
                    detail(&diagnostics::safe_text(service), "Compose service"),
                ));
            } else {
                let visit = self.visit.clone();
                body.push(KeyedView::new(
                    "project-services",
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .is_enabled(!self.pending())
                        .on_click(ctx.callback(move |_| {
                            message(Action::ComposeProjects(
                                visit.clone(),
                                compose_projects::Action::OpenServices,
                            ))
                        }))
                        .content("Services"),
                ));
            }
            let count = self.matches.len();
            let log_label = if service.is_some() {
                "Service logs"
            } else {
                "Project logs"
            };
            let scope = if service.is_some() {
                "service"
            } else {
                "project"
            };
            let title = if count == 1 {
                format!("{log_label} (1 container)")
            } else {
                format!("{log_label} ({count} containers)")
            };
            let project = project.to_owned();
            let visit = self.visit.clone();
            let activity_visit = self.visit.clone();
            body.push(KeyedView::new(
                "project-logs-activity",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .automation_name(log_label)
                            .is_enabled(
                                !self.pending() && (1..=COMPOSE_LOG_CONTAINERS).contains(&count),
                            )
                            .on_click(ctx.callback(move |_| {
                                message(Action::OpenComposeLogs(visit.clone(), project.clone()))
                            }))
                            .content(title),
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .automation_name("Compose activity")
                            .is_enabled(!self.pending())
                            .on_click(ctx.callback(move |_| {
                                message(Action::OpenComposeActivity(activity_visit.clone()))
                            }))
                            .content("Activity"),
                        self.compare_docker_usage_button(ctx),
                    )),
            ));
            if service.is_none() {
                let panel = |label, action: fn(Arc<()>) -> Action| {
                    let visit = self.visit.clone();
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .is_enabled(!self.pending())
                        .on_click(ctx.callback(move |_| message(action(visit.clone()))))
                        .content(label)
                };
                body.push(KeyedView::new(
                    "project-configuration-resources",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            panel("Configuration sources", Action::OpenComposeConfiguration),
                            panel("Resources", Action::OpenComposeResources),
                        )),
                ));
            }
            if count > COMPOSE_LOG_CONTAINERS {
                body.push(KeyedView::new("project-logs-limit", caption(&format!(
                    "Filter to {COMPOSE_LOG_CONTAINERS} or fewer containers to open {scope} logs."
                ))));
            }
        } else if self.kind == Kind::Docker {
            let projects = if self.list_loaded {
                let visit = self.visit.clone();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name("Compose projects")
                    .is_enabled(!self.pending())
                    .on_click(ctx.callback(move |_| {
                        message(Action::ComposeProjects(
                            visit.clone(),
                            compose_projects::Action::Open,
                        ))
                    }))
                    .content("Compose")
            } else {
                View::empty()
            };
            let disk_usage = if self.start_range.is_none() {
                let visit = self.visit.clone();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(docker_disk_usage::TITLE)
                    .is_enabled(self.can_open_docker_views())
                    .on_click(
                        ctx.callback(move |_| message(Action::OpenDockerDiskUsage(visit.clone()))),
                    )
                    .content("Disk usage")
            } else {
                View::empty()
            };
            let catalog_button = |kind, label, automation_name| {
                if self.start_range.is_none() {
                    let visit = self.visit.clone();
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .automation_name(automation_name)
                        .is_enabled(self.can_open_docker_views())
                        .on_click(ctx.callback(move |_| {
                            message(Action::OpenDockerCatalog(visit.clone(), kind))
                        }))
                        .content(label)
                } else {
                    View::empty()
                }
            };
            let activity = if self.start_range.is_none() {
                let visit = self.visit.clone();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name("Docker activity")
                    .is_enabled(self.can_open_docker_views())
                    .on_click(
                        ctx.callback(move |_| message(Action::OpenDockerActivity(visit.clone()))),
                    )
                    .content("Activity")
            } else {
                View::empty()
            };
            body.push(KeyedView::new(
                "docker-views",
                StackPanel::new().spacing(2.0).children((
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            projects,
                            catalog_button(
                                docker_catalog::Kind::Network,
                                "Networks",
                                "Docker networks",
                            ),
                            catalog_button(
                                docker_catalog::Kind::Volume,
                                "Volumes",
                                "Docker volumes",
                            ),
                        )),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            catalog_button(docker_catalog::Kind::Image, "Images", "Docker images"),
                            disk_usage,
                            activity,
                            if self.start_range.is_none() {
                                self.compare_docker_usage_button(ctx)
                            } else {
                                View::empty()
                            },
                        )),
                )),
            ));
        }
        if self.kind == Kind::Systemd {
            let journal = |scope: HostJournal| {
                let visit = self.visit.clone();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .on_click(
                        ctx.callback(move |_| message(Action::HostJournal(visit.clone(), scope))),
                    )
                    .content(scope.label())
            };
            let timers = if self.start_range.is_none() {
                let visit = self.visit.clone();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .is_enabled(!self.pending())
                    .on_click(ctx.callback(move |_| message(Action::OpenTimers(visit.clone()))))
                    .content("Timers")
            } else {
                View::empty()
            };
            let switch = self
                .interval_services
                .as_ref()
                .map_or_else(View::empty, |_| {
                    let visit = self.visit.clone();
                    ComboBox::new()
                        .automation_name("Service list")
                        .items_source(["Services in interval", "Current services"])
                        .selected_index(Some(usize::from(!self.lists_journal_services())))
                        .is_enabled(!self.pending())
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |index| {
                                message(Action::ServiceListing(visit.clone(), index == 0))
                            })
                        }))
                        .into()
                });
            body.push(KeyedView::new(
                "system-tools",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        journal(HostJournal::System),
                        journal(HostJournal::Kernel),
                        timers,
                    )),
            ));
            body.push(KeyedView::new("service-list-switch", switch));
            if !self.lists_journal_services() {
                let visit = self.visit.clone();
                let status = ComboBox::new()
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .automation_name("Service status")
                    .items_source([
                        "All states",
                        "Running",
                        "Active",
                        "Failed",
                        "Inactive",
                        "Not loaded",
                        "Other",
                    ])
                    .selected_index(Some(self.service_status as usize))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .and_then(|i| ServiceStatus::FILTERS.get(i))
                            .map_or(Message::ControlIdle, |&state| {
                                message(Action::ServiceStatus(visit.clone(), state))
                            })
                    }));
                let visit = self.visit.clone();
                let order = ComboBox::new()
                    .grid_column(1)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .automation_name("Service order")
                    .items_source(["Failures first", "Recent starts", "Name"])
                    .selected_index(Some(self.service_order as usize))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .and_then(|i| {
                                [
                                    ServiceOrder::Failures,
                                    ServiceOrder::Recent,
                                    ServiceOrder::Name,
                                ]
                                .get(i)
                            })
                            .map_or(Message::ControlIdle, |&order| {
                                message(Action::ServiceOrder(visit.clone(), order))
                            })
                    }));
                body.push(KeyedView::new("service-options", Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Star(1.1)])
                    .column_spacing(6.0)
                    .children((status, order.tooltip("Recent starts includes restarts in this boot. Unknown times sort last.")))));
            }
        }
        if let Some(IntervalServices::Journal(Some(scan))) = &self.interval_services {
            let status = if scan.capped {
                Some(format!(
                    "Services found in the newest {} journal entries",
                    scan.entries
                ))
            } else if self.rows.is_empty() {
                Some("No service entries found in this interval".into())
            } else {
                None
            };
            if let Some(status) = status {
                body.push(KeyedView::new("journal-scan", caption(&status)));
            }
        }
        let filter_ticket = self.filter_ticket.clone();
        body.push(KeyedView::new(
            "filter",
            TextBox::new()
                .automation_name(if service.is_some() {
                    "Filter service containers"
                } else if project.is_some() {
                    "Filter project containers"
                } else {
                    labels.filter
                })
                .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                .placeholder_text(match self.kind {
                    Kind::Systemd => "Filter services or unit:ssh.service",
                    Kind::Docker => "Filter by name:, id:, state:, health: or attention:",
                })
                .on_text_changed(
                    ctx.callback(move |query| {
                        message(Action::Filter(filter_ticket.clone(), query))
                    }),
                )
                .text(&self.query),
        ));
        let pages = self.matches.len().div_ceil(PAGE).max(1);
        let count = caption(&format!(
            "{} of {} {}",
            self.matches.len(),
            self.rows
                .iter()
                .chain(&self.service_diff.missing)
                .filter(|row| self.includes_row(row))
                .count(),
            labels.plural
        ));
        if self.live_services() && self.list_loaded {
            body.push(KeyedView::new(
                "service-count",
                self.service_count(count, ctx),
            ));
            body.extend(self.service_summary());
            body.extend(self.service_copy_notice());
        } else {
            body.push(KeyedView::new("count", count));
        }
        if pages > 1 {
            let button = |name, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| message(Action::Page(visit.clone(), page))))
                    .content(name)
            };
            body.push(KeyedView::new(
                "pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button(
                            format!("Previous {}", labels.plural),
                            self.page > 0,
                            self.page.saturating_sub(1),
                        ),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        button(
                            format!("Next {}", labels.plural),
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
                .map(|&index| {
                    let row = self.service_diff.display_row(&self.rows, index);
                    let available = index < self.rows.len() && row.target.available();
                    let name = diagnostics::safe_text(&row.name);
                    let status = diagnostics::safe_text(&row.status);
                    let description = diagnostics::safe_text(&row.description);
                    let state: View = if status.is_empty() {
                        TextBlock::new().text(&name).into()
                    } else {
                        detail(&name, &status)
                    };
                    let fields = std::iter::once(KeyedView::new("state", state))
                        .chain(self.service_diff.note(row).map(|note| {
                            KeyedView::new("change", caption(&diagnostics::safe_text(note)))
                        }))
                        .chain(
                            (!description.is_empty())
                                .then(|| KeyedView::new("description", caption(&description))),
                        );
                    let content = StackPanel::new().spacing(2.0).keyed_children(fields);
                    let item = if available {
                        let target = row.target.clone();
                        let visit = self.visit.clone();
                        Button::new()
                            .automation_name(format!("{} {name}", labels.log_action))
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Stretch)
                            .padding(Thickness::xy(5.0, 0.0))
                            .is_enabled(!self.pending())
                            .on_click(ctx.callback(move |_| {
                                message(Action::Log(visit.clone(), target.clone()))
                            }))
                            .content(content)
                    } else {
                        content
                    };
                    let item = if available && !self.lists_journal_services() {
                        Grid::new()
                            .columns([GridLength::Star(1.0), GridLength::Auto])
                            .column_spacing(4.0)
                            .children((item, self.inspect_button(&row.target, &name, true, ctx)))
                    } else {
                        item
                    };
                    let item = self.with_service_interval(item, row, &name, ctx);
                    KeyedView::new(row.target.id(), item)
                }),
        );
    }

    fn inspect_button(
        &self,
        target: &InventoryTarget,
        name: &str,
        icon: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = self.visit.clone();
        let noun = target.noun();
        let target = target.clone();
        let action = ctx.callback(move |_| message(Action::Inspect(visit.clone(), target.clone())));
        let label = format!("Inspect {noun} {name}");
        let enabled = self.can_inspect_target();
        if icon {
            title_tools::button(&label)
                .grid_column(1)
                .width(32.0)
                .height(32.0)
                .vertical_alignment(VerticalAlignment::Center)
                .is_enabled(enabled)
                .on_click(action)
                .content(
                    FontIcon::new()
                        .glyph("\u{e946}")
                        .tooltip_with(title_tools::below(label)),
                )
        } else {
            Button::new()
                .automation_name(&label)
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(enabled)
                .on_click(action)
                .content(format!("Inspect {noun}"))
        }
    }
}

impl TerminalApp {
    fn container_shell_source(&self) -> Option<(&LiveTab, w11term::ssh::ConnectionShare)> {
        let source = self.health.connection?;
        let Page::Terminal(live) = &self.tabs.active()?.page else {
            return None;
        };
        if live.session.pane_id != source.pane
            || live.session.health_connection_generation() != Some(source.generation)
        {
            return None;
        }
        Some((live, live.session.ssh_connection_at(source.generation)?))
    }

    fn open_container_shell(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        if self.health.inventory_control.busy()
            || self.incoming.is_some()
            || self.existing_destination_blocked()
        {
            return;
        }
        let Some((id, name)) = self
            .health
            .inventory
            .as_ref()
            .filter(|browser| !browser.pending() && browser.action_review.is_none())
            .and_then(|browser| browser.inspection.as_ref())
            .and_then(|inspection| inspection.container_shell_target(visit))
        else {
            return;
        };
        let Some((live, connection)) = self.container_shell_source() else {
            self.window_error =
                Some("The SSH connection changed. Reopen the container details.".into());
            return;
        };
        let Source::Ssh(pane) = &live.source else {
            return;
        };
        let options = SshOptions {
            terminal_type: pane.terminal_type.clone(),
            command_notifications: pane.command_notifications,
            long_command_seconds: pane.long_command_seconds,
            scrollback_lines: pane.scrollback_lines,
            color_scheme: live.color_scheme,
            font_size: pane.font_size,
            local_forwards: Vec::new(),
            dotfiles: None,
            tool_bundle: None,
            group_prompt: None,
            remote_starting_directory: String::new(),
            durable: false,
            player: live.session.player.read().unwrap().clone(),
            ..connection.options().clone()
        };
        let startup = match w11term::workspace::SshStartup::new(
            &options,
            String::new(),
            id.shell_command(),
        ) {
            Ok(startup) => startup,
            Err(error) => {
                self.window_error = Some(error.to_string());
                return;
            }
        };
        let (host, user, port, _) = connection.verified_endpoint();
        let label = format!(
            "Docker · {} · {}",
            diagnostics::safe_text(name),
            diagnostics::ssh_endpoint(user, host, port),
        );
        let font_size = live.pane_font_size.get();
        let preferences = self.appearance.read().unwrap().pane_preferences();
        let session = Session::start_ssh_on_connection_with_startup(
            options.clone(),
            TerminalSize::default(),
            preferences,
            startup.clone(),
            connection,
        );
        let mut child = live_tab_for_session(label, Source::Ssh(options), session);
        if let Page::Terminal(live) = &mut child.page {
            live.pane_font_size.set(font_size);
            live.startup = Some(Box::new(startup));
        }
        self.insert_tab(child, ctx);
    }

    pub(in crate::app) fn inspect_group_service(
        &mut self,
        pane: u64,
        generation: u64,
        unit: ServiceUnit,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if !self.triage_session().is_some_and(|session| {
            session.pane_id == pane && session.health_connection_generation() == Some(generation)
        }) {
            return false;
        }
        let source = Connection { pane, generation };
        self.start_live_health(ctx);
        self.select_health_connection(source, ctx);
        if self.health.connection != Some(source) {
            self.close_health();
            return false;
        }
        // Inspect directly. Back will load the full Services list on demand.
        let mut browser = self.health.inventory_preferences.open(Kind::Systemd);
        let name = unit.name().to_owned();
        browser.inspection = Some(inspection::Inspection::new(
            InventoryTarget::Service(unit),
            name,
        ));
        self.open_health_inventory(browser);
        true
    }

    pub(in crate::app) fn show_triage_journal(
        &mut self,
        reading: triage::JournalReading,
        scope: HostJournal,
        range: LogRange,
        event: Option<chrono::DateTime<chrono::Utc>>,
        ctx: &ComponentContext<Self>,
    ) {
        let source = Connection {
            pane: reading.source.pane,
            generation: reading.source.generation,
        };
        let origin = JournalReturn {
            reading,
            borrowed_health: self.active_health_capture() == Some(Capture::Triage),
        };
        // Suspend instead of closing. Closing drops the comparison inspection
        // and the active search, including any return to a chart or pairing.
        if origin.borrowed_health {
            self.health.capture_return = None;
        } else {
            self.close_health();
            self.select_health_connection(source, ctx);
        }
        if self.health.connection != Some(source)
            || self.health.transport != Some(origin.reading.transport)
        {
            self.close_health();
            return;
        }
        self.triage.open = false;
        self.show_live_health(ctx);
        let mut browser = LogDestination::Host(scope)
            .browser(range, "Back to Linux triage", None)
            .with_event(event);
        browser.triage_return = Some(origin);
        self.open_health_inventory(browser);
    }

    fn return_from_triage_journal(&mut self, origin: JournalReturn) {
        if !origin.reading.matches(&self.triage) {
            self.close_health();
            return;
        }
        self.resume_triage_after_logs(origin.borrowed_health);
    }

    pub(super) fn resume_triage_after_logs(&mut self, borrowed_health: bool) {
        if borrowed_health
            && self.profile_connection().is_some_and(|active| {
                self.health.connection
                    == Some(Connection {
                        pane: active.pane,
                        generation: active.generation,
                    })
            })
        {
            self.health.inventory = None;
            self.preserve_health_for_capture(Capture::Triage);
        } else {
            self.close_health();
        }
        self.set_diagnostics_drawer(Some(diagnostics::Drawer::Triage));
    }

    // Historical requests cannot follow the active pane, even on a shared transport.
    pub(super) fn leave_triage_journal(&mut self) -> bool {
        let Some(mut browser) = self.health.inventory.as_mut() else {
            return false;
        };
        while let Some(parent) = browser.return_browser.as_deref_mut() {
            browser = parent;
        }
        let Some(origin) = browser.triage_return.take() else {
            return false;
        };
        self.return_from_triage_journal(origin);
        true
    }

    pub(super) fn open_health_inventory(&mut self, browser: Browser) {
        self.health.pending = None;
        self.health.history.interrupt();
        self.health.disk = None;
        self.health.device_mounts = None;
        if self.health.log_inspection.is_none() && !browser.is_process_service() {
            self.health.processes = None;
        }
        self.health.inventory = Some(browser);
    }

    pub(super) fn health_inventory_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if !self.health.open {
            // An indexed read may finish after the user leaves analysis.
            // Accept its completion for this exact capture, never hidden UI input.
            if let Some(source) = &mut self.health.sftp_review
                && let Action::Document(visit, result) = action
                && matches!(
                    result,
                    log::Action::Found(..)
                        | log::Action::MatchResultsReady(..)
                        | log::Action::PageReady(..)
                )
            {
                source.update(&visit, result, ctx);
            }
            return;
        }
        if self.reviewing_local_log() && !matches!(action, Action::Finished(..)) {
            // The analysis sidebar owns local navigation only. Do not forward
            // delayed inventory actions or resume a remote follow from here.
            if let Action::Document(visit, action) = action {
                match action {
                    log::Action::CopyEntry => self.copy_health_log_entry(&visit),
                    log::Action::ReviewEntry(target) => {
                        self.review_health_log_entry(&visit, target, ctx)
                    }
                    _ => {
                        if let Some(source) = &mut self.health.sftp_review {
                            source.update(&visit, action, ctx);
                        } else if let Some(log) =
                            self.health.inventory.as_mut().and_then(|b| b.log.as_mut())
                        {
                            log.update(&visit, action, ctx);
                        }
                    }
                }
            }
            return;
        }
        if self.health.command_logs.is_some() && self.health_log_session().is_none() {
            self.close_health();
            return;
        }
        if let Action::Document(visit, log::Action::Save(kind)) = &action {
            self.save_health_log(visit, *kind, ctx);
            return;
        }
        if let Action::Document(visit, log::Action::SaveFiltered(ticket)) = &action {
            self.save_filtered_log(visit, ticket, ctx);
            return;
        }
        if let Action::Document(visit, log::Action::SaveBookmarks(kind)) = &action {
            self.save_health_log_bookmarks(visit, *kind, ctx);
            return;
        }
        if let Action::SaveOomEvidence(visit) = &action {
            self.save_health_oom_evidence(visit, ctx);
            return;
        }
        if let Action::Document(visit, log::Action::ReviewEntry(target)) = &action {
            self.review_health_log_entry(visit, *target, ctx);
            return;
        }
        if let Action::Document(visit, log::Action::CopyEntry) = &action {
            self.copy_health_log_entry(visit);
            return;
        }
        // A saved view leaves the live browser and its outstanding reads in place.
        if self.health.saved.is_some() && !matches!(&action, Action::Finished(..)) {
            if let Action::Document(visit, action) = action {
                if matches!(
                    &action,
                    log::Action::Found(..)
                        | log::Action::Filtered(..)
                        | log::Action::MatchResultsReady(..)
                        | log::Action::PageReady(..)
                ) && let Some(document) = self
                    .health
                    .inventory
                    .as_mut()
                    .and_then(|browser| browser.log.as_mut())
                    .filter(|document| document.matches_visit(&visit))
                {
                    document.update(&visit, action, ctx);
                } else if let Some(saved::ViewState::Log(snapshot)) = &mut self.health.saved {
                    snapshot.update(&visit, action, self.export.pending.is_none(), ctx);
                }
            }
            return;
        }
        if let Action::SaveDockerUsageSnapshot(visit) = &action {
            return self.save_docker_usage_snapshot(visit, ctx);
        }
        if let Action::Open(kind) = action {
            if self.health.log_inspection.is_none() && self.health.command_logs.is_none() {
                self.open_health_inventory(self.health.inventory_preferences.open(kind));
            }
            return;
        }
        if let Action::Document(visit, log::Action::StartFollow) = &action {
            return self.follow_health_log(visit, ctx);
        }
        if let Action::FollowDockerActivity(visit) = &action {
            return self.follow_docker_activity(visit, ctx);
        }
        if let Action::OpenActivityLog(row, scope) = &action {
            if let Some(browser) = self.health.inventory.as_mut()
                && browser.can_open_inspection_logs()
                && browser.inspection.is_none()
                && browser.docker_catalog.is_none()
                && let Some(activity) = &mut browser.docker_activity
                && let Some(log) = activity.open_log(row, *scope)
            {
                self.open_log_from_inspection(log);
            }
            return;
        }
        if let Action::ExpandComposeSources(visit, expanded) = action {
            if let Some(browser) = self.health.inventory.as_mut()
                && Arc::ptr_eq(&browser.visit, &visit)
                && matches!(browser.selected, Some((LogSource::Compose(_), _)))
            {
                browser.compose_sources_expanded = expanded;
            }
            return;
        }
        if let Action::OpenComposeSource(origin, id) = action {
            self.open_compose_source(origin, id, ctx);
            return;
        }
        if let Action::OpenContainerShell(visit) = &action {
            return self.open_container_shell(visit, ctx);
        }
        if let Action::OpenContainerUsageLogs(visit, metric) = &action {
            return self.open_container_usage_logs(visit, *metric);
        }
        if let Action::OpenContainerEventLog(choice, scope) = &action {
            if let Some(browser) = self.health.inventory.as_ref()
                && browser.can_open_inspection_logs()
                && let Some(inspection) = &browser.inspection
                && let Some(log) = inspection.event_log(choice, *scope)
            {
                self.open_log_from_inspection(log);
            }
            return;
        }
        if let Action::ServiceInterval(visit, ticket, unit) = &action {
            if let Some(parent) = self.health.inventory.as_ref()
                && let Some(log) = parent.service_interval(visit, ticket, unit)
            {
                self.open_log_from_inspection(log);
            }
            return;
        }
        if let Action::OpenInspectionLogs(visit, ticket) = &action {
            if let Some(browser) = self.health.inventory.as_ref()
                && browser.can_open_inspection_logs()
                && let Some(inspection) = &browser.inspection
                && let Some(log) = inspection.comparison_log(visit, ticket)
            {
                self.open_log_from_inspection(log);
            }
            return;
        }
        if let Action::SaveContainerFile(visit, path) = &action {
            return self.save_container_file(visit, path, ctx);
        }
        if let Action::OpenUnitFile(visit, path) = &action {
            return self.open_health_unit_file(visit, path, ctx);
        }
        if let Action::OpenServiceDirectory(visit, expected, shell) = &action {
            if self.health.open
                && self.health.saved.is_none()
                && let Some(source) = self.health.connection
                && self.can_reveal_health_path(source)
                && self
                    .health
                    .inventory
                    .as_ref()
                    .and_then(|b| b.configured_directory(visit))
                    == Some(expected.as_str())
            {
                if let Some(&(origin, destination)) = shell.as_ref() {
                    if self.shared_ssh_origin() == Some(origin) {
                        self.open_on_ssh_connection(
                            destination,
                            origin,
                            Some(expected.clone()),
                            ctx,
                        );
                    }
                    return;
                }
                let request =
                    FileAction::Reveal(source.pane, source.generation, expected.clone(), None);
                self.show_process_files(
                    source,
                    visit,
                    process_tools::Row::ServiceDirectory,
                    request,
                    ctx,
                );
            }
            return;
        }
        if let Action::OpenServiceJournal(visit, journal) = action {
            return self.open_service_journal(&visit, journal);
        }
        if let Action::CompareServiceRuns(visit) = action {
            return self.compare_service_runs(&visit, ctx);
        }
        if let Action::OpenTimerJournal {
            visit,
            timer,
            unit,
            trigger,
        } = action
        {
            return self.open_timer_journal(&visit, &timer, unit, trigger);
        }
        if let Action::ReviewSnapshot(source, route, new) = &action {
            return source.activate(self, *route, *new, ctx);
        }
        if let Action::ReviewChecks(visit, origin, subject) = &action {
            let current = self
                .health
                .inventory
                .as_ref()
                .filter(|browser| {
                    browser
                        .inspection
                        .as_ref()
                        .is_some_and(|inspection| Arc::ptr_eq(&inspection.visit, visit))
                })
                .and_then(Browser::scratchpad_inspection);
            if self.inspection_checks_origin() == Some(*origin) && current.as_ref() == Some(subject)
            {
                let checks = match subject {
                    CheckSubject::Service(unit) => unit.scratchpad_checks(),
                    CheckSubject::Container(id) => Some(id.scratchpad_checks()),
                    CheckSubject::Process(..)
                    | CheckSubject::Interface(_)
                    | CheckSubject::BlockDevice(_) => None,
                };
                if let Some(checks) = checks {
                    self.review_health_checks(*origin, checks, ctx);
                }
            }
            return;
        }
        if let Action::OpenServiceTimers(visit) = &action {
            return self.open_service_timers(visit);
        }
        if let Action::OpenTimerUnitJournal(visit) = &action {
            return self.open_timer_unit_journal(visit);
        }
        if let Action::BrowseMainProcessDirectory(visit) = &action {
            return self.open_main_process_directory(visit, ctx);
        }
        if let Action::OpenComposeLocation(visit, location) = &action {
            return self.open_compose_location(visit, *location, ctx);
        }
        if matches!(
            action,
            Action::OpenContainerRestartPolicy(_) | Action::EditContainerRestartPolicy(..)
        ) && (self.health.inventory_control.busy() || self.control_connection().is_none())
        {
            return;
        }
        let Some(browser) = self.health.inventory.as_mut() else {
            return;
        };
        match action {
            Action::Back if browser.showing_historical_events() => {
                self.return_from_saved_health_logs();
            }
            Action::Back
                if (browser.timers.is_some() || browser.inspection.is_some())
                    && browser.action_review.is_some() =>
            {
                browser.action_review = None;
            }
            Action::Back
                if !browser.process_details_root()
                    && let Some(inspection) = &mut browser.inspection =>
            {
                if inspection.showing_details() {
                    browser.inspection = browser.inspection_path.pop();
                } else if !inspection.close_image_consumers() {
                    inspection.back_to_details();
                }
                browser.pending = None;
            }
            Action::OpenContainerRestartPolicy(visit)
                if !browser.pending() && browser.action_review.is_none() =>
            {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.open_container_restart_policy(&visit);
                }
            }
            Action::OpenContainerHealthChecks(visit)
                if !browser.pending() && browser.action_review.is_none() =>
            {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.open_container_health_checks(&visit);
                }
            }
            Action::SelectContainerHealthCheck(choice) if !browser.pending() => {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.select_container_health_check(&choice);
                }
            }
            Action::OpenContainerEvents(visit, ticket)
                if !browser.pending() && browser.action_review.is_none() =>
            {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.open_container_events(&visit, &ticket);
                }
            }
            Action::ChooseContainerEvent(choice) if browser.can_open_inspection_logs() => {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.choose_container_event(&choice);
                }
            }
            Action::ContainerEventsWindow(visit, window) if !browser.pending() => {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.select_container_events_window(&visit, window);
                }
            }
            Action::OpenContainerProcesses(visit)
                if !browser.pending() && browser.action_review.is_none() =>
            {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.open_container_processes(&visit);
                }
            }
            Action::OpenContainerFilesystemChanges(visit)
                if !browser.pending() && browser.action_review.is_none() =>
            {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.open_container_filesystem_changes(&visit);
                }
            }
            Action::ContainerFilesystemChanges(visit, edit) => {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.edit_container_filesystem_changes(&visit, edit);
                }
            }
            Action::ContainerProcesses(visit, edit) => {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.edit_container_processes(&visit, edit);
                }
            }
            Action::OpenContainerNetwork(visit, id)
                if !browser.pending() && browser.action_review.is_none() =>
            {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.open_container_network(&visit, id);
                }
            }
            Action::ContainerNetwork(visit, edit) => browser.container_network(&visit, edit),
            Action::OpenContainerVolume(visit, name)
                if !browser.pending() && browser.action_review.is_none() =>
            {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.open_container_volume(&visit, name);
                }
            }
            Action::ContainerConsumers(visit, edit) => {
                browser.container_consumers(&visit, edit);
            }
            Action::OpenContainerImage(visit, id)
                if !browser.pending() && browser.action_review.is_none() =>
            {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.open_container_image(&visit, id);
                }
            }
            Action::OpenImageConsumers(visit)
                if !browser.pending() && browser.action_review.is_none() =>
            {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.open_image_consumers(&visit);
                } else if let Some(disk_usage) = &mut browser.docker_disk_usage {
                    disk_usage.open_image_consumers(&visit);
                } else if let Some(catalog) = &mut browser.docker_catalog {
                    catalog.open_image_consumers(&visit);
                }
            }
            Action::EditContainerRestartPolicy(visit, edit)
                if !browser.pending() && browser.action_review.is_none() =>
            {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.edit_container_restart_policy(&visit, edit);
                }
            }
            Action::Back if let Some(timers) = &mut browser.timers => {
                if !timers.close_details() {
                    if let Some(previous) = browser.return_browser.take() {
                        self.health.inventory = Some(*previous);
                        return;
                    }
                    browser.timers = None;
                }
                browser.pending = None;
            }
            Action::Back if browser.return_browser.is_some() => {
                self.health.inventory = browser.return_browser.take().map(|browser| *browser);
            }
            Action::Back if let Some(disk_usage) = &mut browser.docker_disk_usage => {
                if !disk_usage.close_subview() {
                    browser.docker_disk_usage = None;
                    browser.visit = Arc::new(());
                }
                browser.pending = None;
            }
            Action::Back if browser.docker_usage_ranking.is_some() => {
                browser.docker_usage_ranking = None;
                browser.pending = None;
                browser.visit = Arc::new(());
            }
            Action::Back if let Some(catalog) = &mut browser.docker_catalog => {
                if !catalog.close_details() {
                    browser.docker_catalog = None;
                    browser.visit = Arc::new(());
                }
                browser.pending = None;
            }
            Action::Back if browser.docker_activity.is_some() => {
                browser.docker_activity = None;
                browser.pending = None;
                browser.visit = Arc::new(());
            }
            Action::Back if browser.compose_configuration.is_some() => {
                browser.compose_configuration = None;
                browser.pending = None;
                browser.visit = Arc::new(());
            }
            Action::Back if let Some(dependencies) = &mut browser.compose_dependencies => {
                if !dependencies.close_replicas() {
                    browser.compose_dependencies = None;
                    browser.visit = Arc::new(());
                }
                browser.pending = None;
            }
            Action::Back if !browser.listing() && !browser.direct => {
                browser.return_to_listing();
            }
            Action::Back if browser.compose_projects.is_some() => browser.leave_compose_view(),
            Action::Back => {
                if let Some(origin) = browser.triage_return.take() {
                    self.return_from_triage_journal(origin);
                } else if self.health.command_logs.is_some() {
                    self.close_health();
                } else if !self.return_from_saved_health_logs() {
                    self.health.inventory = None;
                    self.health.refresh_live_sample();
                }
            }
            Action::Refresh if browser.can_refresh() => {
                if let Some(inspection) = &mut browser.inspection {
                    inspection.refresh();
                    return;
                }
                if let Some(timers) = &mut browser.timers {
                    browser.action_review = None;
                    timers.refresh();
                    return;
                }
                if let Some(disk_usage) = &mut browser.docker_disk_usage {
                    disk_usage.refresh();
                    return;
                }
                if let Some(usage) = &mut browser.docker_usage_ranking {
                    usage.refresh();
                    return;
                }
                if let Some(catalog) = &mut browser.docker_catalog {
                    catalog.refresh();
                    return;
                }
                if let Some(activity) = &mut browser.docker_activity {
                    activity.refresh();
                    return;
                }
                if let Some(configuration) = &mut browser.compose_configuration {
                    configuration.refresh();
                    return;
                }
                if let Some(dependencies) = &mut browser.compose_dependencies {
                    dependencies.refresh();
                    return;
                }
                if let Some(log) = browser.log.as_mut() {
                    log.pause_follow();
                }
                browser.inventory_refresh.retry();
                browser.started = false;
                browser.action_review = None;
            }
            Action::CopyServiceTable(visit, revision) if self.health.connection.is_some() => {
                browser.copy_service_table(&visit, &revision);
            }
            Action::Filter(..)
            | Action::ServiceStatus(..)
            | Action::ServiceComparison(..)
            | Action::ServiceOrder(..)
            | Action::Page(..) => {
                browser.edit_listing(action, &mut self.health.inventory_preferences);
            }
            Action::OpenComposeConfiguration(visit)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && let Some(project) = browser.compose_project_panel_source() =>
            {
                browser.compose_configuration =
                    Some(compose_configuration::Panel::new(project.to_owned()));
                browser.visit = Arc::new(());
            }
            Action::OpenComposeDependencies(visit)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.listing()
                    && browser.inspection.is_none()
                    && !browser.pending()
                    && browser.shows_compose_services()
                    && let Some(project) = browser.compose_project() =>
            {
                browser.compose_dependencies =
                    Some(compose_dependencies::Panel::new(project.to_owned()));
                browser.visit = Arc::new(());
            }
            Action::ComposeDependencies(visit, edit) if browser.inspection.is_none() => {
                let pending = browser.pending();
                if let Some(dependencies) = &mut browser.compose_dependencies
                    && let Some((id, name)) = dependencies.edit(&visit, edit, pending)
                {
                    browser.inspect_peer(id, name);
                }
            }
            Action::OpenComposeResources(visit)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && let Some(project) = browser.compose_project_panel_source() =>
            {
                browser.docker_catalog = Some(docker_catalog::Panel::from_compose_project(
                    project.to_owned(),
                ));
                browser.visit = Arc::new(());
            }
            Action::ComposeConfigurationPage(visit, page)
                if let Some(configuration) = &mut browser.compose_configuration
                    && Arc::ptr_eq(&visit, &configuration.visit) =>
            {
                configuration.set_page(page);
            }
            Action::ComposeProjects(visit, action)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.kind == Kind::Docker
                    && browser.listing()
                    && browser.inspection.is_none()
                    && browser.action_review.is_none() =>
            {
                browser.edit_compose_projects(action);
            }
            Action::OpenDockerDiskUsage(visit)
                if Arc::ptr_eq(&visit, &browser.visit) && browser.can_open_docker_views() =>
            {
                browser.docker_disk_usage = Some(docker_disk_usage::Panel::new());
                browser.visit = Arc::new(());
            }
            Action::OpenDockerCatalog(visit, kind)
                if Arc::ptr_eq(&visit, &browser.visit) && browser.can_open_docker_views() =>
            {
                browser.docker_catalog = Some(docker_catalog::Panel::new(kind));
                browser.visit = Arc::new(());
            }
            Action::OpenDockerUsageRanking(visit)
                if Arc::ptr_eq(&visit, &browser.visit) && browser.can_compare_docker_usage() =>
            {
                let subjects = browser
                    .matches
                    .iter()
                    .take(CONTAINER_USAGE_LIMIT + 1)
                    .filter_map(|&index| {
                        let row = &browser.rows[index];
                        let InventoryTarget::Container(id) = &row.target else {
                            return None;
                        };
                        Some((id.clone(), row.name.clone()))
                    })
                    .collect();
                browser.docker_usage_ranking = Some(docker_usage_ranking::Panel::new(subjects));
                browser.visit = Arc::new(());
            }
            Action::SortDockerUsage(visit, index)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.inspection.is_none()
                    && let Some(usage) = &mut browser.docker_usage_ranking =>
            {
                usage.set_sort(index);
            }
            Action::MonitorDockerUsage(visit, enabled)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.inspection.is_none()
                    && let Some(usage) = &mut browser.docker_usage_ranking =>
            {
                usage.monitor(enabled);
                if !enabled && browser.reading_docker_usage() {
                    browser.pending = None;
                }
            }
            Action::DockerCatalog(visit, edit)
                if browser.inspection.is_none()
                    && let Some(catalog) = &mut browser.docker_catalog =>
            {
                catalog.edit(&visit, edit, browser.pending.is_some());
            }
            Action::OpenDockerActivity(visit)
                if Arc::ptr_eq(&visit, &browser.visit) && browser.can_open_docker_views() =>
            {
                browser.docker_activity = Some(docker_activity::History::new(None));
                browser.visit = Arc::new(());
            }
            Action::OpenComposeActivity(visit)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.listing()
                    && browser.inspection.is_none()
                    && !browser.pending()
                    && !browser.shows_compose_services()
                    && let Some(project) = browser.compose_project()
                    && let Some(scope) =
                        ComposeActivityScope::new(project, browser.compose_service()) =>
            {
                browser.docker_activity = Some(docker_activity::History::new(Some(scope)));
                browser.visit = Arc::new(());
            }
            Action::DockerActivity(visit, edit)
                if browser.inspection.is_none()
                    && browser.docker_catalog.is_none()
                    && let Some(activity) = &mut browser.docker_activity =>
            {
                if let Some((resource, name)) =
                    activity.edit(&visit, edit, browser.pending.is_some())
                {
                    use docker_catalog::Id;
                    let id = match resource {
                        DockerEventResource::Container(id) => {
                            browser.inspect_peer(id, name);
                            return;
                        }
                        DockerEventResource::Network(id) => Id::Network(id),
                        DockerEventResource::Image(id) => Id::Image(id),
                        DockerEventResource::CurrentVolume(name) => Id::Volume(name),
                    };
                    browser.docker_catalog = Some(docker_catalog::Panel::from_activity(id, name));
                }
            }
            Action::DockerDiskUsage(visit, edit)
                if browser.inspection.is_none()
                    && let Some(disk_usage) = &mut browser.docker_disk_usage =>
            {
                if let Some((id, name)) = disk_usage.edit(&visit, edit, browser.pending.is_some()) {
                    browser.inspection = Some(inspection::Inspection::new(
                        InventoryTarget::Container(id),
                        name,
                    ));
                }
            }
            Action::OpenComposeLogs(visit, project)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.kind == Kind::Docker
                    && browser.listing()
                    && browser.inspection.is_none()
                    && browser.action_review.is_none()
                    && !browser.pending() =>
            {
                browser.open_compose_logs(project);
            }
            Action::Log(visit, target)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.inspection.is_none()
                    && browser.timers.is_none()
                    && browser.listing()
                    && !browser.shows_compose_index()
                    && !browser.shows_compose_services()
                    && !browser.pending()
                    && target.available() =>
            {
                if let Some(row) = browser
                    .rows
                    .iter()
                    .find(|row| row.target == target && browser.includes_row(row))
                {
                    browser.select_target_log(target, row.name.clone());
                }
            }
            Action::Inspect(visit, target)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.inspection.is_none()
                    && browser.timers.is_none()
                    && browser.action_review.is_none()
                    && !browser.hides_target_inspector()
                    && browser.can_inspect_target()
                    && !browser.lists_journal_services()
                    && !browser.shows_compose_index()
                    && !browser.shows_compose_services()
                    && target.available() =>
            {
                let name = if let Some(usage) = &browser.docker_usage_ranking {
                    match &target {
                        InventoryTarget::Container(id) => usage.name(id),
                        InventoryTarget::Service(_) => None,
                    }
                } else if browser.listing() {
                    browser
                        .rows
                        .iter()
                        .find(|row| row.target == target && browser.includes_row(row))
                        .map(|row| row.name.as_str())
                } else {
                    browser
                        .selected
                        .as_ref()
                        .and_then(|(source, name)| match source {
                            LogSource::Target(selected, _) if selected == &target => {
                                Some(name.as_str())
                            }
                            _ => None,
                        })
                };
                if let Some(name) = name {
                    let inspection = inspection::Inspection::new(target, name.to_owned());
                    if browser.reading_docker_usage() {
                        browser.pending = None;
                    }
                    browser.inspection = Some(inspection);
                }
            }
            Action::ToggleInspectionBaseline(ticket)
                if !matches!(&browser.pending, Some(p) if matches!(p.request, Request::Inspect(_)))
                    && let Some(inspection) = &mut browser.inspection =>
            {
                inspection.toggle_baseline(&ticket);
            }
            Action::MonitorContainerUsage(visit, enabled)
                if let Some(inspection) = &mut browser.inspection
                    && Arc::ptr_eq(&inspection.visit, &visit) =>
            {
                inspection.monitor_usage(enabled);
                if !enabled
                    && matches!(&browser.pending, Some(pending) if matches!(pending.request, Request::ContainerUsage(_)))
                {
                    browser.pending = None;
                }
            }
            Action::HostJournal(visit, scope)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.listing()
                    && browser.inspection.is_none()
                    && browser.timers.is_none()
                    && browser.kind == Kind::Systemd =>
            {
                browser.select_log(
                    LogSource::Host(
                        scope,
                        JournalFilter {
                            boot: browser.start_boot.clone(),
                            ..JournalFilter::default()
                        },
                    ),
                    scope.label().into(),
                );
            }
            Action::ServiceListing(visit, journal)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.listing()
                    && browser.interval_services.is_some()
                    && browser.inspection.is_none()
                    && !browser.pending()
                    && journal != browser.lists_journal_services() =>
            {
                browser.interval_services = Some(if journal {
                    IntervalServices::Journal(None)
                } else {
                    IntervalServices::Current
                });
                browser.visit = Arc::new(());
                browser.rows.clear();
                browser.update_matches();
                browser.list_loaded = false;
                browser.inventory_refresh.retry();
                browser.started = false;
                browser.error = None;
            }
            Action::OpenTimers(visit)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.kind == Kind::Systemd
                    && browser.listing()
                    && browser.start_range.is_none()
                    && browser.inspection.is_none()
                    && browser.timers.is_none()
                    && !browser.pending() =>
            {
                browser.timers = Some(timers::Picker::new());
            }
            Action::TimerList(visit, action)
                if let Some(timers) = &mut browser.timers
                    && Arc::ptr_eq(&timers.visit, &visit) =>
            {
                timers.update(action, browser.pending.is_some());
            }
            Action::TimerCalendar(visit, action)
                if !browser.pending()
                    && browser.action_review.is_none()
                    && let Some(timers) = &mut browser.timers =>
            {
                timers.update_calendar(&visit, action);
            }
            Action::InspectMainProcess(visit, process)
                if !browser.pending()
                    && let Some(inspection) = &mut browser.inspection
                    && Arc::ptr_eq(&inspection.visit, &visit) =>
            {
                inspection.open_main_process(process);
            }
            Action::OpenServiceRuns(visit)
                if !browser.pending()
                    && let Some(inspection) = &mut browser.inspection
                    && Arc::ptr_eq(&inspection.visit, &visit) =>
            {
                inspection.open_service_runs();
            }
            Action::EditServiceRunComparison(visit, change)
                if !browser.pending()
                    && let Some(inspection) = &mut browser.inspection =>
            {
                inspection.edit_service_run_comparison(&visit, change);
            }
            Action::OpenServiceDependencies(visit)
                if !browser.pending()
                    && let Some(inspection) = &mut browser.inspection
                    && Arc::ptr_eq(&inspection.visit, &visit) =>
            {
                inspection.open_service_dependencies();
            }
            Action::ServiceDependencies(visit, action) => {
                browser.service_dependencies(&visit, action);
            }
            Action::JournalSeverity(visit, severity)
                if Arc::ptr_eq(&visit, &browser.visit) && browser.can_filter_journal() =>
            {
                browser.change_journal_filter(|filter| filter.severity = severity);
            }
            Action::JournalBoots(visit, action)
                if Arc::ptr_eq(&visit, &browser.visit) && browser.host_journal().is_some() =>
            {
                match action {
                    boots::Action::Expand(open) => {
                        let waiting = browser.requesting_boots();
                        browser.boots.expand(open, waiting);
                    }
                    boots::Action::Refresh if browser.can_refresh() => {
                        browser.boots.requested = true
                    }
                    boots::Action::Select(id)
                        if browser.can_refresh()
                            && id.as_ref().is_none_or(|id| browser.boots.contains(id)) =>
                    {
                        browser.change_journal_filter(|filter| filter.boot = id);
                    }
                    _ => {}
                }
            }
            Action::RelatedJournal(visit, scope) => browser.open_related_journal(&visit, scope),
            Action::History(visit, action)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && !browser.listing()
                    && !browser.pending()
                    && browser.action_review.is_none() =>
            {
                if matches!(&action, history::Action::Open(_))
                    && let Some(log) = &mut browser.log
                {
                    log.pause_follow();
                }
                if browser.history.update(action) {
                    browser.started = false;
                    browser.error = None;
                }
            }
            Action::Document(visit, mut action) => {
                if let log::Action::PopOut(title) = &mut action
                    && let Some((source, name)) = &browser.selected
                    && !matches!(source, LogSource::Host(..))
                {
                    // The detached window should remain identifiable after the
                    // Health drawer moves to a different service or container.
                    let name = w11term::diagnostic_text::approval_text_preview(name, 160);
                    if !name.is_empty() {
                        title.push_str(" · ");
                        title.push_str(&name);
                    }
                    if let Some(ProcessSource { pid, .. }) = browser.process {
                        title.push_str(&format!(" · PID {pid}"));
                    }
                }
                if let Some(log) = browser.log.as_mut() {
                    log.update(&visit, action, ctx);
                }
            }
            Action::SaveOomEvidence(_)
            | Action::FollowDockerActivity(_)
            | Action::OpenContainerShell(_)
            | Action::SaveDockerUsageSnapshot(_)
            | Action::SaveContainerFile(..) => (),
            Action::Finished(ticket, result) => {
                let Some(pending) = browser.finish_request(&ticket, result.is_ok()) else {
                    return;
                };
                if let Some(inspection) = &mut browser.inspection {
                    inspection.finish(&pending.request, result);
                    return;
                }
                if let Some(timers) = &mut browser.timers {
                    timers.finish(&pending.request, result);
                    return;
                }
                if let Some(disk_usage) = &mut browser.docker_disk_usage {
                    disk_usage.finish(&pending.request, result);
                    return;
                }
                if let Some(usage) = &mut browser.docker_usage_ranking {
                    usage.finish(result);
                    return;
                }
                if let Some(catalog) = &mut browser.docker_catalog {
                    catalog.finish(&pending.request, result);
                    return;
                }
                if let Some(activity) = &mut browser.docker_activity {
                    activity.finish(&pending.request, result);
                    return;
                }
                if let Some(configuration) = &mut browser.compose_configuration {
                    configuration.finish(result);
                    return;
                }
                if let Some(dependencies) = &mut browser.compose_dependencies {
                    dependencies.finish(result);
                    return;
                }
                if matches!(pending.request, Request::JournalBoots) {
                    match result {
                        Ok(Data::JournalBoots(boots)) => browser.boots.replace(boots),
                        Err(error) => browser.boots.error = Some(error),
                        _ => {}
                    }
                    return;
                }
                browser.error = None;
                let resume_follow = std::mem::take(&mut browser.resume_follow_on_load);
                match result {
                    Ok(Data::List(rows)) => browser.set_rows(rows),
                    Ok(Data::JournalServices(services)) => {
                        browser.set_rows(
                            services
                                .units
                                .into_iter()
                                .map(|unit| Row {
                                    service: None,
                                    container_state: Default::default(),
                                    service_status: ServiceStatus::default(),
                                    started_us: None,
                                    name: unit.name().into(),
                                    target: InventoryTarget::Service(unit),
                                    status: String::new(),
                                    description: String::new(),
                                    compose: None,
                                })
                                .collect(),
                        );
                        browser.interval_services =
                            Some(IntervalServices::Journal(Some(JournalScan {
                                entries: services.scanned,
                                capped: services.capped,
                            })));
                    }
                    Ok(Data::Log(capture, range, filter, failures)) => {
                        browser.history.loaded = range;
                        browser.loaded_filter = filter;
                        browser.compose_log_failures = failures;
                        capture.install(&mut browser.log);
                        if resume_follow && let Some(log) = &browser.log {
                            // Resume only when reconcile_inventory can run with the live view visible.
                            browser.deferred_follow = Some(log.visit());
                        }
                    }
                    Ok(Data::ProcessService(unit)) => {
                        let name = unit.name().to_owned();
                        let target = InventoryTarget::Service(unit);
                        if browser
                            .process
                            .is_some_and(|source| source.destination == ProcessDestination::Details)
                        {
                            browser.inspection = Some(inspection::Inspection::new(target, name));
                        } else {
                            browser.select_target_log(target, name);
                        }
                    }
                    Err(error) => browser.error = Some(error),
                    Ok(
                        Data::JournalBoots(_)
                        | Data::Timers(_)
                        | Data::TimerDetails(_)
                        | Data::CalendarOccurrences(_)
                        | Data::DockerDiskUsage(_)
                        | Data::DockerNetworks(_)
                        | Data::DockerVolumes(_)
                        | Data::DockerImages(_)
                        | Data::DockerActivity(_)
                        | Data::DockerContainerDiskUsage(_)
                        | Data::DockerImageDiskUsage(_)
                        | Data::DockerVolumeDiskUsage(_)
                        | Data::DockerBuildCacheDiskUsage(_)
                        | Data::ComposeConfiguration(_)
                        | Data::ComposeDependencies(_)
                        | Data::ComposeResources(_)
                        | Data::Details(_)
                        | Data::ContainerUsage(_)
                        | Data::ContainerUsageSnapshot(_)
                        | Data::ContainerHealthChecks(_)
                        | Data::ContainerEvents(_)
                        | Data::ContainerFilesystemChanges(_)
                        | Data::ContainerProcesses(_)
                        | Data::ContainerNetwork(_)
                        | Data::ContainerVolume(_)
                        | Data::ContainerImage(_)
                        | Data::ImageConsumers(_)
                        | Data::MainProcess(_)
                        | Data::ServiceRuns(_)
                        | Data::ServiceDependencies(_),
                    ) => {}
                }
            }
            _ => {}
        }
    }

    fn compare_service_runs(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        use anyhow::Context;
        use w11term::ssh::health::log_snapshot::comparison::CaptureSource;

        let Some(selection) = self
            .health
            .inventory
            .as_ref()
            .filter(|browser| !browser.pending())
            .and_then(|browser| browser.inspection.as_ref())
            .and_then(|inspection| inspection.service_run_comparison(visit))
        else {
            return;
        };
        let targets = (|| {
            let connection = self
                .health
                .connection
                .context("The service SSH connection closed")?;
            let session = self
                .health_log_session()
                .filter(|session| session.pane_id == connection.pane)
                .context("The service SSH pane is no longer active")?;
            let before = session.health_target(connection.generation)?;
            let after = match selection.peer {
                Some(peer) => self.service_run_peer_target(peer)?,
                None => session.health_target(connection.generation)?,
            };
            Ok([before, after])
        })();
        if let Some(log) = self
            .health
            .inventory
            .as_mut()
            .and_then(|browser| browser.log.as_mut())
        {
            log.pause_follow();
        }
        self.compare_health_logs(
            log_comparison::Origin::ServiceRuns,
            targets,
            selection
                .runs
                .map(|(unit, invocation, range)| CaptureSource::ServiceRun {
                    unit,
                    invocation,
                    severity: selection.severity,
                    range,
                }),
            None,
            ctx,
        );
    }

    fn open_service_journal(&mut self, visit: &Arc<()>, journal: ServiceJournal) {
        let Some(parent) = self.health.inventory.as_ref().filter(|browser| {
            !browser.pending() && browser.action_review.is_none() && !browser.invocation_journal()
        }) else {
            return;
        };
        let Some(inspection) = parent
            .inspection
            .as_ref()
            .filter(|inspection| Arc::ptr_eq(&inspection.visit, visit))
        else {
            return;
        };
        // Recheck the exact scope at click time. A stale invocation action
        // must never broaden its query to all service runs.
        let (source, name, event) = match journal {
            ServiceJournal::Invocation(id) => {
                let Some(unit) = inspection.invocation_unit(&id) else {
                    return;
                };
                (
                    LogSource::Invocation(unit.clone(), id, JournalFilter::default()),
                    unit.name().to_owned(),
                    None,
                )
            }
            ServiceJournal::Recent(unit) => {
                if !parent.offers_recent_journal()
                    || inspection.recent_journal_unit() != Some(&unit)
                {
                    return;
                }
                let name = unit.name().to_owned();
                (
                    LogSource::Target(InventoryTarget::Service(unit), JournalFilter::default()),
                    name,
                    None,
                )
            }
            ServiceJournal::Event(choice) => {
                let Some((source, name, event)) = inspection
                    .current_service()
                    .and_then(|details| choice.resolve(details))
                else {
                    return;
                };
                (source, name, Some(event))
            }
        };
        let return_label = if inspection.showing_service_runs() {
            "Back to service runs"
        } else {
            "Back to service details"
        };
        self.open_log_from_inspection(Browser::direct_journal(source, name, return_label, event));
    }

    fn open_container_usage_logs(
        &mut self,
        visit: &Arc<()>,
        metric: container_details::UsageMetric,
    ) {
        let Some((id, name, event)) = self
            .health
            .inventory
            .as_ref()
            .filter(|browser| browser.can_open_inspection_logs())
            .and_then(|browser| {
                browser
                    .inspection
                    .as_ref()?
                    .container_usage_log_target(visit, metric)
            })
        else {
            return;
        };
        self.open_log_from_inspection(Browser::historical_container_log(
            id,
            name,
            event,
            "Back to container details",
        ));
    }

    fn open_log_from_inspection(&mut self, mut browser: Browser) {
        let Some(mut parent) = self.health.inventory.take() else {
            return;
        };
        parent.pending = None;
        if let Some(log) = &mut parent.log {
            log.pause_follow();
        }
        browser.return_browser = Some(Box::new(parent));
        self.health.inventory = Some(browser);
    }

    fn open_health_unit_file(&mut self, visit: &Arc<()>, path: &str, ctx: &ComponentContext<Self>) {
        let Some(source) = self
            .health
            .connection
            .filter(|&source| self.can_reveal_health_path(source))
        else {
            return;
        };
        let location = self
            .health
            .inventory
            .as_ref()
            .filter(|browser| !browser.pending() && browser.action_review.is_none())
            .and_then(|browser| {
                browser
                    .inspection
                    .as_ref()
                    .filter(|inspection| Arc::ptr_eq(&inspection.visit, visit))
                    .and_then(|inspection| inspection.configuration_location(path))
                    .or_else(|| browser.timers.as_ref()?.configuration_location(visit, path))
            });
        if let Some((directory, name)) = location {
            let action = FileAction::RevealPreview(
                source.pane,
                source.generation,
                directory.into(),
                name.into(),
                crate::app::file_drawer::PreviewKind::Text(None),
            );
            self.show_files_from_health(source, action, ctx);
        }
    }

    fn open_main_process_directory(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        let source = self
            .health
            .connection
            .filter(|&source| self.can_reveal_health_path(source));
        let directory = self
            .health
            .inventory
            .as_ref()
            .and_then(|browser| browser.main_process_directory(visit));
        if let (Some(source), Some(directory)) = (source, directory) {
            let action = FileAction::Reveal(source.pane, source.generation, directory.into(), None);
            self.show_process_files(source, visit, process_tools::Row::Directory, action, ctx);
        }
    }

    fn open_compose_location(
        &mut self,
        visit: &Arc<()>,
        location: compose_configuration::Location,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(source) = self
            .health
            .connection
            .filter(|&source| self.health.open && self.can_reveal_health_path(source))
        else {
            return;
        };
        let location = self
            .health
            .inventory
            .as_ref()
            .filter(|browser| !browser.pending())
            .and_then(|browser| browser.compose_configuration.as_ref())
            .and_then(|configuration| configuration.location(visit, location));
        let Some((directory, file)) = location else {
            return;
        };
        let action = if let Some(file) = file {
            FileAction::RevealPreview(
                source.pane,
                source.generation,
                directory,
                file,
                crate::app::file_drawer::PreviewKind::Text(None),
            )
        } else {
            FileAction::Reveal(source.pane, source.generation, directory, None)
        };
        self.show_files_from_health(source, action, ctx);
    }

    fn follow_health_log(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        let Some((browser, connection)) = self
            .health
            .inventory
            .as_ref()
            .zip(self.health.connection)
            .filter(|(browser, _)| browser.permits_follow())
        else {
            return;
        };
        let Some((source, document)) = browser.selected.as_ref().zip(browser.log.as_ref()) else {
            return;
        };
        if !document.can_follow(visit) {
            return;
        }
        let result = self
            .health_log_session()
            .filter(|session| session.pane_id == connection.pane)
            .context("The selected SSH pane changed")
            .and_then(|session| session.health_target(connection.generation))
            .and_then(|target| source.0.follow(target));
        let browser = self.health.inventory.as_mut().unwrap();
        match result {
            Ok(stream) => {
                browser.error = None;
                browser.log.as_mut().unwrap().start_follow(stream, ctx);
            }
            Err(error) => browser.error = Some(format!("{error:#}")),
        }
    }

    fn follow_docker_activity(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        let Some((browser, connection)) =
            self.health.inventory.as_ref().zip(self.health.connection)
        else {
            return;
        };
        let Some((window, scope)) = browser
            .docker_activity
            .as_ref()
            .filter(|_| browser.inspection.is_none() && browser.docker_catalog.is_none())
            .and_then(|activity| {
                activity
                    .follow_window(visit, browser.pending())
                    .map(|window| (window, activity.scope()))
            })
        else {
            return;
        };
        let result = self
            .health_log_session()
            .filter(|session| session.pane_id == connection.pane)
            .context("The selected SSH pane changed")
            .and_then(|session| session.health_target(connection.generation))
            .map(|target| target.follow_activity(window, scope));
        if let Some(activity) = self
            .health
            .inventory
            .as_mut()
            .and_then(|browser| browser.docker_activity.as_mut())
        {
            activity.start_follow(result, ctx);
        }
    }

    pub(super) fn reconcile_inventory(
        &mut self,
        connection: Connection,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(visit) = self
            .health
            .inventory
            .as_mut()
            .and_then(|browser| browser.deferred_follow.take())
        {
            self.follow_health_log(&visit, ctx);
        }
        let Some(browser) = &mut self.health.inventory else {
            return;
        };
        let matched_line = browser.log.as_mut().and_then(|log| log.poll_follow(ctx));
        let matched_activity = browser
            .docker_activity
            .as_mut()
            .is_some_and(docker_activity::History::poll_follow);
        let request = browser.next_request();
        if (matched_line.is_some() || matched_activity)
            && let Some(session) = self.health_log_session()
            && session.pane_id == connection.pane
            && session.health_connection_generation() == Some(connection.generation)
        {
            if let Some(line) = matched_line {
                session.events.record_log_match(
                    connection.generation,
                    w11term::events::LogMatchSource::Health,
                    line,
                );
            }
            if matched_activity {
                session
                    .events
                    .record_docker_activity_match(connection.generation);
            }
        }
        let Some(request) = request else {
            return;
        };
        let target = match &request {
            Request::PeerServiceRuns(peer, _) | Request::PeerServices(peer) => {
                self.service_run_peer_target(*peer)
            }
            _ => self
                .health_log_session()
                .context("The SSH pane is closed")
                .and_then(|session| session.health_target(connection.generation)),
        };
        let browser = self.health.inventory.as_mut().unwrap();
        let refresh = browser.inventory_refresh_ticket(&request);
        let loading_boots = matches!(request, Request::JournalBoots);
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                if let Some(refresh) = &refresh {
                    browser.inventory_refresh.finish(refresh, false);
                }
                if let Some(inspection) = &mut browser.inspection {
                    inspection.finish(&request, Err(error.to_string()));
                } else if let Some(timers) = &mut browser.timers {
                    timers.finish(&request, Err(error.to_string()));
                } else if let Some(disk_usage) = &mut browser.docker_disk_usage {
                    disk_usage.finish(&request, Err(error.to_string()));
                } else if let Some(usage) = &mut browser.docker_usage_ranking {
                    usage.finish(Err(error.to_string()));
                } else if let Some(catalog) = &mut browser.docker_catalog {
                    catalog.finish(&request, Err(error.to_string()));
                } else if let Some(activity) = &mut browser.docker_activity {
                    activity.finish(&request, Err(error.to_string()));
                } else if let Some(configuration) = &mut browser.compose_configuration {
                    configuration.finish(Err(error.to_string()));
                } else if let Some(dependencies) = &mut browser.compose_dependencies {
                    dependencies.finish(Err(error.to_string()));
                } else if loading_boots {
                    browser.boots.error = Some(error.to_string());
                } else {
                    browser.resume_follow_on_load = false;
                    browser.error = Some(error.to_string());
                }
                return;
            }
        };
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        browser.pending = Some(Pending {
            ticket: ticket.clone(),
            _cancel: cancel,
            request: request.clone(),
            refresh,
        });
        if let Some(timers) = &mut browser.timers {
            timers.clear_error();
        } else if let Some(disk_usage) = &mut browser.docker_disk_usage {
            disk_usage.clear_error();
        } else if loading_boots {
            browser.boots.error = None;
        } else {
            browser.error = None;
        }
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("SSH inventory worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let response = request.run(target, canceled);
                message(Action::Finished(
                    ticket,
                    response.map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }
}
