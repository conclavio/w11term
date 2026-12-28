//! Local predicates over retained events. A filter never changes the SSH request.
use super::DockerEvent;

enum Field {
    Type(String),
    Action(String),
    Name(String),
    Id(String),
    Scope(String),
    Project(String),
    Service(String),
    Health(String),
    Exit(i64),
    Nonzero,
    Signal(String),
    Invalid,
}

impl Field {
    fn matches(&self, row: &DockerEvent) -> bool {
        let event = &row.event;
        match self {
            Self::Type(kind) => row.kind.eq_ignore_ascii_case(kind),
            Self::Action(action) => event.action.eq_ignore_ascii_case(action),
            Self::Name(name) => row.name.as_ref() == Some(name),
            Self::Id(prefix) => row
                .id
                .get(..prefix.len())
                .is_some_and(|id| id.eq_ignore_ascii_case(prefix)),
            Self::Scope(scope) => row
                .scope
                .as_ref()
                .is_some_and(|s| s.eq_ignore_ascii_case(scope)),
            Self::Project(project) => row.compose_project.as_ref() == Some(project),
            Self::Service(service) => row.compose_service.as_ref() == Some(service),
            Self::Health(state) => event
                .action
                .strip_prefix("health_status:")
                .is_some_and(|s| row.kind == "container" && s.trim().eq_ignore_ascii_case(state)),
            Self::Exit(code) => event.exit_code == Some(*code),
            Self::Nonzero => event.exit_code.is_some_and(|code| code != 0),
            Self::Signal(signal) => event
                .signal
                .as_ref()
                .is_some_and(|s| s.eq_ignore_ascii_case(signal)),
            Self::Invalid => false,
        }
    }
}

#[derive(Default)]
pub struct DockerActivityFilter {
    fields: Vec<Field>,
    words: Vec<String>,
}

impl DockerActivityFilter {
    /// Interactive edits can temporarily have incomplete terms. A script
    /// should get an error immediately instead of waiting on an impossible term.
    pub fn checked(query: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(
            query.len() <= 4096,
            "Docker event filter exceeds 4096 bytes"
        );
        let filter = Self::new(query);
        anyhow::ensure!(
            !filter
                .fields
                .iter()
                .any(|field| matches!(field, Field::Invalid)),
            "Provide a value for every Docker event field and use an integer or nonzero for exit"
        );
        Ok(filter)
    }

    pub fn new(query: &str) -> Self {
        let mut filter = Self::default();
        for word in query.split_whitespace() {
            let (key, value) = word.split_once(':').unwrap_or(("", word));
            let field = match key {
                "type" => Field::Type(value.to_owned()),
                "action" => Field::Action(value.to_owned()),
                "name" => Field::Name(value.to_owned()),
                "id" => Field::Id(value.to_owned()),
                "scope" => Field::Scope(value.to_owned()),
                "project" => Field::Project(value.to_owned()),
                "service" => Field::Service(value.to_owned()),
                "health" => Field::Health(value.to_owned()),
                "exit" if value.eq_ignore_ascii_case("nonzero") => Field::Nonzero,
                "exit" => value.parse().map_or(Field::Invalid, Field::Exit),
                "signal" => Field::Signal(value.to_owned()),
                // Image tags and registry ports are still ordinary search terms.
                _ => {
                    filter.words.push(word.to_lowercase());
                    continue;
                }
            };
            filter.fields.push(if value.is_empty() {
                Field::Invalid
            } else {
                field
            });
        }
        filter
    }

    pub fn matches(&self, row: &DockerEvent) -> bool {
        if !self.fields.iter().all(|field| field.matches(row)) {
            return false;
        }
        if self.words.is_empty() {
            return true;
        }
        let haystack = format!(
            "{} {} {} {} {} {} {}",
            row.kind,
            row.event.description(),
            row.name.as_deref().unwrap_or_default(),
            row.id,
            row.scope.as_deref().unwrap_or_default(),
            row.compose_project.as_deref().unwrap_or_default(),
            row.compose_service.as_deref().unwrap_or_default(),
        )
        .to_lowercase();
        self.words.iter().all(|term| haystack.contains(term))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> DockerEvent {
        DockerEvent::from_activity_line(
            r#"{
            "kind":"container", "name":"web-137", "action":"die", "id":"ab12ed9",
            "scope":"local", "compose_project":"edge", "compose_service":"web",
            "exit_code":"137", "time":1782864310,"time_nano":1782864310000000000
        }"#,
        )
        .unwrap()
    }

    #[test]
    fn words_and_qualified_fields_must_all_match_the_same_record() {
        let row = sample();
        for term in [
            "",
            "WEB die local",
            "exit 137",
            "exit:nonzero action:DIE web-",
            "project:edge service:web name:web-137 id:AB12 type:container scope:local exit:137",
        ] {
            assert!(DockerActivityFilter::new(term).matches(&row), "{term}");
        }
        for term in [
            "exit:13",
            "exit:137 signal:9",
            "exit:",
            "exit:NaN",
            "name:web",
            "service:web-137",
            "id:",
            "id:12",
            "action:di",
            "project:web",
            "type:image",
            "scope:swarm",
        ] {
            assert!(!DockerActivityFilter::new(term).matches(&row), "{term}");
        }
    }

    #[test]
    fn missing_codes_signals_and_health_transitions_are_distinct() {
        let mut row = sample();
        row.event.exit_code = None;
        assert!(!DockerActivityFilter::new("exit:137").matches(&row));
        assert!(!DockerActivityFilter::new("exit:nonzero").matches(&row));
        assert!(!DockerActivityFilter::new("exit:0").matches(&row));
        row.event.exit_code = Some(0);
        assert!(!DockerActivityFilter::new("exit:nonzero").matches(&row));
        assert!(DockerActivityFilter::new("exit:0").matches(&row));
        row.event.signal = Some("15".into());
        assert!(DockerActivityFilter::new("signal:15").matches(&row));
        assert!(DockerActivityFilter::new("signal 15").matches(&row));
        assert!(!DockerActivityFilter::new("signal:1").matches(&row));
        row.event.action = "health_status: unhealthy".into();
        assert!(DockerActivityFilter::new("health:unhealthy").matches(&row));
        assert!(!DockerActivityFilter::new("health:healthy").matches(&row));
        row.kind = "image".into();
        row.name = Some("registry:5000/w11term:v1".into());
        assert!(DockerActivityFilter::new("type:image registry:5000 w11term:v1").matches(&row));
    }
}
