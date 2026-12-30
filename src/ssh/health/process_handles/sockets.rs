use super::ProcessHandle;
use anyhow::{Context, Result, ensure};
use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    num::NonZeroU64,
    str,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SocketDetails {
    pub protocol: &'static str,
    pub local: SocketAddr,
    pub peer: Option<SocketAddr>,
    pub state: Option<&'static str>,
}

impl SocketDetails {
    pub fn packet_filter(self) -> Option<String> {
        let protocol = match self.protocol {
            "TCP" => "tcp",
            "UDP" => "udp",
            _ => return None,
        };
        let local = unmapped(self.local);
        if local.ip().is_unspecified() || local.port() == 0 {
            return None;
        }
        let family = if local.is_ipv6() { "ip6" } else { "ip" };
        if self.state == Some("Listening") {
            if protocol != "tcp"
                || self.peer.is_some()
                || local.ip().is_multicast()
                || matches!(local.ip(), IpAddr::V4(ip) if ip.is_broadcast())
            {
                return None;
            }
            // Keep the address and port on the same side of each packet.
            // A separate "host A and port P" would also match a peer's port P.
            let addr = local.ip();
            let port = local.port();
            return Some(format!(
                "{family} and tcp and ((src host {addr} and src port {port}) or (dst host {addr} and dst port {port}))"
            ));
        }
        let peer = unmapped(self.peer?);
        if local.is_ipv6() != peer.is_ipv6() || peer.ip().is_unspecified() || peer.port() == 0 {
            return None;
        }
        let direction = |source: SocketAddr, destination: SocketAddr| {
            format!(
                "src host {} and src port {} and dst host {} and dst port {}",
                source.ip(),
                source.port(),
                destination.ip(),
                destination.port()
            )
        };
        Some(format!(
            "{family} and {protocol} and (({}) or ({}))",
            direction(local, peer),
            direction(peer, local),
        ))
    }
}

fn unmapped(address: SocketAddr) -> SocketAddr {
    SocketAddr::new(address.ip().to_canonical(), address.port())
}

#[derive(Clone, Copy)]
enum ByteOrder {
    Little,
    Big,
}

pub(super) fn attach<'a>(
    mut fields: impl Iterator<Item = &'a [u8]>,
    entries: &mut [ProcessHandle],
) -> Result<(bool, Option<NonZeroU64>)> {
    let order = match fields.next() {
        Some(b"little") => Some(ByteOrder::Little),
        Some(b"big") => Some(ByteOrder::Big),
        Some(b"none") => None,
        _ => anyhow::bail!("Invalid socket address byte order"),
    };
    let namespace = match fields.next().context("Missing capture network namespace")? {
        b"" => None,
        value => {
            ensure!(
                order.is_some(),
                "Capture namespace requires socket address data"
            );
            Some(
                str::from_utf8(value)?
                    .parse()
                    .context("Invalid capture network namespace")?,
            )
        }
    };
    let known: HashSet<_> = entries.iter().filter_map(socket_inode).collect();
    let mut sockets = HashMap::new();
    loop {
        let row = fields.next().context("Missing socket snapshot end")?;
        if row == b"end" {
            break;
        }
        let order = order.context("Unexpected socket row without byte order")?;
        let (inode, socket) = parse_row(str::from_utf8(row)?, order)?;
        ensure!(
            known.contains(&inode),
            "Socket inode has no matching descriptor"
        );
        ensure!(
            sockets.insert(inode, socket).is_none(),
            "Duplicate socket inode"
        );
    }
    let limited = super::scope(fields.next())?;
    ensure!(
        fields.next().is_none(),
        "Unexpected data after socket snapshot"
    );
    for entry in entries {
        entry.socket = socket_inode(entry).and_then(|inode| sockets.get(&inode).copied());
    }
    Ok((limited, namespace))
}

fn socket_inode(handle: &ProcessHandle) -> Option<u64> {
    let target = handle
        .target
        .strip_prefix(b"socket:[")?
        .strip_suffix(b"]")?;
    let inode = str::from_utf8(target).ok()?.parse().ok()?;
    (inode != 0 && handle.inode.is_none_or(|observed| observed == inode)).then_some(inode)
}

fn parse_row(row: &str, order: ByteOrder) -> Result<(u64, SocketDetails)> {
    let mut parts = row.split('|');
    let [
        Some(family),
        Some(inode),
        Some(local),
        Some(peer),
        Some(state),
        None,
    ] = std::array::from_fn(|_| parts.next())
    else {
        anyhow::bail!("Invalid socket endpoint row");
    };
    let (protocol, ipv6) = match family {
        "tcp" => ("TCP", false),
        "tcp6" => ("TCP", true),
        "udp" => ("UDP", false),
        "udp6" => ("UDP", true),
        _ => anyhow::bail!("Invalid socket protocol"),
    };
    let local = address(local, ipv6, order)?;
    let peer = address(peer, ipv6, order)?;
    let state = u8::from_str_radix(state, 16).context("Invalid socket state")?;
    Ok((
        inode.parse().context("Invalid socket inode")?,
        SocketDetails {
            protocol,
            local,
            peer: (!peer.ip().is_unspecified() || peer.port() != 0).then_some(peer),
            state: (protocol == "TCP").then(|| tcp_state(state)),
        },
    ))
}

fn address(field: &str, ipv6: bool, order: ByteOrder) -> Result<SocketAddr> {
    let (host, port) = field.split_once(':').context("Missing socket port")?;
    let port = u16::from_str_radix(port, 16).context("Invalid socket port")?;
    let ip = if ipv6 {
        ensure!(host.len() == 32, "Invalid IPv6 socket address");
        let mut address = [0; 16];
        let (encoded_words, _) = host.as_bytes().as_chunks::<8>();
        let (address_words, _) = address.as_chunks_mut::<4>();
        for (target, word) in address_words.iter_mut().zip(encoded_words) {
            *target = word_bytes(str::from_utf8(word)?, order)?;
        }
        IpAddr::from(address)
    } else {
        ensure!(host.len() == 8, "Invalid IPv4 socket address");
        IpAddr::from(word_bytes(host, order)?)
    };
    Ok(SocketAddr::new(ip, port))
}

fn word_bytes(hex: &str, order: ByteOrder) -> Result<[u8; 4]> {
    let word = u32::from_str_radix(hex, 16).context("Invalid socket address")?;
    Ok(match order {
        ByteOrder::Little => word.to_le_bytes(),
        ByteOrder::Big => word.to_be_bytes(),
    })
}

pub(super) fn tcp_state(state: u8) -> &'static str {
    match state {
        1 => "Established",
        2 => "SYN sent",
        3 | 12 => "SYN received",
        4 => "FIN wait 1",
        5 => "FIN wait 2",
        6 => "Time wait",
        7 => "Closed",
        8 => "Close wait",
        9 => "Last ACK",
        10 => "Listening",
        11 => "Closing",
        13 => "Bound",
        _ => "Unknown state",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_ipv4_ipv6_and_wildcard_peers() -> Result<()> {
        let (_, tcp) = parse_row("tcp|9|0100007F:01BB|010200C0:F01A|01", ByteOrder::Little)?;
        assert_eq!(tcp.local.to_string(), "127.0.0.1:443");
        assert_eq!(tcp.peer.unwrap().to_string(), "192.0.2.1:61466");
        assert_eq!(tcp.state, Some("Established"));
        let (_, listening) = parse_row(
            "tcp6|3|00000000000000000000000001000000:0050|00000000000000000000000000000000:0000|0A",
            ByteOrder::Little,
        )?;
        assert_eq!(listening.local.to_string(), "[::1]:80");
        assert!(listening.peer.is_none());
        assert_eq!(listening.state, Some("Listening"));
        let (_, udp) = parse_row(
            "udp6|4|20010DB8000000000000000000000001:0035|20010DB8000000000000000000000002:2261|01",
            ByteOrder::Big,
        )?;
        assert_eq!(udp.local.to_string(), "[2001:db8::1]:53");
        assert_eq!(udp.peer.unwrap().to_string(), "[2001:db8::2]:8801");
        assert!(udp.state.is_none());
        assert!(parse_row("tcp|1|00:03|00000000:0|01", ByteOrder::Big).is_err());
        Ok(())
    }

    #[test]
    fn listening_filters_pair_each_direction_and_require_a_specific_tcp_address() {
        let listener = SocketDetails {
            protocol: "TCP",
            local: "[::ffff:127.0.0.1]:8443".parse().unwrap(),
            peer: None,
            state: Some("Listening"),
        };
        assert_eq!(
            listener.packet_filter().unwrap(),
            "ip and tcp and ((src host 127.0.0.1 and src port 8443) or (dst host 127.0.0.1 and dst port 8443))"
        );
        let bound = |local: &str| SocketDetails {
            local: local.parse().unwrap(),
            ..listener
        };
        assert_eq!(
            bound("[::1]:80").packet_filter().unwrap(),
            "ip6 and tcp and ((src host ::1 and src port 80) or (dst host ::1 and dst port 80))"
        );
        for local in [
            "0.0.0.0:80",
            "[::]:80",
            "[::ffff:0.0.0.0]:80",
            "127.0.0.1:0",
            "[ff02::1]:80",
            "255.255.255.255:80",
        ] {
            assert!(bound(local).packet_filter().is_none(), "{local}");
        }
        assert!(
            SocketDetails {
                protocol: "UDP",
                state: None,
                ..listener
            }
            .packet_filter()
            .is_none()
        );
        assert!(
            SocketDetails {
                peer: Some("192.0.2.1:80".parse().unwrap()),
                ..listener
            }
            .packet_filter()
            .is_none()
        );
    }

    #[test]
    fn filters_pin_the_two_endpoint_pairs_and_normalize_mapped_ipv4() {
        let socket = SocketDetails {
            protocol: "TCP",
            local: "[::ffff:127.0.0.1]:8080".parse().unwrap(),
            peer: Some("[::ffff:192.0.2.1]:49153".parse().unwrap()),
            state: Some("Established"),
        };
        assert_eq!(
            socket.packet_filter().unwrap(),
            "ip and tcp and ((src host 127.0.0.1 and src port 8080 and dst host 192.0.2.1 and dst port 49153) or (src host 192.0.2.1 and src port 49153 and dst host 127.0.0.1 and dst port 8080))"
        );
        let udp = SocketDetails {
            protocol: "UDP",
            local: "[::1]:53".parse().unwrap(),
            peer: Some("[2001:db8::1]:4000".parse().unwrap()),
            state: None,
        };
        assert!(
            udp.packet_filter()
                .unwrap()
                .starts_with("ip6 and udp and ((src host ::1")
        );
        assert!(
            SocketDetails {
                peer: None,
                ..socket
            }
            .packet_filter()
            .is_none()
        );
        assert!(
            SocketDetails {
                local: "0.0.0.0:8080".parse().unwrap(),
                ..socket
            }
            .packet_filter()
            .is_none()
        );
    }
}
