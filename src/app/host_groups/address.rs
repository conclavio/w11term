use std::net::Ipv6Addr;
use w11term::options::SshOptions;

pub(in crate::app) fn display(user: &str, host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("{user}@[{host}]:{port}")
    } else {
        format!("{user}@{host}:{port}")
    }
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Endpoint {
    pub user: String,
    pub host: String,
    pub port: u16,
}

impl From<&SshOptions> for Endpoint {
    fn from(ssh: &SshOptions) -> Self {
        Self::new(&ssh.user, &ssh.host, ssh.port)
    }
}

impl Endpoint {
    pub(super) fn from_display(endpoint: &str) -> Option<Self> {
        let (user, destination) = endpoint.rsplit_once('@')?;
        let (host, port) = destination.rsplit_once(':')?;
        let port = port.parse().ok()?;
        (!user.is_empty() && !host.is_empty() && host != "[]" && port != 0)
            .then(|| Self::new(user, host, port))
    }

    fn new(user: &str, host: &str, port: u16) -> Self {
        let host = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        let (ip, scope) = host.split_once('%').unwrap_or((host, ""));
        let host = match ip.parse::<Ipv6Addr>() {
            Ok(ip) if !scope.is_empty() => format!("{ip}%{scope}"),
            Ok(ip) => ip.to_string(),
            Err(_) => host.to_ascii_lowercase(),
        };
        Self {
            user: user.to_owned(),
            host,
            port,
        }
    }
}
