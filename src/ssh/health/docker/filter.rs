//! Shared by the inventory, live snapshots and each recording sample.
//! Filters are evaluated locally and never interpolated into the SSH command.
use super::Container;

// Retain these facts when the GUI turns a container into display labels.
// Image names, descriptions and ports can also contain words like "running".
#[derive(Default)]
pub struct ContainerFilterState {
    state: String,
    health: &'static str,
    attention: bool,
}

impl From<&Container> for ContainerFilterState {
    fn from(container: &Container) -> Self {
        let health = if container.status.contains("(unhealthy)") {
            "unhealthy"
        } else if container.status.contains("(healthy)") {
            "healthy"
        } else if container.status.contains("(health: starting)") {
            "starting"
        } else {
            "none"
        };
        Self {
            state: container.state.clone(),
            health,
            attention: container.needs_attention(),
        }
    }
}

enum Condition<'a> {
    Name(&'a str),
    Id(String),
    State(&'a str),
    Health(&'a str),
    Attention(&'a str),
}

#[derive(Default)]
pub struct ContainerFilter<'a> {
    conditions: Vec<Condition<'a>>,
    words: Vec<String>,
}

impl<'a> ContainerFilter<'a> {
    pub fn new(query: &'a str) -> Self {
        let mut filter = Self::default();
        for term in query.split_whitespace() {
            match term.split_once(':') {
                Some(("name", name)) => filter.conditions.push(Condition::Name(name)),
                Some(("id", id)) => filter
                    .conditions
                    .push(Condition::Id(id.to_ascii_lowercase())),
                Some(("state", state)) => filter.conditions.push(Condition::State(state)),
                Some(("health", health)) => filter.conditions.push(Condition::Health(health)),
                Some(("attention", value)) => filter.conditions.push(Condition::Attention(value)),
                _ => filter.words.push(term.to_lowercase()),
            }
        }
        filter
    }

    pub(super) fn matches_container(&self, container: &Container) -> bool {
        if self.conditions.is_empty() && self.words.is_empty() {
            return true;
        }
        let (status, description) = container.inventory_labels();
        self.matches(
            &container.name,
            container.id.full(),
            &ContainerFilterState::from(container),
            &status,
            &description,
            container
                .compose
                .as_ref()
                .map(|member| member.project.as_str()),
        )
    }

    pub fn matches(
        &self,
        name: &str,
        id: &str,
        facts: &ContainerFilterState,
        status: &str,
        description: &str,
        project: Option<&str>,
    ) -> bool {
        let qualifies = self.conditions.iter().all(|condition| match condition {
            Condition::Name(value) => !value.is_empty() && name == *value,
            Condition::Id(prefix) => !prefix.is_empty() && id.starts_with(prefix),
            Condition::State(value) => !value.is_empty() && facts.state.eq_ignore_ascii_case(value),
            Condition::Health(value) => {
                !value.is_empty() && facts.health.eq_ignore_ascii_case(value)
            }
            Condition::Attention(value) => {
                value.eq_ignore_ascii_case(if facts.attention { "true" } else { "false" })
            }
        });
        if !qualifies || self.words.is_empty() {
            return qualifies;
        }
        let haystack = [name, id, status, description, project.unwrap_or_default()]
            .join(" ")
            .to_lowercase();
        self.words.iter().all(|word| haystack.contains(word))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::ContainerId;

    #[test]
    fn status_filters_only_consult_lifecycle_and_health_fields() {
        for (state, status, health, attention) in [
            ("running", "Up 6 days (healthy)", "healthy", false),
            ("running", "Up 2 minutes (unhealthy)", "unhealthy", true),
            (
                "running",
                "Up 8 seconds (health: starting)",
                "starting",
                false,
            ),
            ("running", "Up 1 hour", "none", false),
            ("dead", "Dead", "none", true),
            ("restarting", "Restarting (1)", "none", true),
            ("exited", "Exited (0)", "none", false),
        ] {
            let container = Container {
                id: ContainerId::parse("a".repeat(64)).unwrap(),
                name: "Web".into(),
                state: state.into(),
                status: status.into(),
                image: "healthy/running:latest".into(),
                ports: "443/tcp".into(),
                compose: None,
            };
            let check = |q: &str| ContainerFilter::new(q).matches_container(&container);
            assert!(check(&format!(
                "name:Web id:AA state:{state} health:{health} attention:{attention} 443/TCP running:latest"
            )));
            assert_eq!(check("health:HEALTHY"), health == "healthy");
            assert_eq!(check("state:running"), state == "running");
            assert!(!check(&format!("attention:{}", !attention)));
            for q in [
                "name:web",
                "id:xyz",
                "attention:yes",
                "state:run",
                "health:",
                "state:",
                "id:",
                "name:",
            ] {
                assert!(!check(q), "{q}");
            }
        }
    }
}
