//! Writing PNG and JPEG files.

use fop_types::{FopError, Result};
use oxiarc_jpeg::{Density, EncodeOptions, InputColor, Subsampling};
use oxiarc_png::{BitDepth, ColorType, PixelDimensions, Unit};
use tiny_skia::Pixmap;

/// From this quality on, JPEG files keep the colours in the full resolution. Text
/// in colour gets fringes otherwise.
const FULL_COLOR_QUALITY: u8 = 90;

/// The resolution goes into the file in pixels per metre.
pub(super) fn png(pixmap: Pixmap, dpi: u32, transparent: bool) -> Result<Vec<u8>> {
    let error =
        |e: oxiarc_png::EncodingError| FopError::Generic(format!("PNG encoding failed: {e}"));
    let mut file = Vec::new();
    let mut encoder = oxiarc_png::Encoder::new(&mut file, pixmap.width(), pixmap.height());
    encoder.set_depth(BitDepth::Eight);
    let per_metre = (f64::from(dpi) / 0.0254).round() as u32;
    encoder.set_pixel_dims(Some(PixelDimensions {
        xppu: per_metre,
        yppu: per_metre,
        unit: Unit::Meter,
    }));
    let samples = if transparent {
        encoder.set_color(ColorType::Rgba);
        // PNG wants the pure colours, not those multiplied with alpha.
        pixmap.take_demultiplied()
    } else {
        encoder.set_color(ColorType::Rgb);
        opaque_samples(pixmap)
    };
    let mut writer = encoder.write_header().map_err(error)?;
    writer.write_image_data(&samples).map_err(error)?;
    writer.finish().map_err(error)?;
    Ok(file)
}

/// `quality` is from 1 to 100. A resolution of more than 65535 dpi does not fit into
/// the file and is left out.
pub(super) fn jpeg(pixmap: Pixmap, dpi: u32, quality: u8) -> Result<Vec<u8>> {
    let error = |e: String| FopError::Generic(format!("JPEG encoding failed: {e}"));
    let side = |pixels: u32| u16::try_from(pixels).map_err(|e| error(e.to_string()));
    let (width, height) = (side(pixmap.width())?, side(pixmap.height())?);
    let mut options = EncodeOptions {
        quality,
        // Not all programs read the larger divisors that low qualities would need.
        force_baseline: true,
        ..EncodeOptions::default()
    };
    if quality >= FULL_COLOR_QUALITY {
        options.subsampling = Subsampling::S444;
    }
    if let Ok(dpi) = u16::try_from(dpi) {
        options.density = Density {
            units: 1,
            x: dpi,
            y: dpi,
        };
    }
    let samples = opaque_samples(pixmap);
    oxiarc_jpeg::encode_to_vec_with_options(&samples, width, height, InputColor::Rgb, &options)
        .map_err(|e| error(e.to_string()))
}

/// The colours of an image without transparent parts, without the alpha values.
fn opaque_samples(pixmap: Pixmap) -> Vec<u8> {
    let mut samples = pixmap.take();
    let pixels = samples.len() / 4;
    for i in 0..pixels {
        samples.copy_within(i * 4..i * 4 + 3, i * 3);
    }
    samples.truncate(pixels * 3);
    samples
}
