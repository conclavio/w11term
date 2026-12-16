//! Inventory searches stay local, including explicit identity filters.
use super::{Kind, Row};

enum Identity<'a> {
    Unit(&'a str),
    Name(&'a str),
    ContainerId(String),
}

pub(super) struct Filter<'a> {
    identities: Vec<Identity<'a>>,
    words: Vec<String>,
}

impl<'a> Filter<'a> {
    pub(super) fn new(kind: Kind, query: &'a str) -> Self {
        let mut identities = Vec::new();
        let mut words = Vec::new();
        for term in query.split_whitespace() {
            match (kind, term.split_once(':')) {
                (Kind::Systemd, Some(("unit", unit))) => identities.push(Identity::Unit(unit)),
                (Kind::Docker, Some(("name", name))) => identities.push(Identity::Name(name)),
                (Kind::Docker, Some(("id", id))) => {
                    identities.push(Identity::ContainerId(id.to_ascii_lowercase()))
                }
                _ => words.push(term.to_lowercase()),
            }
        }
        Self { identities, words }
    }

    pub(super) fn matches(&self, row: &Row) -> bool {
        self.identities.iter().all(|identity| match identity {
            Identity::Unit(unit) => row.target.id() == *unit,
            Identity::Name(name) => row.name == *name,
            Identity::ContainerId(id) => !id.is_empty() && row.target.id().starts_with(id),
        }) && row.matches_terms(&self.words)
    }

    pub(super) fn matches_timer(&self, timer: &super::SystemdTimer) -> bool {
        self.identities
            .iter()
            .all(|identity| matches!(identity, Identity::Unit(unit) if timer.name == *unit))
            && self.words.iter().all(|word| {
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
