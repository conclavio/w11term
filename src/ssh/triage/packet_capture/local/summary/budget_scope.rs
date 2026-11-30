use super::{
    super::{BudgetTarget, ConversationEndpoints, ServiceEndpoint},
    PacketStats, ip,
};
use std::net::SocketAddr;

pub(in crate::ssh::triage::packet_capture::local) struct BudgetScan {
    pub target: BudgetTarget,
    pub stats: PacketStats,
    pub unresolved_packets: u32,
}

impl BudgetScan {
    pub(super) fn new(target: BudgetTarget) -> Self {
        Self {
            target,
            stats: PacketStats::default(),
            unresolved_packets: 0,
        }
    }

    pub(super) fn record(
        &mut self,
        frame: &ip::Decoded,
        captured: u32,
        original: u32,
        timestamp: Option<i128>,
    ) {
        let matches = match frame {
            ip::Decoded::NonIp => Some(false),
            ip::Decoded::Unknown => None,
            ip::Decoded::Ip(packet) => match self.target {
                BudgetTarget::Conversation { endpoints } => endpoints.matches_packet(packet),
                BudgetTarget::Service { protocol, endpoint } => {
                    service_matches(protocol, endpoint, packet)
                }
            },
        };
        match matches {
            Some(true) => self.stats.record(captured, original, timestamp),
            Some(false) => {}
            None => self.unresolved_packets += 1,
        }
    }
}

fn service_matches(protocol: u8, endpoint: ServiceEndpoint, packet: &ip::Packet) -> Option<bool> {
    let (source, destination) = packet.addresses;
    if let ServiceEndpoint::Socket(socket) = endpoint
        && ![source, destination].contains(&socket.ip())
    {
        return Some(false);
    }
    if packet.protocol? != protocol {
        return Some(false);
    }
    let (source_port, destination_port) = packet.ports?;
    Some(match endpoint {
        ServiceEndpoint::Port(port) => [source_port, destination_port].contains(&port),
        ServiceEndpoint::Socket(socket) => {
            SocketAddr::new(source, source_port) == socket
                || SocketAddr::new(destination, destination_port) == socket
        }
    })
}

impl ConversationEndpoints {
    /// A missing address, protocol, or port can leave membership undecidable.
    pub(in crate::ssh::triage::packet_capture::local) fn matches_packet(
        self,
        packet: &ip::Packet,
    ) -> Option<bool> {
        let (source, destination) = packet.addresses;
        let matches_addresses =
            |a, b| (source, destination) == (a, b) || (source, destination) == (b, a);
        match self {
            Self::Ip { a, b } => Some(matches_addresses(a, b)),
            Self::Transport { protocol, a, b } => {
                if !matches_addresses(a.ip(), b.ip()) || packet.protocol? != protocol {
                    return Some(false);
                }
                let (source_port, destination_port) = packet.ports?;
                let pair = (
                    SocketAddr::new(source, source_port),
                    SocketAddr::new(destination, destination_port),
                );
                Some(pair == (a, b) || pair == (b, a))
            }
        }
    }
}
