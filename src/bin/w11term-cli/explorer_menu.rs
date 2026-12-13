use anyhow::{Result, bail};
use std::{io::Write, process::ExitCode};
use w11term::explorer_menu::{self, Action};

pub(super) const HELP: &str = "w11term-cli explorer-menu [status|install|remove]\n    Manage Open w11term here in File Explorer for the current Windows user.";

fn parse(args: &[String]) -> Result<Action> {
    match args {
        [] => Ok(Action::Status),
        [action] if action == "status" => Ok(Action::Status),
        [action] if action == "install" => Ok(Action::Install),
        [action] if action == "remove" => Ok(Action::Remove),
        _ => bail!("{HELP}"),
    }
}

pub(super) fn run(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let status = explorer_menu::run(parse(args)?)?;
    super::offline::write_reply(stdout, status)?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_menu_requires_an_explicit_single_action_to_write() {
        assert_eq!(parse(&[]).unwrap(), Action::Status);
        for (arg, expected) in [
            ("status", Action::Status),
            ("install", Action::Install),
            ("remove", Action::Remove),
        ] {
            assert_eq!(parse(&[arg.into()]).unwrap(), expected);
            assert!(parse(&[arg.into(), "install".into()]).is_err());
        }
        assert!(parse(&["--pid".into(), "1".into()]).is_err());
        assert!(parse(&["enable".into()]).is_err());
    }
}
