//! An SSH exec starts a fresh shell. Let the user bring its source pane's
//! directory into one editable check without changing how SSH runs checks.
use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Folder(String);

#[derive(Clone)]
pub struct Choice {
    ticket: Arc<()>,
    index: usize,
    command: Arc<str>,
    folder: Folder,
}

impl TerminalApp {
    pub(super) fn source_shell_folder(
        &self,
        source: Option<Source>,
        target: &Destination,
    ) -> Option<Folder> {
        let source = source?;
        if source != target.source {
            return None;
        }
        let (tab, group, live) = self.check_pane(source).ok()?;
        let frame = live.session.frames.load();
        if (tab, group) != (target.tab, target.group) || frame.prompt.is_some() {
            return None;
        }
        let connection = live.session.ssh_connection_at(source.1)?;
        let (host, _, _, fingerprint) = connection.verified_endpoint();
        target.reported_folder(
            (live.session.pane_id, frame.connection_generation),
            host,
            fingerprint,
            frame.reported_directory.as_deref(),
        )
    }
}

impl Destination {
    fn reported_folder(
        &self,
        frame: Source,
        host: &str,
        fingerprint: &str,
        report: Option<&str>,
    ) -> Option<Folder> {
        if self.source != frame || self.fingerprint != fingerprint {
            return None;
        }
        // Treat OSC 7 as untrusted data, even on the original connection.
        let path = crate::app::file_drawer::shell_directory(report, host)?;
        // The check editor interprets doubled braces even inside shell quotes.
        // An OSC 7 path must never introduce a template or consume fields
        // later in the command.
        if path.contains("{{") {
            return None;
        }
        let quoted = w11term::ssh::posix_shell_argument(&path).ok()?;
        Some(Folder(format!("cd {quoted} || exit 1")))
    }
}

impl Folder {
    fn replacement(&self, draft: &Draft, index: usize) -> Result<String, &'static str> {
        let command = &draft.commands[index];
        if ReviewedCheck::validate(command).is_err() {
            return Err("Enter a valid check first.");
        }
        if command.trim_start().lines().next().is_some_and(|line| {
            line.starts_with("cd '") && line.trim_end().ends_with("' || exit 1")
        }) {
            return Err("This check already starts with a folder. Edit or undo it first.");
        }
        if command_template::Form::parse(command).is_some() {
            return Err("Fill the check placeholders before adding a folder.");
        }
        let updated = format!("{}\n{command}", self.0);
        if ReviewedCheck::validate(&updated).is_err() {
            return Err("Adding the folder would exceed the check limits.");
        }
        if draft.commands.iter().any(|c| c.as_ref() == updated) {
            return Err("Adding the folder would duplicate another check.");
        }
        Ok(updated)
    }

    fn choice(&self, draft: &Draft, index: usize) -> Choice {
        Choice {
            ticket: draft.ticket.clone(),
            index,
            command: draft.commands[index].clone(),
            folder: self.clone(),
        }
    }

    pub(super) fn button(
        &self,
        draft: &Draft,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        index: usize,
    ) -> View {
        let label = if index == 0 {
            "Use source shell folder".to_owned()
        } else {
            format!("Use source shell folder for check {}", index + 1)
        };
        let choice = self.choice(draft, index);
        let replacement = self.replacement(draft, index);
        title_tools::button(&label)
            .grid_column(3)
            .is_enabled(replacement.is_ok())
            .on_click(ctx.callback(move |_| event(id, Edit::UseSourceFolder(choice.clone()))))
            .content(FontIcon::new().glyph("\u{e8b7}"))
            .tooltip_with(title_tools::below(match replacement {
                Ok(_) => format!(
                    "Use source shell folder · Add this line for review\n{}",
                    self.0
                ),
                Err(reason) => reason.into(),
            }))
    }
}

impl Draft {
    pub(super) fn use_source_folder(&mut self, choice: Choice, current: &Folder) {
        let index = choice.index;
        if Arc::ptr_eq(&self.ticket, &choice.ticket)
            && self.saved.is_none()
            && self.sets.picker.is_none()
            && self.choices.is_none()
            && self.values.is_none()
            && self
                .commands
                .get(index)
                .is_some_and(|c| Arc::ptr_eq(c, &choice.command))
            && current == &choice.folder
            && let Ok(command) = current.replacement(self, index)
        {
            self.previous[index] =
                Some(std::mem::replace(&mut self.commands[index], command.into()));
            self.ticket = Arc::new(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: Source = (9, 3);

    fn target() -> Destination {
        Destination {
            source: SOURCE,
            tab: 1,
            group: 2,
            label: "test".into(),
            fingerprint: "fp".into(),
        }
    }

    fn folder(uri: &str) -> Folder {
        target()
            .reported_folder(SOURCE, "host", "fp", Some(uri))
            .unwrap()
    }

    #[test]
    fn source_shell_folder_requires_the_verified_pane_generation_and_a_safe_report() {
        let target = target();
        let report = Some("file://host/srv");
        for (source, key) in [((8, 3), "fp"), ((9, 4), "fp"), (SOURCE, "other")] {
            assert!(
                target
                    .reported_folder(source, "host", key, report)
                    .is_none()
            );
        }
        for report in [
            None,
            Some("file://foreign/srv"),
            Some("relative/path"),
            Some("file:///srv/../etc"),
            Some("file:///srv/%0Aecho"),
            Some("file:///srv/%7B%7Bunit%7D%7D"),
            Some("file:///srv/%E2%80%AEhidden"),
        ] {
            assert!(
                target
                    .reported_folder(SOURCE, "host", "fp", report)
                    .is_none()
            );
        }
        assert_eq!(folder("file:///srv").0, "cd '/srv' || exit 1");
        assert_eq!(folder("file://HOST/a;$(id)").0, "cd '/a;$(id)' || exit 1");
    }

    #[test]
    fn source_shell_folder_edits_one_check_retires_run_and_undoes_locally() {
        let folder = folder("file://host/srv/Operator%27s%20folder");
        let mut page = PageState::default();
        let mut draft = Draft::new(target(), vec!["pwd".into(), "uptime -p".into()]);
        let old = draft.ticket.clone();
        let commands = draft.commands.clone();
        let choice = folder.choice(&draft, 1);
        draft.use_source_folder(choice.clone(), &folder);
        assert_eq!(draft.commands[0], commands[0]);
        assert_eq!(
            draft.commands[1].as_ref(),
            "cd '/srv/Operator'\\''s folder' || exit 1\nuptime -p"
        );
        assert!(folder.replacement(&draft, 1).is_err());
        let undo = Edit::Alternative(draft.ticket.clone(), 1, draft.commands[1].clone());
        page.scratchpad.draft = Some(draft);
        assert_eq!(page.scratchpad.reviewed(&old, &commands), None);
        page.edit_check_review(undo);
        let draft = page.scratchpad.draft.as_mut().unwrap();
        draft.use_source_folder(choice, &folder);
        assert_eq!(draft.commands, commands);
        assert!(draft.previous[1].is_none());
        assert!(page.scratchpad.running.is_none() && page.pending.is_none());
    }

    #[test]
    fn source_shell_folder_rejects_moved_folder_and_stale_editor_events() {
        let current = folder("file:///srv");
        let mut draft = Draft::new(target(), vec!["pwd".into()]);
        let choice = current.choice(&draft, 0);
        draft.use_source_folder(choice.clone(), &folder("file:///etc"));
        assert_eq!(draft.commands[0].as_ref(), "pwd");
        draft.commands[0] = "uptime".into();
        draft.use_source_folder(choice, &current);
        assert_eq!(draft.commands[0].as_ref(), "uptime");
        assert!(draft.previous[0].is_none());
    }

    #[test]
    fn source_shell_folder_keeps_review_limits_and_placeholder_filling() {
        let folder = folder("file:///srv");
        for command in [
            "".to_owned(),
            "pwd\n".repeat(32),
            "a".repeat(4096),
            "stat {{path}}".to_owned(),
            "cd '/other' || exit 1\npwd".to_owned(),
            "pwd".to_owned(),
        ] {
            let draft = Draft::new(
                target(),
                vec![command.into(), "cd '/srv' || exit 1\npwd".into()],
            );
            assert!(folder.replacement(&draft, 0).is_err());
        }
    }
}
