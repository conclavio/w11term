use super::runs::Side;
use super::*;
use crate::app::text_diff;
mod follow_up;
mod report;

pub enum Action {
    Open,
    Choose {
        revision: u64,
        baseline: Option<u64>,
    },
    Compare {
        revision: u64,
        baseline: u64,
    },
    Ready {
        revision: u64,
        result: Result<Vec<Row>, &'static str>,
    },
    IgnoreTimestamps {
        revision: u64,
        ignore: bool,
    },
    ViewDiff {
        revision: u64,
        pane: u64,
    },
    CopySummary {
        revision: u64,
    },
    PrepareChanged {
        revision: u64,
        panes: BTreeSet<u64>,
    },
    SaveSummary {
        revision: u64,
    },
    SearchHosts {
        revision: u64,
        query: String,
    },
    FilterHosts {
        revision: u64,
        selection: usize,
    },
    Back {
        revision: u64,
    },
}

pub(super) struct Open {
    run: u64,
    baseline: Option<u64>,
    host_search: filter::Filter,
    scope: Scope,
    pub(super) ignore_timestamps: bool,
    comparison: ComparisonState,
    export_feedback: Option<String>,
}

enum ComparisonState {
    Idle,
    Pending,
    Ready(Result<Vec<Row>, &'static str>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Change {
    Unchanged,
    #[serde(rename = "output_changed")]
    Output,
    #[serde(rename = "exit_code_changed")]
    ExitCode,
    #[serde(rename = "output_and_exit_code_changed")]
    OutputAndExit,
    EarlierOnly,
    CurrentOnly,
    Unavailable,
}

impl Change {
    fn label(self) -> &'static str {
        match self {
            Self::Unchanged => "Unchanged",
            Self::Output => "Output changed",
            Self::ExitCode => "Exit code changed",
            Self::OutputAndExit => "Output and exit code changed",
            Self::EarlierOnly => "Earlier run only",
            Self::CurrentOnly => "Current run only",
            Self::Unavailable => "Comparison unavailable",
        }
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Scope {
    #[default]
    Differences,
    All,
    Only(Change),
}

const SCOPES: [Scope; 9] = [
    Scope::Differences,
    Scope::All,
    Scope::Only(Change::Output),
    Scope::Only(Change::ExitCode),
    Scope::Only(Change::OutputAndExit),
    Scope::Only(Change::EarlierOnly),
    Scope::Only(Change::CurrentOnly),
    Scope::Only(Change::Unavailable),
    Scope::Only(Change::Unchanged),
];

impl Scope {
    fn label(self) -> &'static str {
        match self {
            Self::Differences => "Differences and unavailable",
            Self::All => "All hosts",
            Self::Only(change) => change.label(),
        }
    }

    fn includes(self, change: Change) -> bool {
        match self {
            Self::Differences => change != Change::Unchanged,
            Self::All => true,
            Self::Only(selected) => selected == change,
        }
    }
}

struct Candidate {
    pane: u64,
    names: filter::Names,
    sides: Contents,
}

enum Contents {
    Both(Result<(Side, Side), String>),
    EarlierOnly,
    CurrentOnly,
}

pub struct Row {
    pane: u64,
    names: filter::Names,
    change: Change,
    without_timestamps: Option<Change>,
    sides: Option<(Side, Side)>,
    detail: Option<String>,
}

fn identity(delivery: &Delivery) -> (u64, &str) {
    (delivery.target.pane, delivery.target.names.address())
}

fn pair_hosts<'a>(
    earlier: &'a [Delivery],
    current: &'a [Delivery],
) -> Vec<(Option<&'a Delivery>, Option<&'a Delivery>)> {
    let mut before: BTreeMap<_, _> = earlier.iter().map(|row| (identity(row), row)).collect();
    let mut rows: Vec<_> = current
        .iter()
        .map(|row| (before.remove(&identity(row)), Some(row)))
        .collect();
    rows.extend(
        earlier
            .iter()
            .filter(|row| before.contains_key(&identity(row)))
            .map(|row| (Some(row), None)),
    );
    rows
}

fn classify(previous: &str, current: &str, before: i32, after: i32) -> (Change, Option<Change>) {
    let status = |same_output| match (same_output, before == after) {
        (true, true) => Change::Unchanged,
        (false, true) => Change::Output,
        (true, false) => Change::ExitCode,
        (false, false) => Change::OutputAndExit,
    };
    let same = previous == current;
    // This runs with the captured outputs on the worker. The UI switches only
    // classifications, even when a group contains long command transcripts.
    let adjusted = (!same && text_diff::has_output_timestamp(previous, current)).then(|| {
        status(text_diff::output_messages(previous).eq(text_diff::output_messages(current)))
    });
    (status(same), adjusted)
}

impl Row {
    fn classification(&self, ignore_timestamps: bool) -> Change {
        self.without_timestamps
            .filter(|_| ignore_timestamps)
            .unwrap_or(self.change)
    }
}

impl From<Candidate> for Row {
    fn from(candidate: Candidate) -> Self {
        let (change, without_timestamps, sides, detail) = match candidate.sides {
            Contents::Both(Ok((before, after))) => {
                let (change, adjusted) = classify(
                    before.output.text(),
                    after.output.text(),
                    before.exit_code,
                    after.exit_code,
                );
                let detail = format!("Exit {} → {}", before.exit_code, after.exit_code);
                (change, adjusted, Some((before, after)), Some(detail))
            }
            Contents::Both(Err(reason)) => (Change::Unavailable, None, None, Some(reason)),
            Contents::EarlierOnly => (Change::EarlierOnly, None, None, None),
            Contents::CurrentOnly => (Change::CurrentOnly, None, None, None),
        };
        Self {
            pane: candidate.pane,
            names: candidate.names,
            change,
            without_timestamps,
            sides,
            detail,
        }
    }
}

#[derive(Default, serde::Serialize)]
struct Counts {
    changed: usize,
    unchanged: usize,
    earlier_only: usize,
    current_only: usize,
    unavailable: usize,
}

impl Counts {
    fn capture(rows: &[Row], ignore_timestamps: bool) -> Self {
        let mut counts = Self::default();
        for row in rows {
            match row.classification(ignore_timestamps) {
                Change::Output | Change::ExitCode | Change::OutputAndExit => counts.changed += 1,
                Change::Unchanged => counts.unchanged += 1,
                Change::EarlierOnly => counts.earlier_only += 1,
                Change::CurrentOnly => counts.current_only += 1,
                Change::Unavailable => counts.unavailable += 1,
            }
        }
        counts
    }

    fn caption(&self) -> String {
        format!(
            "{} changed · {} unchanged · {} earlier only · {} current only · {} unavailable",
            self.changed, self.unchanged, self.earlier_only, self.current_only, self.unavailable,
        )
    }
}

fn message(tab: TabId, run: u64, action: Action) -> Message {
    Message::HostGroup(super::super::Action::Compare(
        tab,
        run,
        super::Action::RunOverview(action),
    ))
}

impl TerminalApp {
    pub(super) fn handle_group_run_overview(
        &mut self,
        tab: TabId,
        run: u64,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open => {
                if self.host_group_command_target() == Some(tab)
                    && let Some(page) = self.host_group_mut(tab)
                    && page.viewed_submission(run).is_some()
                    && page.submissions.iter().any(|item| item.id < run)
                {
                    page.comparison.revision += 1;
                    page.comparison.overview = Some(Box::new(Open {
                        run,
                        baseline: None,
                        host_search: filter::Filter::default(),
                        scope: Scope::default(),
                        comparison: ComparisonState::Idle,
                        ignore_timestamps: false,
                        export_feedback: None,
                    }));
                }
            }
            Action::Choose { revision, baseline } => {
                let Some(page) = self.host_group_mut(tab) else {
                    return;
                };
                if baseline.is_some_and(|id| {
                    id >= run || !page.submissions.iter().any(|item| item.id == id)
                }) {
                    return;
                }
                if let Some(open) = page.comparison.overview_mut(run, revision)
                    && open.baseline != baseline
                {
                    open.baseline = baseline;
                    open.comparison = ComparisonState::Idle;
                    open.ignore_timestamps = false;
                    open.export_feedback = None;
                    page.comparison.revision += 1;
                }
            }
            Action::Compare { revision, baseline } => {
                self.compare_group_runs(tab, run, baseline, revision, ctx)
            }
            Action::Ready { revision, result } => {
                if let Some(Page::HostGroup(page)) = self.tabs.get_mut(tab).map(|tab| &mut tab.page)
                    && let Some(open) = page.comparison.overview_mut(run, revision)
                    && matches!(open.comparison, ComparisonState::Pending)
                {
                    open.ignore_timestamps &= result
                        .as_ref()
                        .is_ok_and(|rows| rows.iter().any(|r| r.without_timestamps.is_some()));
                    open.comparison = ComparisonState::Ready(result);
                }
            }
            Action::IgnoreTimestamps { revision, ignore } => {
                if let Some(page) = self.host_group_mut(tab)
                    && let Some(open) = page.comparison.overview_mut(run, revision)
                    && open.ignore_timestamps != ignore
                    && let ComparisonState::Ready(Ok(rows)) = &open.comparison
                    && rows.iter().any(|r| r.without_timestamps.is_some())
                {
                    open.ignore_timestamps = ignore;
                    open.export_feedback = None;
                    page.comparison.revision += 1;
                }
            }
            Action::ViewDiff { revision, pane } => {
                let Some(page) = self.host_group_mut(tab) else {
                    return;
                };
                let Some(open) = page.comparison.overview_mut(run, revision) else {
                    return;
                };
                let Some(baseline) = open.baseline else {
                    return;
                };
                let ComparisonState::Ready(Ok(rows)) = &open.comparison else {
                    return;
                };
                let sides = rows
                    .iter()
                    .filter(|row| row.pane == pane && open.includes(row))
                    .find_map(|row| row.sides.clone());
                if let Some(sides) = sides {
                    self.open_overview_run_diff(tab, run, baseline, pane, sides, ctx);
                }
            }
            Action::CopySummary { revision } => self.copy_run_comparison_report(tab, run, revision),
            Action::PrepareChanged { revision, panes } => {
                self.follow_up_changed_hosts(tab, run, revision, panes)
            }
            Action::SaveSummary { revision } => {
                self.save_run_comparison_report(tab, run, revision, ctx)
            }
            Action::SearchHosts { revision, query } => {
                if let Some(page) = self.host_group_mut(tab)
                    && let Some(open) = page.comparison.overview_mut(run, revision)
                {
                    open.host_search.set_query(query);
                    open.export_feedback = None;
                }
            }
            Action::FilterHosts {
                revision,
                selection,
            } => {
                if let Some(scope) = SCOPES.get(selection)
                    && let Some(page) = self.host_group_mut(tab)
                    && let Some(open) = page.comparison.overview_mut(run, revision)
                {
                    open.scope = *scope;
                    open.export_feedback = None;
                }
            }
            Action::Back { revision } => {
                if let Some(page) = self.host_group_mut(tab)
                    && page.comparison.overview_mut(run, revision).is_some()
                {
                    page.comparison.overview = None;
                }
            }
        }
    }

    fn compare_group_runs(
        &mut self,
        tab: TabId,
        run: u64,
        baseline: u64,
        revision: u64,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some(Page::HostGroup(page)) = self.tabs.get(tab).map(|tab| &tab.page) else {
            return;
        };
        if !page.comparison.overview().is_some_and(|open| {
            open.run == run
                && page.comparison.revision == revision
                && open.baseline == Some(baseline)
                && !matches!(open.comparison, ComparisonState::Pending)
        }) {
            return;
        }
        let Some(current) = page.viewed_submission(run) else {
            return;
        };
        let Some(earlier) = page
            .submissions
            .iter()
            .find(|item| item.id == baseline && baseline < run)
        else {
            return;
        };
        let candidates: Vec<_> = pair_hosts(&earlier.results, &current.results)
            .into_iter()
            .map(|(before, after)| {
                let row = after
                    .or(before)
                    .expect("every comparison row has a recipient");
                let sides = match (before, after) {
                    (Some(before), Some(after)) => Contents::Both(
                        self.capture_run_side(earlier, before).and_then(|previous| {
                            self.capture_run_side(current, after)
                                .map(|current| (previous, current))
                        }),
                    ),
                    (Some(_), None) => Contents::EarlierOnly,
                    (None, Some(_)) => Contents::CurrentOnly,
                    (None, None) => unreachable!(),
                };
                Candidate {
                    pane: row.target.pane,
                    names: row.target.names.clone(),
                    sides,
                }
            })
            .collect();
        let Some(page) = self.host_group_mut(tab) else {
            return;
        };
        let Some(open) = page.comparison.overview_mut(run, revision) else {
            return;
        };
        open.comparison = ComparisonState::Pending;
        open.export_feedback = None;
        page.comparison.revision += 1;
        let revision = page.comparison.revision;
        let ready = move |result| message(tab, run, Action::Ready { revision, result });
        ctx.spawn_background_with_rejection(
            move |cancel| {
                if cancel.is_cancelled() {
                    ready(Err("Run comparison cancelled."))
                } else {
                    ready(Ok(candidates.into_iter().map(Row::from).collect()))
                }
            },
            ready(Err("Could not start the group run comparison.")),
        );
    }
}

impl State {
    fn overview(&self) -> Option<&Open> {
        self.overview.as_deref().filter(|_| self.runs.is_none())
    }

    fn overview_mut(&mut self, run: u64, revision: u64) -> Option<&mut Open> {
        if self.revision != revision || self.runs.is_some() {
            return None;
        }
        self.overview.as_deref_mut().filter(|open| open.run == run)
    }
}

impl Open {
    fn includes(&self, row: &Row) -> bool {
        self.scope
            .includes(row.classification(self.ignore_timestamps))
            && self
                .host_search
                .matches_profile(&row.names.label, Some(row.names.address()))
    }

    pub(super) fn view(
        &self,
        tab: TabId,
        page: &HostGroup,
        can_save: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let current = page.viewed_submission(self.run)?;
        let run = self.run;
        let revision = page.comparison.revision;
        let choices: Vec<_> = page
            .submissions
            .iter()
            .rev()
            .filter(|item| item.id < run)
            .collect();
        let baseline = self
            .baseline
            .filter(|id| choices.iter().any(|run| run.id == *id));
        let picker = runs::baseline_picker(
            &choices,
            baseline,
            move |baseline| message(tab, run, Action::Choose { revision, baseline }),
            ctx,
        );
        let send = move |action| message(tab, run, action);
        let (status, rows) = match &self.comparison {
            ComparisonState::Idle => (View::empty(), View::empty()),
            ComparisonState::Pending => (
                TextBlock::new().text("Comparing group runs…").into(),
                View::empty(),
            ),
            ComparisonState::Ready(Err(error)) => {
                (TextBlock::new().text(*error).into(), View::empty())
            }
            ComparisonState::Ready(Ok(rows)) => {
                let shown: Vec<_> = rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| self.includes(row))
                    .collect();
                let status = StackPanel::new().spacing(4.0).children((
                    TextBlock::new()
                        .text(Counts::capture(rows, self.ignore_timestamps).caption())
                        .text_wrapping(TextWrapping::Wrap),
                    Grid::new()
                        .column_spacing(8.0)
                        .columns([GridLength::STAR, GridLength::Auto])
                        .children((
                            TextBox::new()
                                .automation_name("Find compared hosts")
                                .placeholder_text("Find compared hosts")
                                .text(self.host_search.query())
                                .on_text_changed(ctx.callback(move |query| {
                                    send(Action::SearchHosts { revision, query })
                                })),
                            ComboBox::new()
                                .grid_column(1)
                                .automation_name("Filter compared hosts")
                                .items_source(SCOPES.map(Scope::label))
                                .selected_index(
                                    SCOPES.iter().position(|scope| *scope == self.scope),
                                )
                                .on_selection_changed(ctx.callback(
                                    move |selection: Option<usize>| {
                                        selection.map_or(Message::ControlIdle, |selection| {
                                            send(Action::FilterHosts {
                                                revision,
                                                selection,
                                            })
                                        })
                                    },
                                )),
                        )),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.)
                        .children((
                            TextBlock::new()
                                .text(format!("Showing {} of {} hosts", shown.len(), rows.len()))
                                .vertical_alignment(VerticalAlignment::Center)
                                .text_wrapping(TextWrapping::Wrap),
                            self.follow_up_button(tab, current, revision, ctx),
                        )),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .on_click(
                                    ctx.callback(move |_| send(Action::CopySummary { revision })),
                                )
                                .content("Copy comparison"),
                            Button::new()
                                .is_enabled(can_save)
                                .on_click(
                                    ctx.callback(move |_| send(Action::SaveSummary { revision })),
                                )
                                .content("Save comparison as JSON…"),
                            if rows.iter().any(|row| row.without_timestamps.is_some()) {
                                CheckBox::new()
                                    .automation_name("Ignore timestamps")
                                    .is_checked(self.ignore_timestamps)
                                    .on_is_checked_changed(ctx.callback(move |ignore| {
                                        send(Action::IgnoreTimestamps { revision, ignore })
                                    }))
                                    .content("Ignore timestamps")
                            } else {
                                View::empty()
                            },
                        )),
                    self.export_feedback
                        .as_ref()
                        .map_or_else(View::empty, |feedback| {
                            TextBlock::new()
                                .text(feedback)
                                .text_wrapping(TextWrapping::Wrap)
                                .into()
                        }),
                ));
                let entries = if shown.is_empty() {
                    TextBlock::new().text("No hosts match these filters").into()
                } else {
                    StackPanel::new()
                        .spacing(10.0)
                        .keyed_children(shown.into_iter().map(|(index, row)| {
                            KeyedView::new(
                                index,
                                row.view(revision, self.ignore_timestamps, send, ctx),
                            )
                        }))
                };
                (status, entries)
            }
        };
        Some(
            Grid::new()
                .margin(16.0)
                .row_spacing(8.0)
                .rows([GridLength::Auto, GridLength::STAR])
                .children((
                    StackPanel::new().spacing(8.0).children((
                        TextBlock::new()
                            .font_size(24.0)
                            .text("SSH group run comparison"),
                        TextBlock::new()
                            .text(format!("Run {run} · {}", current.content.display_label()))
                            .text_trimming(TextTrimming::CharacterEllipsis),
                        picker,
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .children((
                                Button::new()
                                    .on_click(
                                        ctx.callback(move |_| send(Action::Back { revision })),
                                    )
                                    .content("Back to results"),
                                Button::new()
                                    .is_enabled(
                                        baseline.is_some()
                                            && !matches!(self.comparison, ComparisonState::Pending),
                                    )
                                    .on_click(ctx.callback(move |_| {
                                        baseline.map_or(Message::ControlIdle, |baseline| {
                                            send(Action::Compare { revision, baseline })
                                        })
                                    }))
                                    .content("Compare runs"),
                            )),
                        status,
                    )),
                    ScrollViewer::new().grid_row(1).content(rows),
                )),
        )
    }
}

impl Row {
    fn view(
        &self,
        revision: u64,
        ignore_timestamps: bool,
        action: impl Fn(Action) -> Message + Copy + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let pane = self.pane;
        StackPanel::new().spacing(4.0).children((
            TextBlock::new()
                .text(format!(
                    "{} · {}",
                    self.names.display(pane),
                    self.classification(ignore_timestamps).label()
                ))
                .text_wrapping(TextWrapping::Wrap),
            self.detail.as_ref().map_or_else(View::empty, |detail| {
                TextBlock::new()
                    .text(detail)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            }),
            if self.sides.is_some() {
                Button::new()
                    .automation_name(format!("View run differences for pane {pane}"))
                    .on_click(ctx.callback(move |_| action(Action::ViewDiff { revision, pane })))
                    .content("View differences")
            } else {
                View::empty()
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_scopes_distinguish_unchanged_and_unavailable_hosts() {
        assert!(!Scope::Differences.includes(Change::Unchanged));
        assert!(Scope::Differences.includes(Change::Unavailable));
        assert!(Scope::All.includes(Change::Unchanged));
        assert!(Scope::Only(Change::EarlierOnly).includes(Change::EarlierOnly));
        assert!(!Scope::Only(Change::EarlierOnly).includes(Change::CurrentOnly));
        assert!(!Scope::Only(Change::ExitCode).includes(Change::OutputAndExit));
    }

    #[test]
    fn pairs_recipients_by_pane_and_address_in_current_then_earlier_order() {
        let delivery = |pane, address| Delivery {
            target: Target {
                pane,
                name: format!("Pane {pane}"),
                names: filter::Names::new("Fixture", address, "ops", 22),
                profile: None,
                connected: true,
                state: TargetState::Unverified,
            },
            status: DeliveryStatus::Sent,
            execution: None,
            interrupt: None,
        };
        let before = [
            delivery(1, "old"),
            delivery(2, "shared"),
            delivery(3, "left"),
        ];
        let after = [
            delivery(2, "shared"),
            delivery(1, "new"),
            delivery(4, "joined"),
        ];
        let panes: Vec<_> = pair_hosts(&before, &after)
            .into_iter()
            .map(|(before, after)| {
                (
                    before.map(|row| row.target.pane),
                    after.map(|row| row.target.pane),
                )
            })
            .collect();
        assert_eq!(
            panes,
            [
                (Some(2), Some(2)),
                (None, Some(1)),
                (None, Some(4)),
                (Some(1), None),
                (Some(3), None)
            ]
        );
    }

    #[test]
    fn classifies_changes_in_output_and_exit_status_independently() {
        assert_eq!(classify("same", "same", 0, 0), (Change::Unchanged, None));
        assert_eq!(classify("old", "new", 0, 0), (Change::Output, None));
        assert_eq!(classify("same", "same", 0, 17), (Change::ExitCode, None));
        assert_eq!(classify("old", "new", 0, 17), (Change::OutputAndExit, None));
    }

    #[test]
    fn timestamps_alone_never_hide_exit_or_message_differences() {
        use Change::*;
        let first = "[2026-11-01T01:30:00-07:00] ready\r\ndone\n";
        let second = "2026-11-01 01:30:00-0800 ready\r\ndone\n";
        assert_eq!(classify(first, second, 0, 0), (Output, Some(Unchanged)));
        assert_eq!(
            classify(first, second, 0, 1),
            (OutputAndExit, Some(ExitCode))
        );
        for other in [
            "ready\ndone\n",
            " ready\r\ndone\n",
            "ready\r\nfailed\n",
            "ready\r\ndone",
            "2026-11-01T01:30:00 ready\r\ndone\n",
        ] {
            assert_eq!(
                classify(first, other, 0, 1),
                (OutputAndExit, Some(OutputAndExit))
            );
        }
    }
}
