//! Fill related checks together, then return to the ordinary editable SSH review.
use super::*;
use command_template::{Action, Form};

struct Suggestion {
    index: usize,
    available: bool,
    value: String,
    label: &'static str,
}

pub(super) struct Values {
    form: Form,
    text: ElementRef<TextBox>,
    option: ElementRef<ComboBox>,
}

impl Draft {
    fn template(&self) -> Option<Form> {
        // Multiline scripts may contain their own template language, e.g.
        // Docker's {{.ID}}. Keep those checks intact and out of the field list.
        Form::parse_group(self.commands.iter().map(AsRef::as_ref), |source| {
            source.contains('\n') && ReviewedCheck::validate(source).is_ok()
        })
    }

    pub(super) fn fill_button(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> View {
        if self.template().is_none() {
            return View::empty();
        }
        let ticket = self.ticket.clone();
        let commands = self.commands.clone();
        Button::new()
            .automation_name("Fill check placeholders")
            .on_click(
                ctx.callback(move |_| {
                    event(id, Edit::FillChecks(ticket.clone(), commands.clone()))
                }),
            )
            .content("Fill…")
            .tooltip_with(title_tools::below(
                "Fill shared values and review the checks",
            ))
    }

    pub(super) fn start_values(&mut self, ticket: Arc<()>, commands: &[Arc<str>]) {
        if Arc::ptr_eq(&ticket, &self.ticket)
            && choices::same_commands(commands, &self.commands)
            && let Some(form) = self.template()
        {
            self.ticket = Arc::new(());
            self.values = Some(Values {
                form,
                text: ElementRef::new(),
                option: ElementRef::new(),
            });
        }
    }

    pub(super) fn use_inspected_value(&mut self, ticket: &Arc<()>, subject: &health::CheckSubject) {
        if Arc::ptr_eq(ticket, &self.ticket)
            && let Some(values) = &mut self.values
            && let Some(suggestion) = values.suggestion(subject)
            && suggestion.available
        {
            values.form.set_text(suggestion.index, suggestion.value);
            // Retire any input or Apply action queued for the previous preview.
            self.ticket = Arc::new(());
        }
    }

    pub(super) fn edit_values(&mut self, edit: Edit) {
        let Edit::CheckValue(ticket, action) = edit else {
            return;
        };
        let Some(values) = &mut self.values else {
            return;
        };
        if !Arc::ptr_eq(&ticket, &self.ticket) {
            return;
        }
        match action {
            Action::FillText(index, text) => return values.form.set_text(index, text),
            Action::FillOption(index, choice) => return values.form.set_option(index, choice),
            Action::CancelFill => {}
            Action::ApplyFill(preview) => {
                let Some(lines) = values.form.previews() else {
                    return;
                };
                if lines.len() != self.commands.len() || lines.join("\n") != preview {
                    return;
                }
                for (index, (command, line)) in self.commands.iter_mut().zip(lines).enumerate() {
                    if command.as_ref() != line {
                        self.previous[index] = Some(std::mem::replace(command, line.into()));
                    }
                }
            }
        }
        // Applying or canceling retires even an unchanged review and any queued Run.
        self.values = None;
        self.ticket = Arc::new(());
    }
}

impl Values {
    fn suggestion(&self, subject: &health::CheckSubject) -> Option<Suggestion> {
        let (name, value, label) = match subject {
            health::CheckSubject::Process(pid, _) => ("pid", pid.to_string(), "Use inspected PID"),
            health::CheckSubject::BlockDevice(device) => (
                "device",
                format!("'{}'", device.name()),
                "Use inspected block device",
            ),
            health::CheckSubject::Interface(interface) => (
                "interface",
                format!("'{}'", interface.name()),
                "Use inspected interface",
            ),
            health::CheckSubject::Container(id) => (
                "container",
                id.full().to_owned(),
                "Use inspected container ID",
            ),
            // ServiceUnit excludes single quotes. Preserve literal systemd escapes.
            health::CheckSubject::Service(unit) if !unit.name().starts_with('-') => {
                ("unit", format!("'{}'", unit.name()), "Use inspected unit")
            }
            _ => return None,
        };
        let (index, available) = self.form.suggested_text_field(name)?;
        Some(Suggestion {
            index,
            available,
            value,
            label,
        })
    }

    fn suggestion_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        draft: &Draft,
        app: &TerminalApp,
    ) -> View {
        let Some(subject) = app.scratchpad_subject(id, draft.target.source) else {
            return View::empty();
        };
        let Some(Suggestion {
            available,
            value,
            label,
            ..
        }) = self.suggestion(&subject)
        else {
            return View::empty();
        };
        let ticket = draft.ticket.clone();
        Button::new()
            .horizontal_alignment(HorizontalAlignment::Left)
            .automation_name(label)
            .is_enabled(available)
            .on_click(ctx.callback(move |_| {
                event(id, Edit::UseInspectedValue(ticket.clone(), subject.clone()))
            }))
            .content(
                TextBlock::new()
                    .text(format!("{label} · {value}"))
                    .text_wrapping(TextWrapping::Wrap),
            )
            .tooltip_with(title_tools::below(if available {
                "Fill the preview. Check the target and shell quoting before running."
            } else {
                "The field already has a value. Edit it directly or cancel and reopen Fill."
            }))
    }

    pub(super) fn view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        draft: &Draft,
        app: &TerminalApp,
    ) -> View {
        let ticket = draft.ticket.clone();
        StackPanel::new().spacing(6.0).children((
            TextBlock::new()
                .font_weight(FontWeight::SEMI_BOLD)
                .text(format!("Fill checks for {}", draft.target.label))
                .text_wrapping(TextWrapping::Wrap),
            TextBlock::new()
                .text("Repeated names share one value. Check shell quoting before you run. Applying values only updates the drafts.")
                .text_wrapping(TextWrapping::Wrap),
            self.suggestion_button(id, ctx, draft, app),
            ScrollViewer::new().max_height(250.0).content(self.form.view(
                &self.text,
                &self.option,
                "Apply to checks",
                View::empty(),
                move |action| event(id, Edit::CheckValue(ticket.clone(), action)),
                ctx,
            )),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use health::CheckSubject;
    use w11term::ssh::health::ServiceUnit;

    fn form_for(lines: &[&str]) -> Draft {
        let target = Destination {
            source: (7, 2),
            tab: 1,
            group: 2,
            label: "test".into(),
            fingerprint: "fp".into(),
        };
        let lines: Vec<Arc<str>> = lines.iter().copied().map(Arc::from).collect();
        let mut draft = Draft::new(target, lines.clone());
        draft.start_values(draft.ticket.clone(), &lines);
        draft
    }

    #[test]
    fn filling_one_check_preserves_the_multiline_docker_script_and_its_braces() {
        let id = w11term::ssh::health::ContainerId::parse("b".repeat(64)).unwrap();
        let [state, usage] = id.scratchpad_checks();
        let template = "docker container port {{container}}";
        assert!(form_for(&[&state, &usage]).values.is_none());
        let mut draft = form_for(&[&state, template, &usage]);
        let ticket = draft.ticket.clone();
        draft.use_inspected_value(&ticket, &CheckSubject::Container(id.clone()));
        let form = &draft.values.as_ref().unwrap().form;
        assert_eq!(form.suggested_text_field(".ID"), None);
        assert_eq!(form.suggested_text_field(".State.Status"), None);
        let filled = format!("docker container port {}", id.full());
        let preview = format!("{state}\n{filled}\n{usage}");
        assert_eq!(form.preview().unwrap(), preview);
        // A stale preview cannot replace the mixed draft.
        draft.edit_values(Edit::CheckValue(
            draft.ticket.clone(),
            Action::ApplyFill(filled.clone()),
        ));
        assert!(draft.values.is_some());
        draft.edit_values(Edit::CheckValue(
            draft.ticket.clone(),
            Action::ApplyFill(preview),
        ));
        assert!(draft.values.is_none());
        assert_eq!(draft.commands[0].as_ref(), state);
        assert_eq!(draft.commands[1].as_ref(), filled);
        assert_eq!(draft.commands[2].as_ref(), usage);
        assert_eq!(draft.previous[1].as_deref(), Some(template));
        assert!(draft.previous[0].is_none() && draft.previous[2].is_none());
    }

    #[test]
    fn only_reviewable_scripts_can_accompany_a_template() {
        let template = "ps -p {{pid}}";
        for invalid in [
            "one\r\ntwo",
            "one\n\u{202e}two",
            "one\n\0two",
            &"x\n".repeat(33),
            &"x\n".repeat(2049),
        ] {
            assert!(form_for(&[template, invalid]).values.is_none());
        }
        let script = "echo {{pid}}\necho second\n";
        let mut draft = form_for(&[template, script]);
        let ticket = draft.ticket.clone();
        draft.edit_values(Edit::CheckValue(
            ticket.clone(),
            Action::FillText(0, "123\nextra".into()),
        ));
        assert!(draft.values.as_ref().unwrap().form.preview().is_none());
        draft.edit_values(Edit::CheckValue(
            ticket.clone(),
            Action::FillText(0, "123".into()),
        ));
        assert_eq!(
            draft.values.as_ref().unwrap().form.preview().unwrap(),
            format!("ps -p 123\n{script}")
        );
        draft.edit_values(Edit::CheckValue(ticket, Action::CancelFill));
        assert_eq!(draft.commands[0].as_ref(), template);
        assert_eq!(draft.commands[1].as_ref(), script);
    }

    #[test]
    fn fill_the_inspected_block_device_name_as_one_shell_word() {
        let mut draft = form_for(&[
            "iostat -d {{device}}",
            "cat /sys/class/block/{{device}}/stat",
        ]);
        let subject = w11term::ssh::health::NamedBlockDevice::new("dm-0", (253, 0), 9).unwrap();
        let ticket = draft.ticket.clone();
        draft.use_inspected_value(&ticket, &CheckSubject::BlockDevice(subject));
        assert_eq!(
            draft.values.as_ref().unwrap().form.preview().unwrap(),
            "iostat -d 'dm-0'\ncat /sys/class/block/'dm-0'/stat"
        );
        assert_eq!(draft.commands[0].as_ref(), "iostat -d {{device}}");
    }

    #[test]
    fn the_inspected_interface_fills_only_its_own_field() {
        let mut draft = form_for(&[
            "ip link show dev {{interface}}",
            "ip -s link show {{interface}}",
        ]);
        let link = w11term::ssh::health::NamedInterface::new(
            "eth0.25",
            std::num::NonZeroU32::new(2).unwrap(),
        )
        .unwrap();
        let ticket = draft.ticket.clone();
        draft.use_inspected_value(&ticket, &CheckSubject::Interface(link));
        assert_eq!(
            draft.values.as_ref().unwrap().form.preview().unwrap(),
            "ip link show dev 'eth0.25'\nip -s link show 'eth0.25'"
        );
        assert_eq!(draft.commands[0].as_ref(), "ip link show dev {{interface}}");
    }

    #[test]
    fn health_fill_updates_only_matching_placeholders_and_keeps_the_commands_in_review() {
        let unit = CheckSubject::Service(
            ServiceUnit::parse_instance(r"worker@log\x2dship.service").unwrap(),
        );
        let pid = CheckSubject::Process(std::num::NonZeroU32::new(42).unwrap(), 15);
        let mut draft = form_for(&[
            "systemctl status -- {{unit}}",
            "journalctl -u {{unit}}",
            "ps -p {{pid}}",
        ]);
        let ticket = draft.ticket.clone();
        draft.use_inspected_value(&ticket, &unit);
        let expected = "systemctl status -- 'worker@log\\x2dship.service'\njournalctl -u 'worker@log\\x2dship.service'\nps -p pid";
        assert_eq!(
            draft.values.as_ref().unwrap().form.preview().unwrap(),
            expected
        );
        assert_eq!(draft.commands[0].as_ref(), "systemctl status -- {{unit}}");
        // A stale click or text callback from the old form cannot rewrite it.
        draft.use_inspected_value(&ticket, &pid);
        draft.edit_values(Edit::CheckValue(
            ticket,
            Action::FillText(0, "stale".into()),
        ));
        assert_eq!(
            draft.values.as_ref().unwrap().form.preview().unwrap(),
            expected
        );
        let ticket = draft.ticket.clone();
        draft.use_inspected_value(&ticket, &pid);
        assert_eq!(
            draft.values.as_ref().unwrap().form.preview().unwrap(),
            expected.replace("-p pid", "-p 42")
        );
        draft.edit_values(Edit::CheckValue(draft.ticket.clone(), Action::CancelFill));
        assert_eq!(draft.commands[2].as_ref(), "ps -p {{pid}}");
    }

    #[test]
    fn health_fill_leaves_manual_values_flags_and_unrelated_fields_alone() {
        let mut draft = form_for(&["ps -p {{pid}}", "echo {{PID}} {{[unit|name]}}"]);
        let ticket = draft.ticket.clone();
        draft.edit_values(Edit::CheckValue(
            ticket.clone(),
            Action::FillText(0, "789".into()),
        ));
        let pid = CheckSubject::Process(std::num::NonZeroU32::new(42).unwrap(), 15);
        draft.use_inspected_value(&ticket, &pid);
        let values = draft.values.as_ref().unwrap();
        assert_eq!(values.form.preview().unwrap(), "ps -p 789\necho PID name");
        assert!(!values.suggestion(&pid).unwrap().available);
        let unit = CheckSubject::Service(ServiceUnit::parse_instance("worker.service").unwrap());
        assert!(values.suggestion(&unit).is_none());
        let draft = form_for(&["systemctl status {{unit}}"]);
        let flag = CheckSubject::Service(ServiceUnit::parse_instance("-worker.service").unwrap());
        assert!(draft.values.as_ref().unwrap().suggestion(&flag).is_none());
    }
}
