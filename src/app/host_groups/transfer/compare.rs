use super::*;
mod capture;
mod export;
mod follow_up;
mod results_filter;
mod verification;
mod verified_text;
use capture::{Mode, Reader, Snapshot, read_group};
use results_filter::Show;
use std::collections::BTreeMap;
use w11term::{
    diagnostic_text::{approval_text, approval_text_preview},
    sftp::{TransferCancel, validate_group_upload_path},
};

// Up to 16 MiB of text per check before deduplication. Keep only the first and latest
// completed checks. A new check can be cancelled without losing either one.
use w11term::sftp::group_file_report::MAX_HOSTS as HOST_LIMIT;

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

type TextPair = [(String, Arc<str>); 2];

pub enum Action {
    Path(String),
    Mode(Mode),
    Read(String, Mode),
    Select { side: usize, row: usize },
    Inspect([usize; 2]),
    ReadTextPair([usize; 2]),
    Verified(Result<TextPair, String>),
    InspectLocal(usize),
    Reveal(usize),
    InspectChange { row: usize, saved: bool },
    Show(Show),
    UseHosts(BTreeSet<u64>),
    SaveJson,
    Verify(verification::Action),
    Back,
    Cancel,
    Finished(Result<Report, String>),
}

pub(super) struct PageState {
    hosts: Vec<Offer>,
    path: String,
    mode: Mode,
    reading: Option<Reading>,
    report: Option<Report>,
    notice: Option<String>,
}

struct InFlight(TransferCancel);

struct Reading {
    _guard: InFlight,
    pair: Option<[usize; 2]>,
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub struct Report {
    completed_at: Arc<str>,
    versions: Vec<Snapshot>,
    rows: Vec<Result<usize, String>>,
    pair: Option<[usize; 2]>,
    history: Option<History>,
    show: Show,
    verify: Box<verification::Verification>,
}

#[derive(Clone)]
struct Baseline {
    completed_at: Arc<str>,
    files: Arc<[Option<Snapshot>]>,
}

struct History {
    first: Baseline,
    changes: Vec<Change>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum Change {
    Same,
    Changed,
    Recovered,
    Lost,
    Unavailable,
}

impl Change {
    fn caption(self) -> &'static str {
        match self {
            Self::Same => " · Unchanged",
            Self::Changed => " · Changed since first check",
            Self::Recovered => " · Now readable",
            Self::Lost => " · Previously readable",
            Self::Unavailable => "",
        }
    }
}

impl Report {
    fn from_reads(reads: Vec<Result<Snapshot, String>>) -> Self {
        // Use the reviewed order, even when the last host answers first.
        let mut indices = BTreeMap::new();
        let mut versions = Vec::new();
        let rows: Vec<_> = reads
            .into_iter()
            .map(|read| {
                read.map(|snapshot| {
                    *indices.entry(snapshot.clone()).or_insert_with(|| {
                        versions.push(snapshot);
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
            completed_at: chrono::Local::now().to_rfc3339().into(),
            versions,
            rows,
            pair,
            history: None,
            show: Show::All,
            verify: Box::default(),
        }
    }

    fn snapshot(&self, row: usize) -> Option<&Snapshot> {
        self.versions.get(*self.rows.get(row)?.as_ref().ok()?)
    }

    fn baseline(&self) -> Baseline {
        if let Some(history) = &self.history {
            return history.first.clone();
        }
        let files = (0..self.rows.len())
            .map(|row| self.snapshot(row).cloned())
            .collect();
        Baseline {
            completed_at: self.completed_at.clone(),
            files,
        }
    }

    fn compare_to_first(mut self, first: Option<Baseline>) -> Self {
        if let Some(first) = first {
            let changes = first
                .files
                .iter()
                .enumerate()
                .map(|(row, original)| match (original, self.snapshot(row)) {
                    (Some(before), Some(after)) if before == after => Change::Same,
                    (Some(_), Some(_)) => Change::Changed,
                    (None, Some(_)) => Change::Recovered,
                    (Some(_), None) => Change::Lost,
                    (None, None) => Change::Unavailable,
                })
                .collect();
            self.history = Some(History { first, changes });
        }
        self
    }

    fn changed_pair(&self, row: usize, label: &str) -> Option<[(String, Arc<str>); 2]> {
        let history = self.history.as_ref()?;
        if history.changes.get(row) != Some(&Change::Changed) {
            return None;
        }
        Some([
            (
                format!("First check · {label}"),
                history.first.files[row].as_ref()?.text()?,
            ),
            (
                format!("Latest check · {label}"),
                self.snapshot(row)?.text()?,
            ),
        ])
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
        let local = self.verify.local_label();
        let selector = |side: usize, label: &'static str, selected_row: usize| {
            let choices = self
                .rows
                .iter()
                .enumerate()
                .filter_map(|(row, version)| {
                    if local.is_some() && self.matches_expected(row) != Some(false) {
                        return None;
                    }
                    Some((
                        row,
                        format!("V{} · {}", version.as_ref().ok()? + 1, hosts[row].name),
                    ))
                })
                .collect::<Vec<_>>();
            let selected = choices.iter().position(|(row, _)| *row == selected_row);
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
        let (reference, other, host_pair, read_status) = if let Some(label) = &local {
            let Some(row) = self.local_target() else {
                return context_label(label);
            };
            (context_label(label), row, None, None)
        } else if let Some(pair) = self.pair {
            let reference = selector(0, "Reference host", pair[0]);
            let read_status = if self
                .snapshot(pair[0])
                .and_then(Snapshot::hash_only)
                .is_some()
            {
                if self
                    .versions
                    .iter()
                    .filter(|file| verified_text::allows_text(file))
                    .nth(1)
                    .is_none()
                {
                    return reference;
                }
                Some(self.hash_pair_status(pair))
            } else {
                None
            };
            (reference, pair[1], Some(pair), read_status)
        } else {
            return View::empty();
        };
        Grid::new()
            .column_spacing(8.0)
            .columns([GridLength::STAR, GridLength::STAR, GridLength::Auto])
            .children((
                reference,
                selector(1, "Compare with", other),
                Button::new()
                    .grid_column(2)
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .is_enabled(!self.verify.pending() && !matches!(read_status, Some(Err(_))))
                    .on_click(ctx.callback(move |_| {
                        send(match host_pair {
                            Some(pair) if read_status.is_some() => Action::ReadTextPair(pair),
                            Some(pair) => Action::Inspect(pair),
                            None => Action::InspectLocal(other),
                        })
                    }))
                    .content(match read_status {
                        Some(Ok(())) => "Read text differences",
                        Some(Err(reason)) => reason,
                        None => "View differences",
                    }),
            ))
    }

    fn summary(&self) -> String {
        if let Some(summary) = self.verified_summary() {
            return summary;
        }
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
    fn reveal_target(&self, row: usize) -> Option<(u64, u64, String, String)> {
        let report = self.report.as_ref()?;
        let host = self.hosts.get(row)?;
        report.snapshot(row)?;
        if self.reading.is_some()
            || report.verify.pending()
            || !report.visible(row)
            || !valid_path(&self.path)
        {
            return None;
        }
        let (directory, Some(name)) = crate::app::sftp_transfers::remote_location(&self.path)?
        else {
            return None;
        };
        Some((
            host.pane,
            host.generation?,
            directory.to_owned(),
            name.to_owned(),
        ))
    }

    pub(super) fn view(&self, id: TabId, revision: u64, ctx: &ViewContext<TerminalApp>) -> View {
        let send = move |action| message(id, revision, action);
        let path = self.path.clone();
        let mode = self.mode;
        let count = self
            .hosts
            .iter()
            .filter(|host| host.generation.is_some())
            .count();
        let reading = self.reading.is_some();
        let reading_pair = self.reading.as_ref().and_then(|reading| reading.pair);
        let report = self.report.as_ref().filter(|_| !reading);
        let review = !reading && report.is_none();
        let verify = report.map(|report| &report.verify);
        let picking = verify.is_some_and(|state| state.pending());
        let description = match report {
            _ if reading_pair.is_some() => {
                context_label("Reading and verifying the two selected files…")
            }
            _ if reading => context_label(format!("Reading from {count} hosts…")),
            None if !path.is_empty() && !valid_path(&path) => {
                context_label("Enter an absolute path with a filename, such as /etc/hosts.")
            }
            None => context_label(mode.description(count)),
            Some(report) => report.summary_view(id, revision, mode, ctx),
        };
        let editor: View = if review {
            let path_field = TextBox::new()
                .automation_name("Remote file path")
                .placeholder_text("/etc/hosts")
                .text(&path)
                .on_text_changed(ctx.callback(move |text| send(Action::Path(text))));
            StackPanel::new().spacing(4.0).children((
                path_field,
                CheckBox::new()
                    .is_checked(mode == Mode::Sha256)
                    .on_is_checked_changed(ctx.callback(move |on| {
                        send(Action::Mode(if on { Mode::Sha256 } else { Mode::Text }))
                    }))
                    .content("Compare by SHA-256"),
            ))
        } else {
            let label = approval_text(&path);
            context_label(match mode {
                Mode::Text => label,
                Mode::Sha256 => format!("SHA-256 · {label}"),
            })
        };
        let selectors = report.map_or_else(View::empty, |report| {
            report.selectors(&self.hosts, send, ctx)
        });
        let rows = self
            .hosts
            .iter()
            .enumerate()
            .filter(|(index, _)| reading_pair.is_none_or(|rows| rows.contains(index)))
            .filter(|(index, _)| report.is_none_or(|report| report.visible(*index)))
            .map(|(index, host)| {
                let name = &host.name;
                let mut label = match report {
                    Some(report) => match &report.rows[index] {
                        Ok(version) => format!(
                            "Version {} · {name} · {} bytes",
                            version + 1,
                            report.versions[*version].bytes()
                        ),
                        Err(error) => format!("Unavailable · {name} · {error}"),
                    },
                    _ if host.generation.is_none() => format!("{name} · Unavailable"),
                    _ => name.clone(),
                };
                let change = report
                    .and_then(|report| report.history.as_ref())
                    .map(|history| history.changes[index]);
                if let Some(change) = change {
                    label.push_str(change.caption());
                }
                if let Some(report) = report {
                    report.describe_saved(index, &mut label);
                }
                if let Some(report) = report
                    && report.verify.local_text.is_some()
                {
                    match report.matches_expected(index) {
                        Some(true) => label.push_str(" · Matches local file"),
                        Some(false) => label.push_str(" · Differs from local file"),
                        None => {}
                    }
                }
                let saved = mode == Mode::Text
                    && report.is_some_and(|report| report.show == Show::SavedChanges);
                let row = if let Some(report) = report
                    && let Some(digest) = report.snapshot(index).and_then(Snapshot::hash_only)
                {
                    match report.matches_expected(index) {
                        Some(true) => label.push_str(" · Matches expected"),
                        Some(false) => label.push_str(" · Digest mismatch"),
                        None => {}
                    }
                    let mut details = format!("{label}\nSHA-256  {digest}");
                    if change == Some(Change::Changed)
                        && let Some(first) = report
                            .history
                            .as_ref()
                            .and_then(|history| history.first.files[index].as_ref())
                        && let Some(before) = first.hash_only()
                    {
                        details.push_str(&format!("\nFirst check  {before}"));
                    }
                    if let Some(saved) = &report.verify.saved
                        && let Some(file) = &saved.files[index]
                        && file.sha256 != digest
                    {
                        details.push_str(&format!("\nSaved file  {}", file.sha256));
                    }
                    TextBlock::new()
                        .text(details)
                        .is_text_selection_enabled(true)
                        .text_wrapping(TextWrapping::Wrap)
                        .into()
                } else if saved && report.and_then(|report| report.saved_text(index)).is_none() {
                    context_label(format!("{label} · No captured text matches the saved file"))
                } else if saved || change == Some(Change::Changed) {
                    let action = if saved {
                        "View saved change"
                    } else {
                        "View change"
                    };
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            context_label(label),
                            Button::new()
                                .grid_column(1)
                                .style(ButtonStyle::Subtle)
                                .automation_name(format!("{action} on {name}"))
                                .on_click(ctx.callback(move |_| {
                                    send(Action::InspectChange { row: index, saved })
                                }))
                                .content(action),
                        ))
                } else {
                    context_label(label)
                };
                let row = if host.generation.is_some()
                    && report.and_then(|r| r.snapshot(index)).is_some()
                {
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(4.0)
                        .children((
                            row,
                            title_tools::button(&format!("Show in SSH Files · {name}"))
                                .grid_column(1)
                                .is_enabled(!picking)
                                .on_click(ctx.callback(move |_| send(Action::Reveal(index))))
                                .content(FontIcon::new().glyph("\u{e8b7}"))
                                .tooltip_with(title_tools::below(
                                    "Show the current file in SSH Files",
                                )),
                        ))
                } else {
                    row
                };
                KeyedView::new(host.pane.to_string(), row)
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
                    verify.map_or_else(View::empty, |state| state.view(mode, send, ctx)),
                    description,
                    report
                        .and_then(Report::saved_summary)
                        .map_or_else(View::empty, context_label),
                    self.notice.as_ref().map_or_else(View::empty, context_label),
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
                                    .is_enabled(valid_path(&path) && !picking)
                                    .on_click(
                                        ctx.callback(move |_| {
                                            send(Action::Read(path.clone(), mode))
                                        }),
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
                            self.follow_up(send, ctx),
                        )),
                )),
                ScrollViewer::new().grid_row(1).content(
                    if report
                        .is_some_and(|report| !(0..self.hosts.len()).any(|row| report.visible(row)))
                    {
                        context_label("No hosts match this filter.")
                    } else {
                        StackPanel::new().spacing(8.0).keyed_children(rows)
                    },
                ),
            ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn control_group_file_snapshot(
        &self,
        id: TabId,
        path: String,
    ) -> Result<w11term::control::GroupFileCapture, String> {
        let Some(AppTab {
            page: Page::HostGroup(page),
            ..
        }) = self.tabs.get(id)
        else {
            return Err(format!("Unknown SSH group tab {id} in this window"));
        };
        let roster = self.host_group_targets();
        let selected = page.selected_shown(&roster);
        if !(2..=HOST_LIMIT).contains(&selected.len()) {
            return Err(format!("Choose 2 to {HOST_LIMIT} checked, shown SSH hosts"));
        }
        // Resolve each sender and generation together. Never reacquire a pane by ID
        // after a slot in the read queue becomes available.
        let (hosts, readers): (Vec<_>, Vec<_>) = roster
            .into_iter()
            .filter(|target| selected.contains(&target.pane))
            .map(|target| {
                let reader = self
                    .group_transfer_connection(target.pane, Direction::Download)
                    .map(|(session, generation)| Reader {
                        generation,
                        input: session.input.clone(),
                    });
                let host = Offer {
                    pane: target.pane,
                    name: target.name,
                    address: target.names.address().to_owned(),
                    generation: reader.as_ref().map(|reader| reader.generation),
                };
                (host, reader.ok_or("Unavailable at review"))
            })
            .unzip();
        let addresses = hosts.iter().map(|host| host.address.clone()).collect();
        Ok(w11term::control::GroupFileCapture::new(
            addresses,
            async move {
                let guard = InFlight(TransferCancel::default());
                let mode = Mode::Sha256;
                let report =
                    capture::collect_group(readers, path.clone(), mode, guard.0.clone()).await?;
                Ok(export::Export::capture(&hosts, path, mode, &report).document())
            },
        ))
    }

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
                mode: Mode::Text,
                reading: None,
                report: None,
                notice: None,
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
        if !matches!(
            action,
            Action::Finished(_)
                | Action::Verified(_)
                | Action::Verify(verification::Action::Loaded(..))
        ) && self.tabs.active_id() != Some(id)
        {
            return;
        }
        let show_diff = matches!(action, Action::Verified(_))
            && self.tabs.active_id() == Some(id)
            && self.can_open_window_dialog();
        if matches!(action, Action::Reveal(_))
            && (self.picker.is_some()
                || self.switcher.is_some()
                || self.export.pending.is_some()
                || !self.can_open_window_dialog())
        {
            return;
        }
        let owner = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize);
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
            Action::UseHosts(offered) => self.use_file_result_hosts(id, offered),
            Action::Reveal(row) => {
                let Some((pane, generation, directory, name)) = view.reveal_target(row) else {
                    return;
                };
                view.notice = None;
                if let Err(reason) =
                    self.reveal_sftp_item(pane, generation, &directory, Some(&name), ctx)
                    && let Some(page) = self.host_group_mut(id)
                    && let Some(Current::Compare(view)) = &mut page.transfer.view
                {
                    view.notice = Some(reason.into());
                }
            }
            Action::SaveJson => {
                if let Some(export) = view.capture_export()
                    && self.export.pending.is_none()
                {
                    self.begin_text_export(
                        text_export::Subject::HostGroupFiles,
                        move |file| export.write_json(file),
                        ctx,
                    );
                }
            }
            Action::Mode(mode) if view.reading.is_none() && view.report.is_none() => {
                view.mode = mode;
                view.notice = None;
            }
            Action::Path(path) if view.reading.is_none() && view.report.is_none() => {
                view.path = path;
                view.notice = None;
            }
            Action::Cancel if view.reading.is_some() => {
                page.transfer.revision += 1;
                view.reading = None;
            }
            Action::Verified(result)
                if view
                    .reading
                    .as_ref()
                    .is_some_and(|reading| reading.pair.is_some()) =>
            {
                view.reading = None;
                match result {
                    Ok(pair) if show_diff => self.inspect_group_snapshots(pair, ctx),
                    Ok(_) => view.notice = Some(
                        "The comparison was in the background. Choose Read text differences again."
                            .into(),
                    ),
                    Err(error) => view.notice = Some(error),
                }
            }
            Action::Finished(result)
                if view
                    .reading
                    .as_ref()
                    .is_some_and(|reading| reading.pair.is_none()) =>
            {
                view.reading = None;
                match result {
                    Ok(mut report) => {
                        if let Some(previous) = &mut view.report {
                            report.verify = std::mem::take(&mut previous.verify);
                            report.restore_selection(previous);
                        }
                        view.report = Some(report);
                    }
                    Err(error) => view.notice = Some(error),
                }
            }
            Action::Verify(event) if view.reading.is_none() => {
                use verification::Action as Verify;
                let allowed = match &event {
                    Verify::PickText | Verify::ClearText => view.mode == Mode::Text,
                    Verify::PickSaved
                    | Verify::ClearSaved
                    | Verify::Cancel
                    | Verify::Loaded(..) => true,
                    _ => view.mode == Mode::Sha256,
                };
                if !allowed {
                    return;
                }
                if let Some(report) = &mut view.report {
                    report.verify_action(
                        id,
                        revision,
                        event,
                        owner,
                        || verification::Scope {
                            path: view.path.clone(),
                            addresses: view.hosts.iter().map(|host| host.address.clone()).collect(),
                        },
                        ctx,
                    );
                }
            }
            Action::Show(show) if view.reading.is_none() => {
                if let Some(report) = &mut view.report
                    && show.available(report)
                {
                    report.show = show;
                    view.notice = None;
                }
            }
            Action::Select { side, row } if view.reading.is_none() => {
                if let Some(report) = &mut view.report {
                    if report.verify.local_text.is_some() {
                        if side == 1 && report.matches_expected(row) == Some(false) {
                            report.verify.local_row = Some(row);
                        }
                    } else {
                        report.select(side, row);
                    }
                }
            }
            Action::InspectLocal(row) if view.reading.is_none() => {
                if let Some(report) = &view.report
                    && !report.verify.pending()
                    && report.local_target() == Some(row)
                    && let Some(label) = report.verify.local_label()
                    && let Some(text) = report.verify.local_text.clone()
                    && let Some(remote) = report.snapshot(row).and_then(Snapshot::text)
                {
                    let target = format!(
                        "{} · {}",
                        approval_text(&view.hosts[row].name),
                        approval_text(&view.path)
                    );
                    self.inspect_group_snapshots([(label, text), (target, remote)], ctx);
                }
            }
            Action::InspectChange { row, saved } if view.reading.is_none() => {
                if let Some(report) = &view.report
                    && !report.verify.pending()
                    && saved == (report.show == Show::SavedChanges)
                    && let Some(host) = view.hosts.get(row)
                    && report.visible(row)
                {
                    let label = format!(
                        "{} · {}",
                        approval_text(&host.name),
                        approval_text(&view.path)
                    );
                    let pair = if saved {
                        report
                            .saved_text(row)
                            .zip(report.snapshot(row).and_then(Snapshot::text))
                            .map(|(before, after)| {
                                [
                                    (format!("Matches saved version · {label}"), before),
                                    (format!("Latest check · {label}"), after),
                                ]
                            })
                    } else {
                        report.changed_pair(row, &label)
                    };
                    if let Some(pair) = pair {
                        self.inspect_group_snapshots(pair, ctx);
                    }
                }
            }
            Action::ReadTextPair(rows) if view.reading.is_none() && view.mode == Mode::Sha256 => {
                let Some(report) = view
                    .report
                    .as_ref()
                    .filter(|report| report.can_read_pair(rows))
                else {
                    return;
                };
                let pair = verified_text::Pair {
                    hosts: rows.map(|row| view.hosts[row].clone()),
                    files: rows.map(|row| report.snapshot(row).unwrap().clone()),
                    path: view.path.clone(),
                };
                let cancel = TransferCancel::default();
                view.reading = Some(Reading {
                    _guard: InFlight(cancel.clone()),
                    pair: Some(rows),
                });
                view.notice = None;
                page.transfer.revision += 1;
                let revision = page.transfer.revision;
                self.read_verified_pair(id, revision, pair, cancel, ctx);
            }
            Action::Inspect(pair) if view.reading.is_none() && view.mode == Mode::Text => {
                if let Some(report) = &view.report
                    && report.verify.local_text.is_none()
                    && report.pair == Some(pair)
                {
                    let snapshots = pair.map(|row| {
                        let name = &view.hosts[row].name;
                        let version = *report.rows[row].as_ref().ok()?;
                        let label = format!(
                            "Version {} · {} · {}",
                            version + 1,
                            approval_text(name),
                            approval_text(&view.path)
                        );
                        Some((label, report.snapshot(row)?.text()?))
                    });
                    if let [Some(before), Some(after)] = snapshots {
                        self.inspect_group_snapshots([before, after], ctx);
                    }
                }
            }
            Action::Read(path, mode)
                if view.reading.is_none()
                    && !view
                        .report
                        .as_ref()
                        .is_some_and(|report| report.verify.pending())
                    && view.mode == mode
                    && view.path == path
                    && valid_path(&path) =>
            {
                let hosts = view.hosts.clone();
                let cancel = TransferCancel::default();
                let first = view.report.as_ref().map(Report::baseline);
                view.reading = Some(Reading {
                    _guard: InFlight(cancel.clone()),
                    pair: None,
                });
                view.notice = None;
                page.transfer.revision += 1;
                let revision = page.transfer.revision;
                let roster = self.host_group_targets();
                let Some(page) = self.host_group_mut(id) else {
                    return;
                };
                let selected = page.selected_shown(&roster);
                let readers = hosts
                    .iter()
                    .map(|host| self.group_file_reader(host, &selected))
                    .collect();
                let failed = "Could not start file comparison.";
                ctx.spawn_background_with_rejection(
                    move |stop| {
                        if stop.is_cancelled() {
                            cancel.cancel();
                        }
                        let result = read_group(readers, path, mode, cancel)
                            .map(|report| report.compare_to_first(first));
                        message(id, revision, Action::Finished(result))
                    },
                    message(id, revision, Action::Finished(Err(failed.into()))),
                );
            }
            _ => {}
        }
    }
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
    fn successive_checks_always_compare_each_pane_to_its_original_bytes() {
        let run = |files: [Option<&str>; 5]| {
            Report::from_reads(
                files
                    .into_iter()
                    .map(|file| file.map(Snapshot::from).ok_or_else(|| "missing".into()))
                    .collect(),
            )
        };
        let a = Some("a");
        let b = Some("b");
        let original = run([a, b, None, b, None]);
        let second = run([b, b, a, None, None]).compare_to_first(Some(original.baseline()));
        assert_eq!(
            second.history.as_ref().unwrap().changes,
            [
                Change::Changed,
                Change::Same,
                Change::Recovered,
                Change::Lost,
                Change::Unavailable
            ]
        );
        let [before, after] = second.changed_pair(0, "east").unwrap();
        assert_eq!(before.1.as_ref(), "a");
        assert_eq!(after.1.as_ref(), "b");
        for row in 1..6 {
            assert!(second.changed_pair(row, "other").is_none());
        }
        let third = run([a, a, a, b, None]).compare_to_first(Some(second.baseline()));
        assert_eq!(
            third.history.as_ref().unwrap().changes,
            [
                Change::Same,
                Change::Changed,
                Change::Recovered,
                Change::Same,
                Change::Unavailable
            ]
        );
        assert!(third.changed_pair(0, "east").is_none());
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
        let file = Ok(Snapshot::from("same"));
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
