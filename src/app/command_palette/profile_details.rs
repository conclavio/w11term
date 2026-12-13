use super::*;
use pane_picker::ProfileDetails;
use w11term::diagnostic_text::approval_text_preview;

// Keep this an allowlist. Authentication options can contain paths, agent
// selectors and vault references, and command lines can carry credentials.
fn method(auth: &Authentication) -> &'static str {
    match auth {
        Authentication::Agent => "SSH agent",
        Authentication::AgentKey { .. } => "Specific agent key",
        Authentication::AgentCertificate { .. } => "SSH agent with certificate",
        Authentication::Identity {
            certificate: Some(_),
            ..
        } => "Key file with certificate",
        Authentication::Identity { .. } => "Key file",
        Authentication::Password => "Password",
        Authentication::WindowsVault { .. } => "Windows vault password",
        Authentication::KeyboardInteractive => "Keyboard-interactive",
        Authentication::None => "No authentication",
    }
}

fn endpoint(user: &str, host: &str, port: u16, auth: &Authentication, pinned: bool) -> String {
    let user = if user.contains(':') { "[hidden]" } else { user };
    let address = host_groups::ssh_address(user, host, port);
    let trust = if pinned {
        "Pinned host key"
    } else {
        "Known hosts"
    };
    format!(
        "{} · {} · {trust}",
        approval_text_preview(&address, 320),
        method(auth)
    )
}

fn summary(catalog: &Profiles, name: &str, address: Option<&str>) -> Option<Vec<String>> {
    let mut lines = Vec::new();
    if let Some(address) = address {
        let ssh = catalog.profiles.get(name)?;
        if profile_query::address(ssh) != address {
            return None;
        }
        lines.push(format!(
            "Destination   {}",
            endpoint(
                &ssh.user,
                &ssh.host,
                ssh.port,
                &ssh.authentication,
                ssh.host_key.is_some()
            )
        ));
        for (i, hop) in ssh.proxy_jump.iter().enumerate() {
            lines.push(format!(
                "Jump {}   {}",
                i + 1,
                endpoint(
                    &hop.user,
                    &hop.host,
                    hop.port,
                    &hop.authentication,
                    hop.host_key.is_some()
                )
            ));
        }
        let mut features = vec![ssh.terminal_type.as_str(), ssh.color_scheme.label()];
        if ssh.durable {
            features.push("Durable session");
        }
        if ssh.dotfiles.is_some() {
            features.push("Dotfiles");
        }
        if ssh.tool_bundle.is_some() {
            features.push("Tool bundle");
        }
        lines.push(features.join(" · "));
    } else {
        let local = catalog.local.get(name)?;
        let file = local.executable.file_name()?.to_string_lossy();
        lines.push(format!(
            "Local shell   {}",
            approval_text_preview(&file, 120)
        ));
        if let Some(distribution) = local.wsl_distribution() {
            lines.push(format!(
                "WSL   {}",
                approval_text_preview(distribution, 120)
            ));
        }
        if local.powershell_integration {
            lines.push("PowerShell integration".into());
        }
        lines.push(local.color_scheme.label().into());
    }
    Some(lines)
}

pub(super) fn view(
    app: &TerminalApp,
    ctx: &ViewContext<TerminalApp>,
    row: Option<&Row>,
    details: &ProfileDetails,
    height: f64,
) -> View {
    let (Some(picker), Some(row)) = (&app.picker, row) else {
        return View::empty();
    };
    let CommandId::LaunchProfile(_, name, address) = &row.id else {
        return View::empty();
    };
    let Some(lines) = summary(&app.catalog, name, address.as_deref()) else {
        return View::empty();
    };
    let label = if matches!(details, ProfileDetails::Changed(previous) if previous == name) {
        "Profile changed · Review before opening"
    } else {
        "Profile details"
    };
    let heading = format!("{label} · {}", approval_text_preview(name, 120));
    let pinned = app.catalog.pinned_profiles.contains(name);
    let (action, glyph) = profile_pin_action(name, pinned);
    let test = if address.is_some() {
        title_tools::button("Test saved SSH connection")
            .grid_column(1)
            .vertical_alignment(VerticalAlignment::Top)
            .width(32.0)
            .height(32.0)
            .is_enabled(row.enabled && app.profile_error.is_none())
            .on_click(picker.test_profile_callback(ctx, row.id.clone()))
            .content(FontIcon::new().glyph("\u{e968}"))
            .tooltip_with(title_tools::below(
                "Test saved SSH connection in the editor · F5",
            ))
    } else {
        View::empty()
    };
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
        .children((
            guide_lines(height, &heading, lines.iter().map(String::as_str)),
            test,
            title_tools::button(&action)
                .grid_column(2)
                .vertical_alignment(VerticalAlignment::Top)
                .width(32.0)
                .height(32.0)
                .is_enabled(row.enabled && app.profile_error.is_none())
                .on_click(picker.profile_pin_callback(ctx, row.id.clone(), pinned))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(format!("{action} · F6"))),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_lists_the_ordered_route_without_credential_fields() {
        let mut catalog = Profiles::default();
        let mut ssh = SshOptions::from_destination("ops@[2001:db8::2]:2200").unwrap();
        ssh.authentication = Authentication::identity("secret.key", Some("secret.pub".into()));
        ssh.host_key = Some("secret-pin".into());
        ssh.remote_starting_directory = "/secret".into();
        let mut first = SshOptions::from_destination("hop@entry:22").unwrap();
        first.authentication = Authentication::agent_certificate("secret.cert", None);
        let mut second = SshOptions::from_destination("admin@edge:2222").unwrap();
        second.user = "admin:secret".into();
        second.authentication = Authentication::Password;
        ssh.proxy_jump = vec![first.jump_endpoint(), second.jump_endpoint()];
        let address = profile_query::address(&ssh);
        catalog.profiles.insert("Ops".into(), ssh);
        let lines = summary(&catalog, "Ops", Some(&address)).unwrap();
        assert_eq!(
            lines[0],
            "Destination   ops@[2001:db8::2]:2200 · Key file with certificate · Pinned host key"
        );
        assert_eq!(
            lines[1],
            "Jump 1   hop@entry:22 · SSH agent with certificate · Known hosts"
        );
        assert_eq!(
            lines[2],
            "Jump 2   [hidden]@edge:2222 · Password · Known hosts"
        );
        assert!(!lines.join(" ").contains("secret"));
        assert!(summary(&catalog, "Ops", Some("ops@other:22")).is_none());
        assert!(summary(&catalog, "Ops", None).is_none());
    }

    #[test]
    fn local_preview_omits_paths_arguments_and_working_directory() {
        let mut catalog = Profiles::default();
        let local: LocalOptions = serde_json::from_value(serde_json::json!({
            "executable":"C:/secret/pwsh.exe", "args":["-Command","secret"], "cwd":"C:/secret"
        }))
        .unwrap();
        catalog.local.insert("Shell".into(), local);
        let lines = summary(&catalog, "Shell", None).unwrap();
        assert_eq!(lines[0], "Local shell   pwsh.exe");
        assert!(!lines.join(" ").contains("secret"));
        assert!(summary(&catalog, "Shell", Some("user@host:22")).is_none());
    }
}
