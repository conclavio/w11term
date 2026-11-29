use super::*;

const COLUMN_MIN_WIDTH: f64 = 328.0;
const COLUMN_GAP: f64 = 8.0;
const ROW_INSET: f64 = 10.0;
const MISSING: &str = "—";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Details {
    Columns,
    Compact,
}

impl Details {
    pub(super) fn for_listing(layout: DrawerLayout, marking: bool) -> Self {
        if marking || layout.content_width() < COLUMN_MIN_WIDTH {
            Self::Compact
        } else {
            Self::Columns
        }
    }

    pub(super) fn row_padding() -> Thickness {
        Thickness::xy(ROW_INSET, 4.0)
    }

    fn columns() -> Grid {
        Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Pixel(64.0),
                GridLength::Pixel(108.0),
            ])
            .column_spacing(COLUMN_GAP)
    }

    pub(super) fn header(self) -> Option<View> {
        (self == Self::Columns).then(|| {
            Border::new()
                .padding(Thickness::new(ROW_INSET, 0.0, ROW_INSET, 3.0))
                .content(Self::columns().children((
                    Self::caption("Name"),
                    Self::caption("Size").grid_column(1),
                    Self::caption("Modified (UTC)").grid_column(2),
                )))
        })
    }

    fn caption(text: &str) -> TextBlock {
        TextBlock::new().text(text).font_size(12.0)
    }

    pub(super) fn row(self, entry: &Entry, label: &str) -> View {
        let filename = TextBlock::new()
            .text(label)
            .vertical_alignment(VerticalAlignment::Center)
            .text_trimming(TextTrimming::CharacterEllipsis);
        let size = size_labels(entry);
        let (modified, spoken_modified) = modified_labels(entry.mtime, self);
        let modified_cell = |column| {
            let text = TextBlock::new()
                .grid_column(column)
                .automation_id("sftp-entry-modified")
                .automation_name(&spoken_modified)
                .font_size(12.0)
                .vertical_alignment(VerticalAlignment::Center)
                .text(&modified);
            let text = if self == Self::Compact {
                text.text_wrapping(TextWrapping::Wrap)
            } else {
                text
            };
            text.tooltip_with(title_tools::below(&spoken_modified))
        };
        let size_cell = |(visible, spoken): (String, String), column| {
            TextBlock::new()
                .grid_column(column)
                .automation_id("sftp-entry-size")
                .automation_name(&spoken)
                .font_size(12.0)
                .vertical_alignment(VerticalAlignment::Center)
                .text(visible)
                .tooltip_with(title_tools::below(&spoken))
        };
        match self {
            Self::Columns => {
                let size = size.map_or_else(
                    || Self::caption(MISSING).grid_column(1).into(),
                    |label| size_cell(label, 1),
                );
                Self::columns().children((
                    filename.tooltip_with(title_tools::below(label)),
                    size,
                    modified_cell(2),
                ))
            }
            Self::Compact => {
                let metadata = if let Some(labels) = size {
                    Grid::new()
                        .columns([GridLength::Auto, GridLength::STAR])
                        .column_spacing(COLUMN_GAP)
                        .children((size_cell(labels, 0), modified_cell(1)))
                } else {
                    modified_cell(0)
                };
                StackPanel::new().spacing(2.0).children((
                    filename
                        .text_wrapping(TextWrapping::Wrap)
                        .max_lines(2)
                        .tooltip_with(title_tools::below(label)),
                    metadata,
                ))
            }
        }
    }
}

fn size_labels(entry: &Entry) -> Option<(String, String)> {
    if entry.kind != ListedKind::Known(EntryKind::File) {
        return None;
    }
    Some(match entry.size {
        Some(bytes) => {
            let spoken = if bytes == 1 {
                "Size 1 byte".into()
            } else {
                format!("Size {bytes} bytes")
            };
            (listing_size_label(bytes), spoken)
        }
        None => (MISSING.into(), "Size not reported".into()),
    })
}

fn modified_labels(seconds: Option<u32>, details: Details) -> (String, String) {
    let Some(time) = properties::reported_time(seconds) else {
        return (MISSING.into(), "Modified time not reported".into());
    };
    let format = match details {
        Details::Columns => "%Y-%m-%d %H:%M",
        Details::Compact => "%Y-%m-%d %H:%M UTC",
    };
    (
        time.format(format).to_string(),
        format!("Modified {}", time.format("%Y-%m-%d %H:%M:%S UTC")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_fit_narrow_drawers_and_keep_unreported_attributes_distinct_from_zero() {
        let wide = DrawerLayout::for_window(1100.0, 900.0);
        let narrow = DrawerLayout::for_window(620.0, 900.0);
        assert_eq!(Details::for_listing(wide, false), Details::Columns);
        assert_eq!(Details::for_listing(narrow, false), Details::Compact);
        assert_eq!(Details::for_listing(wide, true), Details::Compact);

        assert_eq!(
            modified_labels(Some(0), Details::Columns),
            (
                "1970-01-01 00:00".into(),
                "Modified 1970-01-01 00:00:00 UTC".into()
            ),
        );
        assert_eq!(
            modified_labels(Some(0), Details::Compact).0,
            "1970-01-01 00:00 UTC"
        );
        assert_eq!(
            modified_labels(None, Details::Compact),
            (MISSING.into(), "Modified time not reported".into())
        );

        let mut entry = Entry {
            name: "empty".into(),
            kind: ListedKind::Known(EntryKind::File),
            size: Some(0),
            mtime: None,
        };
        assert_eq!(
            size_labels(&entry),
            Some(("0 B".into(), "Size 0 bytes".into()))
        );
        entry.size = None;
        assert_eq!(
            size_labels(&entry),
            Some((MISSING.into(), "Size not reported".into()))
        );
        entry.kind = ListedKind::Known(EntryKind::Directory);
        assert_eq!(size_labels(&entry), None);
    }
}
