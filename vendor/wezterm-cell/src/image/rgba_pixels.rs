use super::SixelImage;
use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

/// Single-frame pixels. Owned buffers are copied on clone, and sixel pixels
/// share their backing and reservation.
#[derive(Clone)]
pub struct RgbaPixels(Pixels);

#[derive(Clone)]
enum Pixels {
    Owned(Vec<u8>),
    Sixel(Arc<SixelImage>),
}

impl RgbaPixels {
    pub(super) fn from_sixel(image: SixelImage) -> Self {
        Self(Pixels::Sixel(Arc::new(image)))
    }

    pub fn as_slice(&self) -> &[u8] {
        match &self.0 {
            Pixels::Owned(data) => data,
            Pixels::Sixel(image) => image.pixels(),
        }
    }

    pub fn owned_mut(&mut self) -> Option<&mut Vec<u8>> {
        match &mut self.0 {
            Pixels::Owned(data) => Some(data),
            Pixels::Sixel(_) => None,
        }
    }

    pub fn into_owned(self) -> Option<Vec<u8>> {
        match self.0 {
            Pixels::Owned(data) => Some(data),
            Pixels::Sixel(_) => None,
        }
    }

    pub fn sixel(&self) -> Option<&Arc<SixelImage>> {
        match &self.0 {
            Pixels::Owned(_) => None,
            Pixels::Sixel(image) => Some(image),
        }
    }
}

impl From<Vec<u8>> for RgbaPixels {
    fn from(data: Vec<u8>) -> Self {
        Self(Pixels::Owned(data))
    }
}

impl Deref for RgbaPixels {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl PartialEq for RgbaPixels {
    fn eq(&self, other: &Self) -> bool {
        if let (Some(lhs), Some(rhs)) = (self.sixel(), other.sixel()) {
            if Arc::ptr_eq(lhs, rhs) {
                return true;
            }
        }
        self.as_slice() == other.as_slice()
    }
}

impl Eq for RgbaPixels {}

impl fmt::Debug for RgbaPixels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RgbaPixels")
            .field("len", &self.len())
            .finish()
    }
}

#[cfg(feature = "use_serde")]
impl serde::Serialize for RgbaPixels {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Serialize the same element sequence as the original Vec<u8> field.
        serde::Serialize::serialize(self.as_slice(), serializer)
    }
}

#[cfg(feature = "use_serde")]
impl<'de> serde::Deserialize<'de> for RgbaPixels {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <Vec<u8> as serde::Deserialize>::deserialize(deserializer).map(Self::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloned_owned_pixels_are_independent() {
        let source = RgbaPixels::from(vec![32, 64, 96, 255]);
        let mut copy = source.clone();
        copy.owned_mut().unwrap()[0] = 128;
        assert_eq!(source.as_slice(), &[32, 64, 96, 255]);
        assert_eq!(copy.into_owned().unwrap(), vec![128, 64, 96, 255]);
    }
}
