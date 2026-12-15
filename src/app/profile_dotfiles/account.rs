//! Resolve startup file settings only against the draft's verified SSH destination.
use super::*;
use crate::app::command_reference::{ToolPane, run_pane_sftp_job};
use w11term::sftp::Operation;

#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    fingerprint: String,
    pane: Option<ToolPane>,
}

impl Account {
    pub(super) fn matches(&self, editor: &Editor) -> bool {
        editor.fingerprint.trim().is_empty() || editor.fingerprint.trim() == self.fingerprint
    }

    pub(super) fn control(
        &self,
        editor: &Editor,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let home = self.pane.is_some() && editor.home.trim().is_empty();
        if !home && !editor.fingerprint.trim().is_empty() {
            return None;
        }
        let offered = self.clone();
        let label = if home {
            "Use connected SSH account"
        } else {
            "Use verified host key"
        };
        Some(KeyedView::new("use-verified-account", StackPanel::new().spacing(4.0).children((
            Button::new()
                .automation_name(label)
                .is_enabled(editor.checking.is_none() && editor.lookup.is_none() && self.matches(editor))
                .on_click(ctx.callback(move |_| Message::ProfileDotfiles(id, Action::UseAccount(offered.clone()))))
                .content(label),
            TextBlock::new()
                .text(if !self.matches(editor) {
                    "The entered host key differs from this connection. Check the server identity before continuing."
                } else if editor.lookup.is_some() { "Reading the SFTP home…" }
                else if home { "Fill the server key and SFTP home from this window's verified SSH session. No files will be changed." }
                else { "Fill the server key from the verified SSH login." })
                .text_wrapping(TextWrapping::Wrap),
        ))))
    }
}

fn home_path(reply: serde_json::Value) -> Result<String, String> {
    let Some([entry]) = reply["entries"].as_array().map(Vec::as_slice) else {
        return Err("Expected one SFTP home directory".into());
    };
    let path = entry["filename"].as_str().unwrap_or_default();
    validate_dotfiles_home(path).map_err(|e| e.to_string())?;
    if path.trim() != path {
        return Err("The SFTP home ends in whitespace".into());
    }
    Ok(path.into())
}

impl TerminalApp {
    pub(super) fn dotfile_account(&self, draft: &ProfileDraft) -> Option<Account> {
        let alias = draft.host_key_alias();
        let mut matched: Option<Account> = None;
        for tab in self.tabs.entries() {
            let Page::Terminal(live) = &tab.value.page else {
                continue;
            };
            if !live.session.is_direct_ssh_shell() {
                continue;
            }
            let Some(generation) = live.session.ssh_connection_generation() else {
                continue;
            };
            let Some(conn) = live.session.ssh_connection_at(generation) else {
                continue;
            };
            if conn.options().host_key_alias != alias
                || conn.options().proxy_jump != draft.proxy_jump
            {
                continue;
            }
            let Ok(fingerprint) = profile_fingerprint(draft, conn.verified_endpoint()) else {
                continue;
            };
            if matched
                .as_ref()
                .is_some_and(|previous| previous.fingerprint != fingerprint)
            {
                return None;
            }
            matched.get_or_insert(Account {
                fingerprint,
                pane: Some(ToolPane {
                    pane: live.session.pane_id,
                    generation,
                }),
            });
        }
        if matched.is_some() {
            return matched;
        }
        let peer = &draft.test.result.as_ref()?.as_ref().ok()?.route.destination;
        if peer.host_key_alias != alias {
            return None;
        }
        let fingerprint = profile_fingerprint(
            draft,
            (&peer.host, &peer.user, peer.port, &peer.key_fingerprint),
        )
        .ok()?;
        Some(Account {
            fingerprint,
            pane: None,
        })
    }

    pub(super) fn use_dotfile_account(
        &mut self,
        id: TabId,
        offered: Account,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let current = self.dotfile_account(draft);
        let input = offered.pane.and_then(|target| {
            self.tabs
                .entries()
                .iter()
                .find_map(|tab| match &tab.value.page {
                    Page::Terminal(live) if live.session.pane_id == target.pane => {
                        Some((target, live.session.input.clone()))
                    }
                    _ => None,
                })
        });
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        let editor = &mut draft.dotfiles;
        if editor.checking.is_some()
            || editor.lookup.is_some()
            || editor.composer.is_some()
            || editor.rollout.is_some()
        {
            return;
        }
        if current.as_ref() != Some(&offered) || !offered.matches(editor) {
            editor.error =
                Some("The verified account changed. Check the destination and try again.".into());
            return;
        }
        editor.error = None;
        editor.issue = None;
        editor.fingerprint.clone_from(&offered.fingerprint);
        let Some((target, input)) = input.filter(|_| editor.home.trim().is_empty()) else {
            return;
        };
        let ticket = Arc::new(());
        editor.lookup = Some(ticket.clone());
        let rejected = Message::ProfileDotfiles(
            id,
            Action::Resolved(
                ticket.clone(),
                offered.clone(),
                Err("Home lookup unavailable".into()),
            ),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = run_pane_sftp_job(
                    input,
                    target,
                    Operation::Realpath { path: ".".into() },
                    Duration::from_secs(12),
                    None,
                )
                .and_then(home_path);
                Message::ProfileDotfiles(id, Action::Resolved(ticket, offered, result))
            },
            rejected,
        );
    }

    pub(super) fn finish_dotfile_account(
        &mut self,
        id: TabId,
        ticket: &Arc<()>,
        offered: &Account,
        result: Result<String, String>,
    ) {
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let current = self.dotfile_account(draft);
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        let editor = &mut draft.dotfiles;
        if editor
            .lookup
            .take_if(|pending| Arc::ptr_eq(pending, ticket))
            .is_none()
        {
            return;
        }
        if current.as_ref() != Some(offered) || !offered.matches(editor) {
            editor.error = Some(
                "The SSH connection changed. Check the account and retry the home lookup.".into(),
            );
            return;
        }
        match result {
            Ok(home) if editor.home.trim().is_empty() => editor.home = home,
            Ok(_) => (),
            Err(error) => {
                editor.error = Some(format!(
                    "Could not read Remote SFTP home. Enter it manually. {error}"
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_one_canonical_absolute_home_only() {
        let resolve = |paths: &[&str]| {
            home_path(
                serde_json::json!({"entries": paths.iter().map(|path| serde_json::json!({"filename":path})).collect::<Vec<_>>()}),
            )
        };
        assert_eq!(resolve(&["/root"]).unwrap(), "/root");
        for bad in [
            &[][..],
            &["."],
            &["/tmp/../home"],
            &["/home "],
            &["/root", "/home"],
        ] {
            assert!(resolve(bad).is_err());
        }
    }

    #[test]
    fn never_replace_a_different_user_entered_host_key() {
        let account = Account {
            fingerprint: "key-A".into(),
            pane: None,
        };
        let mut editor = Editor::default();
        assert!(account.matches(&editor));
        editor.fingerprint = "key-B".into();
        assert!(!account.matches(&editor));
    }
}
