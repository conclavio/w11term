use chrono::{DateTime, Local, TimeZone};
use std::{borrow::Cow, fmt::Display, sync::LazyLock};

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum TimestampFormat {
    #[default]
    Windows,
    Server,
}

impl TimestampFormat {
    pub(super) fn for_line(self, line: &str) -> Cow<'_, str> {
        match self {
            Self::Windows => in_zone(line, &Local),
            Self::Server => Cow::Borrowed(line),
        }
    }
}

fn in_zone<'a, T: TimeZone>(line: &'a str, zone: &T) -> Cow<'a, str>
where
    T::Offset: Display,
{
    // Docker uses RFC3339Nano. journalctl short-iso also emits numeric offsets
    // without a colon. Only the first field belongs to the logging tool.
    if line.as_bytes().get(10) != Some(&b'T') {
        return Cow::Borrowed(line);
    }
    static PREFIX: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^([0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}",
            r"(\.[0-9]{1,9})?(Z|[+-][0-9]{2}:?[0-9]{2}))(?:[ \t]|$)"
        ))
        .unwrap()
    });
    let Some(parts) = PREFIX.captures(line) else {
        return Cow::Borrowed(line);
    };
    let stamp = parts.get(1).expect("timestamp prefix matched");
    let instant = DateTime::parse_from_rfc3339(stamp.as_str())
        .or_else(|_| DateTime::parse_from_str(stamp.as_str(), "%Y-%m-%dT%H:%M:%S%.f%z"));
    let Ok(instant) = instant else {
        return Cow::Borrowed(line);
    };
    let local = instant.with_timezone(zone);
    let fraction = parts.get(2).map_or("", |part| part.as_str());
    format!(
        "{}{fraction}{}{}",
        local.format("%Y-%m-%dT%H:%M:%S"),
        local.format("%:z"),
        &line[stamp.end()..],
    )
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn converts_a_zulu_docker_prefix_and_preserves_nanoseconds_and_message() {
        let zone = FixedOffset::west_opt(8 * 3600).unwrap();
        let original = "2026-01-01T00:05:00.001020300Z    INFO at 2026-01-01T00:00:00Z 雪";
        assert_eq!(
            in_zone(original, &zone),
            "2025-12-31T16:05:00.001020300-08:00    INFO at 2026-01-01T00:00:00Z 雪"
        );
        assert_eq!(TimestampFormat::Server.for_line(original), original);
    }

    #[test]
    fn accepts_the_journal_offset_and_preserves_unparseable_or_embedded_text() {
        let zone = FixedOffset::west_opt(7 * 3600).unwrap();
        assert_eq!(
            in_zone("2026-07-01T02:30:00+0200\tgateway under load", &zone),
            "2026-06-30T17:30:00-07:00\tgateway under load"
        );
        for text in [
            "2026-07-01T02:30:00 worker",
            " 2026-07-01T02:30:00Z",
            "see 2026-07-01T02:30:00Z",
            "2026-07-01T02:30:00Zsuffix",
            "2026-07-01T02:30:00+9900 worker",
            "2026-02-31T02:30:00Z worker",
            " \u{96ea}",
        ] {
            assert!(matches!(in_zone(text, &zone), Cow::Borrowed(original) if original == text));
        }
    }
}
