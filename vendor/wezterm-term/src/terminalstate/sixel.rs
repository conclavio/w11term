use crate::terminalstate::image::*;
use crate::terminalstate::{default_color_map, ImageAttachParams};
use crate::TerminalState;
use ::image::RgbaImage;
use std::collections::HashMap;
use std::sync::{Arc, Weak};
use wezterm_cell::color::RgbColor;
use wezterm_cell::image::{ImageData, ImageDataType};
use wezterm_escape_parser::{Sixel, SixelData};

impl TerminalState {
    pub(crate) fn sixel(&mut self, sixel: Box<Sixel>) {
        let (width, height) = sixel.dimensions();

        if let Err(err) = check_image_dimensions(width, height) {
            log::error!("{}", err);
            return;
        }
        // The dimension check bounds this product to 32 MiB.
        let bytes = width as usize * height as usize * 4;
        let Some(reservation) = self.sixel_budget.try_reserve(bytes) else {
            if !self.use_private_color_registers_for_each_graphic {
                // Later graphics can select a register defined by this one. Keep the
                // final definitions without rasterizing or repeatedly converting HSL.
                let definitions: HashMap<_, _> = sixel
                    .data
                    .iter()
                    .filter_map(|data| match data {
                        SixelData::DefineColorMapRGB { color_number, .. }
                        | SixelData::DefineColorMapHSL { color_number, .. } => {
                            Some((*color_number, data))
                        }
                        _ => None,
                    })
                    .collect();
                self.color_map
                    .extend(definitions.into_values().filter_map(color_definition));
            }
            log::debug!("Ignoring sixel image because its retained image budget is full");
            return;
        };

        let mut private_color_map;
        let color_map = if self.use_private_color_registers_for_each_graphic {
            private_color_map = default_color_map();
            &mut private_color_map
        } else {
            &mut self.color_map
        };

        let mut image = if sixel.background_is_transparent {
            RgbaImage::new(width, height)
        } else {
            let background_color = color_map
                .get(&0)
                .cloned()
                .unwrap_or(RgbColor::new_8bpc(0, 0, 0));
            let (red, green, blue) = background_color.to_tuple_rgb8();
            RgbaImage::from_pixel(width, height, [red, green, blue, 0xffu8].into())
        };

        let mut x = 0;
        let mut y = 0;
        let mut foreground_color = RgbColor::new_8bpc(0, 0xff, 0);

        let mut emit_sixel = |d: &u8, foreground_color: &RgbColor, x: u32, y: u32| {
            if x >= width {
                return;
            }
            let (red, green, blue) = foreground_color.to_tuple_rgb8();
            for bitno in 0..6 {
                if y + bitno >= height {
                    break;
                }
                let on = (d & (1 << bitno)) != 0;
                if on {
                    image.get_pixel_mut(x, y + bitno).0 = [red, green, blue, 0xffu8];
                }
            }
        };

        // Bound total pixel-column work across the entire graphic so repeated
        // `Repeat` + `CarriageReturn` loops cannot multiply into billions of writes.
        // Encoders paint each band once per colour, so allow a full 256-colour
        // palette per band; the rows decoded before the budget runs out are kept.
        let bands = (height as u64).saturating_add(5) / 6;
        let mut remaining_work = (width as u64)
            .saturating_mul(bands)
            .saturating_mul(256)
            .clamp(65_536, 134_217_728);

        'decode: for d in &sixel.data {
            if remaining_work == 0 {
                log::error!("Stopping sixel decode after exceeding work budget");
                break 'decode;
            }
            match d {
                SixelData::Data(d) => {
                    remaining_work -= 1;
                    if y < height {
                        emit_sixel(d, &foreground_color, x, y);
                    }
                    x = x.saturating_add(1);
                }

                SixelData::Repeat { repeat_count, data } => {
                    let count = (*repeat_count).min(width.saturating_sub(x));
                    if count == 0 {
                        remaining_work -= 1;
                    } else if y >= height {
                        remaining_work = remaining_work.saturating_sub(1);
                        x = x.saturating_add(count);
                    } else {
                        let steps = (count as u64).min(remaining_work) as u32;
                        remaining_work -= steps as u64;
                        for _ in 0..steps {
                            emit_sixel(data, &foreground_color, x, y);
                            x = x.saturating_add(1);
                        }
                        if (steps as u32) < count {
                            log::error!("Stopping sixel decode after exceeding work budget");
                            break 'decode;
                        }
                    }
                }

                SixelData::CarriageReturn => {
                    remaining_work -= 1;
                    x = 0;
                }
                SixelData::NewLine => {
                    remaining_work -= 1;
                    x = 0;
                    y = y.saturating_add(6);
                }

                SixelData::DefineColorMapRGB { .. } | SixelData::DefineColorMapHSL { .. } => {
                    color_map.extend(color_definition(d));
                }

                SixelData::SelectColorMapEntry(n) => {
                    foreground_color = color_map.get(n).cloned().unwrap_or_else(|| {
                        log::error!("sixel selected noexistent colormap entry {}", n);
                        RgbColor::new_8bpc(255, 255, 255)
                    });
                }
            }
        }

        let data = ImageDataType::new_sixel_frame(width, height, image.into_vec(), reservation);
        let key = data.compute_hash();
        let image_data = if let Some(existing) = self.sixel_cache.get(&key).and_then(Weak::upgrade)
        {
            drop(data);
            existing
        } else {
            let image_data = Arc::new(ImageData::with_data(data));
            self.sixel_cache.put(key, Arc::downgrade(&image_data));
            image_data
        };
        let old_cursor = self.cursor;
        if self.sixel_display_mode {
            // Sixel Display Mode (DECSDM) requires placing the image
            // at the top-left corner, but not moving the text cursor
            // position.
            self.cursor.x = 0;
            self.cursor.y = 0;
        }
        if let Err(err) = self.assign_image_to_cells(ImageAttachParams {
            image_width: width,
            image_height: height,
            source_width: None,
            source_height: None,
            rows: None,
            columns: None,
            source_origin_x: 0,
            source_origin_y: 0,
            cell_padding_left: 0,
            cell_padding_top: 0,
            data: image_data,
            style: ImageAttachStyle::Sixel,
            z_index: 0,
            image_id: None,
            placement_id: None,
            do_not_move_cursor: self.sixel_display_mode,
        }) {
            log::error!("set sixel image: {:#}", err);
        }
        if self.sixel_display_mode {
            self.cursor = old_cursor;
        }
    }
}

fn color_definition(data: &SixelData) -> Option<(u16, RgbColor)> {
    match data {
        SixelData::DefineColorMapRGB { color_number, rgb } => Some((*color_number, *rgb)),
        SixelData::DefineColorMapHSL {
            color_number,
            hue_angle,
            saturation,
            lightness,
        } => {
            // Sixel starts its hue wheel at blue. Standard HSL starts at red.
            let angle = f64::from(*hue_angle) - 120.0;
            let angle = if angle < 0.0 { 360.0 + angle } else { angle };
            let color = csscolorparser::Color::from_hsla(
                angle,
                f64::from(*saturation) / 100.0,
                f64::from(*lightness) / 100.0,
                1.0,
            );
            let [r, g, b, _] = color.to_rgba8();
            Some((*color_number, RgbColor::new_8bpc(r, g, b)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{color::ColorPalette, Terminal, TerminalConfiguration, TerminalSize};

    const WIDTH: u32 = 12;
    const HEIGHT: u32 = 6;
    const BYTES: usize = WIDTH as usize * HEIGHT as usize * 4;

    #[derive(Debug)]
    struct SmallBudget(usize, usize);

    impl TerminalConfiguration for SmallBudget {
        fn color_palette(&self) -> ColorPalette {
            ColorPalette::default()
        }

        fn sixel_retained_image_limits(&self) -> (usize, usize) {
            (self.0, self.1)
        }
    }

    fn terminal(bytes: usize, images: usize) -> Terminal {
        Terminal::new(
            TerminalSize {
                rows: 4,
                cols: 8,
                pixel_width: 64,
                pixel_height: 64,
                dpi: 96,
            },
            Arc::new(SmallBudget(bytes, images)),
            "w11term",
            "test",
            Box::new(std::io::sink()),
        )
    }

    fn image(data: u8) -> Box<Sixel> {
        Box::new(Sixel {
            pan: 1,
            pad: 1,
            pixel_width: Some(WIDTH),
            pixel_height: Some(HEIGHT),
            background_is_transparent: false,
            horizontal_grid_size: None,
            data: vec![SixelData::Repeat {
                repeat_count: WIDTH,
                data,
            }],
        })
    }

    fn visible_image(terminal: &Terminal, column: usize) -> Arc<ImageData> {
        let lines = terminal.screen().visible_lines();
        let cell = lines[0].get_cell(column).unwrap();
        let tiles = cell.attrs().images().unwrap();
        Arc::clone(tiles.into_iter().next().unwrap().image_data())
    }

    #[test]
    fn sixel_budget_reuses_live_pixels_and_refuses_over_budget_draws() {
        for (bytes, images) in [(2 * BYTES, 3), (3 * BYTES, 2)] {
            let mut terminal = terminal(bytes, images);
            terminal.sixel(image(1));
            let original = visible_image(&terminal, 0);
            assert!(Arc::ptr_eq(&original, &visible_image(&terminal, 1)));
            assert_eq!(terminal.sixel_image_usage(), (BYTES, 1));

            terminal.cursor.x = 2;
            terminal.sixel(image(1));
            assert!(Arc::ptr_eq(&original, &visible_image(&terminal, 2)));
            assert_eq!(terminal.sixel_image_usage(), (BYTES, 1));

            terminal.cursor.x = 4;
            terminal.sixel(image(2));
            assert_eq!(terminal.sixel_image_usage(), (2 * BYTES, 2));

            terminal.cursor.x = 0;
            let cursor = terminal.cursor_pos();
            terminal.sixel(image(3));
            assert_eq!(terminal.cursor_pos(), cursor);
            assert!(Arc::ptr_eq(&original, &visible_image(&terminal, 0)));
            assert_eq!(terminal.sixel_image_usage(), (2 * BYTES, 2));
        }
    }

    #[test]
    fn sixel_budget_follows_retained_pixels_across_reconnect_and_clear() {
        let mut terminal = terminal(BYTES, 1);
        terminal.sixel(image(1));
        let frozen = visible_image(&terminal, 0).data().clone();
        terminal.reset_connection();
        assert_eq!(terminal.sixel_image_usage(), (BYTES, 1));

        terminal.erase_scrollback();
        assert_eq!(terminal.sixel_image_usage(), (BYTES, 1));
        drop(frozen);
        assert_eq!(terminal.sixel_image_usage(), (0, 0));

        terminal.sixel(image(2));
        assert_eq!(terminal.sixel_image_usage(), (BYTES, 1));
    }
}
