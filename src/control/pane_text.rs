use super::*;
use crate::session::{TextFrame, TextView};

mod compare;
pub use compare::{PaneTextComparison, PaneTextReference};

impl Registry {
    async fn text_frame(
        pane: &Pane,
        view: TextView,
        generation: Option<NonZeroU64>,
    ) -> Result<TextFrame> {
        let (reply, response) = oneshot::channel();
        pane.input
            .send(Command::TextFrame { view, reply })
            .context("pane is closed")?;
        let capture = tokio::time::timeout(TIMEOUT, response)
            .await
            .context("text capture timed out")?
            .context("pane closed before capture")?
            .map_err(anyhow::Error::msg)?;
        ensure!(
            generation.is_none_or(|g| g.get() == capture.frame.connection_generation),
            "The pane connection changed before capture"
        );
        Ok(capture)
    }

    pub(super) async fn save_text(
        &self,
        pane: u64,
        path: PathBuf,
        view: Option<TextView>,
        generation: Option<NonZeroU64>,
        overwrite: bool,
    ) -> Result<Value> {
        ensure!(path.is_absolute(), "save-text path must be absolute");
        let target = self.pane(pane)?;
        // A committed view can be formatted off the session thread. Only
        // the terminal worker has access to the full retained history.
        let capture = if let Some(view) = view {
            let capture = Self::text_frame(&target, view, generation).await?;
            TextCapture::View(view, capture.frame)
        } else {
            let (reply, snapshot) = oneshot::channel();
            target
                .input
                .send(Command::ExportText { generation, reply })
                .context("pane is closed")?;
            let text = tokio::time::timeout(TIMEOUT, snapshot)
                .await
                .context("scrollback capture timed out")?
                .context("pane closed before capture")?
                .map_err(anyhow::Error::msg)?;
            TextCapture::History(text)
        };
        tokio::task::spawn_blocking(move || {
            let mut result = json!({"pane": pane, "path": path});
            let text = match capture {
                TextCapture::History(text) => text,
                TextCapture::View(view, frame) => {
                    result["view"] = json!(view);
                    result["generation"] = json!(frame.generation);
                    result["connection_generation"] = json!(frame.connection_generation);
                    result["scroll_offset"] = json!(frame.scroll_offset);
                    result["alternate_screen"] = json!(frame.alternate);
                    let text =
                        crate::terminal::export_viewport(&frame).map_err(anyhow::Error::msg)?;
                    ensure!(!text.is_empty(), "The pane contains no visible text");
                    text
                }
            };
            crate::transcript::save(&path, &text, overwrite)?;
            result["bytes"] = json!(text.len());
            Ok(result)
        })
        .await?
    }
}

enum TextCapture {
    View(TextView, Arc<Snapshot>),
    History(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn scoped_exports_preserve_the_view_and_refuse_to_replace_a_file_after_reconnect() {
        let files = tempfile::tempdir().unwrap();
        let input = files.path().join("demo.vt");
        std::fs::write(
            &input,
            "one\r\ntwo\r\nthree\r\nfour\r\na\x1b[8msecret\x1b[28mb",
        )
        .unwrap();
        let session = crate::session::Session::start_sized(
            crate::options::Source::Replay(input),
            TerminalSize {
                cols: 20,
                rows: 2,
                ..Default::default()
            },
        );
        session.input.send(Command::SetReadOnly(true)).unwrap();
        session.input.send(Command::ScrollEdge(true)).unwrap();
        let registry = Registry::default();
        registry.replace([Pane {
            id: 1,
            tab_id: 1,
            tab_title: None,
            pane_name: None,
            label: "demo".into(),
            active: false,
            visible: false,
            read_only: true,
            input: session.input.clone(),
            capture: None,
        }]);
        let path = files.path().join("output.txt");
        let save = |view, generation, overwrite| {
            registry.save_text(1, path.clone(), view, generation, overwrite)
        };
        let scrolled = save(Some(TextView::Viewport), None, false).await.unwrap();
        assert_eq!(scrolled["scroll_offset"], 3);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\r\ntwo");
        assert!(save(Some(TextView::Screen), None, false).await.is_err());
        for view in [None, Some(TextView::Viewport), Some(TextView::Screen)] {
            let error = save(view, NonZeroU64::new(99), true).await.unwrap_err();
            assert!(error.to_string().contains("connection changed"));
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\r\ntwo");
        let live = save(Some(TextView::Screen), None, true).await.unwrap();
        assert_eq!(live["scroll_offset"], 0);
        assert_eq!(live["generation"], session.live_snapshot().generation);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "four\r\na      b");
        assert_eq!(scrolled["generation"], session.frames.load().generation);
        assert_eq!(session.frames.load().scroll_offset, 3);
    }
}
