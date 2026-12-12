use super::*;
use clipboard_paste::Origin;
use w11term::workspace::{SavedSource, SshStartup};

pub(super) const SAVE: &str = "Save SSH connection as profile…";
pub(super) const COPY_ADDRESS: &str = "Copy SSH address";

impl LiveTab {
    pub(super) fn quick_connect_address(&self) -> Option<String> {
        match &self.source {
            Source::Ssh(ssh) => quick_connect_address(ssh),
            _ => None,
        }
    }
}

pub(super) fn quick_connect_address(ssh: &SshOptions) -> Option<String> {
    let text = profile_query::address(ssh);
    matches_ssh_address(ssh, &text).then_some(text)
}

pub(super) fn matches_ssh_address(ssh: &SshOptions, text: &str) -> bool {
    // A profile can contain a username or host that Quick Connect cannot
    // represent unambiguously. Never offer a different destination.
    SshOptions::from_destination(text).is_ok_and(|parsed| {
        parsed.user == ssh.user && parsed.host == ssh.host && parsed.port == ssh.port
    })
}

pub(super) fn open(origin: Option<Origin>) -> Message {
    origin.map_or(Message::ControlIdle, |origin| {
        Message::TabTitle(tab_title::Action::SaveProfile(origin))
    })
}

fn profile_options(
    source: &Source,
    startup: Option<&SshStartup>,
) -> anyhow::Result<Box<SshOptions>> {
    // Resolve relative keys before changing their base to the profile catalog.
    let SavedSource::Ssh(mut options) = SavedSource::capture(source, None)? else {
        anyhow::bail!("Select an SSH connection to save");
    };
    // Quick Connect and directory-only splits have an explicit startup folder.
    // Never infer it from terminal output or copy any part of a command recipe.
    if let Some(launch) = startup.filter(|launch| launch.command.is_empty()) {
        launch.check_target(&options)?;
        options
            .remote_starting_directory
            .clone_from(&launch.directory);
    }
    Ok(options)
}

impl TerminalApp {
    pub(super) fn copyable_ssh_address(&self, origin: Option<Origin>) -> Option<String> {
        if self.paste_origin() != Some(origin?) || self.clipboard.is_open() {
            return None;
        }
        let Page::Terminal(live) = &self.tabs.active()?.page else {
            return None;
        };
        live.quick_connect_address()
    }

    pub(super) fn copy_listed_ssh_address(&mut self, leaf: TabId) {
        if self.clipboard.is_open() {
            return;
        }
        if let Some(AppTab {
            page: Page::Terminal(live),
            ..
        }) = self.tabs.get(leaf)
            && let Some(address) = live.quick_connect_address()
        {
            self.write_ssh_address(&address);
        }
    }

    pub(super) fn copy_ssh_address(&mut self, origin: Option<Origin>) {
        if let Some(address) = self.copyable_ssh_address(origin) {
            self.write_ssh_address(&address);
        }
    }

    pub(super) fn write_ssh_address(&mut self, address: &str) {
        if let Err(error) = w11term::clipboard::write(address) {
            self.window_error = Some(format!("Could not copy SSH address. {error:#}"));
        }
    }

    pub(super) fn saveable_ssh_origin(&self) -> Option<Origin> {
        let origin = self.paste_origin()?;
        self.unsaved_ssh(origin)?;
        Some(origin)
    }

    fn unsaved_ssh(&self, origin: Origin) -> Option<(TabId, &LiveTab)> {
        if self.paste_origin() != Some(origin) || self.clipboard.is_open() {
            return None;
        }
        let id = self.tabs.active_id()?;
        let Page::Terminal(live) = &self.tabs.get(id)?.page else {
            return None;
        };
        (matches!(&live.source, Source::Ssh(_))
            && live.profile_name.is_none()
            && !live.device_busy
            && !live.browsing_sessions()
            && !live.files.entry_dialog_open()
            && !live.files.filter_editing()
            && live.session.events.shell_generation() == Some(origin.connection)
            && live.session.frames.load().prompt.is_none()
            && live.session.prompts.current().is_none())
        .then_some((id, live))
    }

    pub(super) fn save_live_ssh_profile(
        &mut self,
        origin: Origin,
        name: &str,
        context: &ComponentContext<Self>,
    ) -> anyhow::Result<()> {
        let (id, live) = self
            .unsaved_ssh(origin)
            .context("The live SSH connection changed. Open the action again.")?;
        let options = profile_options(&live.source, live.startup.as_deref())?;
        self.catalog = self.store.add_to_catalog(name, &options)?;
        self.profile_error = None;
        // The synchronous catalog write cannot change which pane belongs to this tab.
        let Some(AppTab {
            label,
            page: Page::Terminal(live),
        }) = self.tabs.get_mut(id)
        else {
            unreachable!("live pane belongs to the captured tab");
        };
        *label = name.to_owned();
        live.profile_name = Some(name.to_owned());
        self.header.borrow_mut().take();
        self.activate(context);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_address_round_trips_without_login_options_or_startup_data() {
        let mut ssh = SshOptions::from_destination("ops+pilot@[2001:db8::1]:6792").unwrap();
        ssh.remote_starting_directory = "/srv/private".into();
        ssh.agent_pipe = Some(r"\\.\pipe\private-agent".parse().unwrap());
        ssh.host_key_alias = Some("alias".into());
        assert_eq!(
            quick_connect_address(&ssh).as_deref(),
            Some("ops+pilot@[2001:db8::1]:6792")
        );
        let mut ssh = SshOptions::from_destination("ops@conclav.dev").unwrap();
        assert_eq!(
            quick_connect_address(&ssh).as_deref(),
            Some("ops@conclav.dev:22")
        );
        ssh.user = "ops:private".into();
        assert!(quick_connect_address(&ssh).is_none());
        ssh.user = "ops\r\nnext".into();
        assert!(quick_connect_address(&ssh).is_none());
    }

    #[test]
    fn only_a_directory_for_the_original_account_overrides_the_launch_default() {
        let mut ssh = SshOptions::from_destination("ops@build.test:2200").unwrap();
        ssh.remote_starting_directory = "/default".into();
        let source = Source::Ssh(ssh.clone());
        let launch = SshStartup::new(&ssh, "/srv/team one".into(), String::new()).unwrap();
        let command = SshStartup::new(&ssh, "/tool".into(), "top".into()).unwrap();
        for (startup, expected) in [
            (None, "/default"),
            (Some(&launch), "/srv/team one"),
            (Some(&command), "/default"),
        ] {
            assert_eq!(
                profile_options(&source, startup)
                    .unwrap()
                    .remote_starting_directory,
                expected
            );
        }
        ssh.user = "other".into();
        assert!(profile_options(&Source::Ssh(ssh), Some(&launch)).is_err());
    }
}
