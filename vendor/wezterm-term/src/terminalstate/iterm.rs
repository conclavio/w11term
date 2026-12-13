use crate::terminalstate::image::*;
use crate::TerminalState;
use ::image::imageops::FilterType;
use ::image::ImageFormat;
use log::error;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use std::net::IpAddr;
use std::sync::Arc;
use url::Url;
use wezterm_cell::image::ImageDataType;
use wezterm_escape_parser::osc::ITermFileData;

pub(super) struct DirectoryPeer {
    user: String,
    authority: String,
    host_report_matched: bool,
}

// Only construct an authority from the configured peer. Normalize IP literals
// and DNS spelling without consulting DNS or accepting URL syntax in a hostname.
fn authority(host: &str) -> Option<String> {
    if let Some(addr) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return Some(format!("[{}]", addr.parse::<std::net::Ipv6Addr>().ok()?));
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(addr)) => return Some(addr.to_string()),
        Ok(IpAddr::V6(addr)) => return Some(format!("[{addr}]")),
        Err(_) => {}
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.split('.').any(|label| {
        label.is_empty()
            || !label
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    }) {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

fn directory_report(authority: &str, path: &str) -> Option<(Url, Arc<str>)> {
    let components = path.strip_prefix('/')?;
    if components.starts_with('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || components.split('/').any(|part| matches!(part, "." | ".."))
    {
        return None;
    }
    // Quote POSIX filenames before parsing a file URL. Otherwise a first
    // segment "C|" can become the Windows drive "C:", changing the directory.
    const PATH: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~')
        .remove(b'/');
    let raw: Arc<str> = format!("file://{authority}{}", utf8_percent_encode(path, PATH)).into();
    // Keep the original authority even when Url normalizes localhost away.
    let url = Url::parse(&raw).ok()?;
    Some((url, raw))
}

/// Fit a nonempty image into a nonempty viewport without upscaling it.
fn fit_automatic_image(
    (width, height): (u32, u32),
    (max_width, max_height): (usize, usize),
) -> (usize, usize) {
    if width as usize <= max_width && height as usize <= max_height {
        return (width as usize, height as usize);
    }

    // Cross-multiply the two scale factors so that rounding cannot leave
    // both axes looking too large. Keep the other axis at least one pixel.
    let width_limited = max_width as u128 * u128::from(height);
    let height_limited = max_height as u128 * u128::from(width);
    if width_limited <= height_limited {
        (
            max_width,
            (width_limited / u128::from(width)).max(1) as usize,
        )
    } else {
        (
            (height_limited / u128::from(height)).max(1) as usize,
            max_height,
        )
    }
}

impl TerminalState {
    /// A literal POSIX path from a shell integration that omits the host.
    pub(super) fn shell_posix_directory(&self, path: &str) -> Option<(Url, Arc<str>)> {
        let authority = self
            .iterm_directory_peer
            .as_ref()
            .map_or("", |peer| peer.authority.as_str());
        directory_report(authority, path)
    }

    /// Accept iTerm2 shell integration's RemoteHost and CurrentDir for this
    /// authenticated SSH user and destination. Reconnects require a new report.
    pub fn enable_iterm_directory_reports(&mut self, user: &str, host: &str) {
        self.iterm_directory_peer = authority(host).map(|authority| DirectoryPeer {
            user: user.to_owned(),
            authority,
            host_report_matched: false,
        });
        if self.current_dir.is_some() {
            self.set_reported_current_dir(None);
        }
    }

    pub(super) fn forget_iterm_reported_host(&mut self) {
        if let Some(peer) = &mut self.iterm_directory_peer {
            peer.host_report_matched = false;
        }
    }

    pub(super) fn iterm_remote_host(&mut self, report: &str) {
        let Some(peer) = &mut self.iterm_directory_peer else {
            return;
        };
        let matched = report.rsplit_once('@').is_some_and(|(user, host)| {
            !user.is_empty()
                && !user.chars().any(char::is_control)
                && user == peer.user
                && authority(host).as_ref() == Some(&peer.authority)
        });
        let keep_directory = matched && peer.host_report_matched;
        peer.host_report_matched = matched;
        if !keep_directory && self.current_dir.is_some() {
            self.set_reported_current_dir(None);
        }
    }

    pub(super) fn iterm_current_dir(&mut self, path: &str) {
        if let Some(peer) = self
            .iterm_directory_peer
            .as_ref()
            .filter(|peer| peer.host_report_matched)
        {
            self.set_reported_current_dir(directory_report(&peer.authority, path));
        }
    }

    pub(crate) fn set_image(&mut self, image: ITermFileData) {
        if !image.inline {
            if let Some(handler) = &self.download_handler {
                handler.save_to_downloads(image.name, image.data);
            } else {
                error!(
                    "Ignoring file download request name={:?} size={}",
                    image.name,
                    image.data.len()
                );
            }
            return;
        }

        let info = match dimensions(&image.data) {
            Ok(dims) => dims,
            Err(e) => {
                error!(
                    "Unable to decode image: {}: size={} {:?}",
                    e,
                    image.data.len(),
                    image
                );
                return;
            }
        };

        if let Err(err) = check_image_dimensions(info.width, info.height) {
            log::error!("{err:#}, {info:#?}");
            return;
        }

        if self.pixel_width == 0 || self.pixel_height == 0 {
            error!(
                "my pixel dimensions are wacky! {}x{}",
                self.pixel_width, self.pixel_height
            );
            return;
        }

        // Figure out the dimensions.
        let physical_cols = self.screen().physical_cols;
        let physical_rows = self.screen().physical_rows;
        let cell_pixel_width = self.pixel_width / physical_cols;
        let cell_pixel_height = self.pixel_height / physical_rows;

        let width = image.width.to_pixels(cell_pixel_width, physical_cols);
        let height = image.height.to_pixels(cell_pixel_height, physical_rows);

        // Compute any Automatic dimensions
        let aspect = info.width as f32 / info.height as f32;

        let (width, height) = match (width, height) {
            (None, None) => fit_automatic_image(
                (info.width, info.height),
                (self.pixel_width, self.pixel_height),
            ),
            (Some(w), None) => {
                let h = w as f32 / aspect;
                (w, h as usize)
            }
            (None, Some(h)) => {
                let w = h as f32 * aspect;
                (w as usize, h)
            }
            (Some(w), Some(_)) if image.preserve_aspect_ratio => {
                let h = w as f32 / aspect;
                (w, h as usize)
            }
            (Some(w), Some(h)) => (w, h),
        };

        let Ok(display_width) = <u32 as std::convert::TryFrom<usize>>::try_from(width) else {
            log::error!("Ignoring iTerm2 image with out-of-range display width {width}");
            return;
        };
        let Ok(display_height) = <u32 as std::convert::TryFrom<usize>>::try_from(height) else {
            log::error!("Ignoring iTerm2 image with out-of-range display height {height}");
            return;
        };
        if let Err(err) = check_image_dimensions(display_width, display_height) {
            log::error!("{err}");
            return;
        }

        let downscaled = (width < info.width as usize) || (height < info.height as usize);
        let data = match (downscaled, info.format) {
            (true, ImageFormat::Gif)
            | (true, ImageFormat::Png)
            | (true, ImageFormat::WebP)
            | (false, _) => {
                // Don't resample things that might be animations,
                // or things that don't need resampling
                ImageDataType::EncodedFile(image.data)
            }
            (true, _) => {
                let decoded = ::image::ImageReader::new(std::io::Cursor::new(&image.data))
                    .with_guessed_format()
                    .ok()
                    .and_then(|mut reader| {
                        let mut limits = ::image::Limits::default();
                        limits.max_image_width = Some(info.width);
                        limits.max_image_height = Some(info.height);
                        limits.max_alloc = Some(32 * 1024 * 1024);
                        reader.limits(limits);
                        reader.decode().ok()
                    });
                match decoded {
                    Some(im) => {
                        let im =
                            im.resize_exact(display_width, display_height, FilterType::CatmullRom);
                        let data = im.into_rgba8().into_vec();
                        ImageDataType::new_single_frame(display_width, display_height, data)
                    }
                    None => ImageDataType::EncodedFile(image.data),
                }
            }
        };

        let image_data = match self.raw_image_to_image_data(data) {
            Ok(d) => d,
            Err(err) => {
                log::error!("error processing image data: {err:#}");
                return;
            }
        };

        if let Err(err) = self.assign_image_to_cells(ImageAttachParams {
            image_width: width as u32,
            image_height: height as u32,
            source_width: None,
            source_height: None,
            source_origin_x: 0,
            source_origin_y: 0,
            cell_padding_left: 0,
            cell_padding_top: 0,
            z_index: 0,
            columns: None,
            rows: None,
            data: image_data,
            style: ImageAttachStyle::Iterm,
            image_id: None,
            placement_id: None,
            do_not_move_cursor: image.do_not_move_cursor,
        }) {
            log::error!("set iterm2 image: {:#}", err);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fit_automatic_image;

    #[test]
    fn automatic_images_fit_without_upscaling_or_dropping_a_dimension() {
        for (image, viewport, expected) in [
            ((12, 8), (16, 16), (12, 8)),
            ((24, 12), (16, 16), (16, 8)),
            ((12, 24), (16, 16), (8, 16)),
            ((20, 15), (16, 12), (16, 12)),
            ((10, 9), (5, 5), (5, 4)),
            ((1, 24), (16, 16), (1, 16)),
        ] {
            assert_eq!(fit_automatic_image(image, viewport), expected);
        }
    }
}
