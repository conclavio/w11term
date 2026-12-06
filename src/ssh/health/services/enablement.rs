use super::{ChangeOutcome, ServiceUnit, Target, triage};

const PROBE: &str = include_str!("../../health-systemd-service-enablement.sh");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnitFileAction {
    Enable,
    Disable,
}

impl UnitFileAction {
    pub(super) fn for_state(load: Option<&str>, file_state: Option<&str>) -> Option<Self> {
        match (load, file_state) {
            (Some("loaded"), Some("disabled")) => Some(Self::Enable),
            (Some("loaded"), Some("enabled")) => Some(Self::Disable),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Enable => "Enable",
            Self::Disable => "Disable",
        }
    }

    pub fn prior_state(self) -> &'static str {
        match self {
            Self::Enable => "disabled",
            Self::Disable => "enabled",
        }
    }

    pub(super) fn verb(self) -> &'static str {
        match self {
            Self::Enable => "enable",
            Self::Disable => "disable",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceEnablement {
    pub(super) requested: ServiceUnit,
    pub(super) unit: ServiceUnit,
    pub(super) file: String,
    pub(super) action: UnitFileAction,
}

impl ServiceEnablement {
    pub fn requested(&self) -> &ServiceUnit {
        &self.requested
    }

    pub fn unit(&self) -> &ServiceUnit {
        &self.unit
    }

    pub fn action(&self) -> UnitFileAction {
        self.action
    }

    pub fn file(&self) -> &str {
        &self.file
    }

    fn command(&self) -> String {
        format!(
            "/bin/sh -c {} w11term-health-systemd-service-enablement {} {} {} {}",
            triage::quote(PROBE),
            triage::quote(self.requested.name()),
            triage::quote(self.unit.name()),
            triage::quote(&self.file),
            self.action.verb(),
        )
    }
}

impl Target {
    pub fn change_service_enablement_blocking(self, change: &ServiceEnablement) -> ChangeOutcome {
        self.change_blocking(change.command())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_the_selected_alias_canonical_instance_and_reported_unit_file() -> anyhow::Result<()> {
        let change = ServiceEnablement {
            requested: ServiceUnit::parse_instance("worker@alias.service")?,
            unit: ServiceUnit::parse_instance(r"worker@north\x2dwest.service")?,
            file: "/etc/systemd/system/worker's unit@.service".into(),
            action: UnitFileAction::Disable,
        };
        assert!(change.command().ends_with(concat!(
            r" w11term-health-systemd-service-enablement 'worker@alias.service' 'worker@north\x2dwest.service'",
            r" '/etc/systemd/system/worker'\''s unit@.service' disable",
        )));
        Ok(())
    }
}
