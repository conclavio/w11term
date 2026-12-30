use super::{guarded, run};
use crate::ssh::sharing::NETWORK;
use anyhow::{Context, Result};
use std::{
    future::{Future, poll_fn},
    io,
    pin::{Pin, pin},
    sync::{Arc, mpsc},
    task::Poll,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    task::{JoinError, JoinHandle},
    time::{advance, timeout},
};

const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const CALLBACK_WATCHDOG: Duration = Duration::from_secs(20);
const READ_BUDGET: Duration = Duration::from_secs(30);

fn held_read() -> (
    impl FnOnce() -> Result<()> + Send + 'static,
    mpsc::Receiver<()>,
    mpsc::Sender<()>,
) {
    let (entered, ready) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let operation = move || {
        entered.send(()).context("credential fixture was dropped")?;
        wait.recv_timeout(CALLBACK_WATCHDOG)
            .context("credential fixture was not released")
    };
    (operation, ready, release)
}

async fn join<T>(mut task: JoinHandle<T>) -> std::result::Result<T, JoinError> {
    match timeout(CHECK_TIMEOUT, &mut task).await {
        Ok(result) => result,
        Err(error) => {
            task.abort();
            panic!("SSH network fixture task did not finish: {error}");
        }
    }
}

async fn loopback_echo() -> io::Result<[u8; 4]> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let server = async {
        let (mut peer, _) = listener.accept().await?;
        let mut request = [0; 4];
        peer.read_exact(&mut request).await?;
        peer.write_all(&request).await
    };
    let client = async {
        let mut peer = TcpStream::connect(address).await?;
        peer.write_all(b"ping").await?;
        let mut reply = [0; 4];
        peer.read_exact(&mut reply).await?;
        Ok(reply)
    };
    let ((), reply) = tokio::try_join!(server, client)?;
    Ok(reply)
}

#[tokio::test]
async fn running_credential_reads_leave_the_network_responsive_after_cancellation() {
    // There are two async workers on NETWORK. Start both calls there and hold
    // both reads until the echo has completed and the first waiter is gone.
    let slots = Arc::new(Semaphore::new(2));
    let (first_read, first_ready, release_first) = held_read();
    let (second_read, second_ready, release_second) = held_read();
    let first = NETWORK.spawn(run(Arc::clone(&slots), READ_BUDGET, first_read));
    let second = NETWORK.spawn(run(Arc::clone(&slots), READ_BUDGET, second_read));
    first_ready.recv_timeout(CHECK_TIMEOUT).unwrap();
    second_ready.recv_timeout(CHECK_TIMEOUT).unwrap();
    assert_eq!(slots.available_permits(), 0);

    first.abort();
    assert!(join(first).await.unwrap_err().is_cancelled());
    assert_eq!(slots.available_permits(), 0);
    assert_eq!(
        join(NETWORK.spawn(loopback_echo())).await.unwrap().unwrap(),
        *b"ping"
    );

    release_first.send(()).unwrap();
    let first_slot = timeout(CHECK_TIMEOUT, slots.acquire())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(slots.available_permits(), 0);
    drop(first_slot);

    release_second.send(()).unwrap();
    join(second).await.unwrap().unwrap();
    assert_eq!(slots.available_permits(), 2);
}

async fn poll_once<F: Future>(mut future: Pin<&mut F>) -> Poll<F::Output> {
    poll_fn(move |cx| Poll::Ready(future.as_mut().poll(cx))).await
}

fn assert_timed_out(result: Poll<Result<()>>) {
    let Poll::Ready(Err(error)) = result else {
        panic!("credential read did not return a timeout: {result:?}");
    };
    assert!(error.to_string().contains("timed out"), "{error:#}");
}

#[tokio::test(start_paused = true)]
async fn timed_out_storage_cannot_commit_when_a_slow_read_finishes() {
    let slots = Arc::new(Semaphore::new(1));
    let (operation, ready, release) = held_read();
    let (finished, result) = mpsc::channel();
    let mut work = pin!(guarded(Arc::clone(&slots), READ_BUDGET, move |check| {
        operation()?;
        finished.send(check().is_ok()).unwrap();
        Ok(())
    }));
    assert!(poll_once(work.as_mut()).await.is_pending());
    ready.recv_timeout(CHECK_TIMEOUT).unwrap();
    advance(READ_BUDGET + Duration::from_millis(1)).await;
    assert_timed_out(poll_once(work.as_mut()).await);
    assert_eq!(slots.available_permits(), 0);
    release.send(()).unwrap();
    assert!(!result.recv_timeout(CHECK_TIMEOUT).unwrap());
}

#[tokio::test]
async fn cancelling_a_storage_waiter_does_not_release_an_in_flight_rpc() -> Result<()> {
    let slots = Arc::new(Semaphore::new(1));
    let (operation, ready, release) = held_read();
    let (finished, result) = mpsc::channel();
    {
        let mut work = pin!(guarded(Arc::clone(&slots), READ_BUDGET, move |check| {
            operation()?;
            finished.send(check().is_ok()).unwrap();
            Ok(())
        }));
        assert!(poll_once(work.as_mut()).await.is_pending());
        ready.recv_timeout(CHECK_TIMEOUT)?;
    }
    assert_eq!(slots.available_permits(), 0);
    release.send(())?;
    assert!(!result.recv_timeout(CHECK_TIMEOUT)?);
    guarded(slots, CHECK_TIMEOUT, |check| check()).await
}

#[tokio::test(start_paused = true)]
async fn credential_read_can_time_out_without_getting_a_slot() {
    let slots = Arc::new(Semaphore::new(1));
    let occupied = slots.acquire().await.unwrap();
    let budget = Duration::from_secs(5);
    let (started, called) = mpsc::channel();
    {
        let mut read = pin!(run(Arc::clone(&slots), budget, move || {
            started.send(()).unwrap();
            Ok(())
        }));
        assert!(poll_once(read.as_mut()).await.is_pending());
        advance(budget + Duration::from_millis(1)).await;
        assert_timed_out(poll_once(read.as_mut()).await);
    }
    assert!(matches!(
        called.recv_timeout(CHECK_TIMEOUT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    assert_eq!(slots.available_permits(), 0);
    drop(occupied);
    assert_eq!(slots.available_permits(), 1);
}

#[tokio::test(start_paused = true)]
async fn credential_read_uses_one_budget_for_admission_and_execution() {
    let slots = Arc::new(Semaphore::new(1));
    let occupied = slots.acquire().await.unwrap();
    let budget = Duration::from_secs(5);
    let admission_delay = Duration::from_secs(3);
    let (operation, ready, release) = held_read();
    let mut read = pin!(run(Arc::clone(&slots), budget, operation));

    assert!(poll_once(read.as_mut()).await.is_pending());
    advance(admission_delay).await;
    drop(occupied);
    assert!(poll_once(read.as_mut()).await.is_pending());
    // The callback uses NETWORK, so this bounded channel wait keeps the
    // separate test runtime's paused clock from advancing before it starts.
    ready.recv_timeout(CHECK_TIMEOUT).unwrap();
    advance(budget - admission_delay + Duration::from_millis(1)).await;
    assert_timed_out(poll_once(read.as_mut()).await);
    assert_eq!(slots.available_permits(), 0);
    release.send(()).unwrap();
}
