//! Ask NSS for the account default, independently of the interactive shell.
use super::{DEADLINE, Target, triage};
use crate::sftp::DotfileShell;
use anyhow::{Result, anyhow, bail};
use tokio::{sync::oneshot, time};

// Keep the passwd record on the server. Split only on colons with globbing
// disabled. The sentinel preserves an empty final field in the NSS record.
const PROBE: &str = include_str!("login_shell.sh");

fn command() -> String {
    // csh and tcsh reject literal newlines inside quotes and can expand
    // history even in quoted text. Keep this probe one line and free of '!'.
    let script = PROBE.lines().map(str::trim).collect::<Vec<_>>().join(" ");
    format!("/bin/sh -c {} w11term-login-shell", triage::quote(&script))
}

fn parse(output: &[u8]) -> Result<Option<DotfileShell>> {
    match output {
        b"w11term-login-shell-v1\tbash\n" => Ok(Some(DotfileShell::Bash)),
        b"w11term-login-shell-v1\tzsh\n" => Ok(Some(DotfileShell::Zsh)),
        b"w11term-login-shell-v1\tfish\n" => Ok(Some(DotfileShell::Fish)),
        b"w11term-login-shell-v1\tunsupported\n" => Ok(None),
        _ => bail!("Unexpected SSH login shell reply"),
    }
}

impl Target {
    /// An explicit hint for SSH setup. A nested shell or a custom startup
    /// command may differ from the configured login shell.
    pub fn login_shell_blocking(
        &self,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Option<DotfileShell>> {
        crate::ssh::NETWORK.block_on(async {
            // Include the wait for the health channel in the same wall-clock
            // budget. read_on_connection also watches the original pane lease.
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("SSH login shell check canceled"),
                _ = time::sleep(DEADLINE) => bail!("SSH login shell check timed out"),
                reply = self.read_on_connection("SSH login shell check", command(), DEADLINE, 64, false) => {
                    // Never forward remote diagnostics or account data to the editor.
                    let output = reply.map_err(|_| anyhow!("Could not check the SSH login shell"))?;
                    parse(&output)
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_passes_a_single_script_and_uses_only_the_effective_uid() {
        let command = command();
        assert!(!command.contains(['\r', '\n', '!']));
        assert_eq!(command.matches('\'').count(), 2);
        let args = shlex::split(&command).unwrap();
        assert_eq!(args.len(), 4);
        assert_eq!(&args[..2], ["/bin/sh", "-c"]);
        assert_eq!(args[3], "w11term-login-shell");
        assert!(args[2].contains("uid=$(id -u)"));
        assert!(args[2].contains(r#"getent passwd "$uid""#));
        assert!(!PROBE.contains("$SHELL"));
        assert!(!PROBE.contains("$USER"));
    }

    #[test]
    fn only_the_supported_shells_produce_a_hint() {
        for shell in DotfileShell::ALL {
            let name = shell.name();
            assert!(PROBE.contains(&format!("/*/{name}) shell={name} ;;")));
            let response = format!("w11term-login-shell-v1\t{name}\n");
            assert_eq!(parse(response.as_bytes()).unwrap(), Some(shell));
        }
        assert_eq!(
            parse(b"w11term-login-shell-v1\tunsupported\n").unwrap(),
            None
        );
    }

    #[test]
    fn rejects_noise_truncation_and_account_data_without_echoing_it() {
        for response in [
            "",
            "w11term-login-shell-v1\tbash",
            "w11term-login-shell-v1\t/bin/bash\n",
            "w11term-login-shell-v1\tsh\n",
            "w11term-login-shell-v2\tbash\n",
            "notice\nw11term-login-shell-v1\tbash\n",
            "w11term-login-shell-v1\tbash\nw11term-login-shell-v1\tfish\n",
            "user:x:123:123:name:/home/user:/bin/bash\n",
        ] {
            assert_eq!(
                parse(response.as_bytes()).unwrap_err().to_string(),
                "Unexpected SSH login shell reply"
            );
        }
    }
}
