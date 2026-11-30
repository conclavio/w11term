use super::{QUERY_DEADLINE, ServiceUnit, Target, triage, unit_name_syntax};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use tokio::sync::oneshot;

const PROBE: &str = include_str!("../../health-service-dependencies.sh");
const MAX_OUTPUT: usize = 512 * 1024;
const RELATIONSHIPS: &[&str] = &[
    "Requires",
    "Wants",
    "Requisite",
    "BindsTo",
    "PartOf",
    "Upholds",
    "RequiredBy",
    "WantedBy",
    "RequisiteOf",
    "BoundBy",
    "ConsistsOf",
    "UpheldBy",
    "After",
    "Before",
    "Conflicts",
    "ConflictedBy",
    "Triggers",
    "TriggeredBy",
];

pub struct ServiceDependency {
    pub name: String,
    pub relationships: Vec<&'static str>,
    pub service: Option<ServiceUnit>,
}

impl Target {
    pub fn service_dependencies_blocking(
        self,
        unit: ServiceUnit,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<ServiceDependency>> {
        let output = self.read_blocking(
            "SSH service dependencies",
            command(&unit)?,
            QUERY_DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&unit, &output)
    }
}

fn command(unit: &ServiceUnit) -> Result<String> {
    ensure!(unit.has_journal(), "Select a specific service instance");
    Ok(format!(
        "/bin/sh -c {} w11term-health-service-dependencies {}",
        triage::quote(PROBE),
        triage::quote(unit.name()),
    ))
}

fn parse(unit: &ServiceUnit, output: &[u8]) -> Result<Vec<ServiceDependency>> {
    let text = std::str::from_utf8(output).context("Systemd dependencies are not UTF-8")?;
    let mut properties = BTreeMap::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let (key, value) = line
            .split_once('=')
            .context("Invalid dependency property")?;
        ensure!(
            properties.insert(key, value).is_none(),
            "Duplicate dependency property"
        );
    }
    ensure!(
        properties.get("Id") == Some(&unit.name())
            && properties
                .get("LoadState")
                .is_some_and(|&state| !state.is_empty() && state != "not-found"),
        "Systemd no longer reports the selected service. Refresh its details."
    );
    let mut related = BTreeMap::<String, Vec<&'static str>>::new();
    for &relationship in RELATIONSHIPS {
        let Some(value) = properties.get(relationship) else {
            continue;
        };
        let names = shlex::split(value).context("Invalid systemd dependency list")?;
        for name in names {
            ensure!(unit_name_syntax(&name), "Invalid systemd dependency name");
            if name != unit.name() {
                let tags = related.entry(name).or_default();
                if tags.last() != Some(&relationship) {
                    tags.push(relationship);
                }
            }
        }
    }
    Ok(related
        .into_iter()
        .map(|(name, relationships)| ServiceDependency {
            service: ServiceUnit::parse(&name)
                .ok()
                .filter(ServiceUnit::has_journal),
            name,
            relationships,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_direct_relationships_and_preserves_escaped_service_names() -> Result<()> {
        let unit = ServiceUnit::parse("app.service")?;
        let rows = parse(
            &unit,
            br#"Id=app.service
LoadState=loaded
Requires=store.service app.service store.service
After=network.target store.service
RequiredBy=other.service
Wants="worker@a\\x2db.service" example@.service
"#,
        )?;
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].name, "example@.service");
        assert!(rows[0].service.is_none());
        assert_eq!(rows[1].name, "network.target");
        assert_eq!(rows[1].relationships, ["After"]);
        assert!(rows[1].service.is_none());
        assert_eq!(rows[2].relationships, ["RequiredBy"]);
        assert_eq!(rows[3].relationships, ["Requires", "After"]);
        let escaped = rows[4].service.as_ref().unwrap();
        assert_eq!(escaped.name(), r"worker@a\x2db.service");
        assert!(
            command(escaped)?
                .ends_with(r" w11term-health-service-dependencies 'worker@a\x2db.service'")
        );
        Ok(())
    }

    #[test]
    fn verifies_identity_and_rejects_ambiguous_results() -> Result<()> {
        let unit = ServiceUnit::parse("app.service")?;
        for invalid in [
            "Id=other.service\nLoadState=loaded\n",
            "Id=app.service\nLoadState=not-found\n",
            "Id=app.service\nRequires=store.service\n",
            "Id=app.service\nLoadState=loaded\nRequires=*.service\n",
            "Id=app.service\nLoadState=loaded\nRequires=store.service\nRequires=other.service\n",
        ] {
            assert!(parse(&unit, invalid.as_bytes()).is_err(), "{invalid}");
        }
        assert!(parse(&unit, b"Id=app.service\nLoadState=loaded\n")?.is_empty());
        Ok(())
    }
}
