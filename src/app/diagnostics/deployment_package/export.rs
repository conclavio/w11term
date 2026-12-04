use super::*;

#[derive(Default)]
pub(in crate::app::diagnostics) struct State {
    job: Option<Job>,
    feedback: Option<String>,
}

struct Job {
    ticket: Arc<()>,
    cancel: TransferCancel,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl State {
    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        StackPanel::new().spacing(2.0).children((
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(self.job.is_none())
                .on_click(ctx.callback(|_| message(Action::ExportMarkdown)))
                .content("Save comparison as Markdown…"),
            self.feedback
                .as_deref()
                .map_or_else(View::empty, |feedback| text(feedback).into()),
        ))
    }

    pub(super) fn start(
        &mut self,
        paths: &[PathBuf; 2],
        comparison: &Arc<Comparison>,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if self.job.is_some() {
            return;
        }
        let Some(owner) = crate::input::window() else {
            self.feedback = Some("The window is unavailable.".into());
            return;
        };
        let owner = owner.0 as usize;
        let paths = paths.clone();
        let comparison = Arc::clone(comparison);
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        self.job = Some(Job {
            ticket: Arc::clone(&ticket),
            cancel: cancel.clone(),
        });
        self.feedback = None;
        let ready = move |result| message(Action::MarkdownExported(Arc::clone(&ticket), result));
        let rejected = ready(Err(
            "The deployment comparison writer is unavailable.".into()
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = (|| -> anyhow::Result<Option<PathBuf>> {
                    let Some(file) = file_picker::pick(
                        owner,
                        file_picker::Purpose::SaveDeploymentSettingsComparison,
                    )?
                    else {
                        return Ok(None);
                    };
                    comparison.save_markdown(
                        &file.path,
                        paths.each_ref().map(PathBuf::as_path),
                        &cancel,
                    )?;
                    Ok(Some(file.path))
                })();
                ready(result.map_err(|error| format!("{error:#}")))
            },
            rejected,
        );
    }

    pub(super) fn complete(&mut self, ticket: &Arc<()>, result: Result<Option<PathBuf>, String>) {
        if self
            .job
            .as_ref()
            .is_none_or(|job| !Arc::ptr_eq(&job.ticket, ticket))
        {
            return;
        }
        self.job = None;
        self.feedback = match result {
            Ok(None) => None,
            Ok(Some(path)) => Some(format!(
                "Saved Markdown comparison  {}",
                safe_text(&path.to_string_lossy())
            )),
            Err(error) => Some(format!(
                "Could not save Markdown comparison. {}",
                safe_text(&error)
            )),
        };
    }
}
