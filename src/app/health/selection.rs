//! The selected text only filters an inventory. It never becomes a remote command.
use super::*;
use clipboard_paste::Origin;
use w11term::ssh::health::{ServiceUnit, TimerUnit};

#[derive(Clone, PartialEq, Eq)]
pub enum Lookup {
    Pid(u32),
    Children(u32),
    Service(String),
    Timer(String),
    Container(String),
}

// Palette diagnostics and pinned commands must not include terminal text.
impl std::fmt::Debug for Lookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.pin_key())
    }
}

impl Lookup {
    fn parse(text: &str) -> Option<Self> {
        let value = text.trim_matches([' ', '\t']);
        if matches!(value.len(), 12 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit()) {
            Some(Self::Container(value.to_ascii_lowercase()))
        } else if value.ends_with(".service") && ServiceUnit::parse_instance(value).is_ok() {
            Some(Self::Service(value.into()))
        } else if value.ends_with(".timer") && TimerUnit::parse_instance(value).is_ok() {
            Some(Self::Timer(value.into()))
        } else {
            parse_pid(value).map(Self::Pid)
        }
    }

    pub(in crate::app) fn children(&self) -> Option<Self> {
        match self {
            Self::Pid(pid) => Some(Self::Children(*pid)),
            _ => None,
        }
    }

    fn accepts(&self, selected: &Self) -> bool {
        self == selected || selected.children().as_ref() == Some(self)
    }

    pub(in crate::app) fn label(&self) -> &'static str {
        match self {
            Self::Pid(_) => "Find selected PID in SSH Health",
            Self::Children(_) => "Find children of selected PID in SSH Health",
            Self::Service(_) => "Find selected service in SSH Health",
            Self::Timer(_) => "Find selected timer in SSH Health",
            Self::Container(_) => "Find selected container in SSH Health",
        }
    }

    pub(in crate::app) fn pin_key(&self) -> &'static str {
        match self {
            Self::Pid(_) => "find_selected_pid",
            Self::Children(_) => "find_selected_pid_children",
            Self::Service(_) => "find_selected_service",
            Self::Timer(_) => "find_selected_timer",
            Self::Container(_) => "find_selected_container",
        }
    }

    fn section(&self) -> Section {
        match self {
            Self::Pid(_) | Self::Children(_) => Section::Processes,
            Self::Service(_) | Self::Timer(_) => Section::Services,
            Self::Container(_) => Section::Containers,
        }
    }

    fn query(&self) -> String {
        match self {
            Self::Pid(pid) => pid.to_string(),
            Self::Children(pid) => format!("ppid:{pid}"),
            Self::Service(unit) | Self::Timer(unit) => format!("unit:{unit}"),
            Self::Container(id) => format!("id:{id}"),
        }
    }
}

fn parse_pid(text: &str) -> Option<u32> {
    let digits = text.trim_matches([' ', '\t']);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&pid| pid != 0)
}

impl TerminalApp {
    pub(in crate::app) fn selected_health_item(&self) -> Option<(Origin, Lookup)> {
        // Do not replace an inspector, saved document or capture in progress.
        if self.health.open && self.health.section().is_none()
            || self.health.sftp_review.is_some()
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
        // Allow a 255-byte unit name plus column padding.
        let item = Lookup::parse(&selection.visible_row_text(&frame, 320)?)?;
        let generation = tab.session.health_connection_generation()?;
        if generation != frame.connection_generation {
            return None;
        }
        let origin = Origin {
            pane: tab.session.pane_id,
            group: self.tabs.active_group_id()?,
            connection: generation,
        };
        Some((origin, item))
    }

    pub(in crate::app) fn find_selected_in_health(
        &mut self,
        origin: Origin,
        item: Lookup,
        ctx: &ComponentContext<Self>,
    ) {
        // A queued palette action must not follow a changed selection, moved
        // pane or reconnected shell, even when the new pane shows the same text.
        if !self
            .selected_health_item()
            .is_some_and(|(source, current)| source == origin && item.accepts(&current))
        {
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
        let destination = item.section();
        if let Some(section) = self.health.section()
            && section != destination
        {
            self.health_action(Action::Switch(section, destination), ctx);
        }
        if self.health.section() != Some(destination) {
            return;
        }
        if let Some(browser) = &mut self.health.inventory {
            if matches!(item, Lookup::Timer(_)) {
                browser.filter_timer_selection(item.query());
            } else {
                browser.filter_selection(item.query());
            }
        } else if let Some(browser) = &mut self.health.processes {
            browser.filter(item.query());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_preserves_unit_case_normalizes_ids_and_keeps_palette_metadata_static() {
        let unit = Lookup::parse(" Worker@Blue.service\t").unwrap();
        assert_eq!(unit.query(), "unit:Worker@Blue.service");
        assert_ne!(Some(unit.clone()), Lookup::parse("worker@blue.service"));
        assert_eq!(format!("{unit:?}"), "find_selected_service");
        assert!(!unit.label().contains("Blue"));
        let full = "F".repeat(64);
        for id in ["A1b2C3d4e5f6", "123456789012", &full] {
            let item = Lookup::parse(id).unwrap();
            assert_eq!(item.query(), format!("id:{}", id.to_ascii_lowercase()));
            assert_eq!(item.pin_key(), "find_selected_container");
        }
        let pid = Lookup::parse(" 0042 ").unwrap();
        assert_eq!(pid.pin_key(), "find_selected_pid");
        assert_eq!(pid.query(), "42");
    }

    #[test]
    fn timer_lookup_requires_an_instance_and_keeps_the_name_local() {
        let timer = Lookup::parse("\tBackup@Blue.timer ").unwrap();
        assert!(timer.section() == Section::Services);
        assert_eq!(timer.query(), "unit:Backup@Blue.timer");
        assert_eq!(timer.label(), "Find selected timer in SSH Health");
        assert_eq!(format!("{timer:?}"), "find_selected_timer");
        assert_ne!(Some(timer), Lookup::parse("backup@blue.timer"));
        assert!(Lookup::parse(&format!("{}.timer", "x".repeat(249))).is_some());
        assert!(Lookup::parse(&format!("{}.timer", "x".repeat(250))).is_none());
    }

    #[test]
    fn rejects_arbitrary_output_and_ambiguous_inventory_names() {
        for value in [
            "sshd",
            "worker@.service",
            "worker@.timer",
            ".timer",
            "two.timer one.timer",
            "x.timer\n",
            "bad;name.timer",
            "/etc/task.timer",
            "a.service b.service",
            "bad;name.service",
            "x.service\n",
            "aabbcc",
            "a1b2c3d4e5fg",
            "name:web",
            "/etc/app.service",
        ] {
            assert!(Lookup::parse(value).is_none(), "{value:?}");
        }
        assert!(Lookup::parse(&format!("{}.service", "x".repeat(247))).is_some());
        assert!(Lookup::parse(&format!("{}.service", "x".repeat(248))).is_none());
    }

    #[test]
    fn children_lookup_is_bound_to_a_numeric_pid_and_keeps_it_out_of_palette_metadata() {
        let selected = Lookup::parse("0042").unwrap();
        let children = selected.children().unwrap();
        assert!(children.accepts(&selected));
        assert!(children.section() == Section::Processes);
        assert_eq!(children.query(), "ppid:42");
        assert_eq!(format!("{children:?}"), "find_selected_pid_children");
        assert_ne!(children.pin_key(), selected.pin_key());
        assert!(!children.label().contains("42"));
        assert!(!children.accepts(&Lookup::parse("142").unwrap()));
        assert!(Lookup::parse("ppid:42").is_none());
        for name in ["42.service", "42.timer", "000000000042"] {
            let other = Lookup::parse(name).unwrap();
            assert!(other.children().is_none());
            assert!(!children.accepts(&other));
        }
    }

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
