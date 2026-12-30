//! Inventory searches stay local, including explicit identity filters.
use super::{Kind, Row};

use w11term::ssh::health::ContainerFilter;

pub(super) enum Filter<'a> {
    Services {
        units: Vec<&'a str>,
        words: Vec<String>,
    },
    Docker(ContainerFilter<'a>),
}

impl<'a> Filter<'a> {
    pub(super) fn new(kind: Kind, query: &'a str) -> Self {
        if kind == Kind::Docker {
            return Self::Docker(ContainerFilter::new(query));
        }
        let mut units = Vec::new();
        let mut words = Vec::new();
        for term in query.split_whitespace() {
            if let Some(unit) = term.strip_prefix("unit:") {
                units.push(unit);
            } else {
                words.push(term.to_lowercase());
            }
        }
        Self::Services { units, words }
    }

    pub(super) fn matches(&self, row: &Row) -> bool {
        match self {
            Self::Services { units, words } => {
                units.iter().all(|unit| row.target.id() == *unit) && row.matches_terms(words)
            }
            Self::Docker(filter) => filter.matches(
                &row.name,
                row.target.id(),
                &row.container_state,
                &row.status,
                &row.description,
                row.compose.as_ref().map(|c| c.project.as_str()),
            ),
        }
    }

    pub(super) fn matches_timer(&self, timer: &super::SystemdTimer) -> bool {
        let Self::Services { units, words } = self else {
            return false;
        };
        units.iter().all(|unit| timer.name == *unit)
            && words.iter().all(|word| {
                timer.name.to_ascii_lowercase().contains(word)
                    || timer
                        .installed
                        .as_ref()
                        .is_some_and(|state| state.contains(word))
                    || timer
                        .activates
                        .iter()
                        .any(|item| item.name.to_ascii_lowercase().contains(word))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Browser, ContainerId, InventoryTarget, ServiceStatus, ServiceUnit};
    use super::*;

    fn row(name: &str, target: InventoryTarget) -> Row {
        Row {
            service: None,
            container_state: Default::default(),
            service_status: ServiceStatus::default(),
            started_us: None,
            target,
            name: name.into(),
            status: "Running".into(),
            description: "worker@blue.service image:latest".into(),
            compose: None,
        }
    }

    fn service(name: &str) -> Row {
        row(
            name,
            InventoryTarget::Service(ServiceUnit::parse_instance(name).unwrap()),
        )
    }

    fn container(name: &str, prefix: &str) -> Row {
        let id = ContainerId::parse(format!("{prefix:0<64}")).unwrap();
        row(name, InventoryTarget::Container(id))
    }

    #[test]
    fn timer_identity_is_exact_and_can_be_combined_with_a_state() {
        let timer = super::super::SystemdTimer {
            name: "Backup@Blue.timer".into(),
            listed_by_manager: false,
            installed: Some("disabled".into()),
            next: None,
            last: None,
            activates: Vec::new(),
        };
        for (query, matches) in [
            ("backup", true),
            ("unit:Backup@Blue.timer DISABLED", true),
            ("unit:Backup@Blue.timer enabled", false),
            ("unit:backup@Blue.timer", false),
            ("unit:Blue.timer", false),
            ("unit:", false),
        ] {
            assert_eq!(
                Filter::new(Kind::Systemd, query).matches_timer(&timer),
                matches,
                "{query}"
            );
        }
    }

    #[test]
    fn exact_unit_ignores_description_case_variants_and_prefixes_across_refresh() {
        let mut browser = Browser::new(Kind::Systemd);
        browser.query = "unit:worker@blue.service RUNNING".into();
        browser.set_rows(vec![
            service("old-worker@blue.service"),
            service("worker@blue.service"),
            service("Worker@blue.service"),
            service("other.service"),
        ]);
        assert_eq!(browser.matches, [1]);
        browser.set_rows(vec![service("other.service")]);
        assert!(browser.matches.is_empty());
        browser.query = "Worker@Blue".into();
        browser.update_matches();
        assert_eq!(browser.matches, [0]);
    }

    #[test]
    fn selected_unit_resets_status_and_page_but_preserves_sort_and_visit() {
        use super::super::ServiceOrder;
        use std::sync::Arc;
        let mut browser = Browser::new(Kind::Systemd);
        let visit = browser.visit.clone();
        let ticket = browser.filter_ticket.clone();
        browser.service_status = ServiceStatus::Running;
        browser.service_order = ServiceOrder::Recent;
        let mut stopped = service("worker.service");
        stopped.service_status = ServiceStatus::Inactive;
        browser.set_rows(vec![stopped]);
        assert!(browser.matches.is_empty());
        browser.page = 4;
        browser.filter_selection("unit:worker.service".into());
        assert_eq!(browser.matches, [0]);
        assert_eq!(browser.page, 0);
        assert!(browser.service_order == ServiceOrder::Recent);
        assert!(Arc::ptr_eq(&visit, &browser.visit));
        assert!(!Arc::ptr_eq(&ticket, &browser.filter_ticket));
    }

    #[test]
    fn inventory_uses_exact_health_and_state_after_display_conversion() {
        let mut browser = Browser::new(Kind::Docker);
        let build = |name: &str, id: char, health: &str| {
            super::super::Container {
                id: ContainerId::parse(id.to_string().repeat(64)).unwrap(),
                name: name.into(),
                image: "healthy:web".into(),
                state: "running".into(),
                status: format!("Up 1 hour ({health})"),
                ports: String::new(),
                compose: None,
            }
            .into()
        };
        browser.set_rows(vec![
            build("web", 'a', "healthy"),
            build("web-shadow", 'b', "unhealthy"),
        ]);
        browser.query = "health:healthy state:running web".into();
        browser.update_matches();
        assert_eq!(browser.matches, [0]);
        browser.query = "attention:true id:B name:web-shadow".into();
        browser.update_matches();
        assert_eq!(browser.matches, [1]);
    }

    #[test]
    fn docker_prefix_keeps_all_collisions_and_combines_with_exact_name_and_free_text() {
        let mut browser = Browser::new(Kind::Docker);
        browser.query = "id:A1B2".into();
        browser.set_rows(vec![
            container("web", "a1b2c"),
            container("web-shadow", "a1b2d"),
            container("Web", "fa1b2"),
        ]);
        assert_eq!(browser.matches, [0, 1]);
        for (query, expected) in [
            ("id:a1b2 name:web IMAGE:latest", &[0][..]),
            ("name:Web", &[2][..]),
            ("id:a1b2 name:Web", &[][..]),
            ("id:", &[][..]),
            ("name:web stopped", &[][..]),
            ("", &[0, 1, 2][..]),
        ] {
            browser.query = query.into();
            browser.update_matches();
            assert_eq!(browser.matches, expected, "{query}");
        }
    }
}
