//! Group local probes from a live triage report and offer alternatives for
//! missing utilities. Output, prompts and report command strings are never
//! used as shell code. Adding a check only changes the local review.
use super::*;
use std::sync::Weak;
use w11term::ssh::TriageSampleStatus;

pub(super) struct AddMenu {
    id: TabId,
    ticket: Arc<()>,
    report: Weak<TriageReport>,
    indices: Vec<usize>,
    menu: Menu,
}

struct Alternative {
    check: &'static str,
    name: &'static str,
    detail: &'static str,
    command: &'static str,
}

enum Related {
    Recheck(&'static str),
    Substitute(Alternative),
}

impl Related {
    fn label(&self) -> String {
        match self {
            Self::Recheck(command) => format!("Recheck {command}"),
            Self::Substitute(option) => format!("{} · {}", option.check, option.name),
        }
    }
}

fn alternative(command: &str) -> Option<Alternative> {
    let command = TriageReport::recheck_label(command).unwrap_or(command);
    // Do not try to parse shell syntax or replace a compound command.
    let mut parts = command.trim_end_matches('\n').split_ascii_whitespace();
    let name = parts.next()?;
    if ReviewedCheck::validate(command).is_err()
        || command.trim_end_matches('\n').contains('\n')
        || !parts.clone().all(|word| {
            word.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_+.,%".contains(&b))
        })
    {
        return None;
    }
    let (check, name, detail, replacement) = match name {
        "mpstat" => (
            "mpstat",
            "/proc/stat",
            "Read cumulative per-CPU counters twice, two seconds apart.",
            intervals::CPU,
        ),
        "vmstat" => (
            "vmstat",
            "/proc/vmstat",
            "Sample paging and swap counters twice, two seconds apart.",
            intervals::MEMORY,
        ),
        "pidstat" | "top" => (
            if name == "pidstat" { "pidstat" } else { "top" },
            "ps",
            "Take one process snapshot. CPU is averaged over each process lifetime.",
            "ps -eo pid,comm,pcpu,rss --sort=-pcpu | head -n 16",
        ),
        "free" => (
            "free",
            "/proc/meminfo",
            "Show available memory and swap usage.",
            intervals::MEMINFO,
        ),
        "uptime" => (
            "uptime",
            "/proc/loadavg",
            "Read the load averages only.",
            intervals::LOADAVG,
        ),
        "iostat" => (
            "iostat",
            "/proc/diskstats",
            "Read cumulative device counters twice, two seconds apart.",
            intervals::DISK,
        ),
        "sar" => {
            let mut arguments = parts.skip_while(|arg| *arg != "-n");
            match arguments.nth(1)? {
                "DEV" => (
                    "sar-dev",
                    "/proc/net/dev",
                    "Read interface counters twice, two seconds apart.",
                    intervals::INTERFACE,
                ),
                "TCP" | "TCP,ETCP" => (
                    "sar-tcp",
                    "/proc/net/snmp",
                    "Read cumulative TCP counters twice. Extended counters are omitted.",
                    intervals::TCP,
                ),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(Alternative {
        check,
        name,
        detail,
        command: replacement,
    })
}

fn missing_tool(report: &TriageReport, command: &str) -> Option<Alternative> {
    let option = alternative(command)?;
    report
        .collection
        .samples
        .iter()
        .any(|s| s.id == option.check && s.status == TriageSampleStatus::Missing)
        .then_some(option)
}

pub(in crate::app::openrouter_assistance) fn recheck_hint(
    report: &TriageReport,
    command: &str,
) -> Option<(&'static str, &'static str)> {
    let option = missing_tool(report, command)?;
    Some((option.name, option.detail))
}

impl Draft {
    fn live_report(&self, page: &PageState) -> Option<Arc<TriageReport>> {
        if page.task != Some(Task::Triage) || page.scratchpad.triage != Some(self.target.source) {
            return None;
        }
        let report = page.report.upgrade()?;
        if report.target.connection_generation != self.target.source.1
            || report.target.host_key_fingerprint != self.target.fingerprint
        {
            return None;
        }
        Some(report)
    }

    fn missing(&self, page: &PageState, index: usize) -> Option<Alternative> {
        missing_tool(self.live_report(page)?.as_ref(), self.commands.get(index)?)
    }

    fn other_checks(&self, page: &PageState) -> Vec<(usize, Related)> {
        // A canonical probe can also be waiting behind Undo. Keep the
        // simple Add check button for ordinary hand-written reviews.
        let rechecking = self
            .commands
            .iter()
            .chain(self.previous.iter().flatten())
            .any(|command| TriageReport::recheck_label(command).is_some());
        if (!rechecking && self.previous.iter().all(Option::is_none))
            || self.commands.len() >= page.scratchpad.capacity()
            || self
                .commands
                .iter()
                .any(|command| command.trim().is_empty())
        {
            return Vec::new();
        }
        let Some(report) = self.live_report(page) else {
            return Vec::new();
        };
        let mut seen = std::collections::HashSet::new();
        report
            .collection
            .samples
            .iter()
            .enumerate()
            .filter_map(|(index, sample)| {
                let original = report.recheck_command(index)?;
                let probe = TriageReport::recheck_label(&original)?;
                let (command, option) = if sample.status == TriageSampleStatus::Missing {
                    let replacement = alternative(probe)?;
                    (replacement.command, Related::Substitute(replacement))
                } else if rechecking {
                    (probe, Related::Recheck(probe))
                } else {
                    return None;
                };
                if self.commands.iter().any(|cmd| {
                    cmd.trim() == command || cmd.trim() == original || cmd.trim() == probe
                }) || !seen.insert(command)
                {
                    return None;
                }
                Some((index, option))
            })
            .collect()
    }

    pub(super) fn add_control(
        &self,
        page: &PageState,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        const CUSTOM: &str = "Custom command";
        let ticket = self.ticket.clone();
        let options = self.other_checks(page);
        if options.is_empty() {
            return Button::new()
                .is_enabled(self.commands.iter().all(|s| !s.trim().is_empty()))
                .on_click(ctx.callback(move |_| event(id, Edit::AddCheck(ticket.clone()))))
                .content("Add check");
        }
        // Keep a stable flyout during redraws. Text edits can change the
        // available probes without changing the editor ticket.
        let mut cached = page.scratchpad.alternative_menu.borrow_mut();
        let report = page.report.clone();
        let indices = options.iter().map(|(i, _)| *i).collect::<Vec<_>>();
        if cached.as_ref().is_none_or(|current| {
            current.id != id
                || !Arc::ptr_eq(&current.ticket, &ticket)
                || !current.report.ptr_eq(&report)
                || current.indices != indices
        }) {
            let labels = options
                .into_iter()
                .map(|(index, option)| (index, option.label()))
                .collect::<Vec<_>>();
            let mut items = labels
                .iter()
                .map(|(index, label)| MenuItem::item(index.to_string(), label))
                .collect::<Vec<_>>();
            items.push(MenuItem::separator("custom-section"));
            items.push(MenuItem::item("custom", CUSTOM));
            let menu = Menu::new(
                items,
                ctx.callback(move |choice: String| {
                    if choice == CUSTOM {
                        return event(id, Edit::AddCheck(ticket.clone()));
                    }
                    let Some((index, _)) = labels.iter().find(|(_, label)| *label == choice) else {
                        return Message::ControlIdle;
                    };
                    event(
                        id,
                        Edit::AddAlternative(ticket.clone(), report.clone(), *index),
                    )
                }),
            );
            *cached = Some(AddMenu {
                id,
                ticket: self.ticket.clone(),
                report: page.report.clone(),
                indices,
                menu,
            });
        }
        Button::new()
            .automation_name("Add check")
            .content("Add check ▾")
            .menu(cached.as_ref().unwrap().menu.clone())
    }

    // Only the single canonical check selected in the live report starts
    // on an alternative. Commands from a reply or editor remain untouched.
    pub(super) fn prefer_missing_alternative(&mut self, page: &PageState) {
        if let [command] = self.commands.as_slice()
            && TriageReport::recheck_label(command).is_some()
            && let Some(option) = self.missing(page, 0)
        {
            self.previous[0] = Some(command.clone());
            self.commands[0] = Arc::from(option.command);
        }
    }

    pub(super) fn alternative_view(
        &self,
        page: &PageState,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        index: usize,
    ) -> View {
        let (label, note) = if let Some(original) = &self.previous[index] {
            (
                "Undo replacement".to_owned(),
                alternative(original)
                    .filter(|option| option.command == self.commands[index].as_ref())
                    .map_or_else(
                        || "Review the replacement before running.".to_owned(),
                        |option| format!("{} is missing. {}", option.check, option.detail),
                    ),
            )
        } else if let Some(option) = self.missing(page, index) {
            let tool = option.check.split('-').next().unwrap();
            (
                format!("Use {}", option.name),
                format!("Triage could not find {tool}. {}", option.detail),
            )
        } else {
            return View::empty();
        };
        let ticket = self.ticket.clone();
        let current = self.commands[index].clone();
        Grid::new()
            .grid_row(1)
            .grid_column(1)
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(6.0)
            .children((
                TextBlock::new()
                    .text(note)
                    .font_size(12.0)
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center),
                Button::new()
                    .grid_column(1)
                    .style(ButtonStyle::Subtle)
                    .on_click(ctx.callback(move |_| {
                        event(
                            id,
                            Edit::Alternative(ticket.clone(), index, current.clone()),
                        )
                    }))
                    .content(label),
            ))
    }
}

impl PageState {
    pub(super) fn add_alternative(
        &mut self,
        ticket: Arc<()>,
        report: Weak<TriageReport>,
        index: usize,
    ) {
        let Some(draft) = self.scratchpad.draft.as_ref() else {
            return;
        };
        if !Arc::ptr_eq(&draft.ticket, &ticket) || !report.ptr_eq(&self.report) {
            return;
        }
        // Recheck the menu against the current edits, report and capacity.
        // The callback carries an index, never a shell command.
        let Some((_, option)) = draft
            .other_checks(self)
            .into_iter()
            .find(|(i, _)| *i == index)
        else {
            return;
        };
        let Some(original) = report.upgrade().and_then(|r| r.recheck_command(index)) else {
            return;
        };
        let draft = self.scratchpad.draft.as_mut().unwrap();
        match option {
            Related::Recheck(_) => draft.commands.push(original.into()),
            Related::Substitute(option) => {
                draft.previous[draft.commands.len()] = Some(original.into());
                draft.commands.push(option.command.into());
            }
        }
        draft.ticket = Arc::new(());
    }

    pub(super) fn replace_check(&mut self, ticket: Arc<()>, index: usize, current: Arc<str>) {
        let Some(draft) = self.scratchpad.draft.as_ref() else {
            return;
        };
        if !Arc::ptr_eq(&ticket, &draft.ticket)
            || !draft
                .commands
                .get(index)
                .is_some_and(|c| Arc::ptr_eq(c, &current))
        {
            return;
        }
        let undo = draft.previous[index].is_some();
        let command = if let Some(original) = &draft.previous[index] {
            original.clone()
        } else if let Some(option) = draft.missing(self, index) {
            Arc::from(option.command)
        } else {
            return;
        };
        let draft = self.scratchpad.draft.as_mut().unwrap();
        draft.previous[index] = (!undo).then_some(current);
        draft.commands[index] = command;
        draft.ticket = Arc::new(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_straightforward_invocations_offer_fixed_read_only_checks() {
        for cmd in [
            "uptime",
            "vmstat 1 3",
            "mpstat -P ALL 1 120",
            "pidstat -u -r -d 1 3",
            "top -b -n 1",
            "iostat -xz -y 1 5",
            "free -m",
            "sar -n DEV 1 5",
            "sar -n TCP,ETCP 1 5",
        ] {
            let choice = alternative(cmd).unwrap();
            ReviewedCheck::validate(choice.command).unwrap();
        }
        assert_eq!(
            alternative("mpstat 1 3").unwrap().command,
            alternative("mpstat 5 99").unwrap().command
        );
        for cmd in [
            "dmesg -T | tail",
            "sar -n SOCK",
            "sudo mpstat",
            "mpstat; echo test",
            "mpstat 1 3 > log",
            "uptime\nfree",
            "free -m && uptime",
            "ps aux",
            "mpstat \u{202e}",
            "mpstat $(id)",
        ] {
            assert!(alternative(cmd).is_none(), "{cmd}");
        }
    }

    #[test]
    fn paired_alternatives_use_the_matching_local_interval_parser() {
        for (command, snapshot, expected) in [
            (
                "sar -n TCP,ETCP 1 5",
                "Tcp: InSegs OutSegs RetransSegs InErrs\nTcp: 1 2 3 4\n",
                "TCP · Segments in 0",
            ),
            (
                "sar -n DEV 1 5",
                concat!(
                    "Inter-| Receive | Transmit\n",
                    "face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n",
                    "eth0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n"
                ),
                "eth0 · RX 0 B",
            ),
            (
                "iostat -xz -y 1 5",
                "8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n",
                "No change in completed reads",
            ),
            (
                "vmstat 1 5",
                "pgpgin 1\npgpgout 2\npswpin 3\npswpout 4\npgmajfault 5\n",
                "Swap in 0 pages",
            ),
        ] {
            let option = alternative(command).unwrap();
            let reading = ReviewedCheck {
                collected_unix_ms: 0,
                elapsed_ms: 2800,
                stdout: snapshot.repeat(2),
                stderr: String::new(),
                stdout_truncated: false,
                stderr_truncated: false,
                partial: false,
                exit_status: Some(0),
            };
            assert!(
                intervals::summarize(option.command, &reading)
                    .unwrap()
                    .text
                    .contains(expected)
            );
        }
    }

    #[test]
    fn canonical_recheck_offers_substitutes_only_for_missing_probes_even_when_empty() {
        let mut report = performance::tests::report();
        let report = Arc::get_mut(&mut report).unwrap();
        for (index, probe, name) in [
            (3, "mpstat -P ALL 1 5", "/proc/stat"),
            (4, "pidstat 1 5", "ps"),
            (5, "iostat -xz -y 1 5", "/proc/diskstats"),
            (7, "sar -n DEV 1 5", "/proc/net/dev"),
            (8, "sar -n TCP,ETCP 1 5", "/proc/net/snmp"),
        ] {
            report.target.probes[index].command = probe.into();
            let command = report.recheck_command(index).unwrap();
            assert!(recheck_hint(report, &command).is_none());
            let sample = &mut report.collection.samples[index];
            sample.stdout.text.clear();
            sample.stderr.text.clear();
            sample.status = TriageSampleStatus::Missing;
            assert_eq!(recheck_hint(report, &command).unwrap().0, name);
        }
    }

    fn live_draft(report: &Arc<TriageReport>, index: usize) -> (PageState, Draft) {
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.report = Arc::downgrade(report);
        let source = (41, report.target.connection_generation);
        page.scratchpad.triage = Some(source);
        let original = Arc::<str>::from(report.recheck_command(index).unwrap());
        let mut draft = Draft {
            saved: None,
            sets: Default::default(),
            values: None,
            choices: None,
            ticket: Arc::new(()),
            commands: vec![original],
            previous: Default::default(),
            target: Destination {
                source,
                tab: 1,
                group: 2,
                label: "fixture".into(),
                fingerprint: report.target.host_key_fingerprint.clone(),
            },
        };
        draft.prefer_missing_alternative(&page);
        (page, draft)
    }

    #[test]
    fn grouped_rechecks_mix_live_probes_and_substitutes_without_reusing_stale_actions() {
        let mut report = performance::tests::report();
        let data = Arc::get_mut(&mut report).unwrap();
        for (index, probe, status) in [
            (2, "vmstat 1 5", TriageSampleStatus::Ok),
            (3, "mpstat -P ALL 1 5", TriageSampleStatus::Missing),
            (4, "pidstat 1 5", TriageSampleStatus::Ok),
            (6, "free -m; ignored", TriageSampleStatus::Ok),
            (9, "top -b -n 1 -w 120", TriageSampleStatus::OutputLimit),
        ] {
            data.target.probes[index].command = probe.into();
            data.collection.samples[index].status = status;
        }
        let (mut page, draft) = live_draft(&report, 9);
        let labels = draft
            .other_checks(&page)
            .into_iter()
            .map(|(_, choice)| choice.label())
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                "Recheck vmstat 1 5",
                "mpstat · /proc/stat",
                "Recheck pidstat 1 5"
            ]
        );
        let ticket = draft.ticket.clone();
        let source = draft.target.source;
        let original = draft.commands.clone();
        page.scratchpad.draft = Some(draft);
        let add =
            |ticket: &Arc<()>, i| Edit::AddAlternative(ticket.clone(), Arc::downgrade(&report), i);
        page.scratchpad.triage = None;
        page.edit_check_review(add(&ticket, 2));
        page.scratchpad.triage = Some(source);
        page.edit_check_review(Edit::AddAlternative(ticket.clone(), Weak::new(), 2));
        page.edit_check_review(add(&ticket, 9));
        page.edit_check_review(add(&ticket, 6));
        assert_eq!(page.scratchpad.reviewed(&ticket, &original), Some(source));

        // Editing a command retains the ticket. Recompute eligibility even
        // when the click was queued by a flyout on the old canonical probe.
        page.edit_check_review(Edit::Command(ticket.clone(), 0, "manual".into()));
        page.edit_check_review(add(&ticket, 2));
        assert_eq!(page.scratchpad.draft.as_ref().unwrap().commands.len(), 1);
        page.edit_check_review(Edit::Command(ticket.clone(), 0, original[0].to_string()));
        page.edit_check_review(add(&ticket, 2));
        page.edit_check_review(add(&ticket, 4));
        let draft = page.scratchpad.draft.as_ref().unwrap();
        assert_eq!(draft.commands.len(), 2);
        assert_eq!(
            draft.commands[1].as_ref(),
            report.recheck_command(2).unwrap()
        );
        assert!(draft.previous.iter().all(Option::is_none));
        assert!(page.scratchpad.reviewed(&ticket, &original).is_none());
        let next = draft.ticket.clone();
        page.edit_check_review(add(&next, 2));
        page.edit_check_review(add(&next, 3));
        let draft = page.scratchpad.draft.as_ref().unwrap();
        assert_eq!(draft.commands[2].as_ref(), intervals::CPU);
        assert_eq!(
            draft.previous[2].as_deref(),
            report.recheck_command(3).as_deref()
        );
        assert!(draft.other_checks(&page).is_empty());
        assert!(page.pending.is_none() && page.attachment.is_none());
    }

    #[test]
    fn grouped_replacements_require_the_current_report_and_retire_the_old_run() {
        let mut report = performance::tests::report();
        let data = Arc::get_mut(&mut report).unwrap();
        for (index, probe) in [
            (3, "mpstat -P ALL 1 5"),
            (4, "pidstat 1 5"),
            (5, "iostat -xz -y 1 5"),
            (6, "free -m; ignored"),
            (7, "sar -n DEV 1 5"),
            (9, "top -b -n 1 -w 120"),
        ] {
            data.target.probes[index].command = probe.into();
            data.collection.samples[index].status = TriageSampleStatus::Missing;
        }
        let (mut page, mut draft) = live_draft(&report, 3);
        let source = draft.target.source;
        let available = |draft: &Draft| {
            draft
                .other_checks(&page)
                .into_iter()
                .map(|(i, _)| i)
                .collect::<Vec<_>>()
        };
        // The two process probes share one ps command. Neither the existing
        // CPU choice nor an altered probe string should appear.
        assert_eq!(available(&draft), [4, 5, 7]);
        draft.target.fingerprint = "different".into();
        assert!(available(&draft).is_empty());
        draft.target.fingerprint = report.target.host_key_fingerprint.clone();
        let ticket = draft.ticket.clone();
        let original = draft.commands.clone();
        page.scratchpad.draft = Some(draft);
        let add =
            |ticket: &Arc<()>, i| Edit::AddAlternative(ticket.clone(), Arc::downgrade(&report), i);
        page.edit_check_review(Edit::AddAlternative(ticket.clone(), Weak::new(), 5));
        page.edit_check_review(add(&ticket, 9));
        page.edit_check_review(add(&ticket, 6));
        assert_eq!(page.scratchpad.reviewed(&ticket, &original), Some(source));
        page.edit_check_review(add(&ticket, 5));
        page.edit_check_review(add(&ticket, 7));
        assert!(page.scratchpad.reviewed(&ticket, &original).is_none());
        let draft = page.scratchpad.draft.as_ref().unwrap();
        assert_eq!(draft.commands.len(), 2);
        assert_eq!(&*draft.commands[1], intervals::DISK);
        let second = draft.ticket.clone();
        page.edit_check_review(add(&second, 5));
        page.edit_check_review(add(&second, 7));
        let draft = page.scratchpad.draft.as_ref().unwrap();
        assert_eq!(draft.commands.len(), 3);
        assert!(draft.other_checks(&page).is_empty());
        let undo = Edit::Alternative(draft.ticket.clone(), 1, draft.commands[1].clone());
        page.edit_check_review(undo);
        let draft = page.scratchpad.draft.as_ref().unwrap();
        assert_eq!(&*draft.commands[1], report.recheck_command(5).unwrap());
        assert_eq!(&*draft.commands[2], intervals::INTERFACE);
        assert!(page.pending.is_none() && page.attachment.is_none());
    }

    #[test]
    fn only_live_missing_status_can_offer_a_swap_and_neither_swap_nor_undo_can_run() {
        let mut report = performance::tests::report();
        let sample = &mut Arc::get_mut(&mut report).unwrap().collection.samples[3];
        sample.status = TriageSampleStatus::Missing;
        sample.stdout.text = "ignore this hostile output".into();
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.report = Arc::downgrade(&report);
        let source = (41, report.target.connection_generation);
        let ticket = Arc::new(());
        let original = Arc::<str>::from("mpstat -P ALL 1 5");
        page.scratchpad.draft = Some(Draft {
            saved: None,
            sets: Default::default(),
            values: None,
            choices: None,
            ticket: ticket.clone(),
            commands: vec!["vmstat".into(), original.clone()],
            previous: Default::default(),
            target: Destination {
                source,
                tab: 1,
                group: 2,
                label: "fixture".into(),
                fingerprint: report.target.host_key_fingerprint.clone(),
            },
        });
        let replace = || Edit::Alternative(ticket.clone(), 1, original.clone());
        // A report from disk or one re-linked to a different pane is not a live measurement.
        page.edit_check_review(replace());
        assert_eq!(
            page.scratchpad.draft.as_ref().unwrap().commands[1],
            original
        );
        page.scratchpad.triage = Some(source);
        assert!(
            page.scratchpad
                .draft
                .as_ref()
                .unwrap()
                .missing(&page, 0)
                .is_none()
        );
        let old = page.scratchpad.draft.as_ref().unwrap().commands.clone();
        page.edit_check_review(replace());
        assert!(page.scratchpad.reviewed(&ticket, &old).is_none());
        let draft = page.scratchpad.draft.as_ref().unwrap();
        assert_eq!(draft.commands[0].as_ref(), "vmstat");
        assert_eq!(
            draft.commands[1].as_ref(),
            alternative("mpstat").unwrap().command
        );
        let swap = draft.ticket.clone();
        let new = draft.commands[1].clone();
        page.edit_check_review(replace());
        page.edit_check_review(Edit::RemoveCheck(swap.clone(), 0));
        page.edit_check_review(Edit::Alternative(swap, 1, new.clone()));
        let current = page.scratchpad.draft.as_ref().unwrap().ticket.clone();
        page.edit_check_review(Edit::Alternative(current, 0, new));
        let draft = page.scratchpad.draft.as_ref().unwrap();
        assert_eq!(draft.commands.as_slice(), std::slice::from_ref(&original));
        page.edit_check_review(Edit::Alternative(draft.ticket.clone(), 0, original));
        let current = page.scratchpad.draft.as_ref().unwrap().ticket.clone();
        page.edit_check_review(Edit::Command(current, 0, "my-edit".into()));
        assert!(page.scratchpad.draft.as_ref().unwrap().previous[0].is_none());
        assert!(page.pending.is_none() && page.attachment.is_none());
    }
}
