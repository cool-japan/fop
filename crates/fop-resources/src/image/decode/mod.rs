//! Decoders, one module for each format

mod bmp;
#[cfg(feature = "gif")]
mod gif;
mod jpeg;
mod png;
#[cfg(feature = "tiff")]
mod tiff;
