use super::*;
use anyhow::ensure;
use w11term::{
    diagnostic_text::{safe_text, ssh_endpoint},
    ssh::{Endpoint, health::group::report::Report},
};

pub(in crate::app) struct Plan {
    pub(in crate::app) rows: Vec<Row>,
}

pub(in crate::app) struct Row {
    pub(in crate::app) address: String,
    pub(in crate::app) profiles: Vec<(String, SshOptions)>,
    pub(in crate::app) selected: Option<usize>,
}

impl Plan {
    pub(in crate::app) fn new(report: &Report, catalog: &Profiles) -> Result<Self> {
        Ok(Self::for_addresses(&report.rollout_addresses()?, catalog))
    }

    pub(in crate::app) fn for_addresses<'a>(
        addresses: impl IntoIterator<Item = &'a Endpoint>,
        catalog: &Profiles,
    ) -> Self {
        let mut by_address = BTreeMap::<Endpoint, Vec<_>>::new();
        for name in catalog.profiles.keys() {
            if let Some(ssh) = catalog.ssh_host_group_member(name) {
                by_address
                    .entry(Endpoint::from(ssh))
                    .or_default()
                    .push((name, ssh));
            }
        }
        let rows = addresses
            .into_iter()
            .map(|endpoint| {
                let profiles = by_address
                    .remove(endpoint)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(name, ssh)| (name.clone(), ssh.clone()))
                    .collect::<Vec<_>>();
                Row {
                    address: ssh_endpoint(&endpoint.user, &endpoint.host, endpoint.port),
                    selected: (profiles.len() == 1).then_some(0),
                    profiles,
                }
            })
            .collect();
        Self { rows }
    }

    pub(in crate::app) fn ready(&self) -> bool {
        !self.rows.is_empty() && self.rows.iter().all(|row| row.selected.is_some())
    }

    pub(in crate::app) fn select(&mut self, row: usize, choice: Option<usize>) {
        if let Some(row) = self.rows.get_mut(row)
            && row.profiles.len() > 1
        {
            row.selected = choice.filter(|index| *index < row.profiles.len());
        }
    }

    pub(super) fn choose_profiles(&mut self, profiles: &[String]) -> Result<()> {
        let mut remaining = BTreeSet::new();
        for name in profiles {
            ensure!(
                remaining.insert(name.as_str()),
                "SSH profile {name:?} was specified twice"
            );
        }
        for row in &mut self.rows {
            let mut matches = row
                .profiles
                .iter()
                .enumerate()
                .filter(|(_, (name, _))| remaining.contains(name.as_str()));
            if let Some((index, (name, _))) = matches.next() {
                ensure!(
                    matches.next().is_none(),
                    "Specify only one SSH profile for {}",
                    safe_text(&row.address)
                );
                remaining.remove(name.as_str());
                row.selected = Some(index);
            }
        }
        if let Some(name) = remaining.first() {
            anyhow::bail!(
                "SSH profile {name:?} does not match a setup address or cannot open in a group"
            );
        }
        Ok(())
    }

    pub(in crate::app) fn revalidate(&self, current: Self) -> Result<()> {
        ensure!(
            self.rows.len() == current.rows.len()
                && self
                    .rows
                    .iter()
                    .zip(current.rows)
                    .all(|(reviewed, current)| {
                        reviewed.address == current.address && reviewed.profiles == current.profiles
                    }),
            "Matching SSH profiles changed. Refresh the review before opening the group."
        );
        Ok(())
    }

    pub(in crate::app) fn members(&self) -> Result<Vec<(String, SshOptions)>> {
        self.rows
            .iter()
            .map(|row| {
                row.selected_profile().cloned().with_context(|| {
                    let address = safe_text(&row.address);
                    if row.profiles.is_empty() {
                        format!("No eligible SSH profile matches {address}")
                    } else {
                        format!("Choose one SSH profile for {address}")
                    }
                })
            })
            .collect()
    }
}

impl Row {
    pub(super) fn selected_profile(&self) -> Option<&(String, SshOptions)> {
        self.selected.and_then(|index| self.profiles.get(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::health::group::report::{Host, Sort};

    #[test]
    fn profile_review_matches_normalized_endpoints_and_checks_options_again() {
        let now = chrono::Local::now().fixed_offset();
        let report = Report::new(
            "Fleet",
            now,
            now,
            Sort::Roster,
            vec![
                Host::new(1, "Lab", None, "dev@[2001:0db8::1]:22", Err("no probe")),
                Host::new(2, "Web", None, "Admin@WEB.example:2222", Err("no probe")),
            ],
        );
        let profile = |user, host, port| {
            serde_json::from_value(serde_json::json!({
                "user": user, "host": host, "port": port, "auth": "none"
            }))
            .unwrap()
        };
        let mut catalog = Profiles::default();
        let mut durable: SshOptions = profile("dev", "2001:db8::1", 22);
        durable.durable = true;
        catalog.profiles = BTreeMap::from([
            ("Web default".into(), profile("Admin", "web.example", 2222)),
            ("Web other".into(), profile("Admin", "WEB.example", 2222)),
            ("Different port".into(), profile("Admin", "web.example", 22)),
            (
                "Different user".into(),
                profile("admin", "web.example", 2222),
            ),
            ("Durable Lab".into(), durable),
        ]);
        let missing = Plan::new(&report, &catalog).unwrap();
        assert_eq!(missing.rows[0].address, "dev@[2001:db8::1]:22");
        assert!(missing.rows[0].profiles.is_empty());
        assert_eq!(missing.rows[1].profiles.len(), 2);
        assert!(!missing.ready());

        catalog
            .profiles
            .insert("Lab".into(), profile("dev", "2001:db8::1", 22));
        let mut plan = Plan::new(&report, &catalog).unwrap();
        assert!(!plan.ready());
        plan.select(1, Some(1));
        plan.revalidate(Plan::new(&report, &catalog).unwrap())
            .unwrap();
        let members = plan.members().unwrap();
        assert_eq!(
            [members[0].0.as_str(), members[1].0.as_str()],
            ["Lab", "Web other"]
        );

        for choices in [
            ["Web default", "Web other"],
            ["Web default", "Web default"],
            ["Lab", "Durable Lab"],
            ["Lab", "Different port"],
        ] {
            let mut rejected = Plan::new(&report, &catalog).unwrap();
            assert!(
                rejected
                    .choose_profiles(&choices.map(str::to_owned))
                    .is_err()
            );
        }
        let mut explicit = Plan::new(&report, &catalog).unwrap();
        explicit.choose_profiles(&["Web other".into()]).unwrap();
        assert_eq!(explicit.members().unwrap(), members);

        catalog
            .profiles
            .get_mut("Web other")
            .unwrap()
            .host_key_alias = Some("changed".into());
        assert!(
            plan.revalidate(Plan::new(&report, &catalog).unwrap())
                .is_err()
        );
    }
}
