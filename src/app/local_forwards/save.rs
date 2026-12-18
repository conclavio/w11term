//! Offer the bound loopback pair for review in the owning pane's SSH profile.
use super::*;

fn matching_profile<'a>(
    profiles: &'a BTreeMap<String, SshOptions>,
    name: Option<&'a str>,
    source: &Source,
    connected: &SshOptions,
) -> Option<(&'a str, &'a SshOptions)> {
    let name = name?;
    let saved = profiles.get(name)?;
    let Source::Ssh(launch) = source else {
        return None;
    };
    // Shared transports may have been opened by a different profile.
    (live_profile::same_ssh_route(saved, launch) && live_profile::same_ssh_route(saved, connected))
        .then_some((name, saved))
}

impl TerminalApp {
    pub(super) fn forward_profile<'a>(
        &'a self,
        tab: &'a LiveTab,
        origin: Origin,
    ) -> Option<(&'a str, &'a SshOptions)> {
        let link = tab.session.ssh_connection_at(origin.generation)?;
        matching_profile(
            &self.catalog.profiles,
            tab.profile_name.as_deref(),
            &tab.source,
            link.options(),
        )
    }

    pub(super) fn forward_display_name<'a>(
        &'a self,
        tab: &'a LiveTab,
        origin: Origin,
        route: &Route,
    ) -> Option<&'a str> {
        let Some((_, saved)) = self.forward_profile(tab, origin) else {
            return route.preset_name(&tab.source);
        };
        let pair = (route.handle.local_port(), route.handle.remote_port());
        saved
            .local_forwards
            .iter()
            .filter(|p| p.ports() == pair)
            .find_map(LocalForwardPreset::display_name)
    }

    pub(super) fn save_forward_button(
        &self,
        id: TabId,
        origin: Origin,
        tab: &LiveTab,
        route: &Route,
        ctx: &ViewContext<Self>,
    ) -> View {
        let Some((name, profile)) = self.forward_profile(tab, origin) else {
            return View::empty();
        };
        let pair = (route.handle.local_port(), route.handle.remote_port());
        if route.stopping
            || !route.handle.status().running
            || profile.local_forwards.iter().any(|p| p.ports() == pair)
        {
            return View::empty();
        }
        let route_id = route.id;
        let name = name.to_owned();
        let hint = format!(
            "Review Windows {} → remote {} in profile {name}",
            pair.0, pair.1
        );
        title_tools::button("Save forward to profile")
            .on_click(ctx.callback(move |_| {
                Message::LocalForward(Action::SavePreset(id, origin, route_id, name.clone()))
            }))
            .content(
                FontIcon::new()
                    .glyph("\u{e74e}")
                    .tooltip_with(title_tools::below(hint)),
            )
    }

    pub(super) fn save_forward_preset(
        &mut self,
        id: TabId,
        origin: Origin,
        route_id: u64,
        name: &str,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id) || !self.can_use_profile_catalog() {
            return;
        }
        match self.tabs.get(id).map(|t| &t.page) {
            Some(Page::ForwardOverview(_)) => {}
            Some(Page::LocalForwards(panel)) if panel.origin == origin => {}
            _ => return,
        }
        let Some(Page::Terminal(tab)) = self
            .forward_source(origin)
            .and_then(|source| self.tabs.get(source))
            .map(|t| &t.page)
        else {
            return;
        };
        let Some((_, profile)) = self
            .forward_profile(tab, origin)
            .filter(|(n, _)| *n == name)
        else {
            return;
        };
        let Some(route) = tab.forwards.entries.iter().find(|r| {
            r.id == route_id
                && r.generation == origin.generation
                && !r.stopping
                && r.handle.status().running
        }) else {
            return;
        };
        let pair = (route.handle.local_port(), route.handle.remote_port());
        if profile.local_forwards.iter().any(|p| p.ports() == pair) {
            return;
        }
        let conflict = "Finish editing this profile before adding a saved forward.";
        match self.open_clean_profile_editor(name, conflict, ctx) {
            Ok(editor) => {
                if let Some(Page::NewProfile(draft)) =
                    self.tabs.get_mut(editor).map(|t| &mut t.page)
                    && let Some(token) = draft.stage_forward(pair)
                {
                    profile_form::schedule_reveal(editor, token, true, ctx);
                }
            }
            Err(reason) => match self.tabs.get_mut(id).map(|t| &mut t.page) {
                Some(Page::LocalForwards(panel)) => panel.feedback = reason.into(),
                Some(Page::ForwardOverview(feedback)) => *feedback = reason.into(),
                _ => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_a_shared_forward_requires_the_named_launch_profile_and_live_route() {
        let ssh = SshOptions::from_destination("dev@example.test:2222").unwrap();
        let mut changed = ssh.clone();
        changed.host_key_alias = Some("different".into());
        let profiles = BTreeMap::from([
            ("a".to_string(), ssh.clone()),
            ("b".to_string(), ssh.clone()),
            ("old".to_string(), changed.clone()),
        ]);
        let launch = Source::Ssh(ssh.clone());
        let selected = |name| matching_profile(&profiles, name, &launch, &ssh).map(|(n, _)| n);
        assert_eq!(selected(Some("b")), Some("b"));
        assert_eq!(selected(Some("old")), None);
        assert_eq!(selected(Some("missing")), None);
        assert_eq!(selected(None), None);
        assert!(matching_profile(&profiles, Some("a"), &launch, &changed).is_none());
        assert!(matching_profile(&profiles, Some("a"), &Source::Ssh(changed), &ssh).is_none());
    }
}
