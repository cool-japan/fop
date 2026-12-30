//! Image XObject decoding for PDF rendering

use crate::diagnostics::Diagnostics;
use crate::error::{PdfRenderError, Result};
use crate::filters::ImageCodec;
use crate::limits::Limits;
use crate::parser::{Objects, PdfDictionary, PdfDocument, PdfObject};
use oxiarc_jpeg::{DecodeLimits, DecodeOptions, JpegError, PixelFormat};

/// A decoded image ready for rasterization
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    /// RGBA pixel data (row-major, top-to-bottom)
    pub pixels: Vec<u8>,
}

impl DecodedImage {
    /// Width times height
    pub fn pixel_count(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// Decode an image XObject.
    ///
    /// An image that cannot be decoded is an error; one that is only
    /// approximated is reported in `diagnostics`. The bytes that the filters
    /// handle are added to `work`.
    pub(crate) fn from_xobject(
        doc: &PdfDocument,
        dict: &PdfDictionary,
        raw: &[u8],
        diagnostics: &Diagnostics,
        work: &mut usize,
    ) -> Result<Self> {
        // Refuse a declared size over the limit before decompressing.
        dimensions(doc.objects(), dict, doc.limits())?;
        let (data, codec) = doc.decode_image_data(dict, raw, work)?;
        let objects = doc.objects();
        let palette = palette(doc, dict, diagnostics, work)?;
        let palette = palette.as_deref();
        let limits = doc.limits();
        let image = Self::decode(objects, dict, palette, &data, codec, limits, diagnostics)?;
        let (mask, raw) = match objects.get(dict, "SMask") {
            None => return Ok(image),
            Some(PdfObject::Stream(mask, raw)) => (mask, raw),
            Some(_) => {
                diagnostics.malformed("/SMask of an image is not an image; it is ignored");
                return Ok(image);
            }
        };
        if objects.get(mask, "Matte").is_some() {
            diagnostics.unsupported("/Matte of a soft mask is ignored");
        }
        if objects.name(mask, "ColorSpace") != Some("DeviceGray") {
            diagnostics.malformed("/SMask of an image is not gray; it is ignored");
            return Ok(image);
        }
        dimensions(objects, mask, limits)?;
        let (data, codec) = doc.decode_image_data(mask, raw, work)?;
        let mask = Self::decode(objects, mask, None, &data, codec, limits, diagnostics)?;
        Ok(image.with_opacity(&mask, limits))
    }

    /// This image with the brightness of another one as its opacity. Both are stretched to
    /// the same place (ISO 32000-1, 11.6.5.3), so the finer one determines the size.
    fn with_opacity(self, mask: &Self, limits: &Limits) -> Self {
        let (mut width, mut height) = (self.width.max(mask.width), self.height.max(mask.height));
        if check_size(width, height, limits).is_err() {
            (width, height) = (self.width, self.height);
        }
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            for x in 0..width {
                let [r, g, b, a] = self.at((x, y), (width, height));
                let [opacity, ..] = mask.at((x, y), (width, height));
                pixels.extend_from_slice(&[r, g, b, crate::paint::scale(a, opacity)]);
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    /// The pixel at a place in a grid of another size
    fn at(&self, (x, y): (u32, u32), (columns, rows): (u32, u32)) -> [u8; 4] {
        let nearest = |i: u32, count: u32, own: u32| {
            let middle = (2 * u64::from(i) + 1) * u64::from(own);
            (middle / (2 * u64::from(count))) as usize
        };
        let (x, y) = (
            nearest(x, columns, self.width),
            nearest(y, rows, self.height),
        );
        let start = (y * self.width as usize + x) * 4;
        let pixel = self.pixels.get(start..start + 4);
        pixel.map_or([0, 0, 0, 255], |p| [p[0], p[1], p[2], p[3]])
    }

    /// Decode image data to which all filters but `codec` have been applied
    fn decode(
        objects: &Objects,
        dict: &PdfDictionary,
        palette: Option<&[[u8; 3]]>,
        data: &[u8],
        codec: Option<ImageCodec>,
        limits: &Limits,
        diagnostics: &Diagnostics,
    ) -> Result<Self> {
        if let Some(PdfObject::Boolean(true)) = objects.get(dict, "ImageMask") {
            return Err(PdfRenderError::Unsupported("image masks".to_string()));
        }
        if objects.get(dict, "Mask").is_some() {
            diagnostics.unsupported("/Mask of an image; it is drawn opaque");
        }

        let image = match codec {
            Some(ImageCodec::Jpeg) => {
                let ranges = decode_array(objects, dict, diagnostics);
                decode_jpeg(data, ranges.as_deref(), limits)?
            }
            // Samples may begin with any bytes, such as the FF D8 FF of a JPEG
            // file, but hardly with the whole signature of a PNG file.
            None if data.starts_with(b"\x89PNG\r\n\x1A\n") => {
                diagnostics.malformed("an image consists of a PNG file instead of samples");
                decode_png(data, limits)?
            }
            None => return decode_raw(objects, dict, palette, data, limits, diagnostics),
        };
        if dimensions(objects, dict, limits)? != (image.width, image.height) {
            diagnostics.malformed("/Width and /Height of an image differ from its data");
        }
        Ok(image)
    }
}

/// Declared size of an image, checked against the limits
fn dimensions(objects: &Objects, dict: &PdfDictionary, limits: &Limits) -> Result<(u32, u32)> {
    let read = |key| {
        objects
            .integer(dict, key)
            .and_then(|value| u32::try_from(value).ok())
            .filter(|&value| value > 0)
            .ok_or_else(|| PdfRenderError::Image(format!("/{key} is missing or not positive")))
    };
    let (width, height) = (read("Width")?, read("Height")?);
    check_size(width, height, limits)?;
    Ok((width, height))
}

fn check_size(width: u32, height: u32, limits: &Limits) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(PdfRenderError::Image("the image is empty".to_string()));
    }
    if u64::from(width) * u64::from(height) > limits.max_image_pixels {
        return Err(PdfRenderError::LimitExceeded(format!(
            "image of {width} x {height} pixels (limit: {} pixels)",
            limits.max_image_pixels
        )));
    }
    Ok(())
}

/// Bytes that a decoder may allocate for an image within the limits: four
/// channels of up to 16 bits
fn max_decoder_bytes(limits: &Limits) -> usize {
    usize::try_from(limits.max_image_pixels.saturating_mul(8)).unwrap_or(usize::MAX)
}

fn decode_jpeg(data: &[u8], ranges: Option<&[[f64; 2]]>, limits: &Limits) -> Result<DecodedImage> {
    /// Room for the padding to whole blocks: up to 31 more columns and rows of
    /// at most 65 535 pixels, eight bytes each
    const BLOCK_PADDING: u64 = 64 << 20;
    let error = |e: JpegError| PdfRenderError::Image(format!("JPEG: {e}"));
    let samples_limit = limits.max_image_pixels.saturating_mul(8);
    let options = DecodeOptions {
        limits: DecodeLimits {
            // Checked below, for the error of this crate
            max_pixels: u64::MAX,
            max_output_bytes: samples_limit,
            max_coefficient_bytes: samples_limit.saturating_add(BLOCK_PADDING),
            ..DecodeLimits::default()
        },
        ..DecodeOptions::default()
    };
    let mut decoder = oxiarc_jpeg::Decoder::with_options(data, options);
    let info = decoder.read_info().map_err(error)?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    check_size(width, height, limits)?;
    let format = info.pixel_format();
    if format.is_wide() {
        return Err(PdfRenderError::Unsupported(format!(
            "JPEG with {} bits per sample",
            info.precision
        )));
    }
    if !matches!(
        format,
        PixelFormat::L8 | PixelFormat::Rgb8 | PixelFormat::Cmyk8
    ) {
        return Err(PdfRenderError::Unsupported(format!(
            "JPEG with {} components",
            info.num_components
        )));
    }
    let mut samples = decoder.decode().map_err(error)?;
    // The decoder inverts the inks of files with an Adobe marker. PDF does not: it has
    // /Decode for that.
    let is_inverted = format == PixelFormat::Cmyk8 && info.has_adobe;
    if is_inverted {
        samples.iter_mut().for_each(|sample| *sample = !*sample);
    }
    if let Some(ranges) = ranges {
        let tables: Vec<[u8; 256]> = ranges.iter().map(|range| range_table(*range)).collect();
        if tables.len() != usize::from(info.num_components) {
            return Err(PdfRenderError::Image(
                "/Decode does not fit the number of components".to_string(),
            ));
        }
        for pixel in samples.chunks_exact_mut(tables.len()) {
            for (sample, table) in pixel.iter_mut().zip(&tables) {
                *sample = table[usize::from(*sample)];
            }
        }
    }

    let pixels = match format {
        PixelFormat::Rgb8 => samples
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        PixelFormat::Cmyk8 => samples
            .chunks_exact(4)
            .flat_map(|c| {
                let light = |ink: u8| f32::from(!ink);
                let k = light(c[3]);
                let [r, g, b] = [c[0], c[1], c[2]].map(|ink| (light(ink) * k / 255.0) as u8);
                [r, g, b, 255]
            })
            .collect(),
        _ => samples.iter().flat_map(|&g| [g, g, g, 255]).collect(),
    };
    Ok(DecodedImage {
        width,
        height,
        pixels,
    })
}

fn decode_png(data: &[u8], limits: &Limits) -> Result<DecodedImage> {
    let mut decoder = oxiarc_png::Decoder::new(data);
    decoder.set_decode_limits(
        // Width and height are checked below, for the error of this crate.
        oxiarc_png::DecodeLimits::default()
            .with_max_width(u32::MAX)
            .with_max_height(u32::MAX)
            .with_max_pixels(u64::MAX)
            .with_max_alloc_bytes(max_decoder_bytes(limits)),
    );
    // Expand palette-indexed images to RGB/RGBA and strip 16-bit channels to
    // 8-bit so the match arms below always deal with 8-bit-per-channel data.
    // For an Indexed image without a tRNS chunk this yields ColorType::Rgb;
    // with a tRNS chunk it yields ColorType::Rgba.
    decoder.set_transformations(oxiarc_png::Transformations::normalize_to_color8());

    let mut reader = decoder
        .read_info()
        .map_err(|e: oxiarc_png::DecodingError| PdfRenderError::Image(e.to_string()))?;

    check_size(reader.info().width, reader.info().height, limits)?;

    // Capture palette and transparency before next_frame.  These are only
    // consulted by the Indexed fallback arm below (reached only when the decoder
    // did not fire the EXPAND transformation for some reason).
    let palette_data: Vec<u8> = reader
        .info()
        .palette
        .as_deref()
        .map(|s| s.to_vec())
        .unwrap_or_default();
    let trns_data: Vec<u8> = reader
        .info()
        .trns
        .as_deref()
        .map(|s| s.to_vec())
        .unwrap_or_default();

    let buf_size = reader.output_buffer_size().ok_or_else(|| {
        PdfRenderError::Image("PNG: could not determine output buffer size".to_string())
    })?;
    let mut buf = vec![0u8; buf_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e: oxiarc_png::DecodingError| PdfRenderError::Image(e.to_string()))?;
    let frame = &buf[..info.buffer_size()];
    let w = info.width;
    let h = info.height;

    let rgba = match info.color_type {
        oxiarc_png::ColorType::Rgb => frame
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        oxiarc_png::ColorType::Rgba => frame.to_vec(),
        oxiarc_png::ColorType::Grayscale => frame.iter().flat_map(|&g| [g, g, g, 255u8]).collect(),
        oxiarc_png::ColorType::GrayscaleAlpha => frame
            .chunks_exact(2)
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        oxiarc_png::ColorType::Indexed => {
            // Fallback: EXPAND did not fire.  Each byte in `frame` is a palette
            // index; expand to RGBA by looking up the PLTE (and tRNS) data saved
            // above before next_frame was called.
            expand_indexed_png(frame, w, h, &palette_data, &trns_data)
        }
    };
    Ok(DecodedImage {
        width: w,
        height: h,
        pixels: rgba,
    })
}

/// Expand raw palette-index bytes into RGBA by consulting PLTE / tRNS data.
///
/// `indices`: one byte per pixel – the palette index.
/// `palette`: PLTE chunk bytes – `[R, G, B]` triples, one per index entry.
/// `trns`:    tRNS chunk bytes – one alpha byte per index entry (may be shorter
///            than the palette, in which case remaining entries are fully opaque).
fn expand_indexed_png(indices: &[u8], w: u32, h: u32, palette: &[u8], trns: &[u8]) -> Vec<u8> {
    let total_pixels = (w as usize).saturating_mul(h as usize);
    let mut rgba = Vec::with_capacity(total_pixels * 4);

    for &idx in indices.iter().take(total_pixels) {
        let i = idx as usize;
        let base = i * 3;
        let r = palette.get(base).copied().unwrap_or(0);
        let g = palette.get(base + 1).copied().unwrap_or(0);
        let b = palette.get(base + 2).copied().unwrap_or(0);
        let a = trns.get(i).copied().unwrap_or(255);
        rgba.extend_from_slice(&[r, g, b, a]);
    }
    rgba
}

/// The values that the lowest and the highest sample of each component stand for
/// (`/Decode`, ISO 32000-1, 8.9.5.2); `None` for the usual ones
fn decode_array(
    objects: &Objects,
    dict: &PdfDictionary,
    diagnostics: &Diagnostics,
) -> Option<Vec<[f64; 2]>> {
    objects.get(dict, "Decode")?;
    let values = objects.array(dict, "Decode").unwrap_or(&[]);
    let number = |value| objects.resolve(value)?.as_real().filter(|v| v.is_finite());
    // No colour space here has more components.
    let numbers: Option<Vec<f64>> = values.iter().take(9).map(number).collect();
    match numbers.filter(|numbers| matches!(numbers.len(), 2 | 6 | 8)) {
        Some(numbers) => Some(numbers.chunks_exact(2).map(|v| [v[0], v[1]]).collect()),
        None => {
            diagnostics.malformed("/Decode array of an image is ignored");
            None
        }
    }
}

/// What samples of eight bits become with a range of `/Decode`
fn range_table([low, high]: [f64; 2]) -> [u8; 256] {
    std::array::from_fn(|sample| {
        let value = low + (high - low) * sample as f64 / 255.0;
        (value * 255.0).round().clamp(0.0, 255.0) as u8
    })
}

/// Colours that the samples of an Indexed colour space stand for (ISO 32000-1, 8.6.6.3);
/// `None` for any other colour space
fn palette(
    doc: &PdfDocument,
    dict: &PdfDictionary,
    diagnostics: &Diagnostics,
    work: &mut usize,
) -> Result<Option<Vec<[u8; 3]>>> {
    let objects = doc.objects();
    let Some(items) = objects.array(dict, "ColorSpace") else {
        return Ok(None);
    };
    let item = |i: usize| items.get(i).and_then(|item| objects.resolve(item));
    if !matches!(item(0).and_then(PdfObject::as_name), Some("Indexed" | "I")) {
        return Ok(None);
    }
    let malformed = || PdfRenderError::Image("malformed Indexed colour space".to_string());
    let count = components(objects, item(1), diagnostics)?;
    let highest = item(2).and_then(PdfObject::as_integer);
    let highest = highest.filter(|highest| (0..=255).contains(highest));
    let highest = highest.ok_or_else(malformed)? as usize;
    let bytes = match item(3) {
        Some(PdfObject::String(bytes)) => bytes.clone(),
        Some(PdfObject::Stream(dict, raw)) => {
            let (bytes, _) = doc.decode_image_data(dict, raw, work)?;
            bytes
        }
        _ => return Err(malformed()),
    };
    let colors = bytes.chunks_exact(count).take(highest + 1);
    let colors: Vec<[u8; 3]> = colors.map(rgb).collect();
    if colors.len() <= highest {
        diagnostics.malformed("the palette of an image is too short; the rest is black");
    }
    Ok(Some(colors))
}

/// The colour of one, three or four components
fn rgb(values: &[u8]) -> [u8; 3] {
    match *values {
        [gray] => [gray; 3],
        [r, g, b] => [r, g, b],
        [c, m, y, k] => [c, m, y].map(|ink| {
            let [ink, k] = [ink, k].map(|v| f32::from(v) / 255.0);
            ((1.0 - ink) * (1.0 - k) * 255.0) as u8
        }),
        _ => [0; 3],
    }
}

/// Number of components of a colour space whose samples can be converted
fn components(
    objects: &Objects,
    space: Option<&PdfObject>,
    diagnostics: &Diagnostics,
) -> Result<usize> {
    let approximated = |name: &str, components| {
        diagnostics.unsupported(format!(
            "colour space {name} of an image; the device colour space is used"
        ));
        Ok(components)
    };
    let unsupported = |name: &str| {
        Err(PdfRenderError::Unsupported(format!(
            "colour space {} of an image",
            crate::diagnostics::printable(name)
        )))
    };
    let (name, parameters) = match space {
        Some(PdfObject::Name(name)) => (name.as_str(), None),
        Some(PdfObject::Array(items)) => (
            items
                .first()
                .and_then(|name| objects.resolve(name)?.as_name())
                .unwrap_or("?"),
            items.get(1).and_then(|item| objects.resolve(item)),
        ),
        _ => {
            return Err(PdfRenderError::Image(
                "/ColorSpace is missing or malformed".to_string(),
            ))
        }
    };
    match name {
        "DeviceGray" | "G" => Ok(1),
        "DeviceRGB" | "RGB" => Ok(3),
        "DeviceCMYK" | "CMYK" => Ok(4),
        "CalGray" => approximated(name, 1),
        "CalRGB" => approximated(name, 3),
        "ICCBased" => {
            let count = parameters
                .and_then(PdfObject::as_dict)
                .and_then(|stream| objects.integer(stream, "N"));
            match count {
                Some(1) => approximated(name, 1),
                Some(3) => approximated(name, 3),
                Some(4) => approximated(name, 4),
                _ => unsupported(name),
            }
        }
        _ => unsupported(name),
    }
}

/// Convert uncompressed samples to RGBA (ISO 32000-1 §8.9.5.2)
fn decode_raw(
    objects: &Objects,
    dict: &PdfDictionary,
    palette: Option<&[[u8; 3]]>,
    data: &[u8],
    limits: &Limits,
    diagnostics: &Diagnostics,
) -> Result<DecodedImage> {
    let (width, height) = dimensions(objects, dict, limits)?;
    let components = match palette {
        Some(_) => 1,
        None => components(objects, objects.get(dict, "ColorSpace"), diagnostics)?,
    };
    let bits = match objects.integer(dict, "BitsPerComponent") {
        Some(bits @ (1 | 2 | 4 | 8)) => bits as usize,
        Some(16) if palette.is_none() => 16,
        _ => {
            return Err(PdfRenderError::Image(
                "/BitsPerComponent is missing or invalid".to_string(),
            ))
        }
    };
    let ranges = decode_array(objects, dict, diagnostics);
    if ranges
        .as_ref()
        .is_some_and(|ranges| ranges.len() != components)
    {
        return Err(PdfRenderError::Image(
            "/Decode does not fit the number of components".to_string(),
        ));
    }
    // What each possible sample stands for: an amount of 255, or a number of a colour
    let highest = (1u16 << bits.min(8)) - 1;
    let usual = [
        0.0,
        if palette.is_some() {
            f64::from(highest)
        } else {
            1.0
        },
    ];
    let unit = if palette.is_some() { 1.0 } else { 255.0 };
    let tables: Vec<[u8; 256]> = (0..components)
        .map(|i| {
            let range = ranges.as_ref().and_then(|ranges| ranges.get(i));
            let [low, high] = *range.unwrap_or(&usual);
            std::array::from_fn(|sample| {
                let value = low + (high - low) * sample as f64 / f64::from(highest);
                (value * unit).round().clamp(0.0, 255.0) as u8
            })
        })
        .collect();

    // The size is limited, so none of these products can overflow.
    let (columns, rows) = (width as usize, height as usize);
    let row_bytes = (columns * components * bits).div_ceil(8);
    if data.len() < row_bytes * rows {
        diagnostics.image("the image data is shorter than its size requires; the rest is black");
    }

    let mut pixels = Vec::with_capacity(columns * rows * 4);
    for row in 0..rows {
        let row_data = data.get(row * row_bytes..).unwrap_or(&[]);
        for column in 0..columns {
            let mut values = [0u8; 4];
            let mut complete = true;
            for (i, (value, table)) in values.iter_mut().zip(&tables).enumerate() {
                match sample(row_data, column * components + i, bits) {
                    Some(sample) => *value = table[usize::from(sample)],
                    None => complete = false,
                }
            }
            let [r, g, b] = match palette {
                _ if !complete => [0; 3],
                Some(colors) => *colors.get(usize::from(values[0])).unwrap_or(&[0; 3]),
                None => rgb(&values[..components]),
            };
            pixels.extend_from_slice(&[r, g, b, 255]);
        }
    }
    Ok(DecodedImage {
        width,
        height,
        pixels,
    })
}

/// Sample `index` of a row; of one with 16 bits, the upper eight
fn sample(row: &[u8], index: usize, bits: usize) -> Option<u8> {
    match bits {
        8 => row.get(index).copied(),
        16 => row.get(index * 2).copied(),
        _ => {
            let byte = row.get(index * bits / 8)?;
            let shift = 8 - bits - index * bits % 8;
            Some(byte >> shift & ((1u8 << bits) - 1))
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::{PdfDictionary, PdfObject};
    use std::collections::HashMap;

    fn decode(dict: &PdfDictionary, data: &[u8]) -> Result<DecodedImage> {
        DecodedImage::decode(
            &Objects::default(),
            dict,
            None,
            data,
            None,
            &Limits::default(),
            &Diagnostics::default(),
        )
    }

    // -----------------------------------------------------------------------
    // Helper: build a minimal PdfDictionary for an image XObject
    // -----------------------------------------------------------------------

    fn make_image_dict(
        width: i64,
        height: i64,
        bits: i64,
        color_space: &str,
        filter: Option<&str>,
    ) -> PdfDictionary {
        let mut map = HashMap::new();
        map.insert("Subtype".to_string(), PdfObject::Name("Image".to_string()));
        map.insert("Width".to_string(), PdfObject::Integer(width));
        map.insert("Height".to_string(), PdfObject::Integer(height));
        map.insert("BitsPerComponent".to_string(), PdfObject::Integer(bits));
        map.insert(
            "ColorSpace".to_string(),
            PdfObject::Name(color_space.to_string()),
        );
        if let Some(f) = filter {
            map.insert("Filter".to_string(), PdfObject::Name(f.to_string()));
        }
        PdfDictionary(map)
    }

    // -----------------------------------------------------------------------
    // DecodedImage::decode — raw image data
    // -----------------------------------------------------------------------

    #[test]
    fn test_decode_raw_rgb_1x1() {
        let dict = make_image_dict(1, 1, 8, "DeviceRGB", None);
        let data = vec![255u8, 0, 0]; // red pixel
        let img = decode(&dict, &data).expect("decode should succeed");
        assert_eq!(img.width, 1);
        assert_eq!(img.height, 1);
        assert_eq!(img.pixels.len(), 4); // RGBA
        assert_eq!(img.pixels[0], 255); // R
        assert_eq!(img.pixels[1], 0); // G
        assert_eq!(img.pixels[2], 0); // B
        assert_eq!(img.pixels[3], 255); // A (fully opaque)
    }

    #[test]
    fn test_decode_raw_rgb_2x2() {
        let dict = make_image_dict(2, 2, 8, "DeviceRGB", None);
        // 4 pixels, each RGB = [R, G, B]
        let data: Vec<u8> = vec![
            255, 0, 0, // pixel (0,0): red
            0, 255, 0, // pixel (0,1): green
            0, 0, 255, // pixel (1,0): blue
            255, 255, 255, // pixel (1,1): white
        ];
        let img = decode(&dict, &data).expect("decode");
        assert_eq!(img.width, 2);
        assert_eq!(img.height, 2);
        assert_eq!(img.pixels.len(), 16); // 4 pixels * 4 channels
    }

    #[test]
    fn test_decode_raw_gray_1x1() {
        let dict = make_image_dict(1, 1, 8, "DeviceGray", None);
        let data = vec![128u8]; // 50% gray
        let img = decode(&dict, &data).expect("decode");
        assert_eq!(img.width, 1);
        assert_eq!(img.height, 1);
        assert_eq!(img.pixels.len(), 4);
        // Gray: R == G == B == 128
        assert_eq!(img.pixels[0], 128);
        assert_eq!(img.pixels[1], 128);
        assert_eq!(img.pixels[2], 128);
        assert_eq!(img.pixels[3], 255);
    }

    #[test]
    fn test_decode_raw_gray_white() {
        let dict = make_image_dict(1, 1, 8, "DeviceGray", None);
        let data = vec![255u8];
        let img = decode(&dict, &data).expect("decode");
        assert_eq!(&img.pixels[0..3], &[255u8, 255, 255]);
    }

    #[test]
    fn test_decode_raw_gray_black() {
        let dict = make_image_dict(1, 1, 8, "DeviceGray", None);
        let data = vec![0u8];
        let img = decode(&dict, &data).expect("decode");
        assert_eq!(&img.pixels[0..3], &[0u8, 0, 0]);
    }

    #[test]
    fn test_decode_raw_cmyk_1x1() {
        // CMYK pure black: C=0, M=0, Y=0, K=255
        let dict = make_image_dict(1, 1, 8, "DeviceCMYK", None);
        let data = vec![0u8, 0, 0, 255]; // K=255 = pure black
        let img = decode(&dict, &data).expect("decode");
        assert_eq!(img.pixels.len(), 4);
        // (1-0)*(1-1)*255 = 0 for all channels
        assert_eq!(img.pixels[0], 0); // R
        assert_eq!(img.pixels[1], 0); // G
        assert_eq!(img.pixels[2], 0); // B
    }

    #[test]
    fn test_decode_raw_cmyk_white() {
        // CMYK white: C=0, M=0, Y=0, K=0
        let dict = make_image_dict(1, 1, 8, "DeviceCMYK", None);
        let data = vec![0u8, 0, 0, 0];
        let img = decode(&dict, &data).expect("decode");
        // (1-0)*(1-0)*255 = 255 for all channels
        assert_eq!(img.pixels[0], 255); // R
        assert_eq!(img.pixels[1], 255); // G
        assert_eq!(img.pixels[2], 255); // B
    }

    #[test]
    fn test_decode_width_height_extraction() {
        let dict = make_image_dict(100, 200, 8, "DeviceRGB", None);
        let data = vec![0u8; 100 * 200 * 3];
        let img = decode(&dict, &data).expect("decode");
        assert_eq!(img.width, 100);
        assert_eq!(img.height, 200);
    }

    #[test]
    fn test_decode_pixel_count_equals_width_times_height_times_4() {
        let w = 4u32;
        let h = 3u32;
        let dict = make_image_dict(w as i64, h as i64, 8, "DeviceRGB", None);
        let data = vec![0u8; (w * h * 3) as usize];
        let img = decode(&dict, &data).expect("decode");
        assert_eq!(img.pixels.len(), (w * h * 4) as usize);
    }

    #[test]
    fn test_decode_short_data_pads_with_black() {
        // Provide too-short data: missing rows should be padded with black
        let dict = make_image_dict(2, 2, 8, "DeviceRGB", None);
        let data = vec![255u8, 255, 255, 255, 255, 255]; // only 2 of 4 pixels
        let img = decode(&dict, &data).expect("decode");
        assert_eq!(img.width, 2);
        assert_eq!(img.height, 2);
        assert_eq!(img.pixels.len(), 16);
        // Second row should be padded with black (0,0,0,255)
        assert_eq!(img.pixels[8], 0); // row 1, col 0, R
        assert_eq!(img.pixels[9], 0); // row 1, col 0, G
        assert_eq!(img.pixels[10], 0); // row 1, col 0, B
    }

    #[test]
    fn test_decode_flatedecode_filter_treated_as_raw() {
        // FlateDecode filter means the stream is already decoded (in our parser)
        let dict = make_image_dict(1, 1, 8, "DeviceRGB", Some("FlateDecode"));
        let data = vec![0u8, 128, 255]; // one RGB pixel
        let img = decode(&dict, &data).expect("decode with FlateDecode");
        assert_eq!(img.pixels[0], 0); // R
        assert_eq!(img.pixels[1], 128); // G
        assert_eq!(img.pixels[2], 255); // B
        assert_eq!(img.pixels[3], 255); // A
    }

    // -----------------------------------------------------------------------
    // decode_raw helper — internal function, tested via DecodedImage::decode
    // -----------------------------------------------------------------------

    #[test]
    fn test_decode_raw_all_channels_opaque() {
        let dict = make_image_dict(3, 1, 8, "DeviceRGB", None);
        let data: Vec<u8> = vec![
            10, 20, 30, // pixel 0
            40, 50, 60, // pixel 1
            70, 80, 90, // pixel 2
        ];
        let img = decode(&dict, &data).expect("decode");
        // Check alpha is always 255
        for i in 0..3 {
            assert_eq!(
                img.pixels[i * 4 + 3],
                255,
                "Alpha at pixel {} should be 255",
                i
            );
        }
    }

    // -----------------------------------------------------------------------
    // Image XObject detection helpers
    // -----------------------------------------------------------------------

    #[test]
    fn test_image_dict_subtype_is_image() {
        let dict = make_image_dict(1, 1, 8, "DeviceRGB", None);
        assert_eq!(dict.get_name("Subtype"), Some("Image"));
    }

    #[test]
    fn test_image_dict_width_height_bits() {
        let dict = make_image_dict(640, 480, 8, "DeviceRGB", None);
        assert_eq!(dict.get_integer("Width"), Some(640));
        assert_eq!(dict.get_integer("Height"), Some(480));
        assert_eq!(dict.get_integer("BitsPerComponent"), Some(8));
    }

    #[test]
    fn test_image_dict_colorspace_device_gray() {
        let dict = make_image_dict(1, 1, 8, "DeviceGray", None);
        assert_eq!(dict.get_name("ColorSpace"), Some("DeviceGray"));
    }

    #[test]
    fn test_image_dict_colorspace_device_cmyk() {
        let dict = make_image_dict(1, 1, 8, "DeviceCMYK", None);
        assert_eq!(dict.get_name("ColorSpace"), Some("DeviceCMYK"));
    }

    #[test]
    fn test_image_dict_filter_dct_decode() {
        let dict = make_image_dict(1, 1, 8, "DeviceRGB", Some("DCTDecode"));
        assert_eq!(dict.get_name("Filter"), Some("DCTDecode"));
    }

    #[test]
    fn test_image_dict_filter_flatedecode() {
        let dict = make_image_dict(1, 1, 8, "DeviceRGB", Some("FlateDecode"));
        assert_eq!(dict.get_name("Filter"), Some("FlateDecode"));
    }

    #[test]
    fn test_image_dict_no_filter() {
        let dict = make_image_dict(1, 1, 8, "DeviceRGB", None);
        assert_eq!(dict.get_name("Filter"), None);
    }

    // -----------------------------------------------------------------------
    // Indexed PNG palette expansion (the bug fix)
    // -----------------------------------------------------------------------

    /// Build a 2×2 indexed-color PNG in memory with a known palette and verify
    /// that `decode_png` returns the correct RGB colours, not gray noise.
    ///
    /// Palette:  index 0 → red  (255,   0,   0)
    ///           index 1 → blue (  0,   0, 255)
    ///
    /// Pixel layout (row-major):
    ///   (0,0) = 0 → red,   (0,1) = 1 → blue
    ///   (1,0) = 1 → blue,  (1,1) = 0 → red
    #[test]
    fn test_decode_png_indexed_expands_palette() {
        // ------------------------------------------------------------------
        // Encode a tiny indexed PNG with the encoder of `oxiarc-png`.
        // ------------------------------------------------------------------
        let mut png_bytes: Vec<u8> = Vec::new();
        {
            let mut encoder = oxiarc_png::Encoder::new(&mut png_bytes, 2, 2);
            encoder.set_color(oxiarc_png::ColorType::Indexed);
            encoder.set_depth(oxiarc_png::BitDepth::Eight);
            // PLTE: entry 0 = red, entry 1 = blue (3 bytes each)
            encoder.set_palette(vec![255u8, 0, 0, 0, 0, 255]);
            let mut writer = encoder
                .write_header()
                .expect("png::Encoder::write_header should succeed");
            writer
                .write_image_data(&[0u8, 1, 1, 0])
                .expect("png::Writer::write_image_data should succeed");
        }

        // Sanity: the bytes should begin with the PNG signature.
        assert!(
            png_bytes.starts_with(b"\x89PNG"),
            "encoded bytes must start with PNG signature"
        );

        // ------------------------------------------------------------------
        // Decode via DecodedImage::decode (the public API that also calls
        // decode_png when it detects PNG magic bytes in the data).
        // ------------------------------------------------------------------
        let dict = make_image_dict(2, 2, 8, "Indexed", None);
        let img = decode(&dict, &png_bytes)
            .expect("DecodedImage::decode should succeed for a valid indexed PNG");

        assert_eq!(img.width, 2, "decoded width must be 2");
        assert_eq!(img.height, 2, "decoded height must be 2");
        assert_eq!(
            img.pixels.len(),
            16,
            "4 pixels × 4 RGBA bytes = 16 bytes total"
        );

        // Row 0 ── pixel (0,0): index 0 → red
        assert_eq!(
            &img.pixels[0..4],
            &[255u8, 0, 0, 255],
            "pixel(0,0) must be red RGBA, not gray"
        );
        // Row 0 ── pixel (0,1): index 1 → blue
        assert_eq!(
            &img.pixels[4..8],
            &[0u8, 0, 255, 255],
            "pixel(0,1) must be blue RGBA, not gray"
        );
        // Row 1 ── pixel (1,0): index 1 → blue
        assert_eq!(
            &img.pixels[8..12],
            &[0u8, 0, 255, 255],
            "pixel(1,0) must be blue RGBA, not gray"
        );
        // Row 1 ── pixel (1,1): index 0 → red
        assert_eq!(
            &img.pixels[12..16],
            &[255u8, 0, 0, 255],
            "pixel(1,1) must be red RGBA, not gray"
        );
    }

    /// Verify that the manual fallback `expand_indexed_png` yields correct RGBA
    /// even when called directly (i.e. without relying on the EXPAND transform).
    #[test]
    fn test_expand_indexed_png_manual_fallback() {
        // Palette: index 0 = green (0, 255, 0), index 1 = white (255, 255, 255)
        let palette = vec![0u8, 255, 0, 255, 255, 255];
        // tRNS: index 0 is semi-transparent (128), index 1 is opaque (255)
        let trns = vec![128u8, 255];
        // 1×2 image: pixels [0, 1]
        let indices = vec![0u8, 1];

        let rgba = expand_indexed_png(&indices, 2, 1, &palette, &trns);

        assert_eq!(rgba.len(), 8, "2 pixels × 4 bytes = 8");
        // Pixel 0: index 0 → green, alpha 128
        assert_eq!(
            &rgba[0..4],
            &[0u8, 255, 0, 128],
            "pixel 0 must be semi-transparent green"
        );
        // Pixel 1: index 1 → white, alpha 255
        assert_eq!(
            &rgba[4..8],
            &[255u8, 255, 255, 255],
            "pixel 1 must be opaque white"
        );
    }

    /// Out-of-range index entries must not panic – they should silently return
    /// black (palette miss) with full opacity (tRNS miss).
    #[test]
    fn test_expand_indexed_png_oob_index_returns_black() {
        // Palette has only 1 entry (index 0 = red).  Index 1 is out of range.
        let palette = vec![255u8, 0, 0];
        let trns: Vec<u8> = vec![];
        let indices = vec![1u8]; // index 1 – beyond the palette

        let rgba = expand_indexed_png(&indices, 1, 1, &palette, &trns);

        assert_eq!(rgba.len(), 4);
        assert_eq!(
            &rgba[0..4],
            &[0u8, 0, 0, 255],
            "out-of-range index must produce opaque black, not a panic"
        );
    }

    // -----------------------------------------------------------------------
    // PNG files made by hand
    // -----------------------------------------------------------------------

    /// CRC of a PNG chunk (PNG specification, Annex D)
    fn crc(data: &[u8]) -> u32 {
        !data.iter().fold(u32::MAX, |crc, &byte| {
            (0..8).fold(crc ^ u32::from(byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 * (crc & 1))
            })
        })
    }

    /// A PNG file. `rows` holds the filter type and the samples of each row,
    /// `chunks` what comes before the image data.
    fn png_file(
        size: (u32, u32),
        depth: u8,
        color_type: u8,
        chunks: &[(&[u8; 4], &[u8])],
        rows: &[u8],
    ) -> Vec<u8> {
        let header = [
            &size.0.to_be_bytes()[..],
            &size.1.to_be_bytes(),
            &[depth, color_type, 0, 0, 0],
        ]
        .concat();
        let data = oxiarc_deflate::zlib_compress(rows, 6).expect("test: compress");
        let mut out = b"\x89PNG\r\n\x1A\n".to_vec();
        for (kind, data) in [(b"IHDR", &header[..])]
            .into_iter()
            .chain(chunks.iter().copied())
            .chain([(b"IDAT", &data[..]), (b"IEND", &[])])
        {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let chunk = [&kind[..], data].concat();
            out.extend_from_slice(&chunk);
            out.extend_from_slice(&crc(&chunk).to_be_bytes());
        }
        out
    }

    fn png_pixels(file: &[u8]) -> Vec<u8> {
        decode_png(file, &Limits::default())
            .expect("test: PNG")
            .pixels
    }

    #[test]
    fn test_png_sample_formats() {
        // Four bits per pixel, a palette of two colours, one of them with alpha
        let palette: [(&[u8; 4], &[u8]); 2] =
            [(b"PLTE", &[255, 0, 0, 0, 0, 255]), (b"tRNS", &[128])];
        let file = png_file((3, 1), 4, 3, &palette, &[0, 0x01, 0x00]);
        assert_eq!(
            png_pixels(&file),
            [255, 0, 0, 128, 0, 0, 255, 255, 255, 0, 0, 128]
        );
        // 16-bit gray with alpha: the high-order bytes count.
        let file = png_file((1, 1), 16, 4, &[], &[0, 0x12, 0x34, 0x56, 0x78]);
        assert_eq!(png_pixels(&file), [0x12, 0x12, 0x12, 0x56]);
        // One bit per pixel
        let file = png_file((3, 1), 1, 0, &[], &[0, 0b1010_0000]);
        assert_eq!(png_pixels(&file)[..8], [255, 255, 255, 255, 0, 0, 0, 255]);
        // The second row is stored as the difference to the first (filter Up).
        let file = png_file((1, 2), 8, 2, &[], &[0, 10, 20, 30, 2, 1, 2, 3]);
        assert_eq!(png_pixels(&file), [10, 20, 30, 255, 11, 22, 33, 255]);
    }

    /// The size in the file counts, not only the one in the dictionary.
    #[test]
    fn test_png_and_jpeg_sizes_are_limited() {
        let limits = Limits {
            max_image_pixels: 5,
            ..Limits::default()
        };
        let png = png_file((3, 2), 8, 0, &[], &[0; 8]);
        let jpeg = jpeg(&[0; 6], (3, 2), InputColor::Luma, &EncodeOptions::default());
        for result in [decode_png(&png, &limits), decode_jpeg(&jpeg, None, &limits)] {
            let error = result.expect_err("test: over the limit").to_string();
            assert_eq!(
                error,
                "Limit exceeded: image of 3 x 2 pixels (limit: 5 pixels)"
            );
        }
        // A file that only claims to be huge
        let png = png_file((60_000, 60_000), 8, 0, &[], &[]);
        assert!(matches!(
            decode_png(&png, &Limits::default()),
            Err(PdfRenderError::LimitExceeded(_))
        ));
        assert!(decode_png(&png[..40], &Limits::default()).is_err());
    }

    // -----------------------------------------------------------------------
    // JPEG
    // -----------------------------------------------------------------------

    use oxiarc_jpeg::{ColorSpace, EncodeOptions, InputColor, MarkerPolicy};

    fn jpeg(
        samples: &[u8],
        size: (u16, u16),
        color: InputColor,
        options: &EncodeOptions,
    ) -> Vec<u8> {
        let (width, height) = size;
        oxiarc_jpeg::encode_to_vec_with_options(samples, width, height, color, options)
            .expect("test: encode JPEG")
    }

    /// Without quantisation, a block of one colour is stored exactly.
    fn exact() -> EncodeOptions {
        EncodeOptions {
            quality: 100,
            ..EncodeOptions::default()
        }
    }

    fn jpeg_pixels(file: &[u8]) -> Vec<u8> {
        let image = decode_jpeg(file, None, &Limits::default()).expect("test: JPEG");
        assert_eq!((image.width, image.height), (9, 3));
        assert!(image
            .pixels
            .chunks_exact(4)
            .all(|p| p == &image.pixels[..4]));
        image.pixels[..4].to_vec()
    }

    #[test]
    fn test_jpeg_gray_and_rgb() {
        let file = jpeg(&[200; 27], (9, 3), InputColor::Luma, &exact());
        assert_eq!(jpeg_pixels(&file), [200, 200, 200, 255]);
        // White, black and gray have the same luminance and no chrominance.
        for level in [0, 77, 255] {
            let file = jpeg(&[level; 81], (9, 3), InputColor::Rgb, &exact());
            assert_eq!(jpeg_pixels(&file), [level, level, level, 255]);
        }
    }

    /// ISO 32000-1, 7.4.8: DCTDecode gives the stored samples, where 0 is no
    /// ink. An Adobe marker does not change that; /Decode does.
    #[test]
    fn test_jpeg_cmyk() {
        // C 51, M 102, Y 0, K 0 of 255: R = 204, G = 153, B = 255
        let stored = |marker| {
            let options = EncodeOptions {
                write_adobe: marker,
                ..exact()
            };
            jpeg(
                &[51, 102, 0, 0].repeat(27),
                (9, 3),
                InputColor::Cmyk,
                &options,
            )
        };
        let plain = stored(MarkerPolicy::Never);
        assert_eq!(jpeg_pixels(&plain), [204, 153, 255, 255]);

        // The same scan with the marker in front (Adobe Technical Note 5116)
        let marker = b"\xFF\xEE\x00\x0EAdobe\x00\x64\x00\x00\x00\x00\x00";
        let marked = [&plain[..2], marker, &plain[2..]].concat();
        assert_eq!(jpeg_pixels(&marked), [204, 153, 255, 255]);
    }

    /// Transform 2 in the Adobe marker: C, M and Y are stored as the YCbCr of
    /// their complements, K as it is (Adobe Technical Note 5116).
    #[test]
    fn test_jpeg_ycck() {
        let options = EncodeOptions {
            write_adobe: MarkerPolicy::Never,
            ..exact()
        };
        for (k, gray) in [(0, 204), (51, 163)] {
            // Y 204 without chrominance is C = M = Y = 51; 163 is 204 * 204 / 255.
            let samples = [204, 128, 128, k].repeat(27);
            let file = jpeg(&samples, (9, 3), InputColor::Cmyk, &options);
            let marker = b"\xFF\xEE\x00\x0EAdobe\x00\x64\x00\x00\x00\x00\x02";
            let file = [&file[..2], marker, &file[2..]].concat();
            assert_eq!(jpeg_pixels(&file), [gray, gray, gray, 255]);
        }
    }

    #[test]
    fn test_jpeg_errors() {
        let two_components = EncodeOptions {
            jpeg_color_space: Some(ColorSpace::Unknown(2)),
            ..exact()
        };
        let file = jpeg(&[9; 54], (9, 3), InputColor::LumaAlpha, &two_components);
        let error = |file: &[u8]| {
            decode_jpeg(file, None, &Limits::default())
                .expect_err("test: not decodable")
                .to_string()
        };
        assert_eq!(
            error(&file),
            "Unsupported PDF feature: JPEG with 2 components"
        );
        let samples: Vec<u8> = (0..=255).cycle().take(64 * 64).collect();
        let file = jpeg(&samples, (64, 64), InputColor::Luma, &exact());
        assert!(error(&file[..file.len() / 2]).starts_with("Image error: JPEG: "));
        assert!(error(b"\xFF\xD8").starts_with("Image error: JPEG: "));
    }
}
