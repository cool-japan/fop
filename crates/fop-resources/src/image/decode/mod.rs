//! Decoders, one module for each format
//!
//! Each has a function `probe`, which reads only what describes the picture, and
//! a function `decode`. The caller of `decode` has checked the number of pixels.

mod bmp;
mod exif;
#[cfg(feature = "gif")]
mod gif;
mod jpeg;
mod png;
#[cfg(feature = "tiff")]
mod tiff;

#[cfg(test)]
pub(super) mod tests;

pub(super) use jpeg::stream as jpeg_stream;

use super::{svg, ImageError, ImageFormat, ImageInfo, Raster};

/// More pixels than this are never decoded, also without a limit: JPEG files
/// cannot have many more, and sizes in bytes stay within 64 bits.
pub(super) const MAX_PIXELS: u64 = 1 << 32;

/// Reads the description of a picture
pub(super) fn probe(data: &[u8]) -> Result<ImageInfo, ImageError> {
    match ImageFormat::detect(data) {
        ImageFormat::Png => png::probe(data),
        ImageFormat::Jpeg => jpeg::probe(data),
        ImageFormat::Bmp => bmp::probe(data),
        #[cfg(feature = "gif")]
        ImageFormat::Gif => gif::probe(data),
        #[cfg(feature = "tiff")]
        ImageFormat::Tiff => tiff::probe(data),
        ImageFormat::Svg => svg::probe(data),
        format => Err(ImageError::UnsupportedFormat(format)),
    }
}

/// Decodes a picture that [`probe`] has accepted
pub(super) fn decode(format: ImageFormat, data: &[u8]) -> Result<Raster, ImageError> {
    match format {
        ImageFormat::Png => png::decode(data),
        ImageFormat::Jpeg => jpeg::decode(data),
        ImageFormat::Bmp => bmp::decode(data),
        #[cfg(feature = "gif")]
        ImageFormat::Gif => gif::decode(data),
        #[cfg(feature = "tiff")]
        ImageFormat::Tiff => tiff::decode(data),
        ImageFormat::Svg => Err(ImageError::unsupported(
            format,
            "only the layout engine for whole pages paints it, and as shapes",
        )),
        format => Err(ImageError::UnsupportedFormat(format)),
    }
}

/// `len` default values, or an error where the system does not have the memory
fn allocate<T: Clone + Default>(format: ImageFormat, len: u64) -> Result<Vec<T>, ImageError> {
    let no_memory = || ImageError::unsupported(format, "there is not enough memory for it");
    let len = usize::try_from(len).map_err(|_| no_memory())?;
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(len).map_err(|_| no_memory())?;
    buffer.resize(len, T::default());
    Ok(buffer)
}

fn array<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn be16(data: &[u8], at: usize) -> Option<u16> {
    array(data, at).map(u16::from_be_bytes)
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    array(data, at).map(u32::from_be_bytes)
}

fn le16(data: &[u8], at: usize) -> Option<u16> {
    array(data, at).map(u16::from_le_bytes)
}

fn le32(data: &[u8], at: usize) -> Option<u32> {
    array(data, at).map(u32::from_le_bytes)
}
