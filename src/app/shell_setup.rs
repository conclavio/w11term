pub use w11term::shell_setup::Setup;
use windows_reactor::MenuItem;

pub(super) fn copy(setup: Setup) -> anyhow::Result<()> {
    w11term::clipboard::write(clipboard_text(setup))
}

pub(super) fn clipboard_text(setup: Setup) -> &'static str {
    setup.script().trim_end()
}

pub(super) fn copied_message(setup: Setup) -> String {
    use w11term::sftp::DotfileShell;
    let (shell, startup) = match setup.shell() {
        DotfileShell::Bash => ("Bash 5.1+", "~/.bashrc"),
        DotfileShell::Zsh => ("Zsh", "~/.zshrc"),
        DotfileShell::Fish => ("Fish", "~/.config/fish/config.fish"),
    };
    let kind = match setup {
        Setup::BashDirectory | Setup::ZshDirectory | Setup::FishDirectory => "Directory setup",
        _ => "Shell integration",
    };
    format!(
        "{kind} copied. Paste at a {shell} prompt and press Enter.\nFor future sessions, add it after your theme in {startup}."
    )
}

pub(super) fn menu_items() -> impl Iterator<Item = MenuItem> {
    let item = |setup| {
        let key = match setup {
            Setup::BashDirectory => "copy-bash-directory",
            Setup::ZshDirectory => "copy-zsh-directory",
            Setup::FishDirectory => "copy-fish-directory",
            Setup::BashIntegration => "copy-bash-integration",
            Setup::ZshIntegration => "copy-zsh-integration",
            Setup::FishIntegration => "copy-fish-integration",
        };
        MenuItem::item(key, setup.label())
    };
    Setup::INTEGRATIONS
        .into_iter()
        .map(item)
        .chain([MenuItem::separator("directory-only")])
        .chain(
            [
                Setup::BashDirectory,
                Setup::ZshDirectory,
                Setup::FishDirectory,
            ]
            .map(item),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_guidance_covers_every_shell_without_claiming_installation() {
        for setup in Setup::ALL {
            let message = copied_message(setup);
            assert!(message.contains(setup.shell().label()));
            assert!(message.contains("copied") && message.contains("press Enter"));
        }
        let bash = copied_message(Setup::BashIntegration);
        assert!(bash.contains("5.1+") && bash.contains("~/.bashrc"));
    }
}
