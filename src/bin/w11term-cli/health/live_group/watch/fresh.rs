use super::*;
use serde::Deserialize;
use std::collections::BTreeSet;
use w11term::{control::Request, diagnostic_text::ssh_endpoint};

#[derive(Deserialize, Serialize)]
struct Member {
    pane_id: NonZeroU64,
    tab_id: NonZeroU64,
    endpoint: String,
    profile: String,
}

#[derive(Deserialize, Serialize)]
struct OpenedGroup {
    window_id: NonZeroU64,
    tab_id: NonZeroU64,
    name: String,
    members: Vec<Member>,
    roster_token: String,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum LaunchEvent<'a> {
    GroupPlan {
        #[serde(flatten)]
        group: &'a serde_json::Value,
        policy: NamedPolicy,
    },
    GroupOpened {
        #[serde(flatten)]
        group: &'a OpenedGroup,
    },
}

impl NewGroup<'_> {
    pub(in crate::health::live_group) async fn run(self) -> Result<ExitCode> {
        let Repeat {
            mut inputs,
            options,
            timeout_seconds,
            roster,
        } = self.repeat;
        let destinations = options.prepare_destinations()?;
        let pid = control::resolve_pid(self.pid).await?;
        let request = Request::OpenSshGroupHealthWatchRoster {
            window_id: self.window_id.get(),
            name: inputs.baseline.group_name().to_owned(),
            addresses: roster
                .addresses()
                .map(|address| ssh_endpoint(&address.user, &address.host, address.port))
                .collect(),
            profiles: self.profiles,
            dry_run: self.dry_run,
        };
        let reply = control::call(Some(pid), &request).await?;
        ensure!(
            reply.ok,
            "{}",
            reply
                .error
                .as_deref()
                .unwrap_or("Could not open the archived watch group")
        );
        let result = reply
            .result
            .context("The archived watch launch is missing its result")?;
        if self.dry_run {
            emit(&LaunchEvent::GroupPlan {
                group: &result,
                policy: NamedPolicy {
                    name: inputs.policy_name,
                    limits: inputs.limits,
                },
            })?;
            return Ok(ExitCode::SUCCESS);
        }
        let opened: OpenedGroup = serde_json::from_value(result)
            .context("Reading the archived watch group launch reply")?;
        opened.validate(self.window_id, &roster)?;
        emit(&LaunchEvent::GroupOpened { group: &opened })?;
        inputs.pinned_roster = Some(opened.roster_token);
        options
            .run_prepared(
                &GroupTarget {
                    pid: Some(pid),
                    window_id: opened.window_id,
                    tab_id: opened.tab_id,
                    timeout_seconds,
                    connect_timeout_seconds: Some(self.connect_timeout),
                },
                &inputs,
                pid,
                destinations,
            )
            .await
    }
}

impl OpenedGroup {
    fn validate(&self, window: NonZeroU64, roster: &RolloutRoster) -> Result<()> {
        let actual = RolloutRoster::from_addresses(
            self.members.iter().map(|member| member.endpoint.as_str()),
        )?;
        let panes: BTreeSet<_> = self.members.iter().map(|member| member.pane_id).collect();
        ensure!(
            self.window_id == window && actual == *roster && panes.len() == self.members.len(),
            "The opened SSH group does not match the archived roster"
        );
        ensure!(
            self.roster_token.len() == 64
                && self
                    .roster_token
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()),
            "The archived watch group launch has an invalid roster token"
        );
        Ok(())
    }
}
