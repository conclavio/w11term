use super::{JumpHost, MAX_JUMPS, SshOptions, ssh_destination::parse_port};
use anyhow::{Context, Result, ensure};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

const MAX_COMMAND_BYTES: usize = 4096;
const LOGIN_ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'.')
    .remove(b'-')
    .remove(b'_')
    .remove(b'~');

/// Connection fields from a pasted OpenSSH invocation.
pub struct SshCommand {
    pub destination: String,
    pub identity: Option<String>,
    pub proxy_jump: Vec<JumpHost>,
}

impl SshCommand {
    pub fn recognizes(input: &str) -> bool {
        input.split_whitespace().next().is_some_and(program)
    }

    pub fn parse(input: &str) -> Result<Self> {
        ensure!(
            input.len() <= MAX_COMMAND_BYTES,
            "The SSH command is too long"
        );
        ensure!(
            input.chars().all(
                |ch| ch == '\t' || (!ch.is_control() && !matches!(ch, '\u{2028}' | '\u{2029}'))
            ),
            "Enter a single-line SSH command"
        );
        let mut words = command_words(input)?.into_iter();
        ensure!(
            words.next().as_deref().is_some_and(program),
            "Start the command with ssh or ssh.exe"
        );
        let mut destination = None;
        let mut identity = None;
        let mut proxy_jump = Vec::new();
        let mut user = None;
        let mut port = None;
        while let Some(word) = words.next() {
            if let Some(flag) = word.strip_prefix('-') {
                let [letter @ (b'p' | b'l' | b'i' | b'o' | b'J'), ..] = flag.as_bytes() else {
                    anyhow::bail!(
                        "Supported SSH options are -p, -l, -i, -J, -o IdentityFile and -o ProxyJump"
                    );
                };
                let value = if flag.len() == 1 {
                    words.next().context("The SSH option needs a value")?
                } else {
                    flag[1..].to_owned()
                };
                ensure!(!value.starts_with('-'), "The SSH option needs a value");
                let (option, value) = if *letter == b'o' {
                    let (name, parameter) = value
                        .split_once('=')
                        .context("Use -o IdentityFile=path or -o ProxyJump=user@host")?;
                    let option = if name.eq_ignore_ascii_case("ProxyJump") {
                        b'J'
                    } else {
                        ensure!(
                            name.eq_ignore_ascii_case("IdentityFile"),
                            "Use IdentityFile or ProxyJump after -o"
                        );
                        ensure!(
                            !parameter.eq_ignore_ascii_case("none"),
                            "Choose authentication in the form for IdentityFile=none"
                        );
                        b'i'
                    };
                    (option, parameter.to_owned())
                } else {
                    (*letter, value)
                };
                match option {
                    b'p' => {
                        ensure!(port.is_none(), "Specify the SSH port only once");
                        port = Some(parse_port(&value)?);
                    }
                    b'l' => {
                        ensure!(user.is_none(), "Specify the SSH username only once");
                        ensure!(
                            !value.contains([':', '/', '?', '#']),
                            "Enter a valid SSH username"
                        );
                        user = Some(value);
                    }
                    b'J' => {
                        ensure!(
                            proxy_jump.is_empty(),
                            "Specify the SSH jump route only once"
                        );
                        for address in value.split(',') {
                            ensure!(
                                proxy_jump.len() < MAX_JUMPS,
                                "Use at most {MAX_JUMPS} SSH jump hosts"
                            );
                            ensure!(
                                !address.contains("://") && !address.contains(char::is_whitespace),
                                "Use explicit user@host or user@host:port jump addresses"
                            );
                            let hop = SshOptions::from_destination(address).with_context(|| {
                                format!(
                                    "Check jump host {}. Enter user@host or user@host:port",
                                    proxy_jump.len() + 1
                                )
                            })?;
                            proxy_jump.push(hop.jump_endpoint());
                        }
                    }
                    b'i' => {
                        ensure!(identity.is_none(), "Specify one private key file");
                        ensure!(
                            !value.trim().is_empty() && !value.chars().any(char::is_control),
                            "Enter a literal private key file path"
                        );
                        identity = Some(value);
                    }
                    _ => unreachable!(),
                }
            } else {
                ensure!(
                    destination.is_none(),
                    "Enter one SSH destination and omit the remote command"
                );
                destination = Some(word);
            }
        }
        let destination = destination.context("Enter an SSH destination")?;
        let resolved = SshOptions::destination_with(&destination, user.as_deref(), port)?;
        let destination = if user.is_some() || port.is_some() {
            formatted_destination(&resolved, destination.contains("://"))
        } else {
            destination
        };
        Ok(Self {
            destination,
            identity,
            proxy_jump,
        })
    }
}

fn program(name: &str) -> bool {
    name.eq_ignore_ascii_case("ssh") || name.eq_ignore_ascii_case("ssh.exe")
}

fn formatted_destination(ssh: &SshOptions, uri: bool) -> String {
    let host = if uri {
        ssh.host.replace('%', "%25")
    } else {
        ssh.host.clone()
    };
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    if uri {
        let login = utf8_percent_encode(&ssh.user, LOGIN_ESCAPE);
        format!("ssh://{login}@{host}:{}", ssh.port)
    } else {
        format!("{}@{host}:{}", ssh.user, ssh.port)
    }
}

// Single and double quotes group literal text, including Windows paths with
// backslashes. Treat shell syntax as text inside quotes and reject it outside.
fn command_words(input: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut word = None::<String>;
    let mut quote = None;
    for ch in input.chars() {
        if let Some(end) = quote {
            if ch == end {
                quote = None;
            } else {
                word.get_or_insert_with(String::new).push(ch);
            }
        } else if matches!(ch, '\'' | '"') {
            word.get_or_insert_with(String::new);
            quote = Some(ch);
        } else if ch.is_whitespace() {
            words.extend(word.take());
        } else {
            ensure!(
                !matches!(ch, ';' | '&' | '|' | '<' | '>' | '$' | '\u{60}' | '(' | ')'),
                "Use literal SSH arguments and quote paths containing special characters"
            );
            word.get_or_insert_with(String::new).push(ch);
        }
    }
    ensure!(quote.is_none(), "Close the quote in the SSH command");
    words.extend(word);
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_literal_identity_paths_and_a_port_or_login_option() {
        for (command, address, identity) in [
            (
                r#"ssh -o IdentityFile="C:\Work Keys\deploy" play@example.org:6792"#,
                "play@example.org:6792",
                Some(r"C:\Work Keys\deploy"),
            ),
            (
                r"SSH.EXE -i 'C:\Keys & Tools\host' -l play host -p6792",
                "play@host:6792",
                Some(r"C:\Keys & Tools\host"),
            ),
            (
                "ssh -p 2222 ssh://acct%40realm@[fe80::1%2512]",
                "ssh://acct%40realm@[fe80::1%2512]:2222",
                None,
            ),
            ("ssh play@host", "play@host", None),
        ] {
            let parsed = SshCommand::parse(command).unwrap();
            assert_eq!(parsed.destination, address);
            assert_eq!(parsed.identity.as_deref(), identity);
            SshOptions::from_destination(&parsed.destination).unwrap();
        }
        assert!(SshCommand::recognizes("  ssh -i key user@host"));
        assert!(!SshCommand::recognizes("ssh@host"));
    }

    #[test]
    fn pasted_jump_route_preserves_each_login_separately_from_destination_auth() {
        for flag in ["-J ", "-J", "-o ProxyJump=", "-oproxyjump="] {
            let command = SshCommand::parse(&format!(
                "ssh {flag}ops@edge:2201,dev@[2001:db8::1] -i key -p 2222 pilot@game"
            ))
            .unwrap();
            assert_eq!(command.destination, "pilot@game:2222");
            assert_eq!(command.identity.as_deref(), Some("key"));
            let [first, second] = command.proxy_jump.as_slice() else {
                panic!()
            };
            assert_eq!(
                (&*first.user, &*first.host, first.port),
                ("ops", "edge", 2201)
            );
            assert_eq!(
                (&*second.user, &*second.host, second.port),
                ("dev", "2001:db8::1", 22)
            );
            assert!(
                command
                    .proxy_jump
                    .iter()
                    .all(|hop| matches!(hop.authentication, super::super::Authentication::Agent))
            );
        }
        for count in [MAX_JUMPS, MAX_JUMPS + 1] {
            let route = vec!["ops@jump"; count].join(",");
            assert_eq!(
                SshCommand::parse(&format!("ssh -J {route} ops@dest")).is_ok(),
                count == MAX_JUMPS
            );
        }
    }

    #[test]
    fn refuses_unsupported_ambiguous_and_incomplete_commands() {
        for command in [
            "ssh",
            "ssh host",
            "ssh -p 0 user@host",
            "ssh -p 22 user@host:2222",
            "ssh -l different user@host",
            "ssh -i A -o IdentityFile=B user@host",
            "ssh -i '' user@host",
            "ssh -i 'key\tpath' user@host",
            "ssh -p -i key user@host",
            "ssh -o ConnectTimeout=5 user@host",
            "ssh -J alias user@host",
            "ssh -J ops@edge, user@host",
            "ssh -J ops@edge -o ProxyJump=dev@b user@host",
            "ssh -J ops:password@edge user@host",
            "ssh -J ops@edge:0 user@host",
            "ssh -J ops@edge user@host uptime",
            "ssh -o ProxyCommand=exec user@host",
            "ssh -o IdentityFile=none user@host",
            "ssh -v user@host",
            "ssh user@host uptime",
            "ssh user@host; uptime",
            "ssh user@host\nuptime",
            "ssh -i 'unfinished user@host",
        ] {
            assert!(SshCommand::parse(command).is_err(), "{command}");
        }
    }
}
