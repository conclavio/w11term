//! A report link stays in this tab. Saved transcripts only contain reviewed text.
use super::*;
use crate::app::triage::{Focus, excerpt_heading};
use w11term::triage_comparison::status_label;
use w11term::triage_search::Hit;

pub(super) mod report;

#[derive(Clone)]
enum MatchDestination {
    Draft(std::sync::Weak<TriageReport>),
    FollowUp(SampleTarget),
}

#[derive(Clone, Copy)]
enum MatchScope {
    Single(Hit),
    Pinned,
}

#[derive(Clone)]
pub struct MatchTarget {
    destination: MatchDestination,
    revision: std::sync::Weak<()>,
    scope: MatchScope,
}

impl MatchTarget {
    fn excerpt(
        &self,
        sample: Option<SampleTarget>,
        revision: &std::sync::Weak<()>,
        hits: &[Hit],
        report: &Arc<TriageReport>,
    ) -> Option<String> {
        if !self.revision.ptr_eq(revision)
            || hits.is_empty()
            || matches!(self.scope, MatchScope::Single(hit) if hits != [hit])
        {
            return None;
        }
        // A queued click must never switch between starting a separate
        // analysis and attaching evidence to an existing conversation.
        let limit = match (&self.destination, sample) {
            (MatchDestination::Draft(owner), None) if owner.ptr_eq(&Arc::downgrade(report)) => {
                openrouter::InputLimit::default().bytes()
            }
            (MatchDestination::FollowUp(expected), Some(now))
                if *expected == now
                    && now.turns > 0
                    && (matches!(self.scope, MatchScope::Pinned)
                        || hits[0].sample() == now.sample) =>
            {
                now.limit
            }
            _ => return None,
        };
        let text = triage::match_excerpt(report, hits)?;
        (text.len() <= limit).then_some(text)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SampleTarget {
    tab: TabId,
    sequence: u64,
    turns: usize,
    limit: usize,
    pub(super) sample: usize,
    line: Option<Focus>,
    source: Option<(u64, u64)>,
}

impl SampleTarget {
    // Resolve the probe at click time. A stale native button must not follow a
    // different report, selected sample, conversation or SSH generation.
    fn recheck(
        self,
        owner: &std::sync::Weak<TriageReport>,
        current: Self,
        report: &Arc<TriageReport>,
    ) -> Option<((u64, u64), String)> {
        let source = self.source?;
        if self != current
            || !owner.ptr_eq(&Arc::downgrade(report))
            || source.1 != report.target.connection_generation
        {
            return None;
        }
        Some((source, report.recheck_command(self.sample)?))
    }
}

impl PageState {
    pub(super) fn triage_input_notice(&self) -> Option<String> {
        if self.task != Some(Task::Triage) || !self.turns.is_empty() || self.editing_quote() {
            return None;
        }
        let full = self.report_bytes?;
        let source = self.report.upgrade()?;
        let mut hints = Vec::new();
        let mut limited = Vec::new();
        for sample in &source.collection.samples {
            for (name, output) in [("stdout", &sample.stdout), ("stderr", &sample.stderr)] {
                if output.at_byte_limit {
                    limited.push(format!("{} {name}", sample.id));
                }
            }
        }
        if !limited.is_empty() {
            hints.push(format!(
                "SSH capture reached {} KiB on {}. Missing output requires a fresh reading.",
                source.target.max_bytes_per_stream / 1024,
                limited.join(", ")
            ));
        }
        if full > self.input_limit.bytes() && !self.input_edited && !self.redaction_pending() {
            hints.push(match openrouter::InputLimit::CHOICES.into_iter().find(|limit| limit.bytes() >= full) {
                Some(limit) => format!(
                    "Draft shortened to fit {}. Choose {} to include every captured nonblank row.",
                    self.input_limit.label(), limit.label()
                ),
                None if self.input_limit.bytes() < openrouter::HARD_INPUT =>
                    "Draft shortened. A higher input limit can include more rows. The full set exceeds 1024 KiB.".into(),
                None => "Draft shortened. The full set exceeds 1024 KiB. Inspect individual checks in the source report.".into()
            });
        }
        (!hints.is_empty()).then(|| hints.join("\n"))
    }

    pub(super) fn resize_report_preview(&mut self) {
        if self.task != Some(Task::Triage)
            || !self.turns.is_empty()
            || self.report_bytes.is_none()
            || self.report.ptr_eq(&std::sync::Weak::new())
        {
            return;
        }
        if self.input_edited || self.redaction_pending() {
            self.status = Some(
                "The input limit changed. Your edited report and redactions are unchanged.".into(),
            );
            return;
        }
        let Some(source) = self.report.upgrade() else {
            self.status =
                Some("The source report is closed. The current preview is unchanged.".into());
            return;
        };
        let (text, bytes) = report::build(&source, self.report_selection, self.input_limit);
        self.report_bytes = Some(bytes);
        let updated = self.prepare_text(&text);
        if self.evidence != updated {
            // Reject delayed TextChanged events from the previous preview.
            self.sequence += 1;
            self.evidence = updated;
            self.status = Some(format!(
                "Report rebuilt from the same capture · {} bytes. Review the updated text before sending.",
                self.evidence.len(),
            ));
        }
    }

    pub(super) fn linked_report(&self, report: &Arc<TriageReport>) -> bool {
        self.task == Some(Task::Triage)
            && self.conversation_visible()
            && self.report.ptr_eq(&Arc::downgrade(report))
    }

    fn can_recheck_first_sample(&self) -> bool {
        self.turns.is_empty()
            && self.task == Some(Task::Triage)
            && self.scratchpad.triage.is_some()
            && self.attachment.is_none()
            && !self.evidence.trim().is_empty()
            && !self.redaction_pending()
            && !self.needs_provider
            && !self.direct.editing()
    }
}

impl TerminalApp {
    pub(super) fn report_conversation(
        &self,
        tab: TabId,
        sequence: u64,
        turns: usize,
    ) -> Option<(&PageState, &Arc<TriageReport>)> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        let report = self.triage.report_source()?;
        (self.tabs.active_id()? == tab
            && page.sequence == sequence
            && page.turns.len() == turns
            && page.linked_report(report))
        .then_some((page, report))
    }

    pub(super) fn reveal_report(&mut self) {
        self.command_reference.close();
        self.set_diagnostics_drawer(Some(diagnostics::Drawer::Triage));
    }

    fn selected_triage_sample(&self) -> Option<(SampleTarget, &Arc<TriageReport>)> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        let (report, sample, line) = self.triage.report_selection()?;
        if !(page.linked_report(report) && (page.can_attach() || page.can_recheck_first_sample())) {
            return None;
        }
        Some((
            SampleTarget {
                tab: self.tabs.active_id()?,
                sequence: page.sequence,
                turns: page.turns.len(),
                limit: page.input_limit.bytes(),
                sample,
                line,
                source: page.scratchpad.triage.filter(|&source| {
                    self.triage.scratchpad_source(report) == Some(source)
                        && report.target.connection_generation == source.1
                }),
            },
            report,
        ))
    }

    fn can_start_triage_excerpt(&self, report: &Arc<TriageReport>) -> bool {
        !self.tabs.entries().iter().any(|tab| {
            matches!(&tab.value.page, Page::OpenRouter(page)
                if page.pending.is_some()
                || (self.tabs.active_id() == Some(tab.id) && page.linked_report(report)))
        })
    }

    pub(super) fn review_triage_lines(
        &mut self,
        target: &triage::VisibleLines,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some((report, index)) = self
            .triage
            .report_selection()
            .filter(|(report, _, _)| self.can_start_triage_excerpt(report))
            .map(|(report, index, _)| (report.clone(), index))
            && let Some(excerpt) = self.triage.quote_visible_lines(target)
        {
            self.review_triage_with_openrouter(&report, Some(index), Some(excerpt), ctx);
        }
    }

    fn triage_match_buttons(
        &self,
        destination: MatchDestination,
        ctx: &ViewContext<Self>,
    ) -> triage::SearchActions {
        let button = |revision, scope| {
            let (label, glyph, hint) = match (&destination, scope) {
                (MatchDestination::Draft(_), MatchScope::Single(_)) => (
                    "Review triage search excerpt",
                    "\u{e8bd}",
                    "Start an analysis with just the displayed excerpt, check, status and line number",
                ),
                (MatchDestination::FollowUp(_), MatchScope::Single(_)) => (
                    "Attach search excerpt to follow-up",
                    "\u{e723}",
                    "Attach just the displayed excerpt to your follow-up",
                ),
                (MatchDestination::Draft(_), MatchScope::Pinned) => (
                    "Review pinned matches",
                    "\u{e8bd}",
                    "Start an analysis with just the pinned excerpts",
                ),
                (MatchDestination::FollowUp(_), MatchScope::Pinned) => (
                    "Attach pinned matches to follow-up",
                    "\u{e723}",
                    "Attach just the pinned excerpts to your follow-up",
                ),
            };
            let target = MatchTarget {
                destination: destination.clone(),
                revision,
                scope,
            };
            title_tools::button(label)
                .on_click(ctx.callback(move |_| message(Action::TriageMatch(target.clone()))))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(hint))
        };
        triage::SearchActions {
            current: self
                .triage
                .search_match()
                .map(|(revision, hit)| button(revision, MatchScope::Single(hit))),
            pins: self
                .triage
                .pinned_matches()
                .map(|(revision, _)| button(revision, MatchScope::Pinned)),
        }
    }

    pub(in crate::app) fn triage_sample_actions(
        &self,
        ctx: &ViewContext<Self>,
    ) -> triage::SampleActions {
        let Some((target, report)) = self.selected_triage_sample() else {
            let Some((report, _, _)) = self.triage.report_selection() else {
                return triage::SampleActions::default();
            };
            if !self.can_start_triage_excerpt(report) {
                return triage::SampleActions::default();
            }
            let ranking = self.triage.ranking_lines().map(|lines| {
                title_tools::button("Review resource ranking")
                    .grid_column(1)
                    .on_click(
                        ctx.callback(move |_| message(Action::ReviewTriageLines(lines.clone()))),
                    )
                    .content(FontIcon::new().glyph("\u{e8bd}"))
                    .tooltip_with(title_tools::below(
                        "Review all matching rows, including resource names, before sending",
                    ))
            });
            if let Some(lines) = self.triage.visible_lines() {
                let label = "Review visible triage lines";
                let review = title_tools::button(label)
                    .grid_column(1)
                    .on_click(
                        ctx.callback(move |_| message(Action::ReviewTriageLines(lines.clone()))),
                    )
                    .content(FontIcon::new().glyph("\u{e8bd}"))
                    .tooltip_with(title_tools::below(
                        "Start an analysis with the numbered rows and any selected reading guide",
                    ));
                let pinned = self.triage.pinned_lines().map(|pair| {
                    title_tools::button("Review pinned intervals")
                        .grid_column(1)
                        .on_click(ctx.callback(move |_| message(Action::ReviewTriageLines(pair.clone()))))
                        .content(FontIcon::new().glyph("\u{e8bd}"))
                        .tooltip_with(title_tools::below(
                            "Start an analysis with only the paired numeric measurements and changes",
                        ))
                });
                return triage::SampleActions {
                    sample: review,
                    search: triage::SearchActions::default(),
                    pinned,
                    ranking,
                };
            }
            return triage::SampleActions {
                ranking,
                search: self
                    .triage_match_buttons(MatchDestination::Draft(Arc::downgrade(report)), ctx),
                ..Default::default()
            };
        };
        let recheck = if self
            .suggestion_source(target.source)
            .is_some_and(|(_, live)| !live.read_only.get())
            && let Some(command) = report.recheck_command(target.sample)
        {
            let owner = Arc::downgrade(report);
            let review = ctx.callback(move |_| {
                message(Action::Scratchpad(
                    target.tab,
                    scratchpad::Edit::RecheckSample(target, owner.clone()),
                ))
            });
            if let Some((name, detail)) = scratchpad::recheck_hint(report, &command) {
                Button::new()
                    .automation_name(format!("Review {name} alternative"))
                    .on_click(review)
                    .content(format!("Review {name}…"))
                    .tooltip_with(title_tools::below(detail))
            } else {
                title_tools::button("Recheck in scratchpad")
                    .on_click(review)
                    .content(FontIcon::new().glyph("\u{e768}"))
                    .tooltip_with(title_tools::below(format!(
                        "Review a fresh {} check with the scratchpad output limit",
                        report.collection.samples[target.sample].id
                    )))
            }
        } else {
            View::empty()
        };
        // Keep a local, unchecked copy for comparisons. This does not
        // replace any edits in the analysis or issue a new SSH request.
        let baseline = if let Some(Page::OpenRouter(page)) = self.tabs.active().map(|t| &t.page)
            && let Some(source) = target.source
            && let Some(revision) = page.baseline_revision(report, source, target.sample)
            && self
                .suggestion_source(Some(source))
                .is_some_and(|(_, live)| !live.read_only.get())
        {
            let owner = Arc::downgrade(report);
            title_tools::button("Keep report sample in scratchpad")
                .on_click(ctx.callback(move |_| {
                    message(Action::Scratchpad(
                        target.tab,
                        scratchpad::Edit::KeepSample(target, owner.clone(), revision.clone()),
                    ))
                }))
                .content(FontIcon::new().glyph("\u{e710}"))
                .tooltip_with(title_tools::below(
                    "Keep both original output streams for comparison. The result starts unchecked.",
                ))
        } else {
            View::empty()
        };
        let attach = if target.turns > 0 {
            let lines = self.triage.visible_lines();
            let label = if lines.is_some() {
                "Attach visible triage lines to follow-up"
            } else {
                "Attach triage sample to follow-up"
            };
            title_tools::button(label)
                .on_click(
                    ctx.callback(move |_| message(Action::AttachSample(target, lines.clone()))),
                )
                .content(FontIcon::new().glyph("\u{e723}"))
                .tooltip_with(title_tools::below(label))
        } else {
            View::empty()
        };
        let sample = StackPanel::new()
            .grid_column(1)
            .orientation(Orientation::Horizontal)
            .children((recheck, baseline, attach));
        let quote = if target.turns > 0 {
            self.triage_match_buttons(MatchDestination::FollowUp(target), ctx)
        } else {
            triage::SearchActions::default()
        };
        let pinned = self
            .triage
            .pinned_lines()
            .filter(|_| target.turns > 0)
            .map(|pair| {
                title_tools::button("Attach pinned intervals to follow-up")
                    .grid_column(1)
                    .on_click(ctx.callback(move |_| {
                        message(Action::AttachSample(target, Some(pair.clone())))
                    }))
                    .content(FontIcon::new().glyph("\u{e723}"))
                    .tooltip_with(title_tools::below(
                        "Attach only the paired numeric measurements and changes to your follow-up",
                    ))
            });
        triage::SampleActions {
            sample,
            search: quote,
            pinned,
            ranking: self
                .triage
                .ranking_lines()
                .filter(|_| target.turns > 0)
                .map(|lines| {
                    title_tools::button("Attach resource ranking to follow-up")
                        .grid_column(1)
                        .on_click(ctx.callback(move |_| {
                            message(Action::AttachSample(target, Some(lines.clone())))
                        }))
                        .content(FontIcon::new().glyph("\u{e723}"))
                        .tooltip_with(title_tools::below(
                            "Attach matching rows and resource names for review",
                        ))
                }),
        }
    }

    pub(super) fn triage_recheck(
        &self,
        target: SampleTarget,
        owner: &std::sync::Weak<TriageReport>,
    ) -> Option<(&TriageReport, (u64, u64), String)> {
        let (current, report) = self.selected_triage_sample()?;
        let (source, command) = target.recheck(owner, current, report)?;
        Some((report, source, command))
    }

    pub(super) fn attach_triage_sample(
        &mut self,
        target: SampleTarget,
        lines: Option<&triage::VisibleLines>,
    ) {
        let Some((_, report)) = self
            .selected_triage_sample()
            .filter(|(current, _)| current.turns > 0 && *current == target)
        else {
            return;
        };
        // An old click must never substitute a whole sample for a small quote.
        // Leave an oversized quote intact for the normal input limit review.
        let quote = match lines {
            Some(lines) => self.triage.quote_visible_lines(lines),
            None if self.triage.visible_lines().is_none() => {
                excerpt(report, target.sample, target.line, target.limit)
                    .map(|text| triage::Excerpt { text, table: None })
            }
            None => None,
        };
        let Some(excerpt) = quote else {
            return;
        };
        if let Some(page) = self.openrouter_page(target.tab) {
            let table = citations::ReviewedTable::new(&excerpt);
            page.stage_excerpt(Attachment::TriageSample {
                triage_sample: excerpt.text,
            });
            page.staged_output = table.map(CapturedOutput::TriageTable);
        }
    }

    pub(super) fn triage_match(&mut self, target: &MatchTarget, ctx: &ComponentContext<Self>) {
        let current = self.triage.search_match();
        let selection = match target.scope {
            MatchScope::Single(_) => current
                .as_ref()
                .map(|(revision, hit)| (revision.clone(), std::slice::from_ref(hit))),
            MatchScope::Pinned => self.triage.pinned_matches(),
        };
        let Some((revision, hits)) = selection else {
            return;
        };
        match &target.destination {
            MatchDestination::Draft(_) => {
                if let Some((report, _, None)) = self.triage.report_selection()
                    && self.can_start_triage_excerpt(report)
                    && let Some(text) = target.excerpt(None, &revision, hits, report)
                {
                    let excerpt = triage::Excerpt { text, table: None };
                    self.review_triage_with_openrouter(
                        &report.clone(),
                        Some(hits[0].sample()),
                        Some(excerpt),
                        ctx,
                    );
                }
            }
            MatchDestination::FollowUp(_) => {
                if let Some((sample, report)) = self.selected_triage_sample()
                    && let Some(triage_sample) =
                        target.excerpt(Some(sample), &revision, hits, report)
                    && let Some(page) = self.openrouter_page(sample.tab)
                {
                    page.stage_excerpt(Attachment::TriageSample { triage_sample });
                }
            }
        }
    }
}

// Relative timings keep the checks comparable without disclosing the
// collection timestamp. Both boundaries come from the remote supervisor.
fn timing(report: &TriageReport, index: usize) -> String {
    let collection = &report.collection;
    let sample = &collection.samples[index];
    let base = collection.started_unix_ms;
    let Some(span) = collection
        .finished_unix_ms
        .checked_sub(base)
        .filter(|&ms| ms <= 60_000)
    else {
        return "Timing unavailable".into();
    };
    let offset = |t: u64| t.checked_sub(base).filter(|&n| n <= span);
    let Some(start) = sample.started_unix_ms.and_then(offset) else {
        return "Timing unavailable".into();
    };
    match sample.finished_unix_ms {
        Some(t) => match offset(t) {
            Some(end) if end >= start => format!("Ran +{start} to +{end} ms"),
            _ => "Timing unavailable".into(),
        },
        None => format!("Started +{start} ms · Finish unrecorded"),
    }
}

fn excerpt(
    report: &TriageReport,
    index: usize,
    line: Option<Focus>,
    limit: usize,
) -> Option<String> {
    let sample = report.collection.samples.get(index)?;
    let exit = sample
        .exit_status
        .map_or_else(|| "unavailable".into(), |n| n.to_string());
    let mut text = format!(
        "Linux performance sample · {} · {} · Exit {exit}\n",
        sample.id,
        status_label(sample.status)
    );
    let _ = writeln!(
        text,
        "{} · Offsets from collection start",
        timing(report, index)
    );
    if let Some(Focus::Finding {
        index: finding_index,
        line,
    }) = line
        && let Some(finding) = report.findings.get(finding_index)
        && finding.sample_id == sample.id
        && finding.evidence_anchor() == Some(line)
        && let Some(note) =
            crate::app::triage::reading::explanation(report, index, line, finding.metric())
    {
        let _ = writeln!(text, "Selected reading · {note}");
    }
    if sample.stdout.text.is_empty() && sample.stderr.text.is_empty() {
        text.push_str("No output was captured.\n");
    }
    // Reserve space for both streams so a long stdout cannot hide a short error.
    let (out, err) = match line {
        Some(Focus::Stderr(n)) => (None, Some(n)),
        Some(Focus::Stdout(n) | Focus::Finding { line: n, .. }) => (Some(n), None),
        None => (None, None),
    };
    let streams = [
        ("stdout", &sample.stdout, out),
        ("stderr", &sample.stderr, err),
    ];
    let mut sections = Vec::with_capacity(2);
    for (name, output, focus) in streams {
        if !output.text.is_empty() || output.at_byte_limit {
            let mut section = excerpt_heading(&sample.id, name, sample.fallback_source());
            if output.at_byte_limit {
                section.push_str("[Capture byte limit reached]\n");
            }
            let first = focus.unwrap_or(1).saturating_sub(6);
            if first > 0 {
                section.push_str("[Earlier lines omitted]\n");
            }
            let rows = output
                .text
                .lines()
                .enumerate()
                .skip(first)
                .map(|(index, row)| {
                    format!(
                        "{}: {}\n",
                        index + 1,
                        display_safe(row).replace('\r', "\\r")
                    )
                })
                .collect::<Vec<_>>();
            let size = rows.iter().map(String::len).sum::<usize>();
            sections.push((
                section,
                rows,
                size,
                focus.unwrap_or(1).saturating_sub(first + 1),
            ));
        }
    }
    // Share bytes between the two streams, returning a short stream's unused
    // allowance to its sibling. Keep stdout before stderr in the draft.
    let available =
        limit.saturating_sub(text.len() + sections.iter().map(|s| s.0.len()).sum::<usize>());
    for (index, (heading, rows, size, focused)) in sections.iter().enumerate() {
        let other = sections.get(1 - index).map_or(0, |s| s.2);
        let share = if index == 0 {
            available.div_ceil(2)
        } else {
            available / 2
        };
        let budget = share.max(available.saturating_sub(other));
        text.push_str(heading);
        if *size <= budget {
            for row in rows {
                text.push_str(row);
            }
        } else {
            append_lines(&mut text, rows, *focused, budget);
        }
    }
    Some(text)
}

fn append_lines(text: &mut String, rows: &[String], focused: usize, mut budget: usize) {
    const OMITTED: &str = "[Later lines omitted]\n";
    const CLIPPED: &str = " […]\n";
    budget = budget.saturating_sub(OMITTED.len());
    for (index, row) in rows.iter().enumerate() {
        // Reserve room for the selected row even after five long neighbours.
        let room = budget / (focused.saturating_sub(index) + 1);
        if row.len() <= room {
            text.push_str(row);
            budget -= row.len();
        } else if room >= 32 {
            let prefix = clip(row, room - CLIPPED.len());
            text.push_str(prefix);
            text.push_str(CLIPPED);
            budget -= prefix.len() + CLIPPED.len();
        } else {
            text.push_str(OMITTED);
            return;
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn match_uses_only_the_displayed_row_and_requires_the_same_query_and_conversation() {
        let report = report();
        let mut hits = w11term::triage_search::search(&report, "second").unwrap();
        let hit = hits.next().unwrap();
        let sample = SampleTarget {
            tab: 7,
            sequence: 2,
            turns: 1,
            limit: 16384,
            sample: 0,
            line: None,
            source: None,
        };
        let revision = Arc::new(());
        let target = MatchTarget {
            destination: MatchDestination::FollowUp(sample),
            revision: Arc::downgrade(&revision),
            scope: MatchScope::Single(hit),
        };
        assert!(
            target
                .excerpt(None, &target.revision, &[hit], &report)
                .is_none()
        );
        let text = target
            .excerpt(Some(sample), &target.revision, &[hit], &report)
            .unwrap();
        assert!(text.contains("uptime stderr excerpt\n2: second"));
        for hidden in ["first\n", "unrelated", "private", "stdout"] {
            assert!(!text.contains(hidden));
        }
        let other = Arc::new(());
        assert!(
            target
                .excerpt(Some(sample), &Arc::downgrade(&other), &[hit], &report)
                .is_none()
        );
        assert!(
            target
                .excerpt(
                    Some(sample),
                    &target.revision,
                    &[hits.next().unwrap()],
                    &report
                )
                .is_none()
        );
        for stale in [
            SampleTarget { turns: 0, ..sample },
            SampleTarget { turns: 2, ..sample },
            SampleTarget {
                sequence: 3,
                ..sample
            },
            SampleTarget { tab: 8, ..sample },
            SampleTarget {
                limit: 65536,
                ..sample
            },
        ] {
            assert!(
                target
                    .excerpt(Some(stale), &target.revision, &[hit], &report)
                    .is_none()
            );
        }
    }

    #[test]
    fn a_first_match_review_is_bound_to_the_report_query_and_exact_excerpt() {
        let original = report();
        let mut hits = w11term::triage_search::search(&original, "second").unwrap();
        let hit = hits.next().unwrap();
        let revision = Arc::new(());
        let target = MatchTarget {
            destination: MatchDestination::Draft(Arc::downgrade(&original)),
            revision: Arc::downgrade(&revision),
            scope: MatchScope::Single(hit),
        };
        let text = target
            .excerpt(None, &target.revision, &[hit], &original)
            .unwrap();
        assert!(text.ends_with("uptime stderr excerpt\n2: second\n"));
        assert!(text.contains("Single matching line"));
        for hidden in ["first", "unrelated", "private", "stdout"] {
            assert!(!text.contains(hidden));
        }
        assert!(
            target
                .excerpt(None, &target.revision, &[hit], &report())
                .is_none()
        );
        assert!(
            target
                .excerpt(None, &Arc::downgrade(&Arc::new(())), &[hit], &original)
                .is_none()
        );
        assert!(
            target
                .excerpt(None, &target.revision, &[hits.next().unwrap()], &original)
                .is_none()
        );
    }

    #[test]
    fn pins_use_the_current_selection_revision_and_linked_conversation() {
        let original = report();
        let hits: Vec<_> = w11term::triage_search::search(&original, "second")
            .unwrap()
            .take(2)
            .collect();
        let revision = Arc::new(());
        let draft = MatchTarget {
            destination: MatchDestination::Draft(Arc::downgrade(&original)),
            revision: Arc::downgrade(&revision),
            scope: MatchScope::Pinned,
        };
        let text = draft
            .excerpt(None, &draft.revision, &hits, &original)
            .unwrap();
        assert!(text.contains("uptime stderr excerpt\n2: second"));
        assert!(text.contains("dmesg stderr excerpt\n2: second"));
        assert!(!text.contains("first") && !text.contains("private"));
        assert!(
            draft
                .excerpt(None, &draft.revision, &[], &original)
                .is_none()
        );
        assert!(
            draft
                .excerpt(None, &draft.revision, &hits, &report())
                .is_none()
        );
        assert!(
            draft
                .excerpt(None, &Arc::downgrade(&Arc::new(())), &hits[..1], &original)
                .is_none()
        );
        let sample = SampleTarget {
            tab: 5,
            sequence: 2,
            turns: 1,
            limit: text.len(),
            sample: 4,
            line: None,
            source: None,
        };
        let target = MatchTarget {
            destination: MatchDestination::FollowUp(sample),
            ..draft
        };
        assert_eq!(
            target.excerpt(Some(sample), &target.revision, &hits, &original),
            Some(text)
        );
        let stale = SampleTarget { turns: 2, ..sample };
        assert!(
            target
                .excerpt(Some(stale), &target.revision, &hits, &original)
                .is_none()
        );
        let small = SampleTarget {
            limit: 128,
            ..sample
        };
        let short = MatchTarget {
            destination: MatchDestination::FollowUp(small),
            ..target
        };
        assert!(
            short
                .excerpt(Some(small), &short.revision, &hits, &original)
                .is_none()
        );
    }

    pub(in crate::app::openrouter_assistance) fn report() -> Arc<TriageReport> {
        let ids = [
            "uptime", "dmesg", "vmstat", "mpstat", "pidstat", "iostat", "free", "sar-dev",
            "sar-tcp", "top",
        ];
        let probes: Vec<_> = ids
            .iter()
            .map(|id| {
                serde_json::json!({
                    "id": id, "command": "private command", "sampling": "private interval"
                })
            })
            .collect();
        let long_output = "雪".repeat(400) + "\n" + &"row\n".repeat(5000);
        let samples: Vec<_> = ids.iter().map(|id| serde_json::json!({
            "id": id, "status": "failed", "exit_status": 2,
            "stdout": {"text": if *id == "vmstat" { long_output.as_str() } else { "unrelated" }, "at_byte_limit": true},
            "stderr": {"text": "first\nsecond", "at_byte_limit": false}
        })).collect();
        Arc::new(serde_json::from_value(serde_json::json!({
            "version": 1,
            "target": { "connection_generation": 1, "host": "private-host", "user": "private-user", "port": 22,
                "host_key_fingerprint": "private key", "deadline_seconds": 60, "max_bytes_per_stream": 16384, "probes": probes },
            "collection": {"started_unix_ms":1,"finished_unix_ms":2,"supervisor_status":0,"samples":samples}
        })).unwrap())
    }

    #[test]
    fn first_sample_recheck_requires_an_unattached_live_triage_draft() {
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.evidence = "report".into();
        assert!(!page.can_recheck_first_sample());
        page.scratchpad.triage = Some((12, 3));
        assert!(page.can_recheck_first_sample());
        assert!(!page.can_attach());
        page.attachment = Some(Attachment::Scratchpad {
            scratchpad: "existing".into(),
        });
        assert!(!page.can_recheck_first_sample());
        page.attachment = None;
        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("report".into()));
        assert!(!page.can_recheck_first_sample());
        page.redact(redaction::Edit::Toggle);
        page.evidence.clear();
        assert!(!page.can_recheck_first_sample());
    }

    #[test]
    fn rechecks_require_the_original_linked_sample_and_a_local_command() {
        let mut original = report();
        let data = Arc::get_mut(&mut original).unwrap();
        data.target.probes[9].command = "top -b -n 1 -w 120".into();
        data.collection.samples[9].stdout.text = "foreign shell text".into();
        let owner = Arc::downgrade(&original);
        let source = (19, original.target.connection_generation);
        let target = SampleTarget {
            tab: 7,
            sequence: 2,
            turns: 1,
            limit: openrouter::MAX_INPUT,
            sample: 9,
            line: Some(Focus::Stdout(1)),
            source: Some(source),
        };
        let (destination, command) = target.recheck(&owner, target, &original).unwrap();
        assert_eq!(destination, source);
        assert_eq!(
            TriageReport::recheck_label(&command),
            Some("top -b -n 1 -w 120")
        );
        assert!(!command.contains("foreign"));
        assert!(
            target
                .recheck(&Arc::downgrade(&report()), target, &original)
                .is_none()
        );
        for changed in [
            SampleTarget {
                sample: 0,
                ..target
            },
            SampleTarget {
                line: None,
                ..target
            },
            SampleTarget {
                sequence: 3,
                ..target
            },
            SampleTarget { turns: 2, ..target },
            SampleTarget {
                limit: 16384,
                ..target
            },
            SampleTarget {
                source: Some((20, source.1)),
                ..target
            },
        ] {
            assert!(target.recheck(&owner, changed, &original).is_none());
        }
        for invalid in [
            SampleTarget {
                source: None,
                ..target
            },
            SampleTarget {
                source: Some((19, source.1 + 1)),
                ..target
            },
            SampleTarget {
                sample: 10,
                ..target
            },
            // The test fixture gives the other probes valid IDs but foreign commands.
            SampleTarget {
                sample: 0,
                ..target
            },
        ] {
            assert!(invalid.recheck(&owner, invalid, &original).is_none());
        }
    }

    #[test]
    fn excerpts_reserve_error_space_and_keep_the_selected_finding_in_view() {
        let source = report();
        let text = excerpt(&source, 2, None, openrouter::MAX_INPUT).unwrap();
        assert!(text.len() <= openrouter::MAX_INPUT);
        assert!(text.contains("vmstat · Failed · Exit 2"));
        assert!(text.contains("Capture byte limit reached") && text.contains(&"雪".repeat(400)));
        assert!(text.contains("5001: row\n") && !text.contains("Later lines omitted"));
        assert!(text.contains("vmstat stderr excerpt\n1: first\n2: second"));
        assert!(!text.contains("private") && !text.contains("unrelated"));
        let small = excerpt(&source, 2, None, 16 * 1024).unwrap();
        assert!(small.len() <= 16 * 1024 && small.contains("[Later lines omitted]"));
        assert!(small.contains("vmstat stderr excerpt\n1: first\n2: second"));
        let near = excerpt(
            &source,
            2,
            Some(Focus::Finding {
                index: 0,
                line: 4010,
            }),
            16 * 1024,
        )
        .unwrap();
        assert!(near.contains("[Earlier lines omitted]\n4005: row\n"));
        assert!(near.contains("4010: row\n") && !near.contains("雪"));
        assert!(excerpt(&source, 10, None, openrouter::MAX_INPUT).is_none());
    }

    #[test]
    fn a_short_error_leaves_room_for_long_rows_and_a_focused_sample_survives_clipping() {
        let mut source = report();
        let sample = &mut Arc::get_mut(&mut source).unwrap().collection.samples[2];
        sample.stdout.text = "雪".repeat(4600) + "\nlast reading\n";
        let small = openrouter::InputLimit::CHOICES[0].bytes();
        let full = excerpt(&source, 2, None, small).unwrap();
        assert!(full.len() <= small && full.contains("2: last reading"));
        assert!(!full.contains(" […]") && full.contains(&"雪".repeat(4600)));
        let sample = &mut Arc::get_mut(&mut source).unwrap().collection.samples[2];
        sample.stdout.text = format!("{}6th row\n", ("x".repeat(3000) + "\n").repeat(5));
        sample.stderr.text = "error\n".repeat(1900);
        let selected = excerpt(&source, 2, Some(Focus::Stdout(6)), small).unwrap();
        assert!(selected.len() <= small && selected.contains("6: 6th row"));
        assert!(selected.contains(" […]") && selected.contains("1: error"));
    }

    #[test]
    fn preview_guidance_separates_capture_caps_from_formatted_input_size() {
        let mut original = report();
        let samples = &mut Arc::get_mut(&mut original).unwrap().collection.samples;
        for sample in samples.iter_mut() {
            sample.stdout.at_byte_limit = false;
        }
        samples[2].stderr.at_byte_limit = true;
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.report = Arc::downgrade(&original);
        page.report_bytes = Some(report::build(&original, None, page.input_limit).1);
        page.change_input_limit(openrouter::InputLimit::CHOICES[0]);
        let hint = page.triage_input_notice().unwrap();
        assert!(hint.contains("16 KiB on vmstat stderr"));
        assert!(hint.contains("Choose 64 KiB"));
        assert!(!hint.contains("private"));
        assert!(!page.evidence.contains("Choose 64 KiB"));
        page.change_input_limit(openrouter::InputLimit::CHOICES[1]);
        let hint = page.triage_input_notice().unwrap();
        assert!(hint.contains("vmstat stderr") && !hint.contains("Draft shortened"));
        page.report_bytes = Some(openrouter::HARD_INPUT + 1);
        assert!(
            page.triage_input_notice()
                .unwrap()
                .contains("exceeds 1024 KiB")
        );
        page.input_edited = true;
        assert!(
            !page
                .triage_input_notice()
                .unwrap()
                .contains("Draft shortened")
        );
        drop(original);
        assert!(page.triage_input_notice().is_none());
    }

    #[test]
    fn increasing_the_limit_never_expands_a_row_quote_into_a_full_report() {
        let original = report();
        let quote = "vmstat stderr excerpt\n2: second";
        let (text, bytes) = Evidence::Report {
            report: original.clone(),
            origin: None,
            selected: Some(2),
            lines: Some(triage::Excerpt {
                text: quote.into(),
                table: None,
            }),
        }
        .prepare()
        .unwrap();
        assert!(bytes.is_none());
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.report = Arc::downgrade(&original);
        page.report_bytes = bytes;
        page.set_evidence(Ok(text));
        page.question = "Just this warning".into();
        page.switch_away();
        page.resume(page.sequence);
        for limit in openrouter::InputLimit::CHOICES {
            page.change_input_limit(limit);
            assert_eq!(page.evidence, "vmstat stderr excerpt\r2: second");
            assert!(page.triage_input_notice().is_none());
            assert!(page.linked_report(&original));
        }
    }

    #[test]
    fn changed_limit_rebuilds_only_the_untouched_active_capture() {
        let original = report();
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.report = Arc::downgrade(&original);
        page.report_selection = Some(2);
        page.report_bytes = Some(report::build(&original, Some(2), page.input_limit).1);
        page.question = "My question".into();
        page.change_input_limit(openrouter::InputLimit::CHOICES[0]);
        let small = page.evidence.clone();
        assert!(small.contains("[Some rows omitted]") && small.len() <= 16384);
        page.switch_away();
        assert_eq!(page.report_selection, None);
        assert!(page.report_bytes.is_none());
        page.resume(page.sequence);
        assert_eq!(page.report_selection, Some(2));
        assert!(
            page.triage_input_notice()
                .unwrap()
                .contains("Choose 64 KiB")
        );
        let ticket = page.sequence;
        page.change_input_limit(openrouter::InputLimit::CHOICES[3]);
        assert!(page.sequence > ticket && page.evidence.len() > small.len());
        assert_eq!(page.question, "My question");
        let full = page.evidence.clone();
        drop(original);
        page.change_input_limit(openrouter::InputLimit::CHOICES[0]);
        assert_eq!(page.evidence, full);
        assert!(page.status.as_ref().unwrap().contains("closed"));
    }

    #[test]
    fn resizing_never_restores_a_secret_or_replaces_an_already_submitted_input() {
        let original = report();
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.report = Arc::downgrade(&original);
        page.report_bytes = Some(report::build(&original, None, page.input_limit).1);
        page.evidence = "private command".into();
        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("private".into()));
        page.change_input_limit(openrouter::InputLimit::CHOICES[1]);
        assert!(page.redaction_pending());
        assert_eq!(page.evidence, "private command");
        page.redact(redaction::Edit::Apply);
        page.redact(redaction::Edit::Toggle);
        page.change_input_limit(openrouter::InputLimit::CHOICES[3]);
        assert_eq!(page.evidence, "[redacted] command");
        page.turns.push(Turn {
            output: None,
            attachment: None,
            question: String::new(),
            reply: Reply {
                text: "done".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        page.input_edited = false;
        page.change_input_limit(openrouter::InputLimit::CHOICES[4]);
        assert_eq!(page.evidence, "[redacted] command");
        page.restart_evidence();
        page.change_input_limit(openrouter::InputLimit::default());
        assert_eq!(page.evidence, "[redacted] command");
    }

    #[test]
    fn report_links_follow_only_the_live_source_and_survive_a_switch_in_this_tab() {
        let original = report();
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.report = Arc::downgrade(&original);
        page.question = "keep my draft".into();
        assert!(page.linked_report(&original));
        assert!(!page.linked_report(&report()));
        page.switch_away();
        assert!(!page.linked_report(&original));
        page.resume(page.sequence);
        assert!(page.linked_report(&original));
        drop(original);
        assert!(page.report.upgrade().is_none());
    }
}
