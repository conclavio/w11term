use chrono::{DateTime, Local, TimeZone};
use std::{borrow::Cow, fmt::Display, sync::LazyLock};

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(in crate::app) enum TimestampFormat {
    #[default]
    Windows,
    Server,
}

impl TimestampFormat {
    pub(in crate::app) fn for_line(self, line: &str) -> Cow<'_, str> {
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
    // Convert a leading timestamp only when it specifies its time zone.
    let bracketed = line.starts_with('[');
    if !matches!(
        line.as_bytes().get(10 + usize::from(bracketed)),
        Some(b'T' | b' ')
    ) {
        return Cow::Borrowed(line);
    }
    static PREFIX: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^\[?(?<stamp>[0-9]{4}-[0-9]{2}-[0-9]{2}(?<sep>[T ])[0-9]{2}:[0-9]{2}:[0-9]{2}",
            r"(?<fraction>\.[0-9]{1,9})?(?:Z|[+-][0-9]{2}:?[0-9]{2}))(?<close>\])?(?:[ \t]|$)"
        ))
        .unwrap()
    });
    let Some(parts) = PREFIX.captures(line) else {
        return Cow::Borrowed(line);
    };
    if bracketed != parts.name("close").is_some() {
        return Cow::Borrowed(line);
    }
    let stamp = parts.name("stamp").expect("timestamp prefix matched");
    let sep = &parts["sep"];
    // journalctl short-iso can emit a numeric offset without a colon.
    let format = if sep == "T" {
        "%Y-%m-%dT%H:%M:%S%.f%z"
    } else {
        "%Y-%m-%d %H:%M:%S%.f%z"
    };
    let instant = DateTime::parse_from_rfc3339(stamp.as_str())
        .or_else(|_| DateTime::parse_from_str(stamp.as_str(), format));
    let Ok(instant) = instant else {
        return Cow::Borrowed(line);
    };
    let local = instant.with_timezone(zone);
    let fraction = parts.name("fraction").map_or("", |part| part.as_str());
    format!(
        "{}{}{sep}{}{fraction}{}{}",
        &line[..stamp.start()],
        local.format("%Y-%m-%d"),
        local.format("%H:%M:%S"),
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
            "[2026-07-01T02:30:00Z trailing",
            "2026-07-01T02:30:00Z] trailing",
            "[2026-07-01 02:30:00] local to an unspecified host",
            "2026-07-01T02:30:00+9900 worker",
            "2026-02-31T02:30:00Z worker",
            " \u{96ea}",
        ] {
            assert!(matches!(in_zone(text, &zone), Cow::Borrowed(original) if original == text));
        }
    }

    #[test]
    fn preserves_brackets_spacing_and_precision_across_midnight() {
        let zone = FixedOffset::west_opt(7 * 3600).unwrap();
        assert_eq!(
            in_zone("[2026-07-01 00:05:00.01200+0000]  INFO started", &zone),
            "[2026-06-30 17:05:00.01200-07:00]  INFO started",
        );
    }
}
