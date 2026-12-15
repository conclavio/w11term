use super::*;
use russh::{keys::Algorithm, server};
use std::borrow::Cow;
use tokio::{sync::oneshot, task::JoinHandle, time};

const BUDGET: Duration = Duration::from_secs(10);
const WATCHDOG: Duration = Duration::from_secs(60);

pub(super) type LoopbackSession = (
    client::Handle<Handler>,
    SshOptions,
    VerifiedHandshake,
    JoinHandle<Result<()>>,
);

pub(super) async fn loopback_session(
    peer: impl server::Handler<Error = anyhow::Error> + Send + 'static,
    authentication: Authentication,
    agent_pipe: Option<AgentPipe>,
    prompts: &Prompts,
) -> Result<LoopbackSession> {
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let mut options: SshOptions = serde_json::from_value(serde_json::json!({
        "host": "127.0.0.1",
        "user": "fixture",
        "auth": "none",
        "host_key": key.public_key().fingerprint(HashAlg::Sha256).to_string()
    }))?;
    options.authentication = authentication;
    options.agent_pipe = agent_pipe;
    let config = Arc::new(server::Config {
        keys: vec![key],
        auth_rejection_time: Duration::ZERO,
        ..Default::default()
    });
    let (stream, server_stream) = tokio::io::duplex(65_536);
    let server =
        tokio::spawn(async move { server::run_stream(config, server_stream, peer).await?.await });
    let (handle, verified) = key_exchange(&options, Some(prompts), None, stream, None).await?;
    Ok((handle, options, verified, server))
}

#[derive(Debug, PartialEq, Eq)]
enum Request {
    None,
    InteractiveStart,
    InteractiveAnswer(Vec<Vec<u8>>),
}

type Reply = oneshot::Sender<server::Auth>;

struct Peer(mpsc::UnboundedSender<(Request, Reply)>);

impl Peer {
    async fn request(&self, request: Request) -> Result<server::Auth> {
        let (reply, answer) = oneshot::channel();
        self.0
            .send((request, reply))
            .map_err(|_| anyhow::anyhow!("SSH auth fixture stopped listening for requests"))?;
        answer.await.context("SSH auth fixture closed its reply")
    }
}

impl server::Handler for Peer {
    type Error = anyhow::Error;

    async fn auth_none(&mut self, _: &str) -> Result<server::Auth> {
        self.request(Request::None).await
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<server::Auth> {
        let request = match response {
            Some(values) => {
                Request::InteractiveAnswer(values.map(|value| value.to_vec()).collect())
            }
            None => Request::InteractiveStart,
        };
        self.request(request).await
    }
}

struct Fixture {
    prompts: Prompts,
    requests: mpsc::UnboundedReceiver<(Request, Reply)>,
    client: JoinHandle<Result<VerifiedSshAuthentication>>,
    server: JoinHandle<Result<()>>,
    _state: tempfile::TempDir,
}

impl Fixture {
    async fn start(authentication: Authentication) -> Result<Self> {
        let state = tempfile::tempdir()?;
        let prompts = Prompts::with_known_hosts(state.path().join("known_hosts"));
        let (requests, incoming) = mpsc::unbounded_channel();
        let (mut handle, options, verified, server) =
            loopback_session(Peer(requests), authentication, None, &prompts).await?;
        // The trust store runs on the process-wide blocking pool. Pause
        // only after it returns, before the authentication budget begins.
        time::pause();
        let client_prompts = prompts.clone();
        let client = tokio::spawn(async move {
            authenticate(
                &mut handle,
                &options,
                &verified,
                Some(&client_prompts),
                &mut EndpointCredentials::default(),
                None,
                &mut AuthBudget::new(BUDGET),
            )
            .await
        });
        Ok(Self {
            prompts,
            requests: incoming,
            client,
            server,
            _state: state,
        })
    }

    async fn expect_request(&mut self, expected: Request) -> Result<Reply> {
        let (request, reply) = time::timeout(WATCHDOG, self.requests.recv())
            .await
            .context("SSH peer did not receive the authentication request")?
            .context("SSH auth fixture request stream closed")?;
        assert_eq!(request, expected);
        Ok(reply)
    }

    async fn ask(&self) -> Result<u64> {
        let prompt = time::timeout(WATCHDOG, async {
            loop {
                if let Some(prompt) = self.prompts.current() {
                    break prompt;
                }
                self.prompts.changed().await;
            }
        })
        .await
        .context("SSH authentication prompt did not appear")?;
        assert!(matches!(prompt.question, Question::Authentication { .. }));
        Ok(prompt.id)
    }

    fn answer(&self, id: u64, code: &str) -> Result<()> {
        self.prompts.answer(
            id,
            Answer::Authentication(vec![Zeroizing::new(code.to_owned())]),
        )
    }

    async fn finish(
        mut self,
        waiting: Duration,
        withheld: Option<Reply>,
    ) -> Result<Result<VerifiedSshAuthentication>> {
        let result = time::timeout(waiting, &mut self.client)
            .await
            .context("SSH auth did not finish before the test deadline")??;
        drop(withheld);
        let _ = time::timeout(WATCHDOG, &mut self.server)
            .await
            .context("SSH auth fixture server did not stop")?;
        Ok(result)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.client.abort();
        self.server.abort();
    }
}

fn challenge(reply: Reply, label: &'static str) {
    assert!(
        reply
            .send(server::Auth::Partial {
                name: Cow::Borrowed("Fixture authentication"),
                instructions: Cow::Borrowed("Enter the fixture code"),
                prompts: Cow::Owned(vec![(Cow::Borrowed(label), false)]),
            })
            .is_ok(),
        "SSH peer quit before receiving the challenge",
    );
}

#[tokio::test]
async fn ordinary_authentication_times_out_after_the_peer_receives_the_request() -> Result<()> {
    let mut fixture = Fixture::start(Authentication::None).await?;
    let reply = fixture.expect_request(Request::None).await?;
    time::advance(BUDGET + Duration::from_millis(1)).await;
    let error = fixture
        .finish(Duration::from_secs(1), Some(reply))
        .await?
        .unwrap_err();
    assert!(error.is::<AuthTimeout>(), "{error:#}");
    assert!(
        format!("{error:#}").contains("waiting for a none authentication response"),
        "{error:#}"
    );
    Ok(())
}

#[tokio::test]
async fn keyboard_interactive_human_wait_does_not_spend_the_wire_budget() -> Result<()> {
    let mut fixture = Fixture::start(Authentication::KeyboardInteractive).await?;
    challenge(
        fixture.expect_request(Request::InteractiveStart).await?,
        "Code",
    );
    let prompt = fixture.ask().await?;
    time::advance(BUDGET * 2).await;
    assert!(!fixture.client.is_finished());
    assert!(
        fixture
            .prompts
            .current()
            .is_some_and(|value| value.id == prompt)
    );
    fixture.answer(prompt, "fixture-code")?;
    let reply = fixture
        .expect_request(Request::InteractiveAnswer(vec![b"fixture-code".to_vec()]))
        .await?;
    assert!(reply.send(server::Auth::Accept).is_ok());
    let result = fixture.finish(Duration::from_secs(1), None).await??;
    assert!(matches!(
        result,
        VerifiedSshAuthentication::KeyboardInteractive
    ));
    Ok(())
}

#[tokio::test]
async fn keyboard_interactive_rounds_share_one_wire_budget() -> Result<()> {
    let mut fixture = Fixture::start(Authentication::KeyboardInteractive).await?;
    let start = fixture.expect_request(Request::InteractiveStart).await?;
    time::advance(Duration::from_secs(4)).await;
    challenge(start, "First code");
    fixture.answer(fixture.ask().await?, "first")?;

    let first = fixture
        .expect_request(Request::InteractiveAnswer(vec![b"first".to_vec()]))
        .await?;
    time::advance(Duration::from_secs(4)).await;
    challenge(first, "Second code");
    fixture.answer(fixture.ask().await?, "second")?;

    let second = fixture
        .expect_request(Request::InteractiveAnswer(vec![b"second".to_vec()]))
        .await?;
    time::advance(Duration::from_secs(3)).await;
    let error = fixture
        .finish(Duration::from_secs(1), Some(second))
        .await?
        .unwrap_err();
    assert!(error.is::<AuthTimeout>(), "{error:#}");
    assert!(
        format!("{error:#}").contains("waiting for a keyboard-interactive response"),
        "{error:#}"
    );
    Ok(())
}
