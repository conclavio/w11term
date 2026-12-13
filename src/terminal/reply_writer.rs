use super::TransportInput;
use std::{
    io::{self, Write},
    mem,
    sync::Arc,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};

const MAX_PENDING_REPLIES: usize = 1_024;
const MAX_PENDING_BYTES: u32 = 256 * 1024;

/// An automatic report retains its budget through the transport's write.
#[derive(Debug)]
pub struct AutomaticReply {
    bytes: Box<[u8]>,
    _slot: OwnedSemaphorePermit,
    _capacity: OwnedSemaphorePermit,
}

impl AutomaticReply {
    pub fn as_slice(&self) -> &[u8] {
        &self.bytes
    }
}

pub(super) struct InputWriter(pub mpsc::UnboundedSender<TransportInput>);

impl Write for InputWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .send(TransportInput::Data(bytes.to_vec()))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "session closed"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) struct ReplyWriter {
    sender: mpsc::UnboundedSender<TransportInput>,
    slots: Arc<Semaphore>,
    capacity: Arc<Semaphore>,
    pending: Vec<u8>,
    discard_until_flush: bool,
}

impl ReplyWriter {
    pub(super) fn new(sender: mpsc::UnboundedSender<TransportInput>) -> Self {
        Self {
            sender,
            slots: Arc::new(Semaphore::new(MAX_PENDING_REPLIES)),
            capacity: Arc::new(Semaphore::new(MAX_PENDING_BYTES as usize)),
            pending: Vec::new(),
            discard_until_flush: false,
        }
    }
}

impl Write for ReplyWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // The terminal's BufWriter can deliver several fragments in one
        // report. Never queue a prefix or a suffix of a report we discard.
        if !self.discard_until_flush {
            if bytes.len() <= MAX_PENDING_BYTES as usize - self.pending.len() {
                self.pending.extend_from_slice(bytes);
            } else {
                self.pending.clear();
                self.discard_until_flush = true;
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if mem::take(&mut self.discard_until_flush) || self.pending.is_empty() {
            return Ok(());
        }

        let slot = self.slots.clone().try_acquire_owned();
        let capacity = self
            .capacity
            .clone()
            .try_acquire_many_owned(self.pending.len() as u32);
        let (Ok(slot), Ok(capacity)) = (slot, capacity) else {
            // Protocol replies are best effort once the transport backs up.
            // Consuming this flush avoids retrying it ahead of keyboard input.
            self.pending.clear();
            return Ok(());
        };
        let reply = AutomaticReply {
            bytes: mem::take(&mut self.pending).into_boxed_slice(),
            _slot: slot,
            _capacity: capacity,
        };
        self.sender
            .send(TransportInput::Automatic(reply))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "session closed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(writer: &mut ReplyWriter, bytes: &[u8]) {
        writer.write_all(bytes).unwrap();
        writer.flush().unwrap();
    }

    #[test]
    fn reserves_a_slot_until_the_transport_finishes_the_write() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut input = InputWriter(tx.clone());
        let mut writer = ReplyWriter::new(tx);
        for _ in 0..MAX_PENDING_REPLIES {
            reply(&mut writer, b"report");
        }
        let in_flight = rx.try_recv().unwrap();
        reply(&mut writer, b"discard");
        assert_eq!(rx.len(), MAX_PENDING_REPLIES - 1);
        input.write_all(b"typed").unwrap();
        drop(in_flight);
        reply(&mut writer, b"accepted");
        assert_eq!(rx.len(), MAX_PENDING_REPLIES + 1);
        for _ in 1..MAX_PENDING_REPLIES {
            assert!(matches!(
                rx.try_recv().unwrap(),
                TransportInput::Automatic(report) if report.as_slice() == b"report"
            ));
        }
        assert!(matches!(
            rx.try_recv().unwrap(),
            TransportInput::Data(bytes) if bytes == b"typed"
        ));
        assert!(matches!(
            rx.try_recv().unwrap(),
            TransportInput::Automatic(report) if report.as_slice() == b"accepted"
        ));
        assert!(rx.is_empty());
    }

    #[test]
    fn bounds_bytes_and_never_sends_a_partial_report() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut writer = ReplyWriter::new(tx);
        let bytes = vec![b'x'; MAX_PENDING_BYTES as usize / 2];
        for _ in 0..2 {
            writer.write_all(&bytes[..10]).unwrap();
            reply(&mut writer, &bytes[10..]);
        }
        reply(&mut writer, b"discard");
        assert_eq!(rx.len(), 2);
        for _ in 0..2 {
            assert!(matches!(
                rx.try_recv().unwrap(),
                TransportInput::Automatic(report) if report.as_slice() == bytes
            ));
        }
        assert!(rx.is_empty());

        writer.write_all(&bytes).unwrap();
        writer.write_all(&bytes).unwrap();
        writer.write_all(b"overflow").unwrap();
        reply(&mut writer, b"suffix");
        assert!(rx.is_empty());
        reply(&mut writer, b"next");
        assert!(matches!(
            rx.try_recv().unwrap(),
            TransportInput::Automatic(report) if report.as_slice() == b"next"
        ));
    }
}
