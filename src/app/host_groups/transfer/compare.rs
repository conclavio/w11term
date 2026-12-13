use super::*;
use std::collections::BTreeMap;
use tokio::{sync::mpsc, task::JoinSet};
use w11term::{
    diagnostic_text::{approval_text, approval_text_preview},
    sftp::{Job, Operation, TransferCancel, validate_group_upload_path},
};

// One bounded text snapshot per host, at most 16 MiB before deduplication.
const HOST_LIMIT: usize = 64;

pub(in crate::app::host_groups) fn available(selected: &[Target]) -> bool {
    selected.len() <= HOST_LIMIT
        && selected
            .iter()
            .filter(|host| host.connected && Direction::Download.allows(host.state))
            .nth(1)
            .is_some()
}

fn valid_path(path: &str) -> bool {
    path.starts_with('/') && validate_group_upload_path(path).is_ok()
}

pub enum Action {
    Path(String),
    Read(String),
    Select { side: usize, row: usize },
    Inspect([usize; 2]),
    Back,
    Cancel,
    Finished(Result<Report, String>),
}

pub(super) struct PageState {
    hosts: Vec<Offer>,
    path: String,
    phase: Phase,
}

enum Phase {
    Review,
    Reading { _guard: InFlight },
    Finished(Result<Report, String>),
}

struct InFlight(TransferCancel);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub struct Report {
    versions: Vec<Arc<str>>,
    rows: Vec<Result<usize, String>>,
    pair: Option<[usize; 2]>,
}

impl Report {
    fn from_reads(reads: Vec<Result<Arc<str>, String>>) -> Self {
        // Use the reviewed order, even when the last host answers first.
        let mut indices = BTreeMap::new();
        let mut versions = Vec::new();
        let rows: Vec<_> = reads
            .into_iter()
            .map(|read| {
                read.map(|text| {
                    *indices.entry(Arc::clone(&text)).or_insert_with(|| {
                        versions.push(text);
                        versions.len() - 1
                    })
                })
            })
            .collect();
        let pair = rows.iter().position(Result::is_ok).and_then(|first| {
            rows.iter()
                .position(|row| row.is_ok() && *row != rows[first])
                .map(|other| [first, other])
        });
        Self {
            versions,
            rows,
            pair,
        }
    }

    fn select(&mut self, side: usize, row: usize) {
        if side >= 2 || !self.rows.get(row).is_some_and(Result::is_ok) {
            return;
        }
        if let Some(pair) = &mut self.pair {
            if row == pair[1 - side] {
                pair.swap(0, 1);
            } else {
                pair[side] = row;
            }
        }
    }

    fn selectors(
        &self,
        hosts: &[Offer],
        send: impl Fn(Action) -> Message + Copy + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(pair) = self.pair else {
            return View::empty();
        };
        let selector = |side: usize, label: &'static str| {
            let choices = self
                .rows
                .iter()
                .enumerate()
                .filter_map(|(row, version)| {
                    Some((
                        row,
                        format!("V{} · {}", version.as_ref().ok()? + 1, hosts[row].name),
                    ))
                })
                .collect::<Vec<_>>();
            let selected = choices.iter().position(|(row, _)| *row == pair[side]);
            StackPanel::new()
                .grid_column(side as i32)
                .spacing(4.0)
                .children((
                    TextBlock::new().text(label),
                    ComboBox::new()
                        .min_width(0.0)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .automation_name(label)
                        .items_source(choices.iter().map(|(_, label)| label.as_str()))
                        .selected_index(selected)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index
                                .and_then(|index| choices.get(index))
                                .map_or(Message::ControlIdle, |&(row, _)| {
                                    send(Action::Select { side, row })
                                })
                        })),
                ))
        };
        Grid::new()
            .column_spacing(8.0)
            .columns([GridLength::STAR, GridLength::STAR, GridLength::Auto])
            .children((
                selector(0, "Reference host"),
                selector(1, "Compare with"),
                Button::new()
                    .grid_column(2)
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .on_click(ctx.callback(move |_| send(Action::Inspect(pair))))
                    .content("View differences"),
            ))
    }

    fn summary(&self) -> String {
        let count = self.rows.iter().filter(|row| row.is_ok()).count();
        let missing = self.rows.len() - count;
        let versions = self.versions.len();
        if missing == 0 && versions == 1 {
            return format!("All {count} files match");
        }
        let mut summary = match (count, versions) {
            (0 | 1, _) => "Too few files to compare".to_owned(),
            (_, 1) => format!("{count} readable files match"),
            _ => format!("{versions} versions across {count} files"),
        };
        if missing > 0 {
            summary.push_str(&format!(" · {missing} unavailable"));
        }
        summary
    }
}

fn message(id: TabId, revision: u64, action: Action) -> Message {
    Message::HostGroup(super::super::Action::Transfer(
        id,
        super::Action::Compare(revision, action),
    ))
}

impl PageState {
    pub(super) fn view(&self, id: TabId, revision: u64, ctx: &ViewContext<TerminalApp>) -> View {
        let send = move |action| message(id, revision, action);
        let path = self.path.clone();
        let count = self
            .hosts
            .iter()
            .filter(|host| host.generation.is_some())
            .count();
        let reading = matches!(self.phase, Phase::Reading { .. });
        let review = matches!(self.phase, Phase::Review);
        let description = match &self.phase {
            Phase::Review if !path.is_empty() && !valid_path(&path) =>
                "Enter an absolute path with a filename, such as /etc/hosts.".into(),
            Phase::Review => "Read one UTF-8 file up to 256 KiB per host over SFTP. Line endings count. No files are saved.".into(),
            Phase::Reading { .. } => format!("Reading from {count} hosts…"),
            Phase::Finished(Ok(report)) => report.summary(),
            Phase::Finished(Err(error)) => error.clone(),
        };
        let editor: View = if review {
            TextBox::new()
                .automation_name("Remote file path")
                .placeholder_text("/etc/hosts")
                .text(&path)
                .on_text_changed(ctx.callback(move |text| send(Action::Path(text))))
                .into()
        } else {
            context_label(approval_text(&path))
        };
        let selectors = match &self.phase {
            Phase::Finished(Ok(report)) => report.selectors(&self.hosts, send, ctx),
            _ => View::empty(),
        };
        let rows = self.hosts.iter().enumerate().map(|(index, host)| {
            let name = &host.name;
            let label = match &self.phase {
                Phase::Finished(Ok(report)) => match &report.rows[index] {
                    Ok(version) => format!(
                        "Version {} · {name} · {} bytes",
                        version + 1,
                        report.versions[*version].len()
                    ),
                    Err(error) => format!("Unavailable · {name} · {error}"),
                },
                _ if host.generation.is_none() => format!("{name} · Unavailable"),
                _ => name.clone(),
            };
            KeyedView::new(host.pane.to_string(), context_label(label))
        });
        Grid::new()
            .margin(16.0)
            .row_spacing(8.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new()
                        .font_size(24.0)
                        .text("Compare file across SSH hosts"),
                    editor,
                    context_label(description),
                    selectors,
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            if reading {
                                Button::new()
                                    .on_click(ctx.callback(move |_| send(Action::Cancel)))
                                    .content("Cancel comparison")
                            } else {
                                Button::new()
                                    .style(ButtonStyle::Accent)
                                    .is_enabled(valid_path(&path))
                                    .on_click(
                                        ctx.callback(move |_| send(Action::Read(path.clone()))),
                                    )
                                    .content(if review {
                                        format!("Compare on {count} hosts")
                                    } else {
                                        "Compare again".into()
                                    })
                            },
                            Button::new()
                                .on_click(ctx.callback(move |_| send(Action::Back)))
                                .content("Back to host group"),
                        )),
                )),
                ScrollViewer::new()
                    .grid_row(1)
                    .content(StackPanel::new().spacing(8.0).keyed_children(rows)),
            ))
    }
}

impl TerminalApp {
    pub(super) fn review_group_file(&mut self, id: TabId, checked: BTreeSet<u64>) {
        let hosts = self.group_transfer_offers(id, Direction::Download, Some(&checked));
        if hosts.len() <= HOST_LIMIT
            && hosts
                .iter()
                .filter(|host| host.generation.is_some())
                .nth(1)
                .is_some()
            && let Some(page) = self.host_group_mut(id)
        {
            page.transfer.revision += 1;
            page.transfer.view = Some(Current::Compare(PageState {
                hosts,
                path: String::new(),
                phase: Phase::Review,
            }));
        }
    }

    pub(super) fn group_file_action(
        &mut self,
        id: TabId,
        revision: u64,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if !matches!(action, Action::Finished(_)) && self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(page) = self.host_group_by_id_mut(id) else {
            return;
        };
        let Some(Current::Compare(view)) = &mut page.transfer.view else {
            return;
        };
        if page.transfer.revision != revision {
            return;
        }
        match action {
            Action::Back => page.transfer.view = None,
            Action::Path(path) if matches!(view.phase, Phase::Review) => view.path = path,
            Action::Cancel if matches!(view.phase, Phase::Reading { .. }) => {
                page.transfer.revision += 1;
                view.phase = Phase::Review;
            }
            Action::Finished(result) if matches!(view.phase, Phase::Reading { .. }) => {
                view.phase = Phase::Finished(result);
            }
            Action::Select { side, row } => {
                if let Phase::Finished(Ok(report)) = &mut view.phase {
                    report.select(side, row);
                }
            }
            Action::Inspect(pair) => {
                if let Phase::Finished(Ok(report)) = &view.phase
                    && report.pair == Some(pair)
                {
                    let snapshots = pair.map(|row| {
                        let name = &view.hosts[row].name;
                        let version = *report.rows[row]
                            .as_ref()
                            .expect("only readable hosts are selectable");
                        let label = format!(
                            "Version {} · {} · {}",
                            version + 1,
                            approval_text(name),
                            approval_text(&view.path)
                        );
                        (label, Arc::clone(&report.versions[version]))
                    });
                    self.inspect_group_snapshots(snapshots, ctx);
                }
            }
            Action::Read(path)
                if !matches!(view.phase, Phase::Reading { .. })
                    && view.path == path
                    && valid_path(&path) =>
            {
                let hosts = view.hosts.clone();
                let cancel = TransferCancel::default();
                view.phase = Phase::Reading {
                    _guard: InFlight(cancel.clone()),
                };
                page.transfer.revision += 1;
                let revision = page.transfer.revision;
                let roster = self.host_group_targets();
                let Some(page) = self.host_group_mut(id) else {
                    return;
                };
                let selected = page.selected_shown(&roster);
                let readers = hosts
                    .into_iter()
                    .map(|host| {
                        let expected = host.generation.ok_or("Unavailable at review")?;
                        if !selected.contains(&host.pane) {
                            return Err("No longer selected and shown");
                        }
                        let (session, generation) = self
                            .group_transfer_connection(host.pane, Direction::Download)
                            .filter(|(_, generation)| *generation == expected)
                            .ok_or("SSH connection changed")?;
                        Ok(Reader {
                            generation,
                            input: session.input.clone(),
                        })
                    })
                    .collect();
                let failed = "Could not start file comparison.";
                ctx.spawn_background_with_rejection(
                    move |stop| {
                        if stop.is_cancelled() {
                            cancel.cancel();
                        }
                        let result = read_group(readers, path, cancel);
                        message(id, revision, Action::Finished(result))
                    },
                    message(id, revision, Action::Finished(Err(failed.into()))),
                );
            }
            _ => {}
        }
    }
}

struct Reader {
    generation: u64,
    input: mpsc::UnboundedSender<Command>,
}

impl Reader {
    async fn read(self, path: String, cancel: TransferCancel) -> Result<Arc<str>, String> {
        if cancel.is_cancelled() {
            return Err("Cancelled".into());
        }
        let (reply, receive) = oneshot::channel();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        let job = Job {
            expected_generation: Some(self.generation),
            operation: Operation::PreviewText { path },
            deadline,
            reply,
            progress: None,
            cancel: Some(cancel),
        };
        self.input
            .send(Command::Sftp(job))
            .map_err(|_| "SSH pane closed")?;
        let mut reply = tokio::time::timeout_at(deadline, receive)
            .await
            .map_err(|_| "Read timed out")?
            .map_err(|_| "SSH connection closed")?
            .map_err(|error| approval_text_preview(&error, 240))?;
        match reply["text"].take() {
            serde_json::Value::String(text) => Ok(text.into()),
            _ => Err("No text returned".into()),
        }
    }
}

fn read_group(
    readers: Vec<Result<Reader, &'static str>>,
    path: String,
    cancel: TransferCancel,
) -> Result<Report, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|_| "Could not start file comparison.")?;
    runtime.block_on(async {
        let mut active = JoinSet::new();
        let mut reads = vec![Err("Read interrupted".to_owned()); readers.len()];
        let mut pending = readers.into_iter().enumerate();
        loop {
            while active.len() < run::PARALLEL_HOSTS
                && let Some((index, reader)) = pending.next()
            {
                if cancel.is_cancelled() {
                    return Err("Cancelled".into());
                }
                match reader {
                    Err(reason) => reads[index] = Err(reason.to_owned()),
                    Ok(reader) => {
                        let path = path.clone();
                        let cancel = cancel.clone();
                        active.spawn(async move { (index, reader.read(path, cancel).await) });
                    }
                }
            }
            let Some(result) = active.join_next().await else {
                break;
            };
            if let Ok((index, read)) = result {
                reads[index] = read;
            }
        }
        Ok(Report::from_reads(reads))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_preserve_exact_bytes_and_first_seen_order() {
        let result = Report::from_reads(
            ["z\r\n", "a", "z\r\n", "z\n", "", "\u{feff}a", "a"]
                .into_iter()
                .map(|text| Ok(text.into()))
                .collect(),
        );
        assert_eq!(result.rows, [0, 1, 0, 2, 3, 4, 1].map(Ok));
        assert_eq!(result.summary(), "5 versions across 7 files");
    }

    #[test]
    fn comparison_defaults_to_distinct_files_and_can_reverse_direction() {
        let mut result = Report::from_reads(vec![
            Err("missing".into()),
            Ok("a".into()),
            Ok("a".into()),
            Ok("b".into()),
        ]);
        assert_eq!(result.pair, Some([1, 3]));
        result.select(0, 3);
        assert_eq!(result.pair, Some([3, 1]));
        result.select(1, 2);
        result.select(0, 0);
        result.select(1, 4);
        assert_eq!(result.pair, Some([3, 2]));
        assert_eq!(
            Report::from_reads(vec![Ok("x".into()), Ok("x".into())]).pair,
            None
        );
    }

    #[test]
    fn incomplete_results_never_claim_every_host_matches() {
        let file = Ok(Arc::from("same"));
        let missing = Err("Missing".to_owned());
        assert_eq!(
            Report::from_reads(vec![missing.clone(), file.clone(), file.clone()]).summary(),
            "2 readable files match · 1 unavailable"
        );
        assert_eq!(
            Report::from_reads(vec![file.clone(), missing.clone()]).summary(),
            "Too few files to compare · 1 unavailable"
        );
        assert_eq!(
            Report::from_reads(vec![missing.clone(), missing]).summary(),
            "Too few files to compare · 2 unavailable"
        );
        assert_eq!(
            Report::from_reads(vec![file.clone(), file]).summary(),
            "All 2 files match"
        );
    }
}
