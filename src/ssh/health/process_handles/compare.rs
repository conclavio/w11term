use super::{ProcessHandle, ProcessHandles};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleChange {
    Unchanged,
    Added,
    Removed,
    TargetChanged,
    Incomplete,
}

impl HandleChange {
    pub fn observed(self) -> bool {
        matches!(self, Self::Added | Self::Removed | Self::TargetChanged)
    }
}

pub struct HandleRow<'a> {
    pub before: Option<&'a ProcessHandle>,
    pub current: Option<&'a ProcessHandle>,
    pub change: HandleChange,
}

impl<'a> HandleRow<'a> {
    pub fn displayed(&self) -> &'a ProcessHandle {
        self.current
            .or(self.before)
            .expect("handle row has an observation")
    }

    pub fn previous_target(&self) -> Option<&'a ProcessHandle> {
        if matches!(
            self.change,
            HandleChange::TargetChanged | HandleChange::Incomplete
        ) && self.current.is_some()
        {
            self.before
        } else {
            None
        }
    }
}

impl ProcessHandles {
    pub fn compare_to<'a>(&'a self, baseline: &'a Self) -> Vec<HandleRow<'a>> {
        let mut rows = BTreeMap::new();
        for handle in &baseline.entries {
            rows.entry(handle.number).or_insert((None, None)).0 = Some(handle);
        }
        for handle in &self.entries {
            rows.entry(handle.number).or_insert((None, None)).1 = Some(handle);
        }
        rows.into_values()
            .map(|(before, current)| {
                let change = match (before, current) {
                    (Some(before), Some(current)) => compare_target(before, current),
                    (None, Some(_)) if !baseline.limited => HandleChange::Added,
                    (Some(_), None) if !self.limited => HandleChange::Removed,
                    _ => HandleChange::Incomplete,
                };
                HandleRow {
                    before,
                    current,
                    change,
                }
            })
            .collect()
    }
}

fn compare_target(before: &ProcessHandle, current: &ProcessHandle) -> HandleChange {
    if before.target.is_empty() || current.target.is_empty() {
        return HandleChange::Incomplete;
    }
    let endpoint_changed = before
        .socket
        .zip(current.socket)
        .is_some_and(|(left, right)| {
            (left.protocol, left.local, left.peer) != (right.protocol, right.local, right.peer)
        });
    if before.target != current.target
        || differs(before.inode, current.inode)
        || differs(before.mount_id, current.mount_id)
        || endpoint_changed
    {
        HandleChange::TargetChanged
    } else if before.socket.is_some() != current.socket.is_some() {
        HandleChange::Incomplete
    } else {
        HandleChange::Unchanged
    }
}

fn differs<T: Eq>(before: Option<T>, current: Option<T>) -> bool {
    before
        .zip(current)
        .is_some_and(|(before, current)| before != current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::SocketDetails;

    fn snapshot(entries: Vec<ProcessHandle>, limited: bool) -> ProcessHandles {
        ProcessHandles {
            entries,
            boot_id: None,
            usage: None,
            limited,
            sockets_limited: false,
            capture_namespace: None,
        }
    }

    fn handle(number: u32, target: &[u8], inode: u64) -> ProcessHandle {
        ProcessHandle {
            number,
            target: target.into(),
            offset: None,
            flags: None,
            mount_id: Some(1),
            inode: Some(inode),
            socket: None,
        }
    }

    fn changes(current: &ProcessHandles, baseline: &ProcessHandles) -> Vec<(u32, HandleChange)> {
        current
            .compare_to(baseline)
            .iter()
            .map(|row| (row.displayed().number, row.change))
            .collect()
    }

    #[test]
    fn reports_distinct_descriptor_numbers_and_replacement_at_the_same_path() {
        let baseline = snapshot(
            vec![handle(6, b"/same", 19), handle(8, b"pipe:[27]", 27)],
            false,
        );
        let current = snapshot(vec![handle(6, b"/same", 21), handle(7, b"/new", 30)], false);
        assert_eq!(
            changes(&current, &baseline),
            [
                (6, HandleChange::TargetChanged),
                (7, HandleChange::Added),
                (8, HandleChange::Removed),
            ]
        );
        let rows = current.compare_to(&baseline);
        assert_eq!(rows[0].previous_target().unwrap().inode, Some(19));
        assert!(rows[2].current.is_none());
    }

    #[test]
    fn does_not_guess_at_missing_or_unreadable_descriptors() {
        let baseline = snapshot(vec![handle(3, b"/old", 19), handle(4, b"", 20)], true);
        let current = snapshot(vec![handle(4, b"/new", 20), handle(5, b"/other", 21)], true);
        assert_eq!(
            changes(&current, &baseline),
            [
                (3, HandleChange::Incomplete),
                (4, HandleChange::Incomplete),
                (5, HandleChange::Incomplete),
            ]
        );
        assert!(!HandleChange::Incomplete.observed());
    }

    #[test]
    fn ignores_offset_flags_and_tcp_state_but_reports_a_changed_endpoint() {
        let socket = SocketDetails {
            protocol: "TCP",
            local: "127.0.0.1:80".parse().unwrap(),
            peer: Some("127.0.0.1:9000".parse().unwrap()),
            state: Some("Established"),
        };
        let before = ProcessHandle {
            socket: Some(socket),
            ..handle(2, b"socket:[7]", 7)
        };
        let after = ProcessHandle {
            offset: Some(40),
            flags: Some(1),
            socket: Some(SocketDetails {
                state: Some("Close wait"),
                ..socket
            }),
            ..handle(2, b"socket:[7]", 7)
        };
        assert_eq!(compare_target(&before, &after), HandleChange::Unchanged);
        let after = ProcessHandle {
            socket: Some(SocketDetails {
                peer: Some("127.0.0.1:9030".parse().unwrap()),
                ..socket
            }),
            ..after
        };
        assert_eq!(compare_target(&before, &after), HandleChange::TargetChanged);
        let unavailable = handle(2, b"socket:[7]", 7);
        assert_eq!(
            compare_target(&before, &unavailable),
            HandleChange::Incomplete
        );
    }
}
