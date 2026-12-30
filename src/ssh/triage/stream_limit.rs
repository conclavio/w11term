//! One capture setting covers the worker's file limits and the SSH decoder.
use super::PROBES;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum StreamLimit {
    #[default]
    Kib16,
    Kib64,
    Kib256,
}

impl StreamLimit {
    pub const ALL: [Self; 3] = [Self::Kib16, Self::Kib64, Self::Kib256];
    pub const MAX_BYTES: usize = Self::Kib256.bytes();

    pub const fn kib(self) -> usize {
        match self {
            Self::Kib16 => 16,
            Self::Kib64 => 64,
            Self::Kib256 => 256,
        }
    }

    pub const fn bytes(self) -> usize {
        self.kib() * 1024
    }

    pub fn from_bytes(bytes: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|limit| limit.bytes() == bytes)
    }

    pub fn from_kib(kib: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|limit| limit.kib() == kib)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Kib16 => "16 KiB",
            Self::Kib64 => "64 KiB",
            Self::Kib256 => "256 KiB",
        }
    }

    pub(super) fn encoded_bytes(self) -> usize {
        self.bytes().div_ceil(3) * 4
    }

    pub(super) fn wire_bytes(self) -> usize {
        // Both streams of every probe plus metadata and progress messages.
        PROBES.len() * 2 * self.encoded_bytes() + 4096
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Output, PROBES, SampleStatus, command, parse};
    use super::StreamLimit;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::fmt::Write;

    #[test]
    fn every_limit_bounds_the_worker_and_the_complete_wire_report() {
        assert_eq!(StreamLimit::default().bytes(), 16384);
        for limit in StreamLimit::ALL {
            assert_eq!(StreamLimit::from_bytes(limit.bytes()), Some(limit));
            assert_eq!(StreamLimit::from_bytes(limit.bytes() + 1), None);
            assert!(command(limit).ends_with(&format!(" {}", limit.kib())));
            let exact = STANDARD.encode(vec![b'x'; limit.bytes()]);
            assert_eq!(exact.len(), limit.encoded_bytes());
            let mut wire = String::from("w11term-linux-triage-v1\t10\t20\t0\n");
            for (id, _, _) in PROBES {
                writeln!(wire, "{id}\t10\t20\t153\t{exact}\t{exact}").unwrap();
            }
            wire.push_str("end\n");
            assert!(wire.len() + 128 * PROBES.len() <= limit.wire_bytes());
            let report = parse(wire.as_bytes(), limit).unwrap();
            assert!(
                report
                    .samples
                    .iter()
                    .all(|sample| sample.status == SampleStatus::OutputLimit
                        && sample.stdout.at_byte_limit
                        && sample.stderr.at_byte_limit)
            );
            if limit != StreamLimit::default() {
                assert!(parse(wire.as_bytes(), StreamLimit::default()).is_err());
                let short = STANDARD.encode(vec![0; StreamLimit::default().bytes()]);
                assert!(!Output::decode(&short, limit).unwrap().at_byte_limit);
            }
            // Padding makes an extra byte indistinguishable by encoded length.
            let over = STANDARD.encode(vec![0; limit.bytes() + 1]);
            assert_eq!(over.len(), exact.len());
            assert!(Output::decode(&over, limit).is_err());
        }
    }
}
