//! A selection is a local filter, never a process identity or a shell command.
use super::*;
use clipboard_paste::Origin;

fn parse_pid(text: &str) -> Option<u32> {
    let digits = text.trim_matches([' ', '\t']);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&pid| pid != 0)
}

impl TerminalApp {
    pub(in crate::app) fn selected_health_pid(&self) -> Option<(Origin, u32)> {
        // Do not replace an inspector, saved document or capture in progress.
        if self.health.open && self.health.section().is_none()
            || self.health.trace_draft.is_some()
            || self.health.disk.is_some()
            || self.command_reference.has_work()
            || self.flame_graph.open
            || self.packet_capture.open
            || self.triage.open
        {
            return None;
        }
        let Page::Terminal(tab) = &self.tabs.active()?.page else {
            return None;
        };
        let frame = tab.session.frames.load();
        if frame.prompt.is_some() {
            return None;
        }
        let selection = self.terminal_selection(tab, &frame)?;
        if selection.anchor.row != selection.end.row {
            return None;
        }
        let pid = parse_pid(&selection.text_bounded(&frame, true, 64).ok()?)?;
        let generation = tab.session.health_connection_generation()?;
        if generation != frame.connection_generation {
            return None;
        }
        let origin = Origin {
            pane: tab.session.pane_id,
            group: self.tabs.active_group_id()?,
            connection: generation,
        };
        Some((origin, pid))
    }

    pub(in crate::app) fn find_selected_pid(
        &mut self,
        origin: Origin,
        pid: u32,
        ctx: &ComponentContext<Self>,
    ) {
        // A queued palette action must not follow a changed selection, moved
        // pane or reconnected shell, even when the new pane shows the same PID.
        if self.selected_health_pid() != Some((origin, pid)) {
            return;
        }
        if !self.health.open {
            self.start_live_health(ctx);
        }
        let connection = Connection {
            pane: origin.pane,
            generation: origin.connection,
        };
        if self.health.connection != Some(connection) {
            self.select_health_connection(Some(connection));
        }
        if let Some(section) = self.health.section()
            && section != Section::Processes
        {
            self.health_action(Action::Switch(section, Section::Processes), ctx);
        }
        if let Some(browser) = &mut self.health.processes {
            browser.filter(pid.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_one_positive_decimal_pid_with_column_padding() {
        assert_eq!(parse_pid(" \t0042  "), Some(42));
        assert_eq!(parse_pid("1"), Some(1));
        for invalid in [
            "",
            "  ",
            "0",
            "000",
            "-42",
            "+42",
            "42\n",
            "42 1",
            "４２",
            "PID 42",
            "42; id",
            "4294967296",
        ] {
            assert_eq!(parse_pid(invalid), None, "{invalid:?}");
        }
    }
}
