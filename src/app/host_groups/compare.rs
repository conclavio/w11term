use super::*;
use crate::app::text_diff;
use std::{
    cmp::Reverse,
    collections::HashMap,
    hash::{Hash, Hasher},
};
use wezterm_term::CompletedCommand;

mod diff;
pub(in crate::app) use diff::{DifferenceScope, GroupDifference};
mod overview;
mod runs;
pub use overview::Action as RunOverviewAction;
pub use runs::Action as RunDiffAction;

const PREVIEW_BYTES: usize = 1024;
const PREVIEW_LINES: usize = 6;

pub enum Action {
    Open,
    Refresh,
    Back,
    PrepareFollowUp(FollowUp),
    OpenDiff {
        revision: u64,
        pane: u64,
    },
    CloseDiff,
    IgnoreTimestamps {
        revision: u64,
        ignore: bool,
    },
    IgnoreDiffTimestamps {
        revision: u64,
        ignore: bool,
    },
    SaveDiff {
        revision: u64,
    },
    ReviewDiff {
        revision: u64,
    },
    Runs(RunDiffAction),
    RunOverview(RunOverviewAction),
    SetReference {
        revision: u64,
        pane: Option<u64>,
    },
    DiffReady {
        revision: u64,
        result: Result<text_diff::OutputComparison, &'static str>,
    },
    Ready {
        revision: u64,
        preferred: Option<u64>,
        comparison: Result<Comparison, &'static str>,
    },
}

#[derive(Default)]
pub(super) struct State {
    revision: u64,
    open: Option<Box<Open>>,
    runs: Option<Box<runs::Open>>,
    overview: Option<Box<overview::Open>>,
}

struct Open {
    submission: u64,
    comparison: Option<Result<Comparison, &'static str>>,
    feedback: Option<&'static str>,
    diff: Option<diff::Panel>,
    updating: bool,
}

enum Update {
    Reference(Option<u64>),
    IgnoreTimestamps(bool),
}

impl State {
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some() || self.runs.is_some() || self.overview.is_some()
    }

    pub(super) fn close(&mut self) {
        self.open = None;
        self.runs = None;
        self.overview = None;
    }
}

#[derive(Clone)]
struct Member {
    pane: u64,
    name: String,
    address: String,
    link: CommandLink,
}

struct Sample {
    member: Member,
    exit_code: i32,
    output: report::Output,
}

#[derive(Clone)]
struct Unavailable {
    pane: u64,
    label: String,
}

#[derive(Clone)]
struct Group {
    members: Vec<Member>,
    // A merged group may contain several different original timestamps.
    representative: Option<u64>,
    exit_code: i32,
    size: usize,
    preview: String,
    note: Option<String>,
    output: report::Output,
}

impl Group {
    fn visible_members(&self, visible: &BTreeMap<u64, &str>) -> BTreeSet<u64> {
        self.members
            .iter()
            .filter(|member| visible.get(&member.pane) == Some(&member.address.as_str()))
            .map(|member| member.pane)
            .collect()
    }
}

#[derive(Clone, Copy)]
enum Scope {
    Group(u64),
    Differences,
}

#[derive(Clone)]
pub struct FollowUp {
    revision: u64,
    scope: Scope,
    panes: BTreeSet<u64>,
}

#[derive(Clone)]
pub struct Comparison {
    samples: Arc<[Sample]>,
    timestamps_available: bool,
    ignore_timestamps: bool,
    largest: Option<u64>,
    reference: Option<u64>,
    preferred: Option<u64>,
    groups: Vec<Group>,
    unavailable: Vec<Unavailable>,
}

fn sample(
    delivery: &Delivery,
    retained: impl FnOnce(CommandLink) -> Option<Arc<CompletedCommand>>,
) -> Result<Sample, String> {
    let (exit_code, link, output) = capture_output(delivery, retained)?;
    Ok(Sample {
        member: Member {
            pane: delivery.target.pane,
            name: delivery.target.name.clone(),
            address: delivery.target.names.address().into(),
            link,
        },
        exit_code,
        output,
    })
}

fn capture_output(
    delivery: &Delivery,
    retained: impl FnOnce(CommandLink) -> Option<Arc<CompletedCommand>>,
) -> Result<(i32, CommandLink, report::Output), String> {
    let Some(execution) = delivery.execution() else {
        return Err(delivery.description());
    };
    let host = &delivery.target.name;
    let GroupExecution::Finished(result) = execution else {
        return Err(format!("{host} · {}", execution_caption(&execution)));
    };
    let Some(exit_code) = result.exit_code else {
        return Err(format!("{host} · Exit status unavailable"));
    };
    if let GroupOutput::Unavailable(reason) = &result.output {
        return Err(format!("{host} · Output unavailable · {reason}"));
    }
    let link = result.link;
    let Some(output) = report::Output::capture(result, retained) else {
        return Err(format!("{host} · Output unavailable"));
    };
    if output.complete().is_none() {
        return Err(format!("{host} · Full output unavailable · Preview only"));
    }
    Ok((exit_code, link, output))
}

fn preview(text: &str) -> String {
    if text.is_empty() {
        return "No output captured".into();
    }
    let bytes = text.floor_char_boundary(text.len().min(PREVIEW_BYTES));
    let end = text[..bytes]
        .match_indices('\n')
        .nth(PREVIEW_LINES - 1)
        .map_or(bytes, |(index, _)| index + 1);
    let mut preview = text[..end].trim_end_matches(['\r', '\n']).to_owned();
    if end < text.len() {
        preview.push_str("\n…");
    }
    preview
}

// Borrow the captured output. Hashes narrow down the candidates only. Compare
// the full line keys as well, preserving LF boundaries and the final newline.
#[derive(Clone, Copy)]
struct OutputKey<'a> {
    text: &'a str,
    ignore_timestamps: bool,
}

impl Hash for OutputKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.ignore_timestamps.hash(state);
        if self.ignore_timestamps {
            for message in text_diff::output_messages(self.text) {
                message.hash(state);
            }
        } else {
            self.text.hash(state);
        }
    }
}

impl PartialEq for OutputKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.ignore_timestamps == other.ignore_timestamps
            && first_difference(self.text, other.text, self.ignore_timestamps).is_none()
    }
}

impl Eq for OutputKey<'_> {}

fn first_difference(baseline: &str, text: &str, ignore_timestamps: bool) -> Option<usize> {
    if baseline == text {
        return None;
    }
    if ignore_timestamps {
        let mut left = text_diff::output_messages(baseline);
        let mut right = text_diff::output_messages(text);
        let mut line = 1;
        loop {
            match (left.next(), right.next()) {
                (None, None) => return None,
                (Some(a), Some(b)) if a == b => line += 1,
                _ => return Some(line),
            }
        }
    }
    let shared = baseline
        .split_inclusive('\n')
        .zip(text.split_inclusive('\n'))
        .take_while(|(left, right)| left == right)
        .count();
    Some(shared + 1)
}

impl Comparison {
    fn build(
        samples: Vec<Sample>,
        unavailable: Vec<Unavailable>,
        preferred: Option<u64>,
        ignore_timestamps: bool,
    ) -> Self {
        let timestamps_available = samples.len() > 1
            && samples.iter().any(|sample| {
                sample
                    .output
                    .text()
                    .split_inclusive('\n')
                    .any(text_diff::has_timestamp)
            });
        let mut comparison = Self {
            samples: samples.into(),
            timestamps_available,
            ignore_timestamps: false,
            largest: None,
            reference: None,
            preferred,
            groups: Vec::new(),
            unavailable,
        };
        comparison.regroup(ignore_timestamps);
        comparison
    }

    fn regroup(&mut self, ignore_timestamps: bool) {
        self.ignore_timestamps = self.timestamps_available && ignore_timestamps;
        let samples = &self.samples;
        let mut grouped: Vec<Vec<usize>> = Vec::new();
        let mut indices = HashMap::new();
        for (index, sample) in samples.iter().enumerate() {
            let key = (
                sample.exit_code,
                OutputKey {
                    text: sample.output.text(),
                    ignore_timestamps: self.ignore_timestamps,
                },
            );
            let group = indices.entry(key).or_insert_with(|| {
                grouped.push(Vec::new());
                grouped.len() - 1
            });
            grouped[*group].push(index);
        }
        let baseline = grouped
            .iter()
            .enumerate()
            .max_by_key(|(index, items)| (items.len(), Reverse(*index)))
            .map(|(index, _)| index);
        self.largest = baseline.map(|index| samples[grouped[index][0]].member.pane);
        let mut groups = Vec::with_capacity(grouped.len());
        for members in &grouped {
            let sample = &samples[members[0]];
            let representative =
                (self.ignore_timestamps && members.len() > 1).then_some(sample.member.pane);
            let text = sample.output.text();
            groups.push(Group {
                representative,
                members: members
                    .iter()
                    .map(|&member| samples[member].member.clone())
                    .collect(),
                exit_code: sample.exit_code,
                size: text.len(),
                preview: preview(text),
                note: None,
                output: sample.output.clone(),
            });
        }
        groups.sort_by_key(|group| group.members.len());
        self.groups = groups;
        self.set_reference(self.preferred);
    }

    fn set_reference(&mut self, preferred: Option<u64>) {
        let selected = preferred.and_then(|pane| {
            let group = self
                .groups
                .iter()
                .find(|group| group.members.iter().any(|member| member.pane == pane))?;
            Some((pane, group.members[0].pane))
        });
        self.preferred = selected.map(|(pane, _)| pane);
        self.reference = selected.map(|(_, group)| group).or(self.largest);
        // Never label the first host's timestamps with a different host's name.
        for group in &mut self.groups {
            let Some(current) = group.representative else {
                continue;
            };
            let first = group.members[0].pane;
            let pane = if Some(first) == self.reference {
                self.preferred.unwrap_or(first)
            } else {
                first
            };
            if current != pane
                && let Some(sample) = self.samples.iter().find(|s| s.member.pane == pane)
            {
                group.representative = Some(pane);
                group.output = sample.output.clone();
                group.size = group.output.text().len();
                group.preview = preview(group.output.text());
            }
        }
        let Some(reference) = self.reference.and_then(|pane| self.group(pane)) else {
            return;
        };
        let pane = reference.members[0].pane;
        let output = reference.output.clone();
        let manual = self.preferred.is_some();
        let reference_label = if manual {
            "selected reference"
        } else {
            "largest group"
        };
        let show_notes = self.groups.len() > 1 || manual;
        for group in &mut self.groups {
            group.note = show_notes.then(|| {
                if group.members[0].pane == pane {
                    return if manual {
                        "Selected reference group".into()
                    } else {
                        "Largest result group".into()
                    };
                }
                match first_difference(output.text(), group.output.text(), self.ignore_timestamps) {
                    Some(line) => format!("First different line from {reference_label} · {line}"),
                    None => format!("Same output as {reference_label}"),
                }
            });
        }
    }

    fn group(&self, pane: u64) -> Option<&Group> {
        self.groups
            .iter()
            .find(|group| group.members[0].pane == pane)
    }

    /// Use the displayed groups, including their exit codes and timestamp
    /// policy. With one outlying group its own action already covers the set.
    fn differences(&self) -> Option<BTreeSet<u64>> {
        let reference = self.reference?;
        if self.groups.len() < 3 {
            return None;
        }
        Some(
            self.groups
                .iter()
                .filter(|group| group.members[0].pane != reference)
                .flat_map(|group| group.members.iter().map(|member| member.pane))
                .collect(),
        )
    }

    fn caption(&self) -> String {
        let count = self.groups.len();
        let result = if count == 1 { "result" } else { "results" };
        let host = if self.samples.len() == 1 {
            "host"
        } else {
            "hosts"
        };
        format!(
            "{count} distinct {result} · {} {host} compared · {} pending or unavailable",
            self.samples.len(),
            self.unavailable.len()
        )
    }
}

impl HostGroup {
    fn prepare_comparison_follow_up(
        &mut self,
        submission: u64,
        offer: FollowUp,
        roster: &[Target],
        generations: &BTreeMap<u64, u64>,
    ) {
        if self.comparison.revision != offer.revision || offer.panes.is_empty() {
            return;
        }
        let Some(run) = self.viewed_submission(submission) else {
            return;
        };
        let Some(command) = run.content.command() else {
            return;
        };
        let Some(open) =
            self.comparison.open.as_ref().filter(|open| {
                open.submission == submission && !open.updating && open.diff.is_none()
            })
        else {
            return;
        };
        let Some(Ok(comparison)) = open.comparison.as_ref() else {
            return;
        };
        let expected = match offer.scope {
            Scope::Group(pane) => comparison
                .group(pane)
                .map(|group| group.visible_members(&self.visible_addresses(roster))),
            Scope::Differences => comparison.differences(),
        };
        if self.recorded_send.pending()
            || expected.as_ref() != Some(&offer.panes)
            || !self.follow_up_matches(run, &offer.panes, roster, generations, false)
        {
            if let Some(open) = &mut self.comparison.open {
                open.feedback = Some(
                    "The available hosts changed or a send is pending. Review the roster and original logins before preparing a follow-up.",
                );
            }
            return;
        }
        self.load_scoped_draft(command.to_owned(), offer.panes);
        self.comparison.open = None;
        self.focus_loaded_command = true;
    }
}

impl TerminalApp {
    pub(super) fn handle_host_group_comparison(
        &mut self,
        id: TabId,
        submission_id: u64,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Runs(action) => self.handle_group_run_diff(id, submission_id, action, ctx),
            Action::RunOverview(action) => {
                self.handle_group_run_overview(id, submission_id, action, ctx)
            }
            Action::Open if self.host_group_command_target() == Some(id) => {
                self.begin_host_group_comparison(id, submission_id, ctx);
            }
            Action::Refresh => {
                if self.host_group_mut(id).is_some_and(|page| {
                    page.comparison.open.as_ref().is_some_and(|open| {
                        open.submission == submission_id
                            && open.comparison.is_some()
                            && !open.updating
                            && open.diff.is_none()
                    })
                }) {
                    self.begin_host_group_comparison(id, submission_id, ctx);
                }
            }
            Action::Back => {
                if let Some(page) = self.host_group_mut(id)
                    && page
                        .comparison
                        .open
                        .as_ref()
                        .is_some_and(|open| open.submission == submission_id)
                {
                    page.comparison.open = None;
                }
            }
            Action::PrepareFollowUp(offer) => {
                let Some(generations) = self.follow_up_logins(id, &offer.panes) else {
                    return;
                };
                let roster = self.host_group_targets();
                if let Some(page) = self.host_group_mut(id) {
                    page.prepare_comparison_follow_up(submission_id, offer, &roster, &generations);
                }
            }
            Action::OpenDiff { revision, pane } => {
                self.open_group_diff(id, submission_id, revision, pane, ctx);
            }
            Action::SetReference { revision, pane } => {
                self.update_group_comparison(
                    id,
                    submission_id,
                    revision,
                    Update::Reference(pane),
                    ctx,
                );
            }
            Action::IgnoreTimestamps { revision, ignore } => {
                self.update_group_comparison(
                    id,
                    submission_id,
                    revision,
                    Update::IgnoreTimestamps(ignore),
                    ctx,
                );
            }
            Action::IgnoreDiffTimestamps { revision, ignore } => {
                if let Some(page) = self.host_group_mut(id)
                    && page.comparison.revision == revision
                    && let Some(open) = page.comparison.open.as_mut()
                    && open.submission == submission_id
                    && let Some(panel) = &mut open.diff
                    && let Some(Ok(diff)) = panel.result.as_mut()
                    && diff.set_ignore_timestamps(ignore)
                {
                    page.comparison.revision += 1;
                }
            }
            Action::CloseDiff => {
                if let Some(page) = self.host_group_mut(id)
                    && let Some(open) = page.comparison.open.as_mut()
                    && open.submission == submission_id
                {
                    open.diff = None;
                }
            }
            Action::SaveDiff { revision } => {
                self.save_group_diff(id, submission_id, revision, ctx);
            }
            Action::ReviewDiff { revision } => {
                self.review_group_difference(
                    id,
                    GroupDifference::hosts(submission_id, revision),
                    ctx,
                );
            }
            Action::DiffReady { revision, result } => {
                if let Some(Page::HostGroup(page)) = self.tabs.get_mut(id).map(|tab| &mut tab.page)
                    && page.comparison.revision == revision
                    && let Some(open) = &mut page.comparison.open
                    && open.submission == submission_id
                    && let Some(diff) = &mut open.diff
                {
                    diff.result = Some(result);
                }
            }
            Action::Ready {
                revision,
                preferred,
                comparison,
            } => {
                if let Some(Page::HostGroup(page)) = self.tabs.get_mut(id).map(|tab| &mut tab.page)
                    && page.comparison.revision == revision
                    && let Some(open) = &mut page.comparison.open
                    && open.submission == submission_id
                {
                    let changing = std::mem::take(&mut open.updating);
                    open.feedback = match &comparison {
                        Err(message) if changing => Some(*message),
                        Ok(comparison) if preferred.is_some() && comparison.preferred.is_none() => {
                            Some(if comparison.reference.is_some() {
                                "The selected host no longer has a comparable result. Using the largest group."
                            } else {
                                "The selected host no longer has a comparable result."
                            })
                        }
                        _ => None,
                    };
                    if !changing || comparison.is_ok() {
                        open.comparison = Some(comparison);
                    }
                }
            }
            _ => {}
        }
    }

    fn begin_host_group_comparison(
        &mut self,
        id: TabId,
        submission_id: u64,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(Page::HostGroup(page)) = self.tabs.get(id).map(|tab| &tab.page) else {
            return;
        };
        let Some(submission) = page.viewed_submission(submission_id) else {
            return;
        };
        let previous = page
            .comparison
            .open
            .as_ref()
            .filter(|open| open.submission == submission_id)
            .and_then(|open| open.comparison.as_ref()?.as_ref().ok());
        let preferred = previous.and_then(|comparison| comparison.preferred);
        let ignore_timestamps = previous.is_some_and(|comparison| comparison.ignore_timestamps);
        let mut samples = Vec::new();
        let mut unavailable = Vec::new();
        for delivery in &submission.results {
            let pane = delivery.target.pane;
            match sample(delivery, |link| {
                self.history_frame(pane)?.command_for_link(link).cloned()
            }) {
                Ok(sample) => samples.push(sample),
                Err(label) => unavailable.push(Unavailable { pane, label }),
            }
        }
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        let state = &mut page.comparison;
        state.revision += 1;
        state.open = Some(Box::new(Open {
            submission: submission_id,
            comparison: None,
            feedback: None,
            diff: None,
            updating: false,
        }));
        let revision = state.revision;
        Self::queue_comparison(id, submission_id, revision, preferred, ctx, move || {
            Comparison::build(samples, unavailable, preferred, ignore_timestamps)
        });
    }

    fn update_group_comparison(
        &mut self,
        id: TabId,
        submission: u64,
        revision: u64,
        update: Update,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        let state = &mut page.comparison;
        if state.revision != revision {
            return;
        }
        let Some(open) = state
            .open
            .as_mut()
            .filter(|open| open.submission == submission && !open.updating && open.diff.is_none())
        else {
            return;
        };
        let Some(Ok(comparison)) = &open.comparison else {
            return;
        };
        let preferred = match update {
            Update::Reference(pane) => {
                if pane == comparison.preferred
                    || pane.is_some_and(|id| comparison.group(id).is_none())
                {
                    return;
                }
                pane
            }
            Update::IgnoreTimestamps(ignore) => {
                if !comparison.timestamps_available || ignore == comparison.ignore_timestamps {
                    return;
                }
                comparison.preferred
            }
        };
        let mut comparison = comparison.clone();
        open.updating = true;
        open.feedback = None;
        state.revision += 1;
        Self::queue_comparison(id, submission, state.revision, preferred, ctx, move || {
            match update {
                Update::Reference(pane) => comparison.set_reference(pane),
                Update::IgnoreTimestamps(ignore) => comparison.regroup(ignore),
            }
            comparison
        });
    }

    fn queue_comparison(
        id: TabId,
        submission_id: u64,
        revision: u64,
        preferred: Option<u64>,
        ctx: &ComponentContext<Self>,
        build: impl FnOnce() -> Comparison + Send + 'static,
    ) {
        let ready = move |comparison| {
            Message::HostGroup(super::Action::Compare(
                id,
                submission_id,
                Action::Ready {
                    revision,
                    preferred,
                    comparison,
                },
            ))
        };
        ctx.spawn_background_with_rejection(
            move |cancel| {
                let comparison = if cancel.is_cancelled() {
                    Err("Comparison cancelled.")
                } else {
                    Ok(build())
                };
                ready(comparison)
            },
            ready(Err("Could not start the comparison.")),
        );
    }

    pub(super) fn host_group_comparison(
        &self,
        id: TabId,
        page: &HostGroup,
        ctx: &ViewContext<Self>,
    ) -> Option<View> {
        if let Some(open) = &page.comparison.runs {
            return open.view(
                id,
                page,
                self.export.pending.is_none(),
                self.can_start_analysis(),
                ctx,
            );
        }
        if let Some(open) = &page.comparison.overview {
            return open.view(id, page, self.export.pending.is_none(), ctx);
        }
        let open = page.comparison.open.as_ref()?;
        let submission_id = open.submission;
        let submission = page.viewed_submission(submission_id)?;
        let action =
            move |action| Message::HostGroup(super::Action::Compare(id, submission_id, action));
        if let Some(diff) = &open.diff {
            return Some(diff.view(
                &submission.content.display_label(),
                page.comparison.revision,
                self.export.pending.is_none(),
                self.can_start_analysis(),
                action,
                ctx,
            ));
        }
        let mut rows = Vec::new();
        let mut reset_reference = View::empty();
        let mut timestamps = View::empty();
        let status = match &open.comparison {
            Some(Ok(comparison)) => {
                let targets = self.host_group_targets();
                let visible = page.visible_addresses(&targets);
                let revision = page.comparison.revision;
                if comparison.timestamps_available {
                    timestamps = CheckBox::new()
                        .automation_name("Ignore timestamps")
                        .is_enabled(!open.updating)
                        .is_checked(comparison.ignore_timestamps)
                        .on_is_checked_changed(ctx.callback(move |ignore| {
                            action(Action::IgnoreTimestamps { revision, ignore })
                        }))
                        .content("Ignore timestamps");
                }
                if comparison.preferred.is_some() {
                    reset_reference = Button::new()
                        .is_enabled(!open.updating)
                        .on_click(ctx.callback(move |_| {
                            action(Action::SetReference {
                                revision,
                                pane: None,
                            })
                        }))
                        .content("Use largest group");
                }
                if submission.content.command().is_some()
                    && let Some(panes) = comparison.differences()
                {
                    let count = panes.len();
                    let available = self.follow_up_logins(id, &panes).is_some_and(|logins| {
                        page.follow_up_matches(submission, &panes, &targets, &logins, false)
                    });
                    let offer = FollowUp {
                        revision,
                        scope: Scope::Differences,
                        panes,
                    };
                    let help = if page.recorded_send.pending() {
                        "Finish the pending send first."
                    } else if !available {
                        "Every differing host must be visible in the roster on its original SSH login."
                    } else {
                        "Edit the command for hosts outside the reference group. Pending and unavailable results are excluded."
                    };
                    rows.push(KeyedView::new(
                        "all-differences",
                        StackPanel::new().spacing(4.0).children((
                            Button::new()
                                .automation_name("Prepare follow-up for all differences")
                                .is_enabled(
                                    available && !open.updating && !page.recorded_send.pending(),
                                )
                                .on_click(ctx.callback(move |_| {
                                    action(Action::PrepareFollowUp(offer.clone()))
                                }))
                                .content(format!(
                                    "Prepare follow-up for all differences ({count} hosts)"
                                )),
                            TextBlock::new()
                                .text(help)
                                .text_wrapping(TextWrapping::Wrap),
                        )),
                    ));
                }
                for group in &comparison.groups {
                    let pane = group.members[0].pane;
                    let difference = if comparison
                        .reference
                        .is_some_and(|reference| reference != pane)
                    {
                        Button::new()
                            .automation_name(format!("View differences for pane {pane}"))
                            .is_enabled(!open.updating)
                            .on_click(
                                ctx.callback(move |_| action(Action::OpenDiff { revision, pane })),
                            )
                            .content("View differences")
                    } else {
                        View::empty()
                    };
                    let choose_reference =
                        if comparison.preferred.is_none() || comparison.reference != Some(pane) {
                            Button::new()
                                .automation_name(format!("Use pane {pane} as comparison reference"))
                                .is_enabled(!open.updating)
                                .on_click(ctx.callback(move |_| {
                                    action(Action::SetReference {
                                        revision,
                                        pane: Some(pane),
                                    })
                                }))
                                .content("Use as reference")
                        } else {
                            View::empty()
                        };
                    let follow_up =
                        submission
                            .content
                            .command()
                            .filter(|_| !open.updating)
                            .map(|_| FollowUp {
                                revision,
                                scope: Scope::Group(pane),
                                panes: group.visible_members(&visible),
                            });
                    rows.push(KeyedView::new(
                        format!("group-{pane}"),
                        self.comparison_group(
                            id,
                            submission_id,
                            group,
                            follow_up,
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(8.0)
                                .children((difference, choose_reference)),
                            ctx,
                        ),
                    ));
                }
                if !comparison.unavailable.is_empty() {
                    rows.push(KeyedView::new(
                        "unavailable",
                        TextBlock::new()
                            .font_size(18.0)
                            .text("Pending or unavailable"),
                    ));
                    for unavailable in &comparison.unavailable {
                        rows.push(KeyedView::new(
                            format!("unavailable-{}", unavailable.pane),
                            TextBlock::new()
                                .text(&unavailable.label)
                                .text_wrapping(TextWrapping::Wrap),
                        ));
                    }
                }
                if open.updating {
                    "Updating comparison…".into()
                } else {
                    comparison.caption()
                }
            }
            Some(Err(message)) => (*message).into(),
            None => "Comparing command results…".into(),
        };
        Some(
            Grid::new()
                .margin(16.0)
                .row_spacing(8.0)
                .rows([GridLength::Auto, GridLength::STAR])
                .children((
                    StackPanel::new().spacing(6.0).children((
                        TextBlock::new()
                            .font_size(24.0)
                            .text("SSH group result comparison"),
                        TextBlock::new()
                            .text(format!(
                                "Submitted · {}",
                                submission.content.display_label()
                            ))
                            .text_trimming(TextTrimming::CharacterEllipsis),
                        TextBlock::new()
                            .text(status)
                            .text_wrapping(TextWrapping::Wrap),
                        open.feedback.map_or_else(View::empty, |feedback| {
                            TextBlock::new()
                                .text(feedback)
                                .text_wrapping(TextWrapping::Wrap)
                                .into()
                        }),
                        StackPanel::new()
                            .spacing(8.0)
                            .orientation(Orientation::Horizontal)
                            .children((
                                Button::new()
                                    .on_click(ctx.callback(move |_| action(Action::Back)))
                                    .content("Back to results"),
                                Button::new()
                                    .is_enabled(open.comparison.is_some() && !open.updating)
                                    .on_click(ctx.callback(move |_| action(Action::Refresh)))
                                    .content("Refresh comparison"),
                                reset_reference,
                            )),
                        timestamps,
                    )),
                    ScrollViewer::new()
                        .grid_row(1)
                        .content(StackPanel::new().spacing(12.0).keyed_children(rows)),
                )),
        )
    }

    fn comparison_group(
        &self,
        id: TabId,
        submission: u64,
        group: &Group,
        follow_up: Option<FollowUp>,
        reference_actions: View,
        ctx: &ViewContext<Self>,
    ) -> View {
        let count = group.members.len();
        let host = if count == 1 { "host" } else { "hosts" };
        let first = group.members[0].pane;
        let history = group.members.iter().find(|member| {
            group.representative.is_none_or(|pane| member.pane == pane)
                && self
                    .history_frame(member.pane)
                    .is_some_and(|frame| frame.has_command(member.link))
        });
        let details = history.map(|member| (member.pane, member.link));
        let follow_up = follow_up.map_or_else(View::empty, |offer| {
            let visible = offer.panes.len();
            let caption = if visible == count {
                format!("Prepare follow-up ({count} {host})")
            } else {
                format!("Prepare follow-up ({visible} of {count} {host} in roster)")
            };
            Button::new()
                .automation_name(format!(
                    "Prepare follow-up for result group starting at pane {first} · {caption}"
                ))
                .is_enabled(visible > 0)
                .on_click(ctx.callback(move |_| {
                    Message::HostGroup(super::Action::Compare(
                        id,
                        submission,
                        Action::PrepareFollowUp(offer.clone()),
                    ))
                }))
                .content(caption)
        });
        let members = group.members.iter().map(|member| {
            let pane = member.pane;
            KeyedView::new(
                pane.to_string(),
                Button::new()
                    .automation_name(format!("Focus compared pane {pane}"))
                    .is_enabled(self.tab_for_pane(pane).is_some())
                    .on_click(
                        ctx.callback(move |_| Message::HostGroup(super::Action::Visit(id, pane))),
                    )
                    .content(member.name.as_str()),
            )
        });
        StackPanel::new().spacing(4.0).children((
            TextBlock::new()
                .font_size(18.0)
                .text(format!(
                    "Exit {} · {count} {host} · {} bytes{}",
                    group.exit_code,
                    group.size,
                    group
                        .representative
                        .map_or_else(String::new, |pane| format!(" · Preview from pane {pane}"))
                ))
                .text_wrapping(TextWrapping::Wrap),
            group.note.as_ref().map_or_else(View::empty, |note| {
                TextBlock::new()
                    .text(note)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            }),
            TextBlock::new()
                .text(&group.preview)
                .text_wrapping(TextWrapping::Wrap),
            details.map_or_else(View::empty, |(pane, link)| {
                Button::new()
                    .automation_name(format!("View comparison output for pane {first}"))
                    .on_click(ctx.callback(move |_| {
                        Message::HostGroup(super::Action::ViewOutput(id, pane, link))
                    }))
                    .content("View full output")
            }),
            reference_actions,
            follow_up,
            StackPanel::new().spacing(3.0).keyed_children(members),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::events::GroupCommandResult;

    pub(super) fn completed(pane: u64, exit_code: Option<i32>, output: GroupOutput) -> Delivery {
        let result = GroupCommandResult {
            link: CommandLink {
                generation: 3,
                id: 5,
            },
            exit_code,
            duration: Duration::ZERO,
            output,
        };
        Delivery {
            target: Target {
                pane,
                name: format!("Host {pane}"),
                names: filter::Names::new(&format!("Host {pane}"), "example.test", "ops", 22),
                profile: None,
                connected: true,
                state: TargetState::InUse,
            },
            status: DeliveryStatus::Sent,
            execution: Some(watch::channel(GroupExecution::Finished(Arc::new(result))).1),
            interrupt: None,
        }
    }

    pub(super) fn capture(text: &str, truncated: bool) -> GroupOutput {
        GroupOutput::Captured {
            text: text.into(),
            truncated,
        }
    }

    #[test]
    fn follow_up_only_loads_the_reviewed_result_members_still_in_the_roster() {
        let deliveries = vec![
            completed(1, Some(0), capture("different\n", false)),
            completed(2, Some(0), capture("matching\n", false)),
            completed(3, Some(0), capture("matching\n", false)),
        ];
        let mut roster: Vec<_> = deliveries.iter().map(|item| item.target.clone()).collect();
        let samples = deliveries
            .iter()
            .map(|item| sample(item, |_| None).unwrap())
            .collect();
        let mut page = HostGroup {
            draft: "working draft".into(),
            selected: BTreeSet::from([1, 3]),
            roster: Some(Box::new(MemberRoster {
                panes: BTreeSet::from([1, 2]),
                ..Default::default()
            })),
            ..Default::default()
        };
        page.filter.set_query("Host".into());
        page.submit(
            SubmissionContent::Command("original  command".into()),
            deliveries,
            GroupTranscript::default(),
        );
        page.comparison = State {
            revision: 2,
            open: Some(Box::new(Open {
                submission: 1,
                comparison: Some(Ok(Comparison::build(samples, Vec::new(), None, false))),
                feedback: None,
                diff: None,
                updating: false,
            })),
            ..Default::default()
        };
        let offer = FollowUp {
            revision: 2,
            scope: Scope::Group(2),
            panes: BTreeSet::from([2]),
        };
        let generations = BTreeMap::from([(2, 3)]);
        page.comparison.open.as_mut().unwrap().updating = true;
        page.prepare_comparison_follow_up(1, offer.clone(), &roster, &generations);
        assert_eq!(page.draft, "working draft");
        page.comparison.open.as_mut().unwrap().updating = false;
        page.prepare_comparison_follow_up(
            1,
            FollowUp {
                revision: 1,
                ..offer.clone()
            },
            &roster,
            &generations,
        );
        assert!(page.comparison.is_open());
        assert_eq!(page.draft, "working draft");

        let old_names = roster[1].names.clone();
        roster[1].names = filter::Names::new("Host 2", "example.test", "someone", 22);
        page.prepare_comparison_follow_up(1, offer.clone(), &roster, &generations);
        assert!(page.comparison.open.as_ref().unwrap().feedback.is_some());
        assert_eq!(page.selected, BTreeSet::from([1, 3]));
        assert!(page.previous_draft.is_none());

        roster[1].names = old_names;
        page.prepare_comparison_follow_up(1, offer, &roster, &generations);
        assert!(!page.comparison.is_open());
        assert_eq!(page.selected, BTreeSet::from([2]));
        assert_eq!(page.draft, "original  command");
        assert_eq!(page.submissions.len(), 1);
        page.filter.clear();
        assert!(page.restore_draft());
        assert_eq!(page.filter.query(), "Host");
        assert_eq!(page.selected, BTreeSet::from([1, 3]));
        assert_eq!(page.draft, "working draft");
    }

    #[test]
    fn prepare_all_differences_checks_the_entire_selection_before_changing_the_draft() {
        let deliveries = vec![
            completed(1, Some(0), capture("normal", false)),
            completed(2, Some(0), capture("normal", false)),
            completed(3, Some(0), capture("other", false)),
            completed(4, Some(1), capture("normal", false)),
            completed(5, Some(0), capture("other", false)),
            completed(6, None, capture("uncertain", false)),
        ];
        let mut roster: Vec<_> = deliveries.iter().map(|item| item.target.clone()).collect();
        let samples = deliveries
            .iter()
            .filter_map(|item| sample(item, |_| None).ok())
            .collect();
        let mut comparison = Comparison::build(samples, Vec::new(), None, false);
        let panes = comparison.differences().unwrap();
        assert_eq!(panes, BTreeSet::from([3, 4, 5]));
        comparison.set_reference(Some(5));
        assert_eq!(comparison.differences(), Some(BTreeSet::from([1, 2, 4])));
        comparison.set_reference(None);

        let mut page = HostGroup {
            draft: "unfinished".into(),
            selected: BTreeSet::from([1, 2]),
            ..Default::default()
        };
        page.submit(
            SubmissionContent::Command("check version".into()),
            deliveries,
            GroupTranscript::default(),
        );
        page.comparison = State {
            revision: 7,
            open: Some(Box::new(Open {
                submission: 1,
                comparison: Some(Ok(comparison)),
                feedback: None,
                diff: None,
                updating: false,
            })),
            ..Default::default()
        };
        let offer = FollowUp {
            revision: 7,
            scope: Scope::Differences,
            panes: panes.clone(),
        };
        let mut logins = BTreeMap::from([(3, 3), (4, 3), (5, 4)]);
        page.prepare_comparison_follow_up(1, offer.clone(), &roster, &logins);
        assert!(page.comparison.open.as_ref().unwrap().feedback.is_some());
        logins.insert(5, 3);
        roster[2].connected = false;
        page.prepare_comparison_follow_up(1, offer.clone(), &roster, &logins);
        roster[2].connected = true;
        page.filter.set_query("Host 3".into());
        page.prepare_comparison_follow_up(1, offer.clone(), &roster, &logins);
        page.filter.clear();
        page.prepare_comparison_follow_up(
            1,
            FollowUp {
                panes: BTreeSet::from([3, 5]),
                ..offer.clone()
            },
            &roster,
            &logins,
        );
        page.prepare_comparison_follow_up(
            1,
            FollowUp {
                revision: 6,
                ..offer.clone()
            },
            &roster,
            &logins,
        );
        assert_eq!(page.draft, "unfinished");
        assert!(page.previous_draft.is_none());
        assert_eq!(page.selected, BTreeSet::from([1, 2]));
        page.prepare_comparison_follow_up(1, offer, &roster, &logins);
        assert!(!page.comparison.is_open());
        assert_eq!(page.selected, panes);
        assert_eq!(page.draft, "check version");
        assert_eq!(page.submissions.len(), 1);
        assert!(page.restore_draft());
        assert_eq!(page.draft, "unfinished");
        assert_eq!(page.selected, BTreeSet::from([1, 2]));
    }

    #[test]
    fn groups_by_full_text_and_exit_status_and_puts_outliers_first() {
        let inputs = [
            completed(1, Some(0), capture("line 1\r\nline 2\r\n", false)),
            completed(2, Some(0), capture("line 1\r\nline 2\r\n", false)),
            completed(3, Some(0), capture("line 1\r\nline 2 \r\n", false)),
            completed(4, Some(7), capture("line 1\r\nline 2\r\n", false)),
        ];
        let samples = inputs
            .iter()
            .map(|item| sample(item, |_| None).unwrap())
            .collect();
        let results = Comparison::build(samples, Vec::new(), None, false);
        assert_eq!(
            results.caption(),
            "3 distinct results · 4 hosts compared · 0 pending or unavailable"
        );
        assert_eq!(results.groups[0].members[0].pane, 3);
        assert_eq!(
            results.groups[0].note.as_deref(),
            Some("First different line from largest group · 2")
        );
        assert_eq!(results.groups[1].exit_code, 7);
        assert_eq!(
            results.groups[1].note.as_deref(),
            Some("Same output as largest group")
        );
        let largest = &results.groups[2];
        assert_eq!(
            largest
                .members
                .iter()
                .map(|member| member.pane)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(largest.note.as_deref(), Some("Largest result group"));
    }

    #[test]
    fn regrouping_uses_complete_messages_and_keeps_the_chosen_hosts_capture() {
        let east = "[2026-11-01T10:01:00Z] ready\nvalue\n";
        let west = "2026-11-01T11:01:00+01:00 ready\nvalue\n";
        let samples = [
            (1, 0, east),
            (2, 0, west),
            (3, 17, east),
            (4, 0, "ready\nchanged\n"),
        ]
        .into_iter()
        .map(|(id, code, output)| {
            sample(&completed(id, Some(code), capture(output, false)), |_| None).unwrap()
        })
        .collect();
        let mut comparison = Comparison::build(samples, Vec::new(), Some(2), false);
        assert_eq!(comparison.groups.len(), 4);
        assert_eq!(comparison.differences(), Some(BTreeSet::from([1, 3, 4])));
        assert!(comparison.timestamps_available);
        assert_eq!(comparison.reference, Some(2));
        comparison.regroup(true);
        assert_eq!(comparison.groups.len(), 3);
        assert_eq!(comparison.reference, Some(1));
        assert_eq!(comparison.differences(), Some(BTreeSet::from([3, 4])));
        assert_eq!(comparison.preferred, Some(2));
        let merged = comparison.group(1).unwrap();
        assert_eq!(merged.members.len(), 2);
        assert_eq!(merged.representative, Some(2));
        assert_eq!(merged.output.text(), west);
        assert_eq!(merged.size, west.len());
        assert_eq!(
            comparison.group(3).unwrap().note.as_deref(),
            Some("Same output as selected reference")
        );
        assert_eq!(
            comparison.group(4).unwrap().note.as_deref(),
            Some("First different line from selected reference · 2")
        );
        comparison.regroup(false);
        assert_eq!(comparison.groups.len(), 4);
        assert_eq!(comparison.reference, Some(2));
        assert_eq!(comparison.group(1).unwrap().output.text(), east);
        comparison.regroup(true);
        comparison.set_reference(None);
        assert_eq!(comparison.reference, Some(1));
        assert_eq!(comparison.group(1).unwrap().output.text(), east);
    }

    #[test]
    fn message_comparison_preserves_line_endings_spaces_and_unrecognized_prefixes() {
        let tag = "[2026-11-01T11:01:00Z] ";
        let output = format!("{tag}a\n{tag}b\n");
        assert_eq!(first_difference(&output, "a\nb\n", true), None);
        assert_eq!(first_difference(&output, "a\nb\n", false), Some(1));
        for other in ["a\nb", "a\nb \n", "a\nb\r\n", "a\n", "a\n[12:01] b\n"] {
            assert_eq!(first_difference(&output, other, true), Some(2));
        }
        assert_eq!(first_difference(&output, "a\nb\nc", true), Some(3));
        assert_eq!(
            first_difference("a\rb", &format!("a\r{tag}b"), true),
            Some(1)
        );
    }

    #[test]
    fn requires_complete_text_and_a_verified_status_before_grouping() {
        let a = completed(1, Some(0), capture("same preview\n", true));
        let b = completed(2, Some(0), capture("same preview\n", true));
        let c = completed(3, None, capture("same preview\n", false));
        assert_eq!(
            sample(&a, |_| None).err().as_deref(),
            Some("Host 1 · Full output unavailable · Preview only")
        );
        assert_eq!(
            sample(&c, |_| None).err().as_deref(),
            Some("Host 3 · Exit status unavailable")
        );
        let unavailable = completed(4, Some(0), GroupOutput::Unavailable("capture expired"));
        assert_eq!(
            sample(&unavailable, |_| None).err().as_deref(),
            Some("Host 4 · Output unavailable · capture expired")
        );
        let retained = |link: CommandLink, output: &str| {
            assert_eq!(
                link,
                CommandLink {
                    generation: 3,
                    id: 5
                }
            );
            Some(Arc::new(CompletedCommand {
                id: link.id,
                start_token: None,
                finished_at: std::time::Instant::now(),
                timing: Default::default(),
                command: None,
                reported_directory: None,
                exit_code: Some(0),
                output: Ok(output.into()),
            }))
        };
        let results = Comparison::build(
            vec![
                sample(&a, |link| retained(link, "same preview\nfirst tail")).unwrap(),
                sample(&b, |link| retained(link, "same preview\nsecond tail")).unwrap(),
            ],
            Vec::new(),
            None,
            false,
        );
        assert_eq!(results.groups.len(), 2);
        assert_eq!(
            results.groups[1].note.as_deref(),
            Some("First different line from largest group · 2")
        );
    }

    #[test]
    fn chosen_host_remains_the_reference_when_its_group_gains_an_earlier_member() {
        let build = |entries: &[(u64, &str)], preferred| {
            let samples = entries
                .iter()
                .map(|&(pane, text)| {
                    sample(&completed(pane, Some(0), capture(text, false)), |_| None).unwrap()
                })
                .collect();
            Comparison::build(samples, Vec::new(), preferred, false)
        };
        let mut results = build(&[(1, "common"), (2, "common"), (3, "outlier")], None);
        assert_eq!(results.reference, Some(1));
        results.set_reference(Some(3));
        assert_eq!(results.reference, Some(3));
        assert_eq!(
            results.group(3).unwrap().note.as_deref(),
            Some("Selected reference group")
        );
        assert_eq!(
            results.group(1).unwrap().note.as_deref(),
            Some("First different line from selected reference · 1")
        );
        let mut refreshed = build(
            &[(1, "common"), (2, "common"), (4, "outlier"), (3, "outlier")],
            results.preferred,
        );
        assert_eq!(refreshed.preferred, Some(3));
        assert_eq!(refreshed.reference, Some(4));
        refreshed.set_reference(None);
        assert_eq!(refreshed.reference, Some(1));
        assert!(refreshed.preferred.is_none());

        let expired = build(&[(1, "common"), (2, "different")], Some(3));
        assert_eq!(expired.reference, Some(1));
        assert!(expired.preferred.is_none());
        let unavailable = build(&[], Some(3));
        assert!(unavailable.reference.is_none());
        assert!(unavailable.preferred.is_none());
    }

    #[test]
    fn comparison_preview_is_bounded_and_respects_utf8() {
        let unicode = "夜".repeat(PREVIEW_BYTES);
        let excerpt = preview(&unicode);
        assert!(excerpt.ends_with('\u{2026}'));
        assert!(excerpt.len() <= PREVIEW_BYTES + 4);
        assert_eq!(
            preview(&"row\n".repeat(9)).lines().count(),
            PREVIEW_LINES + 1
        );
        assert_eq!(first_difference("a\n", "a\nb", false), Some(2));
        assert_eq!(first_difference("", "b", false), Some(1));
    }
}
