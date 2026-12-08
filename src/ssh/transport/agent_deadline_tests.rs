use super::{auth_deadline_tests::loopback_session, *};
use russh::server;
use std::io::ErrorKind;
use tokio::{io::AsyncReadExt, net::windows::named_pipe::ServerOptions, time};

struct Peer;

impl server::Handler for Peer {
    type Error = anyhow::Error;
}

#[tokio::test]
async fn stalled_agent_inventory_times_out_and_closes_the_private_pipe() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let prompts = Prompts::with_known_hosts(directory.path().join("known_hosts"));
    let name = format!(
        r"\\.\pipe\w11term-test-auth-deadline-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    );
    let mut pipe = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&name)?;
    let (mut session, options, verified, server) =
        loopback_session(Peer, Authentication::Agent, Some(name.parse()?), &prompts).await?;
    let mut credentials = EndpointCredentials::default();
    let mut budget = AuthBudget::new(Duration::from_secs(30));

    {
        let auth = authenticate(
            &mut session,
            &options,
            &verified,
            Some(&prompts),
            &mut credentials,
            None,
            &mut budget,
        );
        tokio::pin!(auth);
        // Keep real time while Windows connects and delivers the request to the mock.
        let inventory = async {
            pipe.connect().await?;
            let mut request = [0u8; 5];
            pipe.read_exact(&mut request).await?;
            // One-byte SSH_AGENTC_REQUEST_IDENTITIES message with a big-endian length.
            assert_eq!(request, [0, 0, 0, 1, 11]);
            Ok::<_, std::io::Error>(())
        };
        tokio::select! {
            result = &mut auth => anyhow::bail!("authentication ended before inventory was read: {result:?}"),
            request = time::timeout(Duration::from_secs(10), inventory) => {
                request.context("waiting for the private agent's inventory request")??;
            }
        }

        time::pause();
        time::advance(Duration::from_secs(31)).await;
        let error = time::timeout(Duration::from_secs(2), &mut auth)
            .await
            .context("authentication kept waiting for the private agent")?
            .unwrap_err();
        assert!(error.is::<AuthTimeout>(), "{error:#}");
        assert_eq!(
            error.to_string(),
            "SSH authentication timed out while reading Windows SSH agent identities"
        );
        time::resume();
    }

    let mut byte = [0];
    let closed = time::timeout(Duration::from_secs(5), pipe.read(&mut byte))
        .await
        .context("timed-out authentication kept its private agent pipe open")?;
    assert!(
        matches!(&closed, Ok(0))
            || matches!(&closed, Err(err) if err.kind() == ErrorKind::BrokenPipe),
        "expected the agent client to close: {closed:?}"
    );
    drop(session);
    server.abort();
    Ok(())
}
