use super::Snapshot;
use super::{KIND, VERSION};
use crate::ssh::health::HandleChange;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::SecondsFormat;
use serde_json::{Value, json};
use std::num::NonZeroU32;

pub fn document(
    (host, user, port): (&str, &str, u16),
    (pid, start_time_ticks): (NonZeroU32, u64),
    current: &Snapshot,
    baseline: Option<&Snapshot>,
) -> Value {
    let comparison = baseline.map(|baseline| {
        let descriptors = (current.has_descriptor_details() && baseline.has_descriptor_details())
            .then(|| {
                current
                    .handles
                    .compare_to(&baseline.handles)
                    .into_iter()
                    .map(|row| {
                        let change = match row.change {
                            HandleChange::Unchanged => "unchanged",
                            HandleChange::Added => "added",
                            HandleChange::Removed => "removed",
                            HandleChange::TargetChanged => "target_changed",
                            HandleChange::Incomplete => "incomplete",
                        };
                        json!({"number": row.displayed().number, "change": change})
                    })
                    .collect::<Vec<_>>()
            });
        json!({"baseline": sample(baseline), "descriptors": descriptors})
    });
    json!({
        "kind": KIND,
        "schema_version": VERSION,
        "endpoint": {"host": host, "user": user, "port": port},
        "process": {"pid": pid.get(), "start_time_ticks": start_time_ticks},
        "current": sample(current),
        "comparison": comparison,
    })
}

fn sample(snapshot: &Snapshot) -> Value {
    let handles = &snapshot.handles;
    let entries: Vec<_> = handles
        .entries
        .iter()
        .map(|entry| {
            let target = (!entry.target.is_empty()).then(|| String::from_utf8_lossy(&entry.target));
            let target_bytes = std::str::from_utf8(&entry.target)
                .is_err()
                .then(|| STANDARD.encode(&entry.target));
            let socket = entry.socket.map(|socket| {
                json!({
                    "protocol": socket.protocol,
                    "local": socket.local,
                    "peer": socket.peer,
                    "state": socket.state,
                })
            });
            json!({
                "number": entry.number,
                "target": target,
                "target_bytes_base64": target_bytes,
                "offset": entry.offset,
                "flags_octal": entry.flags.map(|flags| format!("0{flags:o}")),
                "mount_id": entry.mount_id,
                "inode": entry.inode,
                "socket": socket,
            })
        })
        .collect();
    json!({
        "sampled_at": snapshot.observed_at.to_rfc3339_opts(SecondsFormat::Millis, false),
        "boot_id": handles.boot_id,
        "descriptor_usage": handles.usage,
        "descriptor_history": snapshot.descriptor_history.as_deref(),
        "descriptor_limit_reached": handles.limited,
        "socket_scan_limit_reached": handles.sockets_limited,
        "handles": entries,
    })
}
