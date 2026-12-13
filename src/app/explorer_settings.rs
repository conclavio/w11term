use super::*;
use std::path::Path;
use w11term::explorer_menu::{Action as Change, Status};

pub(super) const LABEL: &str = "File Explorer menu";

pub enum Action {
    Expand(bool),
    Change(Change, Arc<Status>),
}

#[derive(Default)]
pub(super) struct Panel {
    state: Option<Result<Arc<Status>, String>>,
    notice: Option<&'static str>,
}

fn registrations(status: &Status) -> [Option<&Path>; 3] {
    [
        status.folder.as_deref(),
        status.background.as_deref(),
        status.drive.as_deref(),
    ]
}

fn summary(status: &Status) -> (&'static str, Option<&'static str>, bool) {
    let paths = registrations(status);
    if status.installed {
        ("On for this copy of w11term", None, true)
    } else if paths.iter().all(Option::is_none) {
        ("Off", Some("Add to File Explorer"), false)
    } else if paths
        .iter()
        .flatten()
        .any(|path| *path != status.executable)
    {
        ("Another copy is registered", Some("Use this copy"), true)
    } else {
        ("Some menu entries are missing", Some("Repair menu"), true)
    }
}

impl Panel {
    pub(super) fn update(
        &mut self,
        action: Action,
        mut run: impl FnMut(Change) -> anyhow::Result<Status>,
    ) {
        let result = match action {
            Action::Expand(expanded) => {
                self.notice = None;
                if !expanded {
                    self.state = None;
                    return;
                }
                run(Change::Status)
            }
            Action::Change(change, expected) => {
                let Some(Ok(shown)) = &self.state else { return };
                if !Arc::ptr_eq(shown, &expected) {
                    return;
                }
                // The CLI or another w11term window can update these entries
                // while Settings remains open. Show the new state first.
                run(Change::Status).and_then(|current| {
                    if registrations(&current) != registrations(&expected) {
                        self.notice = Some(
                            "The menu changed elsewhere. Review the new status before continuing.",
                        );
                        return Ok(current);
                    }
                    self.notice = None;
                    run(change)
                })
            }
        };
        self.state = Some(result.map(Arc::new).map_err(|e| format!("{e:#}")));
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let mut fields = vec![KeyedView::new(
            "intro",
            TextBlock::new().text("Open w11term here starts Windows PowerShell in the selected folder. Right-click a folder, its background or a drive and choose Show more options. This setting applies to your Windows account.")
                .text_wrapping(TextWrapping::Wrap),
        )];
        if let Some(notice) = self.notice {
            fields.push(KeyedView::new(
                "notice",
                TextBlock::new()
                    .text(notice)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        match &self.state {
            Some(Ok(status)) => {
                let (label, install, remove) = summary(status);
                fields.push(KeyedView::new("status", TextBlock::new().text(label)));
                let mut paths = vec![status.executable.as_path()];
                for path in registrations(status).into_iter().flatten() {
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
                for (index, path) in paths.iter().enumerate() {
                    let role = if index == 0 {
                        "This copy"
                    } else {
                        "Registered"
                    };
                    fields.push(KeyedView::new(
                        format!("path-{index}"),
                        TextBlock::new()
                            .text(format!("{role} · {}", path.display()))
                            .text_wrapping(TextWrapping::Wrap)
                            .is_text_selection_enabled(true),
                    ));
                }
                let button = |label: &'static str, change| {
                    let shown = Arc::clone(status);
                    Button::new()
                        .on_click(ctx.callback(move |_| {
                            Message::ExplorerSettings(Action::Change(change, shown.clone()))
                        }))
                        .content(label)
                };
                let mut actions = Vec::new();
                if let Some(label) = install {
                    actions.push(KeyedView::new("install", button(label, Change::Install)));
                }
                if remove {
                    actions.push(KeyedView::new(
                        "remove",
                        button("Remove menu", Change::Remove),
                    ));
                }
                fields.push(KeyedView::new(
                    "actions",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .keyed_children(actions),
                ));
            }
            Some(Err(message)) => {
                fields.push(KeyedView::new(
                    "error",
                    TextBlock::new()
                        .text(message)
                        .text_wrapping(TextWrapping::Wrap),
                ));
                fields.push(KeyedView::new(
                    "retry",
                    Button::new()
                        .on_click(ctx.callback(|_| Message::ExplorerSettings(Action::Expand(true))))
                        .content("Check again"),
                ));
            }
            None => {}
        }
        Expander::new()
            .automation_name(LABEL)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.state.is_some())
            .on_is_expanded_changed(
                ctx.callback(|open| Message::ExplorerSettings(Action::Expand(open))),
            )
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(LABEL)),
                SlotView::new(
                    ExpanderSlot::Content,
                    StackPanel::new().spacing(8.0).keyed_children(fields),
                ),
            ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(on: bool) -> Status {
        let executable = std::path::PathBuf::from(r"C:\Tools\w11term.exe");
        let path = on.then(|| executable.clone());
        Status {
            executable,
            installed: on,
            changed: false,
            folder: path.clone(),
            background: path.clone(),
            drive: path,
        }
    }

    fn shown(panel: &Panel) -> Arc<Status> {
        Arc::clone(panel.state.as_ref().unwrap().as_ref().unwrap())
    }

    #[test]
    fn only_an_explicit_action_on_the_displayed_registration_can_change_it() {
        let mut panel = Panel::default();
        let mut installed = false;
        let mut writes = vec![];
        let mut manage = |action| {
            if action != Change::Status {
                writes.push(action);
                installed = action == Change::Install;
            }
            Ok(status(installed))
        };
        panel.update(Action::Expand(true), &mut manage);
        let stale = shown(&panel);
        panel.update(Action::Change(Change::Install, stale.clone()), &mut manage);
        assert!(shown(&panel).installed);
        panel.update(Action::Change(Change::Install, stale), &mut manage);
        panel.update(Action::Change(Change::Remove, shown(&panel)), &mut manage);
        assert!(!shown(&panel).installed);
        let closed = shown(&panel);
        panel.update(Action::Expand(false), &mut manage);
        panel.update(Action::Change(Change::Install, closed), &mut manage);
        assert!(panel.state.is_none());
        assert_eq!(writes, [Change::Install, Change::Remove]);
    }

    #[test]
    fn external_changes_and_registry_errors_require_another_decision() {
        let mut panel = Panel::default();
        panel.update(Action::Expand(true), |_| Ok(status(true)));
        panel.update(Action::Change(Change::Remove, shown(&panel)), |action| {
            assert_eq!(action, Change::Status);
            let mut changed = status(true);
            changed.installed = false;
            changed.drive = Some(r"D:\App\w11term.exe".into());
            Ok(changed)
        });
        assert!(panel.notice.is_some());
        assert_eq!(summary(&shown(&panel)).1, Some("Use this copy"));
        let mut partial = status(true);
        partial.installed = false;
        partial.folder = None;
        assert_eq!(summary(&partial).1, Some("Repair menu"));
        panel.update(Action::Expand(true), |_| anyhow::bail!("Customized menu"));
        assert!(matches!(&panel.state, Some(Err(message)) if message == "Customized menu"));
    }
}
