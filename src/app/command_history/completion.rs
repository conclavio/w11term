use tokio::sync::{mpsc, oneshot};
use w11term::{events::CommandCompletionResult, session::Command};

// Listen for a single capture without arming an Attention notification or sending shell input.
pub(in crate::app) struct CompletionWatch {
    input: mpsc::UnboundedSender<Command>,
    pub(in crate::app) response: oneshot::Receiver<CommandCompletionResult>,
}

impl CompletionWatch {
    pub(in crate::app) fn start(input: &mpsc::UnboundedSender<Command>, start_token: u64) -> Self {
        let (reply, response) = oneshot::channel();
        let _ = input.send(Command::WaitCommandCapture { start_token, reply });
        Self {
            input: input.clone(),
            response,
        }
    }
}

impl Drop for CompletionWatch {
    fn drop(&mut self) {
        self.response.close();
        let _ = self.input.send(Command::PruneCommandWaits);
    }
}
