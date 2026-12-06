use super::{ChangeOutcome, ContainerId, Target, triage};
use std::fmt;

const PROBE: &str = include_str!("../../health-docker-restart-policy.sh");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContainerRestartPolicy {
    Never,
    OnFailure(u32),
    Always,
    UnlessStopped,
}

impl ContainerRestartPolicy {
    pub(super) fn reported(name: &str, retries: i64) -> Option<Self> {
        match (name, retries) {
            ("" | "no", 0) => Some(Self::Never),
            ("on-failure", retries) => Some(Self::OnFailure(u32::try_from(retries).ok()?)),
            ("always", 0) => Some(Self::Always),
            ("unless-stopped", 0) => Some(Self::UnlessStopped),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Never => "no",
            Self::OnFailure(_) => "on-failure",
            Self::Always => "always",
            Self::UnlessStopped => "unless-stopped",
        }
    }

    fn retries(self) -> u32 {
        match self {
            Self::OnFailure(retries) => retries,
            _ => 0,
        }
    }
}

impl fmt::Display for ContainerRestartPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())?;
        let retries = self.retries();
        if retries == 0 {
            return Ok(());
        }
        write!(formatter, ":{retries}")
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContainerRestartChange {
    id: ContainerId,
    previous: ContainerRestartPolicy,
    next: ContainerRestartPolicy,
}

impl ContainerRestartChange {
    pub fn new(
        id: ContainerId,
        previous: ContainerRestartPolicy,
        next: ContainerRestartPolicy,
    ) -> Option<Self> {
        (previous != next).then_some(Self { id, previous, next })
    }

    pub fn id(&self) -> &ContainerId {
        &self.id
    }

    pub fn previous(&self) -> ContainerRestartPolicy {
        self.previous
    }

    pub fn next(&self) -> ContainerRestartPolicy {
        self.next
    }

    fn command(&self) -> String {
        let id = self.id.full();
        let expected = format!(
            "{id} false {} {}",
            self.previous.name(),
            self.previous.retries()
        );
        format!(
            "/bin/sh -c {} w11term-health-docker-restart-policy {id} {} {}",
            triage::quote(PROBE),
            triage::quote(&expected),
            self.next,
        )
    }
}

impl Target {
    pub fn change_container_restart_policy_blocking(
        self,
        change: &ContainerRestartChange,
    ) -> ChangeOutcome {
        self.change_blocking(change.command())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_full_id_and_previous_retry_count_before_updating() -> anyhow::Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let previous = ContainerRestartPolicy::OnFailure(5);
        assert!(ContainerRestartChange::new(id.clone(), previous, previous).is_none());
        let change =
            ContainerRestartChange::new(id.clone(), previous, ContainerRestartPolicy::OnFailure(7))
                .unwrap();
        assert!(change.command().ends_with(&format!(
            " w11term-health-docker-restart-policy {0} '{0} false on-failure 5' on-failure:7",
            id.full(),
        )));
        assert_eq!(
            ContainerRestartPolicy::OnFailure(0).to_string(),
            "on-failure"
        );
        assert_eq!(
            ContainerRestartPolicy::reported("", 0),
            Some(ContainerRestartPolicy::Never)
        );
        assert_eq!(ContainerRestartPolicy::reported("on-failure", -1), None);
        assert_eq!(ContainerRestartPolicy::reported("always", 1), None);
        Ok(())
    }
}
