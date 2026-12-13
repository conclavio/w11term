use super::*;
use termwiz::color::RgbColor;
use termwiz::escape::{Action, Sixel, SixelData};
use wezterm_term::image::{ImageDataType, SixelImage};

#[derive(Debug)]
struct SixelLimits((usize, usize));

impl TerminalConfiguration for SixelLimits {
    fn color_palette(&self) -> ColorPalette {
        ColorPalette::default()
    }

    fn sixel_retained_image_limits(&self) -> (usize, usize) {
        self.0
    }
}

fn terminal(limits: (usize, usize)) -> Terminal {
    Terminal::with_nonblocking_writer(
        TerminalSize {
            rows: 2,
            cols: 12,
            pixel_width: 120,
            pixel_height: 32,
            dpi: 96,
        },
        Arc::new(SixelLimits(limits)),
        "w11term",
        env!("CARGO_PKG_VERSION"),
        Box::new(std::io::sink()),
    )
}

fn paint_pixel(terminal: &mut Terminal) {
    paint(terminal, vec![SixelData::Data(1)]);
}

fn paint(terminal: &mut Terminal, data: Vec<SixelData>) {
    terminal.perform_actions(vec![Action::Sixel(Box::new(Sixel {
        pan: 1,
        pad: 1,
        pixel_width: Some(1),
        pixel_height: Some(1),
        background_is_transparent: true,
        horizontal_grid_size: None,
        data,
    }))]);
}

fn capture(terminal: &Terminal, scroll: usize) -> Snapshot {
    Snapshot::capture(terminal, None, 1, scroll, String::new(), 0)
}

fn sixel(snapshot: &Snapshot) -> &Arc<SixelImage> {
    assert_eq!(snapshot.images.len(), 1);
    let frozen = snapshot.images.values().next().unwrap();
    let ImageDataType::Rgba8 { data, .. } = &*frozen.data else {
        panic!("expected frozen RGBA pixels");
    };
    let image = data.sixel().expect("expected shared sixel pixels");
    assert_eq!(frozen.hash, image.hash());
    image
}

#[test]
fn independent_snapshots_share_sixel_pixels_and_keep_their_charge() {
    let mut terminal = terminal((8, 2));
    paint_pixel(&mut terminal);
    terminal.advance_bytes(b"\x1b[1;3H");
    paint_pixel(&mut terminal);
    assert_eq!(terminal.sixel_image_usage(), (4, 1));

    let first = capture(&terminal, 0);
    let second = capture(&terminal, 0);
    assert!(
        first.rows[0]
            .get_cell(0)
            .unwrap()
            .attrs()
            .images()
            .is_some()
    );
    assert!(
        first.rows[0]
            .get_cell(2)
            .unwrap()
            .attrs()
            .images()
            .is_some()
    );
    let image = sixel(&first);
    assert!(Arc::ptr_eq(image, sixel(&second)));
    assert_eq!((image.width(), image.height()), (1, 1));
    assert_eq!(image.pixels(), &[0, 255, 0, 255]);

    terminal.advance_bytes(b"\x1b[2;1H\r\n");
    assert!(capture(&terminal, 0).images.is_empty());
    let history = capture(&terminal, 1);
    assert!(Arc::ptr_eq(image, sixel(&history)));
    drop(second);
    drop(history);
    assert_eq!(terminal.sixel_image_usage(), (4, 1));

    terminal.erase_scrollback();
    assert!(capture(&terminal, 1).images.is_empty());
    assert_eq!(terminal.sixel_image_usage(), (4, 1));
    drop(first);
    assert_eq!(terminal.sixel_image_usage(), (0, 0));
}

#[test]
fn sixel_byte_and_image_limits_leave_text_and_cursor_in_place() {
    for limits in [(4, 8), (64, 1)] {
        let mut terminal = terminal(limits);
        paint_pixel(&mut terminal);
        terminal.advance_bytes(b"\x1b[2;1Hstatus");
        let before = capture(&terminal, 0);
        paint_pixel(&mut terminal);
        let after = capture(&terminal, 0);

        assert_eq!(terminal.sixel_image_usage(), (4, 1), "{limits:?}");
        assert_eq!(after.cursor, before.cursor, "{limits:?}");
        for (after, before) in after.rows.iter().zip(&before.rows) {
            assert_eq!(after.as_str(), before.as_str(), "{limits:?}");
        }
        assert!(Arc::ptr_eq(sixel(&before), sixel(&after)), "{limits:?}");
    }
}

#[test]
fn declined_sixel_preserves_shared_palette_for_later_graphics() {
    let mut terminal = terminal((4, 1));
    paint_pixel(&mut terminal);
    let cursor = terminal.cursor_pos();
    paint(
        &mut terminal,
        vec![
            SixelData::DefineColorMapRGB {
                color_number: 20,
                rgb: RgbColor::new_8bpc(200, 30, 70),
            },
            SixelData::Data(1),
            SixelData::DefineColorMapRGB {
                color_number: 20,
                rgb: RgbColor::new_8bpc(12, 34, 56),
            },
        ],
    );
    assert_eq!(terminal.cursor_pos(), cursor);
    assert_eq!(sixel(&capture(&terminal, 0)).pixels(), &[0, 255, 0, 255]);
    terminal.advance_bytes(b"\x1b[2;1H\r\n");
    terminal.erase_scrollback();
    assert_eq!(terminal.sixel_image_usage(), (0, 0));
    paint(
        &mut terminal,
        vec![SixelData::SelectColorMapEntry(20), SixelData::Data(1)],
    );
    assert_eq!(sixel(&capture(&terminal, 0)).pixels(), &[12, 34, 56, 255]);
}

#[test]
fn sixel_budget_follows_primary_history_through_alternate_screen_and_reconnect() {
    let mut terminal = terminal((4, 1));
    paint_pixel(&mut terminal);
    terminal.advance_bytes(b"\x1b[?1049h");
    assert!(terminal.is_alt_screen_active());
    paint_pixel(&mut terminal);
    assert!(capture(&terminal, 0).images.is_empty());
    assert_eq!(terminal.sixel_image_usage(), (4, 1));

    terminal.reset_connection();
    assert!(!terminal.is_alt_screen_active());
    assert!(capture(&terminal, 0).images.is_empty());
    assert_eq!(sixel(&capture(&terminal, 2)).pixels(), &[0, 255, 0, 255]);
    assert_eq!(terminal.sixel_image_usage(), (4, 1));
    terminal.erase_scrollback();
    assert_eq!(terminal.sixel_image_usage(), (0, 0));
    paint_pixel(&mut terminal);
    assert_eq!(terminal.sixel_image_usage(), (4, 1));
    assert_eq!(sixel(&capture(&terminal, 0)).pixels(), &[0, 255, 0, 255]);
}
