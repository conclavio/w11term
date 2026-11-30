use super::*;
use w11term::ssh::health::process_io::{IoReading, Unit};

pub(super) fn rows(snapshot: &IoSnapshot) -> Vec<KeyedView> {
    let mut rows = vec![KeyedView::new(
        "io-interval",
        caption(&format!(
            "I/O rates over {:.2} s",
            snapshot.interval.as_secs_f64(),
        )),
    )];
    rows.extend(section(
        "Storage accounting",
        snapshot.storage().map(format_counter),
        "Storage counters unavailable",
    ));
    rows.extend(section(
        "Read and write calls",
        snapshot.calls().map(format_counter),
        "Read and write call counters unavailable",
    ));
    rows
}

fn format_counter(reading: IoReading) -> (&'static str, String) {
    let total = match reading.unit {
        Unit::Bytes => bytes(reading.total),
        Unit::Calls => format!("{} calls", reading.total),
    };
    let rate = match (reading.rate, reading.unit) {
        (None, _) => "Rate unavailable".to_owned(),
        (Some(rate), Unit::Bytes) => format!("{}/s", bytes(rate)),
        (Some(tenths), Unit::Calls) => format!("{}.{} calls/s", tenths / 10, tenths % 10),
    };
    (reading.label, format!("{rate} · {total} total"))
}
