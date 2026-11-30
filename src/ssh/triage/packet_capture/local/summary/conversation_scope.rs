use super::{PacketStats, ip};
use crate::ssh::triage::packet_capture::local::ConversationEndpoints;
use std::net::SocketAddr;

pub(in crate::ssh::triage::packet_capture::local) struct ConversationScan {
    pub endpoints: ConversationEndpoints,
    pub stats: PacketStats,
    pub unresolved_packets: u32,
}

impl ConversationScan {
    pub(super) fn new(endpoints: ConversationEndpoints) -> Self {
        Self {
            endpoints,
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
            ip::Decoded::Ip(packet) => self.endpoints.matches_packet(packet),
        };
        match matches {
            Some(true) => self.stats.record(captured, original, timestamp),
            Some(false) => {}
            None => self.unresolved_packets += 1,
        }
    }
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
