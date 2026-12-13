use sha2::{Digest, Sha256};
use std::fmt;
use std::sync::{Arc, Mutex};

/// Shared limits on the decoded sixel bytes and images retained by a session.
#[derive(Clone, Debug)]
pub struct SixelBudget(Arc<Budget>);

#[derive(Debug)]
struct Budget {
    max_bytes: usize,
    max_images: usize,
    used: Mutex<(usize, usize)>,
}

impl SixelBudget {
    pub fn new(max_bytes: usize, max_images: usize) -> Self {
        Self(Arc::new(Budget {
            max_bytes,
            max_images,
            used: Mutex::new((0, 0)),
        }))
    }

    /// Reserve pixels and one image together before allocating the decoded frame.
    pub fn try_reserve(&self, bytes: usize) -> Option<SixelReservation> {
        let mut used = self.0.used.lock().unwrap();
        let total_bytes = used.0.checked_add(bytes)?;
        let total_images = used.1.checked_add(1)?;
        if total_bytes > self.0.max_bytes || total_images > self.0.max_images {
            return None;
        }
        *used = (total_bytes, total_images);
        Some(SixelReservation {
            budget: Arc::clone(&self.0),
            bytes,
        })
    }

    /// Return currently reserved bytes and images, in that order.
    pub fn usage(&self) -> (usize, usize) {
        *self.0.used.lock().unwrap()
    }
}

/// One decoded frame's charge, released when its final backing reference drops.
#[derive(Debug)]
pub struct SixelReservation {
    budget: Arc<Budget>,
    bytes: usize,
}

impl Drop for SixelReservation {
    fn drop(&mut self) {
        let mut used = self.budget.used.lock().unwrap();
        used.0 -= self.bytes;
        used.1 -= 1;
    }
}

/// Immutable decoded pixels. An image's reservation accompanies its backing.
pub struct SixelImage {
    width: u32,
    height: u32,
    pixels: Box<[u8]>,
    hash: [u8; 32],
    _reservation: SixelReservation,
}

impl SixelImage {
    pub(super) fn new(
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        reservation: SixelReservation,
    ) -> Self {
        assert_eq!(pixels.len(), reservation.bytes, "invalid sixel reservation");
        let area = u64::from(width) * u64::from(height);
        let expected_len = area
            .checked_mul(4)
            .and_then(|bytes| usize::try_from(bytes).ok());
        assert!(
            expected_len == Some(pixels.len()) && !pixels.is_empty(),
            "invalid sixel frame dimensions"
        );

        let mut hasher = Sha256::new();
        hasher.update(b"w11term-sixel-rgba8-v1\0");
        hasher.update(width.to_le_bytes());
        hasher.update(height.to_le_bytes());
        hasher.update(&pixels);
        Self {
            width,
            height,
            pixels: pixels.into_boxed_slice(),
            hash: hasher.finalize().into(),
            _reservation: reservation,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn hash(&self) -> [u8; 32] {
        self.hash
    }
}

impl fmt::Debug for SixelImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SixelRgba8")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("data_of_len", &self.pixels.len())
            .field("hash", &self.hash)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{ImageData, ImageDataType};

    #[test]
    fn reservations_respect_both_limits_and_release_without_a_frame() {
        let budget = SixelBudget::new(12, 2);
        let full = budget.try_reserve(12).unwrap();
        assert!(budget.try_reserve(4).is_none());
        assert_eq!(budget.usage(), (12, 1));
        drop(full);

        let first = budget.try_reserve(4).unwrap();
        let second = budget.try_reserve(4).unwrap();
        assert!(budget.try_reserve(4).is_none());
        assert_eq!(budget.usage(), (8, 2));
        drop((first, second));
        assert_eq!(budget.usage(), (0, 0));
    }

    #[test]
    fn cloned_frame_keeps_pixels_charged_until_last_reference() {
        let budget = SixelBudget::new(4, 1);
        let reservation = budget.try_reserve(4).unwrap();
        let image = ImageData::with_data(ImageDataType::new_sixel_frame(
            1,
            1,
            vec![32, 64, 96, 255],
            reservation,
        ));
        let mut snapshot = image.data().clone();
        assert_eq!(image.len(), 4);
        assert_eq!(snapshot.dimensions().unwrap(), (1, 1));
        let ImageDataType::Rgba8 { data, .. } = &mut snapshot else {
            panic!("expected decoded pixels");
        };
        assert!(data.sixel().is_some());
        assert!(data.owned_mut().is_none());
        drop(image);
        assert_eq!(budget.usage(), (4, 1));
        assert!(budget.try_reserve(4).is_none());
        drop(snapshot);
        assert_eq!(budget.usage(), (0, 0));
        assert!(budget.try_reserve(4).is_some());
    }

    #[test]
    fn sixel_identity_binds_dimensions_and_protocol() {
        let budget = SixelBudget::new(16, 2);
        let pixels = vec![32, 64, 96, 255, 96, 64, 32, 255];
        let wide =
            ImageDataType::new_sixel_frame(2, 1, pixels.clone(), budget.try_reserve(8).unwrap());
        let tall =
            ImageDataType::new_sixel_frame(1, 2, pixels.clone(), budget.try_reserve(8).unwrap());
        assert_ne!(wide.compute_hash(), tall.compute_hash());
        assert_ne!(wide.compute_hash(), ImageDataType::hash_bytes(&pixels));
    }
}
