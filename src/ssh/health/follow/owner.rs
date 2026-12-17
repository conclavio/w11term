//! Only the shell responsible for cancellation changes during a switch.
//! The SSH transport, command and channel stay fixed.
use tokio::sync::{oneshot, watch};

type Lease = watch::Receiver<()>;

pub(super) struct Owner {
    transport: u64,
    leases: watch::Sender<Lease>,
}

impl Owner {
    pub(super) fn transfer(&self, transport: u64, next: Lease) -> bool {
        if self.transport != transport || self.leases.is_closed() {
            return false;
        }
        self.leases.send_if_modified(|current| {
            if !matches!(current.has_changed(), Ok(false))
                || !matches!(next.has_changed(), Ok(false))
            {
                return false;
            }
            *current = next;
            true
        })
    }
}

pub(super) struct Control {
    cancel: oneshot::Receiver<()>,
    changes: Option<watch::Receiver<Lease>>,
}

impl Control {
    pub(super) fn new(cancel: oneshot::Receiver<()>) -> Self {
        Self {
            cancel,
            changes: None,
        }
    }

    pub(super) fn track(&mut self, transport: u64, initial: Lease) -> Owner {
        let (leases, changes) = watch::channel(initial);
        self.changes = Some(changes);
        Owner { transport, leases }
    }

    pub(super) async fn stopped(self, initial: Lease) -> anyhow::Result<()> {
        tokio::select! {
            biased;
            _ = self.cancel => Ok(()),
            _ = retired(initial, self.changes) => anyhow::bail!("The selected SSH connection closed or changed"),
        }
    }
}

async fn retired(mut initial: Lease, changes: Option<watch::Receiver<Lease>>) {
    let Some(mut changes) = changes else {
        let _ = initial.changed().await;
        return;
    };
    loop {
        // The old pane can close immediately after a successful switch.
        // Recheck the latest lease on either wake before stopping the stream.
        let mut current = changes.borrow_and_update().clone();
        if !matches!(current.has_changed(), Ok(false)) {
            return;
        }
        tokio::select! {
            _ = current.changed() => {}
            changed = changes.changed() => if changed.is_err() { return; }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::Future,
        task::{Context, Poll, Waker},
    };

    #[test]
    fn only_the_latest_verified_sibling_can_stop_a_transferred_stream() {
        let (initial, lease) = watch::channel(());
        let (middle, second) = watch::channel(());
        let (last, third) = watch::channel(());
        let mut control = Control::new(oneshot::channel().1);
        let owner = control.track(4, lease.clone());
        let mut wait = std::pin::pin!(retired(lease, control.changes));
        let mut ctx = Context::from_waker(Waker::noop());
        assert!(wait.as_mut().poll(&mut ctx).is_pending());
        assert!(!owner.transfer(5, second.clone()));
        assert!(owner.transfer(4, second));
        assert!(owner.transfer(4, third));
        drop(initial);
        middle.send_replace(());
        assert!(wait.as_mut().poll(&mut ctx).is_pending());
        last.send_replace(());
        assert!(!owner.transfer(4, middle.subscribe()));
        assert_eq!(wait.as_mut().poll(&mut ctx), Poll::Ready(()));
    }

    #[test]
    fn a_switch_before_the_first_poll_keeps_cancellation_and_expiry_distinct() {
        let (source, lease) = watch::channel(());
        let (sibling, next) = watch::channel(());
        let (cancel, canceled) = oneshot::channel();
        let mut control = Control::new(canceled);
        let owner = control.track(7, lease.clone());
        assert!(owner.transfer(7, next));
        drop(source);
        let mut stopped = std::pin::pin!(control.stopped(lease));
        let mut ctx = Context::from_waker(Waker::noop());
        assert!(stopped.as_mut().poll(&mut ctx).is_pending());
        drop(sibling);
        assert!(matches!(
            stopped.as_mut().poll(&mut ctx),
            Poll::Ready(Err(_))
        ));
        drop(cancel);

        let (cancel, canceled) = oneshot::channel();
        let (_source, lease) = watch::channel(());
        let mut stopped = std::pin::pin!(Control::new(canceled).stopped(lease));
        drop(cancel);
        assert!(matches!(
            stopped.as_mut().poll(&mut ctx),
            Poll::Ready(Ok(()))
        ));
    }

    #[test]
    fn a_retired_lease_cannot_receive_or_revive_a_follow() {
        let (source, lease) = watch::channel(());
        let (next, other) = watch::channel(());
        let mut control = Control::new(oneshot::channel().1);
        let owner = control.track(7, lease);
        next.send_replace(());
        assert!(!owner.transfer(7, other));
        drop(source);
        assert!(!owner.transfer(7, next.subscribe()));
    }
}
