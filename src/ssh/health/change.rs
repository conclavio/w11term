use super::Target;
use russh::{Channel, ChannelMsg, client};
use std::time::Duration;
use tokio::time::{Instant, timeout, timeout_at};

const OPEN_TIMEOUT: Duration = Duration::from_secs(7);
const REPLY_TIMEOUT: Duration = Duration::from_secs(120);
const OUTPUT_LIMIT: usize = 32 * 1024;
const DETAIL_LIMIT: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlAction {
    Start,
    Stop,
    Restart,
}

impl ControlAction {
    pub const ALL: [Self; 3] = [Self::Start, Self::Stop, Self::Restart];

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Stop => "Stop",
            Self::Restart => "Restart",
        }
    }

    pub(super) fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }
}

#[derive(Debug)]
pub enum ChangeOutcome {
    Completed,
    NotSent(String),
    Failed { exit_status: u32, detail: String },
    Unconfirmed(String),
}

impl Target {
    pub(super) fn change_blocking(self, command: String) -> ChangeOutcome {
        super::super::NETWORK.block_on(async move {
            let Self { link, mut lease, .. } = self;
            let deadline = Instant::now() + OPEN_TIMEOUT;
            let mut session = tokio::select! {
                biased;
                _ = lease.changed() => return ChangeOutcome::NotSent("The reviewed SSH connection closed or changed".into()),
                // The shared opener closes channels that are confirmed late.
                opened = timeout_at(deadline, link.open_shell()) => match opened {
                    Ok(Ok(channel)) => channel,
                    Ok(Err(error)) => return ChangeOutcome::NotSent(format!("Opening SSH action channel failed. {error:#}")),
                    Err(_) => return ChangeOutcome::NotSent("Opening SSH action channel timed out".into()),
                },
            };
            let channel = session.channel();
            tokio::select! {
                biased;
                _ = lease.changed() => return ChangeOutcome::NotSent("The reviewed SSH connection closed or changed".into()),
                // exec completes when the request enters the SSH driver's queue.
                queued = timeout_at(deadline, channel.exec(true, command)) => match queued {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => return ChangeOutcome::NotSent(format!("Could not queue the SSH action. {error}")),
                    Err(_) => return ChangeOutcome::NotSent("Queueing the SSH action timed out".into()),
                },
            }
            tokio::select! {
                biased;
                reply = timeout(REPLY_TIMEOUT, read_reply(channel)) => {
                    reply.unwrap_or_else(|_| ChangeOutcome::Unconfirmed("Timed out waiting for the server's exit status".into()))
                }
                _ = lease.changed() => ChangeOutcome::Unconfirmed("The SSH connection closed or changed after submission".into()),
            }
        })
    }
}

async fn read_reply(channel: &mut Channel<client::Msg>) -> ChangeOutcome {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut received = 0;
    loop {
        let (data, output) = match channel.wait().await {
            Some(ChannelMsg::Data { data }) => (data, &mut stdout),
            Some(ChannelMsg::ExtendedData { data, .. }) => (data, &mut stderr),
            Some(ChannelMsg::Failure) => {
                return ChangeOutcome::NotSent("The server rejected the SSH exec request".into());
            }
            Some(ChannelMsg::ExitStatus { exit_status: 0 }) => return ChangeOutcome::Completed,
            Some(ChannelMsg::ExitStatus { exit_status }) => {
                let detail = if stderr.is_empty() { &stdout } else { &stderr };
                return ChangeOutcome::Failed {
                    exit_status,
                    detail: String::from_utf8_lossy(detail).trim().into(),
                };
            }
            Some(ChannelMsg::ExitSignal { .. } | ChannelMsg::Close) | None => {
                return ChangeOutcome::Unconfirmed(
                    "The action channel ended without an exit status".into(),
                );
            }
            _ => continue,
        };
        received += data.len();
        if received > OUTPUT_LIMIT {
            return ChangeOutcome::Unconfirmed(
                "The action exceeded its output limit before reporting an exit status".into(),
            );
        }
        output.extend_from_slice(&data[..data.len().min(DETAIL_LIMIT - output.len())]);
    }
}
