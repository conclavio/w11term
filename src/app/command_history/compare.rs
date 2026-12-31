use super::*;
use std::io::{self, Write};

const REFERENCE: &str = "Use output as reference";
const COMPARE: &str = "Compare with reference";
const CLEAR: &str = "Clear reference";
fn no_output_changes(ignore_timestamps: bool) -> &'static str {
    if ignore_timestamps {
        "No output changes after ignoring timestamps."
    } else {
        "No output changes."
    }
}
const SAVED: &str = "Saved comparison…";
const RUNS: &str = "Run history…";
const TEXT_FILE: &str = "Local text file…";

#[derive(Clone)]
pub enum Request {
    OpenRuns(CommandLink),
    CloseRuns(Arc<CommandLink>),
    CopyRuns(Arc<CommandLink>),
    CompareRun(Arc<CommandLink>, u64),
    SetReference(OutputCapture),
    ClearReference(OutputCapture),
    Saved(CommandLink, ReferenceFile),
    Earlier {
        selected: CommandLink,
        expected: u64,
        successful: bool,
    },
    Show {
        reference: OutputCapture,
        selected: OutputCapture,
    },
    Back(Arc<()>),
    IgnoreTimestamps(Arc<()>, bool),
    Review(Arc<()>),
    Attach(
        Arc<()>,
        openrouter_assistance::QuoteTarget,
        w11term::openrouter::InputLimit,
    ),
    Collect(Arc<()>, clipboard_paste::Origin, [ScratchpadCapture; 2]),
    Save(Arc<()>),
    SaveArchive(Arc<()>),
}

#[derive(Clone, PartialEq)]
pub(super) struct EarlierMenu {
    pub previous: Option<u64>,
    pub successful: Option<u64>,
    pub has_runs: bool,
    pub readable: bool,
    pub available: bool,
}

pub(super) fn earlier_menu(
    pane: u64,
    selected: CommandLink,
    menu: EarlierMenu,
    sender: LocalSender<Message>,
) -> View {
    let EarlierMenu {
        previous,
        successful,
        has_runs,
        readable,
        available,
    } = menu;
    let choices = [
        ("Previous run", previous, false),
        ("Previous successful run", successful, true),
    ];
    title_tools::button("Compare earlier runs")
        .is_enabled(available)
        .width(32.0)
        .height(32.0)
        .content(
            FontIcon::new()
                .glyph("\u{e81c}")
                .tooltip_with(title_tools::below(
                    "View run history or compare with a previous run, saved comparison or local text file",
                )),
        )
        .menu(Menu::new(
            choices
                .map(|(label, id, _)| {
                    if readable && id.is_some() {
                        MenuItem::item(label, label)
                    } else {
                        MenuItem::disabled(label, label)
                    }
                })
                .into_iter()
                .chain([
                    if has_runs { MenuItem::item(RUNS, RUNS) } else { MenuItem::disabled(RUNS, RUNS) },
                    if readable { MenuItem::item(SAVED, SAVED) } else { MenuItem::disabled(SAVED, SAVED) },
                    if readable { MenuItem::item(TEXT_FILE, TEXT_FILE) } else { MenuItem::disabled(TEXT_FILE, TEXT_FILE) },
                ]),
            sender.callback(move |choice: String| {
                if choice == RUNS {
                    return Message::History(Action::InPane(pane, HistoryAction::Compare(Request::OpenRuns(selected))));
                }
                if let Some(source) = match choice.as_str() {
                    SAVED => Some(ReferenceFile::Comparison),
                    TEXT_FILE => Some(ReferenceFile::Text),
                    _ => None,
                } {
                    return Message::History(Action::InPane(
                        pane,
                        HistoryAction::Compare(Request::Saved(selected, source)),
                    ));
                }
                let Some((_, Some(expected), successful)) =
                    choices.into_iter().find(|(label, _, _)| *label == choice)
                else {
                    return Message::ControlIdle;
                };
                Message::History(Action::InPane(
                    pane,
                    HistoryAction::Compare(Request::Earlier {
                        selected,
                        expected,
                        successful,
                    }),
                ))
            }),
        ))
}

pub(super) struct Panel {
    pub(super) request: Arc<()>,
    back_to_search: bool,
    reference: OutputCapture,
    selected: OutputCapture,
    before: String,
    after: String,
    timing: String,
    problem: Option<&'static str>,
    result: Option<Result<text_diff::OutputComparison, &'static str>>,
}

impl TerminalApp {
    // The analysis tab must never substitute a newer comparison in this tab.
    pub(in crate::app) fn history_difference(
        &self,
        page: TabId,
        request: &Arc<()>,
    ) -> Option<(&text_diff::Difference, [OutputCapture; 2])> {
        let Page::CommandHistory(history) = &self.tabs.get(page)?.page else {
            return None;
        };
        let panel = history.comparison.as_ref()?;
        if !Arc::ptr_eq(&panel.request, request) {
            return None;
        }
        Some((
            &panel.result.as_ref()?.as_ref().ok()?.shown,
            [panel.reference, panel.selected],
        ))
    }

    pub(in crate::app) fn capture_output(
        &self,
        capture: OutputCapture,
    ) -> Option<Arc<CompletedCommand>> {
        self.review_history_frame(capture.pane)
            .or_else(|| {
                self.sibling_capture_source(capture)
                    .map(|source| source.frame)
            })?
            .command_for_link(capture.link)
            .filter(|command| command.output.is_ok())
            .cloned()
    }

    pub(in crate::app) fn capture_heading(
        &self,
        capture: OutputCapture,
        entry: &CompletedCommand,
    ) -> String {
        let origin = self
            .tab_for_pane(capture.pane)
            .and_then(|id| self.tabs.get(id))
            .map(|tab| {
                let label = tab
                    .pane_name()
                    .map_or(tab.label.as_str(), |title| title.as_str());
                format!("{label} · Pane {}", capture.pane)
            })
            .or_else(|| {
                self.sibling_capture_source(capture)
                    .map(|source| source.origin)
            })
            .unwrap_or_else(|| format!("Pane {}", capture.pane));
        format!(
            "{origin} · Capture {} · {} · {}",
            capture.link.id,
            command_status(entry),
            command_name(entry),
        )
    }

    pub(super) fn history_compare(
        &mut self,
        page: TabId,
        pane: u64,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(Page::CommandHistory(history)) = self.tabs.get(page).map(|tab| &tab.page) else {
            return;
        };
        let selected = history.selected.map(|(generation, id)| OutputCapture {
            pane,
            link: CommandLink { generation, id },
        });
        match request {
            Request::OpenRuns(link)
                if history.shows_command(pane, link)
                    && history.setup_review.is_none()
                    && history.save.is_none()
                    && history.stepping.is_none() =>
            {
                if self
                    .review_history_frame(pane)
                    .is_some_and(|frame| frame.command_runs(link).next().is_some())
                    && let Some(Page::CommandHistory(history)) =
                        self.tabs.get_mut(page).map(|tab| &mut tab.page)
                {
                    history.runs = Some(Arc::new(link));
                    history.feedback.clear();
                }
            }
            Request::CloseRuns(token) if history.current_runs(&token) => {
                if let Some(Page::CommandHistory(history)) =
                    self.tabs.get_mut(page).map(|tab| &mut tab.page)
                {
                    history.runs = None;
                    history.feedback.clear();
                }
            }
            Request::CopyRuns(token) if history.current_runs(&token) => {
                let Some(table) = self
                    .review_history_frame(pane)
                    .and_then(|frame| runs::timings_tsv(&frame, *token))
                else {
                    return;
                };
                if let Some(Page::CommandHistory(history)) =
                    self.tabs.get_mut(page).map(|tab| &mut tab.page)
                {
                    history.feedback = match w11term::clipboard::write(&table) {
                        Ok(()) => "Copied run timings".into(),
                        Err(error) => format!("Could not copy to clipboard · {error}"),
                    };
                }
            }
            Request::CompareRun(token, id) if history.current_runs(&token) => {
                if id >= token.id
                    || !self.review_history_frame(pane).is_some_and(|frame| {
                        frame
                            .command_runs(*token)
                            .any(|entry| entry.id == id && entry.output.is_ok())
                    })
                {
                    return;
                }
                let reference = OutputCapture {
                    pane,
                    link: CommandLink {
                        generation: token.generation,
                        id,
                    },
                };
                self.start_history_comparison(
                    page,
                    reference,
                    OutputCapture { pane, link: *token },
                    false,
                    ctx,
                );
            }
            Request::SetReference(capture)
                if history.comparison.is_none() && selected == Some(capture) =>
            {
                if self.capture_output(capture).is_some() {
                    self.history_reference = Some(capture);
                }
            }
            Request::ClearReference(capture) if self.history_reference == Some(capture) => {
                self.history_reference = None;
            }
            Request::Saved(link, source) if history.shows_command(pane, link) => {
                let capture = OutputCapture { pane, link };
                if let Some(entry) = self.capture_output(capture) {
                    self.compare_with_saved_command(capture, entry, source, ctx);
                }
            }
            Request::Earlier {
                selected: link,
                expected,
                successful,
            } if history.shows_command(pane, link) => {
                let Some(frame) = self.review_history_frame(pane) else {
                    return;
                };
                let Some(previous) = frame
                    .previous_command_run(link, successful)
                    .filter(|entry| entry.id == expected && entry.output.is_ok())
                else {
                    return;
                };
                let reference = OutputCapture {
                    pane,
                    link: CommandLink {
                        generation: link.generation,
                        id: previous.id,
                    },
                };
                self.start_history_comparison(
                    page,
                    reference,
                    OutputCapture { pane, link },
                    history.window_search.is_some(),
                    ctx,
                );
            }
            Request::Show {
                reference,
                selected: capture,
            } if selected == Some(capture)
                && reference != capture
                && history.comparison.is_none()
                && self.history_reference == Some(reference) =>
            {
                self.start_history_comparison(
                    page,
                    reference,
                    capture,
                    history.window_search.is_some(),
                    ctx,
                );
            }
            Request::Back(request) => {
                if let Some(history) = self.current_history_comparison(page, &request) {
                    history.comparison = None;
                }
            }
            Request::IgnoreTimestamps(request, ignore) => {
                if let Some(panel) = self
                    .current_history_comparison(page, &request)
                    .and_then(|history| history.comparison.as_mut())
                    && let Some(Ok(result)) = &mut panel.result
                    && result.set_ignore_timestamps(ignore)
                {
                    // A queued export or resized analysis must keep its original mode.
                    panel.request = Arc::new(());
                }
            }
            Request::Review(request) => {
                self.review_command_comparison(page, request, ctx);
            }
            Request::Attach(request, target, limit) => {
                if self
                    .attach_command_differences(page, request.clone(), target, limit, ctx)
                    .is_none()
                    && let Some(history) = self.current_history_comparison(page, &request)
                    && let Some(panel) = &mut history.comparison
                {
                    panel.problem = Some(
                        "The conversation or a capture changed. Check the comparison before attaching again.",
                    );
                }
            }
            Request::Collect(request, origin, captures) => {
                let Some((_, pair)) = self.history_difference(page, &request) else {
                    return;
                };
                if origin.pane != pane
                    || self.history_scratchpad_origin(pane, origin.connection) != Some(origin)
                    || !pair.iter().zip(&captures).all(|(link, capture)| {
                        link.pane == pane
                            && link.link.generation == origin.connection
                            && capture
                                .entry
                                .upgrade()
                                .is_some_and(|entry| entry.id == link.link.id)
                    })
                {
                    return;
                }
                let problem = self
                    .collect_from_command_history(page, origin, &captures, ctx)
                    .err();
                if let Some(history) = self.current_history_comparison(page, &request)
                    && let Some(panel) = &mut history.comparison
                {
                    panel.problem = problem;
                }
            }
            Request::Save(request) => self.save_history_comparison(page, &request, false, ctx),
            Request::SaveArchive(request) => {
                self.save_history_comparison(page, &request, true, ctx)
            }
            _ => {}
        }
    }

    pub(super) fn start_history_comparison(
        &mut self,
        page: TabId,
        reference: OutputCapture,
        capture: OutputCapture,
        back_to_search: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(before) = self.capture_output(reference) else {
            return;
        };
        let Some(after) = self.capture_output(capture) else {
            return;
        };
        let request = Arc::new(());
        let panel = Panel {
            request: Arc::clone(&request),
            back_to_search,
            reference,
            selected: capture,
            before: self.capture_heading(reference, &before),
            after: self.capture_heading(capture, &after),
            timing: comparison_timing([before.timing.duration_ms, after.timing.duration_ms]),
            problem: None,
            result: None,
        };
        let Page::CommandHistory(history) = &mut self.tabs.get_mut(page).unwrap().page else {
            return;
        };
        // A pane action can reuse a history tab currently showing the shell
        // script. Only dismiss that review once both captures are available.
        history.setup_review = None;
        history.comparison = Some(panel);
        let ready = move |result| {
            Message::History(Action::ComparisonReady {
                page,
                request: Arc::clone(&request),
                result,
            })
        };
        let rejected = ready(Err("Could not start the output comparison."));
        ctx.spawn_background_with_rejection(
            move |cancel| {
                if cancel.is_cancelled() {
                    return ready(Err("Output comparison cancelled."));
                }
                ready(Ok(text_diff::OutputComparison::new(
                    before.output.as_ref().unwrap(),
                    after.output.as_ref().unwrap(),
                )))
            },
            rejected,
        );
    }

    fn current_history_comparison(
        &mut self,
        page: TabId,
        request: &Arc<()>,
    ) -> Option<&mut HistoryPage> {
        let Page::CommandHistory(history) = &mut self.tabs.get_mut(page)?.page else {
            return None;
        };
        Arc::ptr_eq(&history.comparison.as_ref()?.request, request).then_some(history)
    }

    pub(super) fn finish_history_comparison(
        &mut self,
        page: TabId,
        request: &Arc<()>,
        result: Result<text_diff::OutputComparison, &'static str>,
    ) {
        if let Some(panel) = self
            .current_history_comparison(page, request)
            .and_then(|history| history.comparison.as_mut())
        {
            panel.result = Some(result);
        }
    }

    fn save_history_comparison(
        &mut self,
        page: TabId,
        request: &Arc<()>,
        archive: bool,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() {
            return;
        }
        let Some(Page::CommandHistory(history)) = self.tabs.get(page).map(|tab| &tab.page) else {
            return;
        };
        let Some(panel) = history
            .comparison
            .as_ref()
            .filter(|panel| Arc::ptr_eq(&panel.request, request))
        else {
            return;
        };
        let Some(Ok(comparison)) = &panel.result else {
            return;
        };
        let ignore_timestamps = comparison.shown.ignore_timestamps;
        let (reference, selected) = (panel.reference, panel.selected);
        let Some(before) = self.capture_output(reference) else {
            return;
        };
        let Some(after) = self.capture_output(selected) else {
            return;
        };
        if archive {
            self.begin_text_export(
                text_export::Subject::CommandOutputArchive,
                move |file| {
                    let pair = w11term::sftp::ComparisonArchive::command_output(
                        (reference.pane, reference.link.generation, &before),
                        (selected.pane, selected.link.generation, &after),
                    )
                    .map_err(io::Error::other)?;
                    let mut file = io::BufWriter::new(file);
                    pair.write(&mut file).map_err(io::Error::other)?;
                    file.flush()
                },
                ctx,
            );
            return;
        }
        let (before_heading, after_heading) = (panel.before.clone(), panel.after.clone());
        let timing = panel.timing.clone();
        self.begin_text_export(
            text_export::Subject::CommandOutputDiff {
                reference_pane: reference.pane,
                reference: reference.link.id,
                selected_pane: selected.pane,
                selected: selected.link.id,
            },
            move |file| {
                let mut file = io::BufWriter::new(file);
                writeln!(file, "Reference · {before_heading}\r")?;
                writeln!(file, "Selected · {after_heading}\r")?;
                writeln!(file, "{timing}\r")?;
                text_diff::write_command_changes(
                    &mut file,
                    before.output.as_ref().unwrap(),
                    after.output.as_ref().unwrap(),
                    ignore_timestamps,
                    no_output_changes(ignore_timestamps),
                )?;
                file.flush()
            },
            ctx,
        );
    }

    pub(super) fn history_reference_view(
        &self,
        pane: u64,
        generation: u64,
        selected: Option<&CompletedCommand>,
        ctx: &ViewContext<Self>,
    ) -> View {
        let selected = selected
            .filter(|entry| entry.output.is_ok())
            .map(|entry| OutputCapture {
                pane,
                link: CommandLink {
                    generation,
                    id: entry.id,
                },
            });
        let reference = self.history_reference;
        if selected.is_none() && reference.is_none() {
            return View::empty();
        }
        let retained = reference
            .and_then(|capture| self.capture_output(capture).map(|entry| (capture, entry)));
        let reference_caption = if let Some((capture, entry)) = &retained {
            format!("Reference · {}", self.capture_heading(*capture, entry))
        } else if reference.is_some() {
            "The reference capture is no longer retained.".into()
        } else {
            String::new()
        };
        let compare = retained
            .as_ref()
            .map(|(capture, _)| *capture)
            .zip(selected)
            .filter(|(reference, selected)| reference != selected);
        let button = |label: &'static str, request: Option<Request>| {
            Button::new()
                .is_enabled(request.is_some())
                .on_click(ctx.callback(move |_| {
                    request.clone().map_or(Message::ControlIdle, |request| {
                        Message::History(Action::InPane(pane, HistoryAction::Compare(request)))
                    })
                }))
                .content(label)
        };
        StackPanel::new().spacing(4.0).children((
            if reference_caption.is_empty() {
                View::empty()
            } else {
                TextBlock::new()
                    .text(reference_caption)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            },
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button(
                        REFERENCE,
                        selected
                            .filter(|capture| Some(*capture) != reference)
                            .map(Request::SetReference),
                    ),
                    if let Some(reference) = reference {
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .children((
                                button(
                                    COMPARE,
                                    compare.map(|(reference, selected)| Request::Show {
                                        reference,
                                        selected,
                                    }),
                                ),
                                button(CLEAR, Some(Request::ClearReference(reference))),
                            ))
                    } else {
                        View::empty()
                    },
                )),
        ))
    }

    pub(super) fn history_comparison_view(
        &self,
        history: &HistoryPage,
        panel: &Panel,
        ctx: &ViewContext<Self>,
    ) -> View {
        let pane = history.pane;
        let request = Arc::clone(&panel.request);
        let save_request = Arc::clone(&panel.request);
        let archive_request = Arc::clone(&panel.request);
        let review_request = Arc::clone(&panel.request);
        let review_label = "Review command differences with OpenRouter…";
        let pair = self
            .capture_output(panel.reference)
            .zip(self.capture_output(panel.selected));
        let collect = if let Some((before, after)) = &pair
            && panel.reference.pane == pane
            && panel.selected.pane == pane
            && panel.reference.link.generation == panel.selected.link.generation
            && before.id != after.id
            && can_analyze(before)
            && can_analyze(after)
            && let Some(origin) =
                self.history_scratchpad_origin(pane, panel.selected.link.generation)
        {
            let captures = [before, after].map(|entry| self.scratchpad_capture(origin, entry));
            let token = panel.request.clone();
            title_tools::button("Compare in SSH scratchpad")
                .is_enabled(matches!(panel.result, Some(Ok(_))))
                .on_click(ctx.callback(move |_| {
                    Message::History(Action::InPane(pane, HistoryAction::Compare(
                        Request::Collect(token.clone(), origin, captures.clone()),
                    )))
                }))
                .content(FontIcon::new().glyph("\u{e896}"))
                .tooltip_with(title_tools::below(
                    "Compare both outputs in the SSH scratchpad. Reuse local edits without running either command."
                ))
        } else {
            View::empty()
        };
        let retained = pair.is_some();
        let fits = pair.is_some_and(|(before, after)| {
            [before, after].iter().all(|capture| {
                capture
                    .output
                    .as_ref()
                    .is_ok_and(|text| text.len() <= w11term::sftp::TEXT_PREVIEW_MAX_BYTES)
            })
        });
        let can_review = retained && matches!(panel.result, Some(Ok(_)));
        let attach = if can_review
            && let Some((target, limit)) =
                self.command_difference_target([panel.reference, panel.selected])
        {
            let token = panel.request.clone();
            let label = "Attach differences to follow-up";
            title_tools::button(label)
                .on_click(ctx.callback(move |_| {
                    Message::History(Action::InPane(
                        pane,
                        HistoryAction::Compare(Request::Attach(token.clone(), target, limit)),
                    ))
                }))
                .content(FontIcon::new().glyph("\u{e723}"))
                .tooltip_with(title_tools::below(label))
        } else {
            View::empty()
        };
        let can_save = can_review && self.export.pending.is_none();
        Grid::new()
            .margin(16.0)
            .row_spacing(8.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(6.0).children((
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .children((
                            TextBlock::new()
                                .font_size(24.0)
                                .text_wrapping(TextWrapping::Wrap)
                                .text("Command output differences"),
                            if panel.back_to_search && history.window_search.is_some() {
                                Button::new()
                                    .grid_column(1)
                                    .on_click(ctx.callback(move |_| {
                                        Message::History(Action::InPane(
                                            pane,
                                            HistoryAction::ReturnToWindowSearch,
                                        ))
                                    }))
                                    .content("Back to search results")
                            } else {
                                Button::new()
                                    .grid_column(1)
                                    .is_enabled(self.tab_for_pane(pane).is_some())
                                    .on_click(ctx.callback(move |_| {
                                        Message::History(Action::InPane(
                                            pane,
                                            HistoryAction::Return,
                                        ))
                                    }))
                                    .content("Return to pane")
                            },
                        )),
                    TextBlock::new()
                        .text(format!("Reference · {}", panel.before))
                        .text_wrapping(TextWrapping::Wrap),
                    TextBlock::new()
                        .text(format!("Selected · {}", panel.after))
                        .text_wrapping(TextWrapping::Wrap),
                    TextBlock::new()
                        .text(panel.timing.clone())
                        .text_wrapping(TextWrapping::Wrap),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .on_click(ctx.callback(move |_| {
                                    Message::History(Action::InPane(
                                        pane,
                                        HistoryAction::Compare(Request::Back(Arc::clone(&request))),
                                    ))
                                }))
                                .content(if history.runs.is_some() {
                                    "Back to run history"
                                } else {
                                    "Back to command history"
                                }),
                            Button::new()
                                .is_enabled(can_save)
                                .on_click(ctx.callback(move |_| {
                                    Message::History(Action::InPane(
                                        pane,
                                        HistoryAction::Compare(Request::Save(Arc::clone(
                                            &save_request,
                                        ))),
                                    ))
                                }))
                                .content("Save full differences…"),
                            title_tools::button("Save both command outputs…")
                                .is_enabled(can_save && fits)
                                .on_click(ctx.callback(move |_| {
                                    Message::History(Action::InPane(
                                        pane,
                                        HistoryAction::Compare(Request::SaveArchive(Arc::clone(
                                            &archive_request,
                                        ))),
                                    ))
                                }))
                                .content(FontIcon::new().glyph("\u{e792}"))
                                .tooltip_with(title_tools::below(if retained && !fits {
                                    "A capture exceeds 256 KiB. Use Save full differences instead."
                                } else {
                                    "Save both complete outputs to reopen later (.w11diff)"
                                })),
                            collect,
                            attach,
                            title_tools::button(review_label)
                                .is_enabled(can_review)
                                .on_click(ctx.callback(move |_| {
                                    Message::History(Action::InPane(
                                        pane,
                                        HistoryAction::Compare(Request::Review(Arc::clone(
                                            &review_request,
                                        ))),
                                    ))
                                }))
                                .content(FontIcon::new().glyph("\u{e897}"))
                                .tooltip_with(title_tools::below(review_label)),
                        )),
                    if let Some(Ok(comparison)) = &panel.result
                        && let Some(ignore) = comparison.timestamp_option()
                    {
                        let token = panel.request.clone();
                        CheckBox::new()
                            .automation_name("Ignore timestamps")
                            .is_checked(ignore)
                            .on_is_checked_changed(ctx.callback(move |checked| {
                                Message::History(Action::InPane(
                                    pane,
                                    HistoryAction::Compare(Request::IgnoreTimestamps(
                                        token.clone(),
                                        checked,
                                    )),
                                ))
                            }))
                            .content("Ignore timestamps")
                    } else {
                        View::empty()
                    },
                    if let Some(reason) = panel.problem {
                        TextBlock::new()
                            .text(reason)
                            .text_wrapping(TextWrapping::Wrap)
                            .into()
                    } else {
                        View::empty()
                    },
                )),
                ScrollViewer::new()
                    .grid_row(1)
                    .content(text_diff::command_output_view(
                        panel.result.as_ref(),
                        no_output_changes(
                            panel.result.as_ref().is_some_and(|r| {
                                r.as_ref().is_ok_and(|c| c.shown.ignore_timestamps)
                            }),
                        ),
                    )),
            ))
    }
}
