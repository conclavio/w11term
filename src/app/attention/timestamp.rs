//! Keep the action's accessible name stable. Expose the complete local
//! timestamp separately, including the offset during a repeated DST hour.
use super::*;
use chrono::{DateTime, Datelike, FixedOffset, Local, NaiveDate, Utc};

pub(super) fn captions(time: DateTime<FixedOffset>, today: NaiveDate) -> (String, String) {
    let format = if time.date_naive() == today {
        "%H:%M:%S"
    } else if time.year() == today.year() {
        "%b %-d %H:%M"
    } else {
        "%Y-%m-%d"
    };
    (
        time.format(format).to_string(),
        format!("Received {}", time.format("%Y-%m-%d %H:%M:%S%.3f %:z")),
    )
}

pub(super) fn message(
    button: Button,
    label: String,
    received_at: DateTime<Utc>,
    today: NaiveDate,
) -> View {
    let (time, detail) = captions(received_at.with_timezone(&Local).fixed_offset(), today);
    button
        .automation_name(label.clone())
        .automation_help_text(&detail)
        .content(
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(10.0)
                .children((
                    TextBlock::new()
                        .min_width(52.0)
                        .font_size(12.0)
                        .opacity(0.78)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(time),
                    TextBlock::new()
                        .grid_column(1)
                        .text(label)
                        .text_wrapping(TextWrapping::Wrap),
                )),
        )
        .tooltip_with(title_tools::below(detail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_times_use_the_client_date_and_disambiguate_repeated_hours() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let stamp = |time: &str| captions(DateTime::parse_from_rfc3339(time).unwrap(), today);
        let summer = stamp("2026-11-01T01:15:00.234-07:00");
        let winter = stamp("2026-11-01T01:15:00.234-08:00");
        assert_eq!(summer.0, "01:15:00");
        assert_eq!(winter.0, summer.0);
        assert_eq!(summer.1, "Received 2026-11-01 01:15:00.234 -07:00");
        assert_eq!(winter.1, "Received 2026-11-01 01:15:00.234 -08:00");
        assert_eq!(stamp("2026-10-31T23:59:00-07:00").0, "Oct 31 23:59");
        assert_eq!(stamp("2025-11-01T23:59:00-07:00").0, "2025-11-01");
    }
}
