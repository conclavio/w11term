use super::*;
use w11term::{
    diagnostic_text::{approval_text, ssh_endpoint},
    options::SshCommand,
};

struct Destination {
    host: String,
    user: String,
    port: u16,
    identity: Option<String>,
}

impl Destination {
    fn parse(input: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(input.len() <= 4096, "The SSH destination is too long");
        let (address, identity) = if SshCommand::recognizes(input) {
            let command = SshCommand::parse(input)?;
            (
                SshOptions::from_destination(&command.destination)?,
                command.identity,
            )
        } else {
            (SshOptions::from_destination(input)?, None)
        };
        Ok(Self {
            host: address.host,
            user: address.user,
            port: address.port,
            identity,
        })
    }

    fn summary(&self) -> String {
        let endpoint = ssh_endpoint(&self.user, &self.host, self.port);
        let mut text = format!("Use {}?", approval_text(&endpoint));
        if let Some(identity) = &self.identity {
            text.push_str(&format!("\nPrivate key · {}", approval_text(identity)));
        }
        text
    }
}

impl ProfileDraft {
    pub(super) fn has_pasted_destination(&self) -> bool {
        if !matches!(self.origin, DraftOrigin::New) {
            return false;
        }
        let input = self.host.trim();
        // Both "ssh" and "ssh.exe" can also be literal host names.
        input.contains('@')
            || input.contains("://")
            || (input.contains(char::is_whitespace) && SshCommand::recognizes(input))
    }

    pub(in crate::app) fn fill_destination(&mut self, reviewed: &str) {
        if self.host != reviewed || self.busy_reason().is_some() || !self.has_pasted_destination() {
            return;
        }
        let Ok(destination) = Destination::parse(reviewed) else {
            return;
        };
        self.host = destination.host;
        self.user = destination.user;
        self.port = destination.port.to_string();
        if let Some(path) = destination.identity {
            self.authentication = PRIVATE_KEY_AUTH;
            self.identity = path;
            self.certificate.clear();
        }
        self.saved = false;
        self.clear_feedback();
    }
}

impl Form<'_> {
    pub(super) fn review_destination(&self) -> View {
        let Self { id, context, draft } = *self;
        let label = TextBlock::new().text_wrapping(TextWrapping::Wrap);
        let review = match Destination::parse(&draft.host) {
            Ok(destination) => destination.summary(),
            Err(error) => {
                return label
                    .text(format!("{error:#}"))
                    .foreground(Color::rgb(255, 160, 150))
                    .into();
            }
        };
        let reviewed = draft.host.clone();
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                ScrollViewer::new()
                    .max_height(96.0)
                    .content(label.text(review)),
                Button::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .on_click(
                        context.callback(move |_| {
                            Message::FillProfileDestination(id, reviewed.clone())
                        }),
                    )
                    .content("Fill fields"),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_review_keeps_unrelated_fields_and_does_not_replace_authentication() {
        let input = "ssh://acct%2Bpilot@[2001:db8::1]:6792/";
        let mut draft = ProfileDraft {
            host: input.into(),
            name: "Game".into(),
            identity: "keys/game".into(),
            authentication: PRIVATE_KEY_AUTH,
            ..Default::default()
        };
        assert_eq!(
            Destination::parse(input).unwrap().summary(),
            "Use acct+pilot@[2001:db8::1]:6792?"
        );
        assert!(draft.ssh_options().is_err());
        draft.fill_destination(input);
        let login = draft.ssh_options().unwrap();
        assert_eq!(login.user, "acct+pilot");
        assert_eq!(login.host, "2001:db8::1");
        assert_eq!(login.port, 6792);
        assert_eq!(draft.name, "Game");
        assert_eq!(draft.authentication, PRIVATE_KEY_AUTH);
        assert_eq!(draft.identity, "keys/game");
    }

    #[test]
    fn command_review_checks_the_current_input_and_replaces_an_old_certificate_with_the_new_key() {
        let input = r#"ssh -p2222 -i "C:\Test Keys\id" -l ops build"#;
        let mut draft = ProfileDraft {
            host: input.into(),
            certificate: "old.pub".into(),
            ..Default::default()
        };
        draft.fill_destination("ops@other.example");
        assert_eq!(draft.host, input);
        draft.generating = true;
        draft.fill_destination(input);
        assert_eq!(draft.host, input);
        draft.generating = false;
        draft.fill_destination(input);
        assert_eq!(draft.host, "build");
        assert_eq!(draft.user, "ops");
        assert_eq!(draft.port, "2222");
        assert_eq!(draft.authentication, PRIVATE_KEY_AUTH);
        assert_eq!(draft.identity, r"C:\Test Keys\id");
        assert!(draft.certificate.is_empty());
    }

    #[test]
    fn ordinary_hosts_stay_editable_and_invalid_pastes_never_reach_a_connection() {
        let mut draft = ProfileDraft {
            user: "original".into(),
            ..Default::default()
        };
        for host in ["ssh", "ssh.exe", "conclav.io", "fe80::1%12", "[::1]"] {
            draft.host = host.to_owned();
            assert!(draft.save_blocker().is_none());
        }
        for input in [
            "ssh user@host uptime",
            "ssh://user:pw@host",
            "ssh -p 0 u@h",
            "user@host:99999",
        ] {
            draft.host = input.into();
            assert!(draft.has_pasted_destination());
            assert!(Destination::parse(input).is_err());
            draft.fill_destination(input);
            assert_eq!(draft.host, input);
            assert_eq!(draft.user, "original");
            assert!(draft.save_blocker().is_some());
        }
    }
}
