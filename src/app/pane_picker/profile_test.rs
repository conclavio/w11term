use super::*;
use command_palette::CommandId;

impl Picker {
    pub(in crate::app) fn test_profile_callback(
        &self,
        ctx: &ViewContext<TerminalApp>,
        id: CommandId,
    ) -> Callback<()> {
        let launch = self.launch.clone();
        ctx.callback(move |_| Message::PickerTestProfile(launch.clone(), id.clone()))
    }
}

impl TerminalApp {
    pub(in crate::app) fn test_picker_profile(
        &mut self,
        offered: Option<(&Arc<()>, &CommandId)>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        let Some(row) = picker.commands.rows.get(picker.selected) else {
            return;
        };
        let CommandId::LaunchProfile(_, name, Some(address)) = &row.id else {
            return;
        };
        if !row.enabled
            || self.identity_picker.is_some()
            || !self.can_open_window_dialog()
            || offered
                .is_some_and(|(launch, id)| !Arc::ptr_eq(launch, &picker.launch) || id != &row.id)
        {
            return;
        }

        // Use one read for both the check and the editor. A second lookup by
        // name could silently substitute a different route or authentication.
        let Ok((catalog, base)) = self.store.inspect_catalog(name) else {
            self.refresh_profiles();
            self.profile_test_notice(
                "Could not load the saved SSH profile. Check the profile and try again.",
                ctx,
            );
            return;
        };
        let changed = self.catalog.profiles.get(name) != Some(&base.options)
            || profile_query::address(&base.options) != *address;
        self.catalog = catalog;
        self.profile_error = None;
        self.header.borrow_mut().take();
        if changed {
            if let Some(picker) = &mut self.picker {
                picker.palette_search_help = false;
                picker.profile_details = ProfileDetails::Changed(base.name);
            }
            self.profile_test_notice(
                "Saved settings changed. Review the profile before testing.",
                ctx,
            );
            return;
        }
        let existing = match self.profile_editor(&base.name) {
            Some((_, draft))
                if draft.has_changes()
                    || draft.save_blocker().is_some()
                    || draft
                        .origin
                        .editing()
                        .is_none_or(|original| original.options != base.options) =>
            {
                self.profile_test_notice("An editor is open for this profile. Press Ctrl+Enter to review it before testing.", ctx);
                return;
            }
            Some((id, _)) => Some(id),
            None => None,
        };
        self.close_picker(ctx);
        let id = if let Some(id) = existing {
            self.tabs.select(id);
            self.activate(ctx);
            id
        } else {
            self.insert_profile_editor(base, ctx)
        };
        self.start_profile_test(id, ctx);
    }

    fn profile_test_notice(&mut self, notice: &str, ctx: &ComponentContext<Self>) {
        if let Some(picker) = &mut self.picker {
            picker.profile_action_status = Some(notice.into());
        }
        self.refresh_open_commands();
        self.focus_picker_input(0, ctx);
    }
}
