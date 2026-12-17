//! Own recent-diagnostics writes beyond the lifetime of any one WinUI window.
//! A window can drop its receipts without cancelling the rest of a comparison.
use std::{
    sync::{OnceLock, mpsc},
    thread,
    time::Duration,
};
use w11term::diagnostic_history::{Catalog, Edit, Store};

type Outcome = Result<Catalog, String>;
pub(crate) type Receipt = mpsc::Receiver<Outcome>;

enum Request {
    Apply(Edit, mpsc::Sender<Outcome>),
    Finish(mpsc::Sender<()>),
}

struct Writer(mpsc::Sender<Request>);
static WRITER: OnceLock<Writer> = OnceLock::new();

impl Writer {
    fn start(mut apply: impl FnMut(Edit) -> Outcome + Send + 'static) -> Self {
        let (send, requests) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("diagnostic history".into())
            .spawn(move || {
                for request in requests {
                    match request {
                        Request::Apply(edit, reply) => {
                            let result = apply(edit);
                            let _ = reply.send(result);
                        }
                        Request::Finish(done) => {
                            let _ = done.send(());
                            break;
                        }
                    }
                }
            });
        if let Err(error) = worker {
            log::warn!("Starting diagnostic history worker failed: {error}");
        }
        Self(send)
    }

    fn submit(&self, edit: Edit) -> Receipt {
        let (reply, receipt) = mpsc::channel();
        // A disconnected receipt reports worker failure to the window.
        let _ = self.0.send(Request::Apply(edit, reply));
        receipt
    }

    fn finish(&self, timeout: Duration) -> bool {
        let (done, receipt) = mpsc::channel();
        self.0.send(Request::Finish(done)).is_ok() && receipt.recv_timeout(timeout).is_ok()
    }
}

pub(crate) fn submit(edit: Edit) -> Receipt {
    WRITER
        .get_or_init(|| {
            Writer::start(|edit| {
                Store::user()
                    .and_then(|store| store.apply(edit))
                    .map_err(|error| format!("{error:#}"))
            })
        })
        .submit(edit)
}

pub(crate) fn finish() {
    // Another process can hold the catalog lock indefinitely.
    if let Some(writer) = WRITER.get()
        && !writer.finish(Duration::from_secs(2))
    {
        log::warn!("Could not finish saving recent diagnostics before exit");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_survive_closed_windows_and_are_applied_in_submission_order() {
        let (written, observed) = mpsc::channel();
        let writer = Writer::start(move |edit| {
            written.send(matches!(edit, Edit::Load)).unwrap();
            Ok(Catalog::default())
        });
        drop(writer.submit(Edit::Load));
        drop(
            writer.submit(Edit::Forget(w11term::diagnostic_history::Artifact {
                kind: w11term::diagnostic_history::Kind::SyscallTrace,
                paths: vec!["sample.strace".into()],
            })),
        );
        assert!(writer.finish(Duration::from_secs(5)));
        assert_eq!(observed.try_iter().collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn exit_has_a_deadline_even_if_the_catalog_is_locked() {
        let (unlock, locked) = mpsc::channel();
        let writer = Writer::start(move |_| {
            locked.recv().unwrap();
            Ok(Catalog::default())
        });
        let receipt = writer.submit(Edit::Load);
        assert!(!writer.finish(Duration::ZERO));
        unlock.send(()).unwrap();
        receipt
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
    }
}
