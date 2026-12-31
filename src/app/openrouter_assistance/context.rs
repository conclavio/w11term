use super::*;
use openrouter::MAX_HISTORY;
#[cfg(test)]
use openrouter::{MAX_CONTEXT, MAX_INPUT};

/// Use the same visible question for the editor, byte budget and review.
/// All suggestions are local constants, independent of remote or model text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuggestedQuestion {
    pub(super) label: &'static str,
    pub(super) text: &'static str,
}

pub(super) const CONTINUATION: SuggestedQuestion = SuggestedQuestion {
    label: "Review continuation",
    text: "Continue where your previous answer stopped. Skip the sections already covered. If a command, code block or table was cut off, repeat it in full.",
};

impl PageState {
    pub(super) fn suggested_question(&self, last: Option<&Turn>) -> Option<SuggestedQuestion> {
        let last = last?;
        if !self.question.is_empty() {
            return None;
        }
        let attachment = match self.attachment.as_ref() {
            None => return last.reply.truncated.then_some(CONTINUATION),
            Some(text) if text.trim().is_empty() => return None,
            Some(text) => text,
        };
        let (label, text) = match attachment {
            Attachment::Scratchpad { .. } => (
                "Compare scratchpad results",
                "What do these checks tell us about the earlier findings? Identify any failed or incomplete checks and explain what is still uncertain.",
            ),
            Attachment::TerminalOutput { .. } => (
                "Review Open Terminal output",
                "What can we learn from this Open Terminal output? Compare it with the previous evidence without assuming the same environment.",
            ),
            Attachment::LocalText { .. } => (
                "Review diagnostic text",
                "How does this saved diagnostic text affect your assessment? Compare the evidence and flag differences in collection time or source.",
            ),
            Attachment::CommandDifferences { .. } => (
                "Review command differences",
                "How do the changes between the reference and selected runs affect the earlier diagnosis? Distinguish the evidence from assumptions about either environment.",
            ),
            Attachment::Command(_) => (
                "Review command result",
                "What does this command result confirm or rule out? Update your diagnosis and suggest the next read-only check if needed.",
            ),
            Attachment::Viewport { .. } => (
                "Review pane update",
                "What changed in this pane? Explain what the visible rows tell us and what might be missing.",
            ),
            Attachment::Scrollback { .. } => (
                "Review matching lines",
                "How do these matching lines affect the diagnosis? Explain which details matter and where missing context limits the conclusion.",
            ),
            Attachment::ScrollbackContext { .. } => (
                "Review matches and context",
                "How do these matches and the surrounding lines affect the diagnosis? Identify evidence for each conclusion and any gaps.",
            ),
            Attachment::Selection { .. } => (
                "Review selected text",
                "How does this selection relate to the issue? Point out which details matter and why.",
            ),
            Attachment::PacketRange { .. } => (
                "Compare packet intervals",
                "How does the selected interval compare with the earlier measurements? Separate changes in traffic from gaps in timestamp coverage.",
            ),
            Attachment::WatchPoint { .. } => (
                "Compare watch readings",
                "What do these readings tell us about this host? Compare them with the earlier watch evidence and explain how the baseline, limits and any missing rounds affect the conclusion.",
            ),
            Attachment::TriageChange { .. } => (
                "Compare triage changes",
                "Does this additional reading support the earlier diagnosis? Account for the sampling and any missing data, and distinguish correlation from cause.",
            ),
            Attachment::CpuChange { .. } => (
                "Compare CPU changes",
                "How does this change relate to the earlier evidence? Compare self and inclusive shares where available, and avoid double counting overlapping samples.",
            ),
            Attachment::TimelineEvent { .. } => (
                "Review timeline event",
                "How does this event change the sequence of events and the likely explanations? Cite the relevant entries and note any gaps or uncertainty.",
            ),
            Attachment::LogChange { .. } => (
                "Compare log changes",
                "How does this additional message change the diagnosis? Compare its frequency with the earlier evidence, accounting for the coverage of each log.",
            ),
            Attachment::SyscallSamples { .. } => (
                "Explain slow calls",
                "How do these slow calls affect your interpretation of the timing summary? Consider the selected call, timing, outcomes and limits of this sample.",
            ),
            Attachment::SyscallPair { .. } => (
                "Compare syscall pairs",
                "How does this evidence pair change the diagnosis? Compare the working and failing runs, and distinguish the earliest difference from later symptoms or successful fallbacks.",
            ),
            Attachment::CpuProfile { .. } => (
                "Compare call paths",
                "How does this branch change the diagnosis? Compare self and inclusive samples across the two views without counting overlapping work twice.",
            ),
            Attachment::MemorySample { .. } => (
                "Compare memory samples",
                "What changed between the two readings? Compare process memory with the pressure and limits of each cgroup. Which conclusions depend on missing data?",
            ),
            Attachment::Inspection { .. } => (
                "Compare snapshots",
                "What changed since the previous reading? Check for a restart, changes in resource limits and signs of pressure. Which conclusions need another measurement?",
            ),
            Attachment::InspectionComparison { .. } => (
                "Compare inspections",
                "Which changes persisted in the new comparison? Check whether the baseline changed and identify any evidence of recovery.",
            ),
            Attachment::HealthSection { .. } => (
                "Relate readings",
                "How do these readings change your earlier assessment? Cite the relevant values, explain what they support and point out what we cannot tell from these samples.",
            ),
            Attachment::HealthInterval { .. } => (
                "Compare intervals",
                "Compare these readings with the earlier intervals. Which changes stand out, and what evidence would help distinguish a brief spike from persistent load?",
            ),
            Attachment::TriageSample { .. } => (
                "Review sample",
                "Compare this sample with the earlier measurements. Which changes matter for the issue, and why?",
            ),
            Attachment::HealthLog { .. } => (
                "Review Health log",
                "Compare this log excerpt with the Health readings. Which events could explain the measurements, and what evidence would distinguish cause from coincidence?",
            ),
            Attachment::LogEntry { .. } => (
                "Review log entry",
                "How does this log entry affect the diagnosis? Distinguish timing coincidences from evidence of a cause.",
            ),
            Attachment::ManualExample { .. } => (
                "Compare example",
                "How would this manual example apply here? Compare it with the earlier advice. Explain any changes needed for this system and flag side effects.",
            ),
            Attachment::RecentReply { .. }
            | Attachment::WebChat { .. }
            | Attachment::Saved {
                saved: SavedPart::Reply,
                ..
            } => (
                "Review comparison",
                "Where do the two analyses agree or disagree? Which claims does the evidence here support, and what would settle any disagreement?",
            ),
            Attachment::Saved { .. } => (
                "Review saved evidence",
                "Compare the saved evidence with this case. What differences might matter, allowing for different systems or times?",
            ),
        };
        Some(SuggestedQuestion { label, text })
    }

    pub(super) fn draft_suggested(
        &mut self,
        sequence: u64,
        turns: usize,
        suggested: SuggestedQuestion,
    ) -> bool {
        if self.sequence != sequence
            || self.turns.len() != turns
            || self.suggested_question(self.turns.last()) != Some(suggested)
        {
            return false;
        }
        self.question = suggested.text.into();
        true
    }
}

pub(super) fn input_bytes(text: &str) -> usize {
    // Review converts CRLF and single CR to LF. Saved exchanges are already
    // in their outbound form, including any newlines in the model reply.
    text.len() - text.matches("\r\n").count()
}

impl Turn {
    fn context_bytes(&self) -> usize {
        self.question.len()
            + self.reply.text.len()
            + self.attachment.as_ref().map_or(0, Attachment::quoted_bytes)
    }
}

pub(super) struct Usage {
    limit: openrouter::InputLimit,
    bytes: usize,
    largest_input: usize,
    replies: usize,
    oversized: Option<&'static str>,
}

impl PageState {
    pub(super) fn analysis_limits(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        enabled: bool,
    ) -> View {
        Grid::new()
            .columns([GridLength::STAR, GridLength::STAR])
            .column_spacing(12.0)
            .children((
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text("Input limit"),
                    self.input_limit_picker(id, ctx, enabled),
                )),
                StackPanel::new()
                    .grid_column(1)
                    .children((self.reply_limit_control(id, ctx, enabled),)),
            ))
    }

    pub(super) fn reply_limit_control(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        enabled: bool,
    ) -> View {
        let choices = openrouter::ReplyLimit::CHOICES;
        let sequence = self.sequence;
        let opinion = self.opinion.is_some();
        StackPanel::new().spacing(4.0).children((
            TextBlock::new().text("Reply limit"),
            ComboBox::new().automation_name("Reply limit for this analysis")
                .items_source(choices.map(|choice| choice.label()))
                .selected_index(choices.iter().position(|&choice| choice == self.reply_limit))
                .is_enabled(enabled && !self.redaction_pending())
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    message(super::Action::ReplyLimit(id, sequence, opinion, index))
                })).tooltip_with(title_tools::below("Maximum tokens per reply, including reasoning. A higher limit can increase cost. The model may have a lower maximum.")),
        ))
    }

    pub(super) fn input_limit_control(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        enabled: bool,
    ) -> View {
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                TextBlock::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .text("Input limit for this analysis"),
                self.input_limit_picker(id, ctx, enabled),
            ))
    }

    fn input_limit_picker(&self, id: TabId, ctx: &ViewContext<TerminalApp>, enabled: bool) -> View {
        let choices = openrouter::InputLimit::CHOICES;
        let sequence = self.sequence;
        ComboBox::new().automation_name("Input limit for this analysis")
                .items_source(choices.map(|choice| choice.label()))
                .selected_index(choices.iter().position(|&choice| choice == self.input_limit))
                .is_enabled(enabled && !self.redaction_pending())
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    message(super::Action::InputLimit(id, sequence, index))
                })).tooltip_with(title_tools::below("Per input, question or attachment, measured in UTF-8 bytes. The model may have a smaller token limit."))
    }

    pub(super) fn context_usage(&self) -> Usage {
        self.projected_usage(&|_| true)
    }

    /// Saved transcripts contain completed text, not the original draft's
    /// settings. Reuse the review byte accounting including attachment labels.
    /// A history over the hard cap still opens intact with its usual warning.
    pub(super) fn fit_saved_context(&mut self) {
        for limit in openrouter::InputLimit::CHOICES {
            if limit.bytes() < openrouter::MAX_INPUT {
                continue;
            }
            self.input_limit = limit;
            let usage = self.context_usage();
            if usage.oversized.is_none() && usage.bytes <= limit.context() {
                break;
            }
        }
    }

    fn projected_usage(&self, keep: &dyn Fn(usize) -> bool) -> Usage {
        let mut bytes = 0;
        let mut replies = 0;
        let mut last = None;
        let mut largest_prior = 0;
        for (i, turn) in self.turns.iter().enumerate() {
            if keep(i) {
                // Assistant answers count toward context, but only user
                // questions and attachments have a per-input limit.
                largest_prior = largest_prior
                    .max(turn.question.len())
                    .max(turn.attachment.as_deref().map_or(0, str::len));
                bytes += turn.context_bytes();
                replies += 1;
                last = Some(turn);
            }
        }
        let evidence = input_bytes(&self.evidence);
        let question = self.suggested_question(last).map_or_else(
            || input_bytes(&self.question),
            |suggestion| suggestion.text.len(),
        );
        let extra = self.attachment.as_deref().map_or(0, input_bytes);
        let quoted = self
            .attachment
            .as_ref()
            .map_or(0, |text| text.quoted_bytes() - text.len() + extra);
        Usage {
            limit: self.input_limit,
            bytes: evidence + bytes + question + quoted,
            largest_input: evidence.max(question).max(extra).max(largest_prior),
            replies,
            oversized: [
                (evidence, "original input"),
                (question, "question"),
                (extra, "attachment"),
                (largest_prior, "previous exchange"),
            ]
            .into_iter()
            .find(|(bytes, _)| *bytes > self.input_limit.bytes())
            .map(|(_, label)| label),
        }
    }
}

impl Usage {
    pub(super) fn fitting_limit(&self) -> Option<openrouter::InputLimit> {
        if self.replies > MAX_HISTORY
            || (self.oversized.is_none() && self.bytes <= self.limit.context())
        {
            return None;
        }
        openrouter::InputLimit::CHOICES
            .into_iter()
            .find(|limit| self.largest_input <= limit.bytes() && self.bytes <= limit.context())
    }

    pub(super) fn caption(&self) -> String {
        format!(
            "Context with original input · {} of {MAX_HISTORY} prior replies · {} bytes of {} KiB",
            self.replies,
            self.bytes,
            self.limit.context() / 1024
        )
    }

    pub(super) fn warning(&self) -> Option<String> {
        if self.replies > MAX_HISTORY {
            Some("Too many replies. Choose fewer replies to continue.".into())
        } else if self.oversized == Some("previous exchange") {
            Some("A previous question or attachment exceeds the input limit. You can choose fewer replies.".into())
        } else if let Some(label) = self.oversized {
            Some(format!(
                "The {label} exceeds {}. You can shorten it before review.",
                self.limit.label()
            ))
        } else if self.bytes > self.limit.context() {
            Some(format!(
                "{} bytes over the context limit. Shorten the draft, keep fewer replies or start over.",
                self.bytes - self.limit.context()
            ))
        } else {
            None
        }
    }
}

pub enum Action {
    Open(u64, usize),
    Toggle(Arc<()>, usize, bool),
    Apply(Arc<()>),
    Cancel(Arc<()>),
}

pub(super) struct Picker {
    ticket: Arc<()>,
    keep: Vec<bool>,
    suggested_start: Option<usize>,
}

fn event(id: TabId, action: Action) -> Message {
    message(super::Action::Context(id, action))
}

impl PageState {
    pub(super) fn choose_replies_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        enabled: bool,
    ) -> View {
        let count = self.turns.len();
        if count < 2 {
            return View::empty();
        }
        let sequence = self.sequence;
        Button::new()
            .style(ButtonStyle::Subtle)
            .is_enabled(enabled)
            .on_click(ctx.callback(move |_| event(id, Action::Open(sequence, count))))
            .content("Choose replies…")
    }

    pub(super) fn context_action(&mut self, change: Action) {
        if let Action::Open(sequence, count) = change {
            if self.picker.is_none()
                && self.sequence == sequence
                && self.turns.len() == count
                && count >= 2
                && !self.redaction_pending()
            {
                self.review = None;
                self.picker = Some(Picker::new(self));
            }
            return;
        }
        let Some(mut picker) = self.picker.take() else {
            return;
        };
        match change {
            Action::Toggle(ticket, i, keep) if Arc::ptr_eq(&ticket, &picker.ticket) => {
                if let Some(row) = picker.keep.get_mut(i)
                    && *row != keep
                {
                    *row = keep;
                    picker.suggested_start = None;
                }
            }
            Action::Cancel(ticket) if Arc::ptr_eq(&ticket, &picker.ticket) => return,
            Action::Apply(ticket)
                if Arc::ptr_eq(&ticket, &picker.ticket)
                    && picker.can_apply(&picker.usage(self)) =>
            {
                self.keep_turns(|index| picker.keep[index]);
                self.status =
                    Some("Kept the selected exchanges. The original is in Recent analyses.".into());
                return;
            }
            _ => (),
        }
        self.picker = Some(picker);
    }

    pub(super) fn keep_turns(&mut self, keep: impl Fn(usize) -> bool) {
        // Only completed exchanges belong to the archive. Move the unsent
        // draft intact and rebuild callbacks for the new path.
        let turns = self
            .turns
            .iter()
            .enumerate()
            .filter(|(i, _)| keep(*i))
            .map(|(_, turn)| Turn {
                output: turn.output.clone(),
                question: turn.question.clone(),
                reply: turn.reply.clone(),
                attachment: turn.attachment.clone(),
                formatted: Default::default(),
            })
            .collect();
        let attachment = self.attachment.take();
        let staged_output = self.staged_output.take();
        let staged_review = std::mem::take(&mut self.staged_review);
        let command = self.command.take();
        let redaction = self.redaction.take();
        self.archive();
        self.turns = turns;
        self.attachment = attachment;
        self.staged_output = staged_output;
        self.staged_review = staged_review;
        self.command = command;
        self.redaction = redaction;
    }
}

impl Picker {
    fn new(page: &PageState) -> Self {
        let mut keep = vec![true; page.turns.len()];
        let mut usage = page.context_usage();
        let mut suggested_start = None;
        // A contiguous suffix always ends on the same answer, so the cost
        // of the draft (including a possible continuation) stays constant.
        if usage.oversized.is_none() {
            for (i, turn) in page.turns.iter().enumerate() {
                if usage.bytes <= usage.limit.context() && usage.replies <= MAX_HISTORY {
                    break;
                }
                if usage.replies == 1 {
                    // Never silently skip the latest answer to fit older ones.
                    keep.fill(true);
                    suggested_start = None;
                    break;
                }
                usage.bytes -= turn.context_bytes();
                usage.replies -= 1;
                keep[i] = false;
                suggested_start = Some(i + 1);
            }
        }
        Self {
            ticket: Arc::new(()),
            keep,
            suggested_start,
        }
    }

    fn usage(&self, page: &PageState) -> Usage {
        page.projected_usage(&|i| self.keep[i])
    }

    fn can_apply(&self, usage: &Usage) -> bool {
        (1..self.keep.len()).contains(&usage.replies) && usage.warning().is_none()
    }

    pub(super) fn view(&self, page: &PageState, id: TabId, ctx: &ViewContext<TerminalApp>) -> View {
        let usage = self.usage(page);
        let apply = self.ticket.clone();
        let cancel = self.ticket.clone();
        let rows = page.turns.iter().enumerate().map(|(i, turn)| {
            let ticket = self.ticket.clone();
            let number = i + 1;
            let label = if turn.question.is_empty() {
                page.task.unwrap_or(Task::Draft).purpose()
            } else {
                &turn.question
            };
            let mut meta = format!("Reply {number} · {} bytes", turn.context_bytes());
            if let Some(attachment) = &turn.attachment {
                write!(meta, " · {}", attachment.label()).unwrap();
            }
            if turn.reply.truncated {
                meta.push_str(" · Incomplete");
            }
            KeyedView::new(
                i,
                CheckBox::new()
                    .automation_name(format!("Keep reply {number}"))
                    .is_checked(self.keep[i])
                    .on_is_checked_changed(ctx.callback(move |checked| {
                        event(id, Action::Toggle(ticket.clone(), i, checked))
                    }))
                    .content(
                        StackPanel::new().spacing(2.0).children((
                            TextBlock::new()
                                .text(meta)
                                .font_size(12.0)
                                .foreground(Color::rgb(154, 204, 238))
                                .text_wrapping(TextWrapping::Wrap),
                            TextBlock::new()
                                .text(approval_text_preview(label, 104))
                                .font_weight(FontWeight::SEMI_BOLD)
                                .text_wrapping(TextWrapping::Wrap),
                            TextBlock::new()
                                .text(approval_text_preview(&turn.reply.text, 116))
                                .foreground(Color::rgb(188, 192, 198))
                                .text_wrapping(TextWrapping::Wrap),
                        )),
                    ),
            )
        });
        let hint = if let Some(start) = self.suggested_start {
            format!(
                "The full conversation exceeds the limit. Selected the newest replies that fit, starting with reply {}. Check the selection before keeping it.",
                start + 1
            )
        } else if usage.replies == 0 {
            "Keep at least one reply, or go back and start over with the original input.".into()
        } else {
            usage.warning().unwrap_or_else(|| "Keep each checked reply with its question and attachment. Replies may quote earlier messages.".into())
        };
        Grid::new()
            .margin(16.0)
            .max_width(860.0)
            .row_spacing(14.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new()
                        .text("Choose replies to keep")
                        .font_size(22.0),
                    TextBlock::new()
                        .text(usage.caption())
                        .text_wrapping(TextWrapping::Wrap),
                    TextBlock::new()
                        .text(hint)
                        .text_wrapping(TextWrapping::Wrap),
                    TextBlock::new()
                        .text("The original stays in Recent analyses. Nothing is sent until you review and approve.")
                        .font_size(12.0)
                        .foreground(Color::rgb(188, 192, 198))
                        .text_wrapping(TextWrapping::Wrap),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(self.can_apply(&usage))
                                .on_click(
                                    ctx.callback(move |_| event(id, Action::Apply(apply.clone()))),
                                )
                                .content("Keep selected replies"),
                            Button::new()
                                .on_click(
                                    ctx.callback(move |_| {
                                        event(id, Action::Cancel(cancel.clone()))
                                    }),
                                )
                                .content("Cancel"),
                        )),
                )),
                ScrollViewer::new()
                    .grid_row(1)
                    .content(StackPanel::new().spacing(14.0).keyed_children(rows)),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(text: &str) -> Turn {
        Turn {
            output: None,
            question: String::new(),
            attachment: None,
            reply: Reply {
                text: text.into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        }
    }

    #[test]
    fn health_section_follow_ups_stay_with_one_visit_and_preserve_the_question() {
        let visit = Arc::new(());
        let other = Arc::new(());
        let mut page = PageState::default();
        page.task = Some(Task::HealthSection);
        page.health_history = Arc::downgrade(&visit);
        assert!(page.health_section_target(7, &visit).is_none());
        page.turns.push(turn("Memory looks stable"));
        page.question = "What about CPU?".into();
        let (target, enabled) = page.health_section_target(7, &visit).unwrap();
        assert!(enabled);
        assert!(page.health_section_target(7, &other).is_none());
        page.stage_excerpt(Attachment::HealthSection {
            health_section: "CPU 0 · 92%".into(),
        });
        assert_eq!(page.question, "What about CPU?");
        assert!(!page.health_section_target(7, &visit).unwrap().1);
        page.remove_attachment(page.sequence);
        page.turns.push(turn("Another answer"));
        assert_ne!(page.health_section_target(7, &visit).unwrap().0, target);
        page.switch_away();
        assert!(page.health_section_target(7, &visit).is_none());
        page.resume(page.sequence);
        assert!(page.health_section_target(7, &visit).unwrap().1);
        page.task = Some(Task::HealthInterval);
        assert!(page.health_section_target(7, &visit).is_none());
        drop(visit);
        assert!(page.health_history.upgrade().is_none());
    }

    #[test]
    fn context_counts_utf8_normalized_edits_and_quoted_source_headers() {
        let mut page = PageState::default();
        page.evidence = "雪\r\nx\r".into();
        page.question = "why\r\n?".into();
        page.attachment = Some(Attachment::Command("π\r\n".into()));
        let mut prior = turn("reply\r\n");
        prior.question = "q".into();
        prior.attachment = Some(Attachment::Selection {
            selection: "old".into(),
        });
        page.turns.push(prior);
        let expected = "雪\nx\nwhy\n?reply\r\nq".len()
            + Attachment::Command("π\n".into()).quoted_bytes()
            + page.turns[0].attachment.as_ref().unwrap().quoted_bytes();
        assert_eq!(page.context_usage().bytes, expected);
        page.attachment = None;
        page.turns[0].reply.truncated = true;
        page.question.clear();
        let continuation = page.context_usage().bytes;
        assert!(page.draft_suggested(0, 1, CONTINUATION));
        assert_eq!(page.context_usage().bytes, continuation);
    }

    #[test]
    fn picker_rejects_stale_events_and_preserves_only_complete_selected_exchanges() {
        let mut page = PageState::default();
        page.turns = vec![turn("first"), turn("middle"), turn("last")];
        page.turns[1].attachment = Some(Attachment::Command("private".into()));
        page.turns[2].reply.truncated = true;
        page.pane = Some((4, 8));
        page.context_action(Action::Open(1, 3));
        page.context_action(Action::Open(0, 2));
        assert!(page.picker.is_none());
        page.context_action(Action::Open(0, 3));
        assert!(!page.bound_to(4, 8));
        let old = page.picker.as_ref().unwrap().ticket.clone();
        page.context_action(Action::Cancel(old.clone()));
        page.context_action(Action::Open(0, 3));
        let ticket = page.picker.as_ref().unwrap().ticket.clone();
        page.context_action(Action::Toggle(old.clone(), 0, false));
        page.context_action(Action::Toggle(ticket.clone(), 1, false));
        page.context_action(Action::Apply(old));
        let projected = page.picker.as_ref().unwrap().usage(&page);
        assert_eq!(projected.replies, 2);
        assert_eq!(projected.bytes, "firstlast".len() + CONTINUATION.text.len());
        page.context_action(Action::Apply(ticket));
        assert_eq!(page.context_usage().bytes, projected.bytes);
        assert!(page.turns.iter().all(|t| t.attachment.is_none()));
        assert_eq!(
            page.recent[0].turns[1].attachment.as_deref(),
            Some("private")
        );
        assert!(page.bound_to(4, 8));
        assert_eq!(page.sequence, 1);
    }

    #[test]
    fn suggestions_change_with_the_attachment_and_charge_the_same_bytes_after_review() {
        let mut page = PageState::default();
        page.evidence = "initial".into();
        page.turns = vec![turn("prior")];
        page.turns[0].reply.truncated = true;
        let command = Attachment::Command("untrusted".into());
        page.attachment = Some(command.clone());
        let first = page.suggested_question(page.turns.last()).unwrap();
        for (attachment, label) in [
            (command, "Review command result"),
            (
                Attachment::CommandDifferences {
                    command_differences: "untrusted".into(),
                },
                "Review command differences",
            ),
            (
                Attachment::LocalText {
                    local_text: "untrusted".into(),
                },
                "Review diagnostic text",
            ),
            (
                Attachment::Viewport {
                    viewport: "untrusted".into(),
                },
                "Review pane update",
            ),
            (
                Attachment::Selection {
                    selection: "untrusted".into(),
                },
                "Review selected text",
            ),
            (
                Attachment::Scrollback {
                    scrollback: "untrusted".into(),
                },
                "Review matching lines",
            ),
            (
                Attachment::ScrollbackContext {
                    scrollback_context: "untrusted".into(),
                },
                "Review matches and context",
            ),
            (
                Attachment::LogEntry {
                    log_entry: "untrusted".into(),
                },
                "Review log entry",
            ),
            (
                Attachment::MemorySample {
                    memory_sample: "untrusted".into(),
                },
                "Compare memory samples",
            ),
            (
                Attachment::Inspection {
                    inspection: "untrusted".into(),
                },
                "Compare snapshots",
            ),
            (
                Attachment::InspectionComparison {
                    inspection_comparison: "untrusted".into(),
                },
                "Compare inspections",
            ),
            (
                Attachment::HealthSection {
                    health_section: "untrusted".into(),
                },
                "Relate readings",
            ),
            (
                Attachment::HealthInterval {
                    health_interval: "untrusted".into(),
                },
                "Compare intervals",
            ),
            (
                Attachment::TriageSample {
                    triage_sample: "untrusted".into(),
                },
                "Review sample",
            ),
            (
                Attachment::WebChat {
                    web_chat: "untrusted".into(),
                },
                "Review comparison",
            ),
            (
                Attachment::ManualExample {
                    manual_example: "untrusted".into(),
                },
                "Compare example",
            ),
            (
                Attachment::RecentReply {
                    recent_reply: "untrusted".into(),
                },
                "Review comparison",
            ),
            (
                Attachment::Saved {
                    saved: SavedPart::Reply,
                    excerpt: "untrusted".into(),
                },
                "Review comparison",
            ),
            (
                Attachment::Saved {
                    saved: SavedPart::Input,
                    excerpt: "untrusted".into(),
                },
                "Review saved evidence",
            ),
        ] {
            page.attachment = Some(attachment);
            let suggestion = page.suggested_question(page.turns.last()).unwrap();
            assert_eq!(suggestion.label, label);
            assert!(!suggestion.text.contains("untrusted"));
            if suggestion != first {
                assert!(!page.draft_suggested(0, 1, first));
            }
            let bytes = page.context_usage().bytes;
            assert!(page.question.is_empty());
            assert!(page.draft_suggested(0, 1, suggestion));
            assert_eq!(page.question, suggestion.text);
            assert_eq!(page.context_usage().bytes, bytes);
            assert!(!page.draft_suggested(0, 1, suggestion));
            page.question.clear();
        }
        page.attachment = Some(Attachment::Command(" \r\n".into()));
        assert!(page.suggested_question(page.turns.last()).is_none());
        assert!(!page.draft_suggested(0, 1, first));
        page.detach();
        assert!(!page.draft_suggested(0, 1, first));
    }

    #[test]
    fn picker_requires_a_nonempty_shorter_path_that_fits() {
        let mut page = PageState::default();
        page.turns = (0..=MAX_HISTORY).map(|_| turn("reply")).collect();
        page.turns[1].reply.text = "x".repeat(MAX_CONTEXT);
        page.context_action(Action::Open(0, page.turns.len()));
        let ticket = page.picker.as_ref().unwrap().ticket.clone();
        page.context_action(Action::Toggle(ticket.clone(), 0, true));
        page.context_action(Action::Toggle(ticket.clone(), 1, true));
        page.context_action(Action::Apply(ticket.clone()));
        page.context_action(Action::Toggle(ticket.clone(), 0, false));
        page.context_action(Action::Apply(ticket.clone()));
        for i in 1..=MAX_HISTORY {
            page.context_action(Action::Toggle(ticket.clone(), i, false));
        }
        page.context_action(Action::Apply(ticket.clone()));
        assert!(page.recent.is_empty());
        page.context_action(Action::Toggle(ticket.clone(), 2, true));
        page.context_action(Action::Apply(ticket));
        assert_eq!(page.turns.len(), 1);
        assert_eq!(page.recent[0].turns.len(), MAX_HISTORY + 1);
    }

    #[test]
    fn suggestion_keeps_the_longest_recent_run_including_staged_output_and_continuation_costs() {
        let mut page = PageState::default();
        page.turns = vec![turn("first"), turn("middle"), turn("last")];
        page.turns[2].reply.truncated = true;
        page.evidence = "initial".into();
        let remaining = MAX_CONTEXT - page.context_usage().bytes;
        page.turns[1].reply.text.push_str(&"x".repeat(remaining));
        assert_eq!(Picker::new(&page).suggested_start, None);
        page.turns[0].reply.text.push('x');
        let picker = Picker::new(&page);
        assert_eq!(picker.keep, [false, true, true]);
        assert!(picker.can_apply(&picker.usage(&page)));
        page.attachment = Some(Attachment::Command("x".repeat(MAX_INPUT)));
        let picker = Picker::new(&page);
        assert_eq!(picker.keep, [false, false, true]);
        assert_eq!(picker.suggested_start, Some(2));
        page.turns[2].reply.text = "y".repeat(MAX_CONTEXT);
        let picker = Picker::new(&page);
        assert!(picker.keep.iter().all(|&keep| keep));
        assert!(picker.suggested_start.is_none());
        assert!(!picker.can_apply(&picker.usage(&page)));
    }

    #[test]
    fn suggestion_only_changes_the_checklist_until_applied() {
        let mut page = PageState::default();
        page.turns = (0..=MAX_HISTORY).map(|_| turn("reply")).collect();
        page.context_action(Action::Open(0, page.turns.len()));
        let picker = page.picker.as_ref().unwrap();
        assert_eq!(picker.suggested_start, Some(1));
        assert!(picker.can_apply(&picker.usage(&page)));
        let ticket = picker.ticket.clone();
        page.context_action(Action::Toggle(ticket.clone(), 0, true));
        assert!(page.picker.as_ref().unwrap().suggested_start.is_none());
        page.context_action(Action::Cancel(ticket));
        assert!(page.recent.is_empty());
        assert_eq!(page.turns.len(), MAX_HISTORY + 1);
        page.question = "x".repeat(MAX_INPUT + 1);
        assert!(Picker::new(&page).suggested_start.is_none());
    }

    #[test]
    fn offer_the_smallest_limit_that_fits_normalized_fields_and_retained_history() {
        let [small, medium, default, large, maximum] = openrouter::InputLimit::CHOICES;
        let mut page = PageState::default();
        page.input_limit = small;
        page.evidence = "é".repeat(small.bytes() / 2 - 1) + "\r\nx";
        assert_eq!(page.context_usage().fitting_limit(), None);
        page.evidence.push('x');
        assert_eq!(page.context_usage().fitting_limit(), Some(medium));
        page.question = "q".repeat(medium.bytes() + 1);
        assert_eq!(page.context_usage().fitting_limit(), Some(default));
        page.turns = vec![turn("ok")];
        page.turns[0].attachment = Some(Attachment::Command("a".repeat(large.bytes())));
        assert_eq!(page.context_usage().fitting_limit(), Some(large));
        assert_eq!(
            page.projected_usage(&|_| false).fitting_limit(),
            Some(default)
        );
        page.attachment = Some(Attachment::Command("a".repeat(large.bytes() + 1)));
        assert_eq!(page.context_usage().fitting_limit(), Some(maximum));
        page.change_input_limit(maximum);
        assert!(page.context_usage().warning().is_none());
        page.question = "q".repeat(maximum.bytes() + 1);
        assert_eq!(page.context_usage().fitting_limit(), None);
        assert!(!page.context_usage().warning().unwrap().contains("raise"));
    }

    #[test]
    fn fit_accounts_for_quoted_headers_and_suggested_questions_without_capping_answers() {
        let [small, medium, default, _, maximum] = openrouter::InputLimit::CHOICES;
        let mut page = PageState::default();
        page.input_limit = small;
        page.evidence = "original".into();
        page.turns = vec![turn("")];
        page.attachment = Some(Attachment::Command("x\r\ny".into()));
        let fixed = page.context_usage().bytes;
        assert!(fixed > page.evidence.len() + 3);
        page.turns[0].reply.text = "r".repeat(small.context() - fixed);
        assert_eq!(page.context_usage().fitting_limit(), None);
        page.turns[0].reply.text.push('r');
        assert_eq!(page.context_usage().fitting_limit(), Some(medium));
        page.turns[0].reply.text = "r".repeat(medium.context() - fixed + 1);
        assert_eq!(page.context_usage().fitting_limit(), Some(default));
        page.turns[0].reply.text = "r".repeat(maximum.context());
        assert_eq!(page.context_usage().fitting_limit(), None);
        page.turns = (0..=MAX_HISTORY).map(|_| turn("x")).collect();
        page.evidence = "e".repeat(small.bytes() + 1);
        assert_eq!(page.context_usage().fitting_limit(), None);
        assert!(
            page.context_usage()
                .warning()
                .unwrap()
                .contains("Too many replies")
        );
    }

    #[test]
    fn only_exceeding_the_limits_blocks_review() {
        let mut page = PageState::default();
        page.evidence = "a".repeat(MAX_INPUT);
        page.question = "é".repeat(MAX_INPUT / 2);
        page.turns = (0..MAX_HISTORY).map(|_| turn("x")).collect();
        let remaining = MAX_CONTEXT - page.context_usage().bytes;
        page.turns[0].reply.text.push_str(&"a".repeat(remaining));
        assert!(page.context_usage().warning().is_none());
        page.turns[0].reply.text.push('π');
        assert!(
            page.context_usage()
                .warning()
                .unwrap()
                .starts_with("2 bytes over")
        );
        page.turns[0] = turn("x");
        page.turns.push(turn("y"));
        assert!(page.context_usage().warning().unwrap().contains("replies"));
        page.turns.pop();
        page.question.push('x');
        assert!(page.context_usage().warning().unwrap().contains("question"));
        page.question.clear();
        page.attachment = Some(Attachment::Command(" ".repeat(MAX_INPUT + 1)));
        assert!(
            page.context_usage()
                .warning()
                .unwrap()
                .contains("attachment")
        );
    }
}
