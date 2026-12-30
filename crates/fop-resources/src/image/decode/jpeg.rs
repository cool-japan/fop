//! JPEG, through `oxiarc-jpeg`

use super::exif::Exif;
use super::{be16, be32};
use crate::image::raster::{icc_fits, stretch};
use crate::image::{ColorModel, Density, ImageError, ImageFormat, ImageInfo};
use crate::image::{JpegProcess, JpegStream, JpegTraits, Raster, RasterColor, Samples};
use oxiarc_jpeg::{CodingProcess, ColorSpace, DecodeLimits, DecodeOptions, Decoder};
use oxiarc_jpeg::{EntropyCoding, JpegError};
use std::io::Cursor;
use std::sync::Arc;

const FORMAT: ImageFormat = ImageFormat::Jpeg;

/// Encoders write about ten scans. A hostile file has many that contain nothing,
/// and each of them takes as long as a real one.
const MAX_SCANS: u32 = 100;

type Reader<'a> = Decoder<Cursor<&'a [u8]>>;

fn damaged(reason: impl ToString) -> ImageError {
    ImageError::damaged(FORMAT, reason)
}

fn open(data: &[u8]) -> Reader<'_> {
    let limits = DecodeLimits {
        max_scans: MAX_SCANS,
        ..DecodeLimits::UNLIMITED
    };
    let options = DecodeOptions {
        limits,
        ..DecodeOptions::default()
    };
    Decoder::with_options(Cursor::new(data), options)
}

/// Reads everything in front of the pixels.
pub(super) fn probe(data: &[u8]) -> Result<ImageInfo, ImageError> {
    let mut decoder = open(data);
    let header = decoder.read_info().map_err(error)?;
    let color = match header.output_color_space {
        ColorSpace::Luma => ColorModel::Gray,
        ColorSpace::Rgb => ColorModel::Rgb,
        ColorSpace::Cmyk => ColorModel::Cmyk,
        _ => {
            let reason = format!("it has {} colour components", header.num_components);
            return Err(ImageError::unsupported(FORMAT, reason));
        }
    };
    let process = match header.process {
        CodingProcess::Baseline => JpegProcess::Baseline,
        CodingProcess::ExtendedSequential => JpegProcess::Extended,
        CodingProcess::Progressive => JpegProcess::Progressive,
        CodingProcess::Lossless => JpegProcess::Lossless,
        _ => return Err(ImageError::unsupported(FORMAT, "it is hierarchical")),
    };
    let size = (header.width.into(), header.height.into());
    if size.0 == 0 {
        return Err(damaged("the width is 0"));
    }
    let mut info = ImageInfo::new(FORMAT, size, color, header.precision);
    info.has_icc = matches!(decoder.icc_profile(), Ok(Some(_)));
    info.jpeg = Some(JpegTraits {
        components: header.num_components,
        process,
        arithmetic: header.entropy == EntropyCoding::Arithmetic,
        adobe_transform: header.adobe_transform,
    });

    let exif = decoder.exif().map(Exif::parse).unwrap_or_default();
    info.orientation = exif.orientation;
    info.density = jfif_density(&decoder)
        .or_else(|| photoshop_density(&decoder))
        .or(exif.density);
    Ok(info)
}

fn jfif_density(decoder: &Reader<'_>) -> Option<Density> {
    let jfif = decoder.jfif()?;
    let (x, y) = (f64::from(jfif.x_density), f64::from(jfif.y_density));
    match jfif.units {
        1 => Density::per_inch(x, y),
        2 => Density::per_metre(x * 100.0, y * 100.0),
        // Only the ratio of the sides is known.
        _ => None,
    }
}

/// The resolution that Photoshop stores among its own data; its files often have
/// no JFIF header
fn photoshop_density(decoder: &Reader<'_>) -> Option<Density> {
    const RESOLUTION: u16 = 0x03ed;
    let segments = decoder.app_segments().iter();
    let mut resources = segments
        .filter(|segment| segment.marker == 0xed)
        .find_map(|segment| segment.data.strip_prefix(b"Photoshop 3.0\0"))?;
    loop {
        // Signature, number, name with its length, length, content. Name and
        // content are filled up to an even number of bytes.
        let after = resources.strip_prefix(b"8BIM")?;
        let name = 1 + usize::from(*after.get(2)?);
        let length = 2 + name.next_multiple_of(2);
        let content = after.get(length + 4..)?;
        if be16(after, 0)? == RESOLUTION {
            let fixed = |at| Some(f64::from(be32(content, at)?) / 65536.0);
            return Density::per_inch(fixed(0)?, fixed(8)?);
        }
        let size = usize::try_from(be32(after, length)?).ok()?;
        resources = content.get(size.checked_next_multiple_of(2)?..)?;
    }
}

pub(super) fn decode(data: &[u8]) -> Result<Raster, ImageError> {
    let mut decoder = open(data);
    let header = decoder.read_info().map_err(error)?;
    let color = match header.output_color_space {
        ColorSpace::Luma => RasterColor::Gray,
        ColorSpace::Rgb => RasterColor::Rgb,
        ColorSpace::Cmyk => RasterColor::Cmyk,
        _ => return Err(ImageError::unsupported(FORMAT, "its colours are not known")),
    };
    // The decoder reports a scan that ends too early, but it cannot know that one
    // is missing, or that zeros were read behind the end of arithmetic coding.
    let sequential = matches!(
        header.process,
        CodingProcess::Baseline | CodingProcess::ExtendedSequential | CodingProcess::Lossless
    );
    let one_scan = components_of_first_scan(data) == Some(header.num_components);
    let checked = sequential && one_scan && header.entropy == EntropyCoding::Huffman;
    if !checked && !has_end(data) {
        return Err(damaged("the end of the file is missing"));
    }

    let greatest = (1 << header.precision) - 1;
    let samples = if header.precision <= 8 {
        let mut samples = decoder.decode().map_err(error)?;
        stretch(&mut samples, greatest);
        Samples::U8(samples)
    } else {
        let mut samples = decoder.decode_u16().map_err(error)?;
        stretch(&mut samples, greatest);
        Samples::U16(samples)
    };
    // A damaged profile is no reason to leave the picture out.
    let icc = decoder.icc_profile().unwrap_or_default();
    let size = (header.width.into(), header.height.into());
    Ok(Raster::new(size, samples, color, None, icc))
}

/// Whether a PDF can contain the file as it is, and how it has to describe it. A
/// file without its end has to be decoded, which finds out whether pixels are
/// missing.
pub(in crate::image) fn stream(data: &Arc<[u8]>) -> Option<JpegStream> {
    let mut decoder = open(data);
    let header = decoder.read_info().ok()?;
    let usable = header.precision == 8
        && header.entropy == EntropyCoding::Huffman
        && matches!(
            header.process,
            CodingProcess::Baseline | CodingProcess::Progressive
        );
    if !usable || height_in_frame(data) == Some(0) || !has_end(data) {
        return None;
    }
    // A reader of the PDF takes the transform from Adobe's marker. Without the
    // marker it converts three components from YCbCr, but not four.
    let transformed = header.input_color_space != header.output_color_space;
    let color_transform = match (header.adobe_transform, header.num_components) {
        (_, 1) => None,
        (Some(transform), _) if (transform != 0) == transformed => None,
        (Some(_), _) => return None,
        (None, 3) if !transformed => Some(0),
        (None, _) => None,
    };
    let (color, model) = match header.output_color_space {
        ColorSpace::Luma => (RasterColor::Gray, ColorModel::Gray),
        ColorSpace::Rgb => (RasterColor::Rgb, ColorModel::Rgb),
        ColorSpace::Cmyk => (RasterColor::Cmyk, ColorModel::Cmyk),
        _ => return None,
    };
    let icc = decoder.icc_profile().ok().flatten();
    Some(JpegStream {
        data: Arc::clone(data),
        color: model,
        inverted: model == ColorModel::Cmyk && header.has_adobe,
        color_transform,
        icc: icc
            .filter(|icc| icc_fits(icc, color.components(), &color))
            .map(Arc::from),
    })
}

/// The segments of a file up to its first scan, with their markers
fn segments(data: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut at = 2;
    std::iter::from_fn(move || {
        let start = at + data.get(at..)?.iter().position(|&byte| byte == 0xff)?;
        let marker = start + data.get(start..)?.iter().position(|&byte| byte != 0xff)?;
        let code = data[marker];
        let length = usize::from(be16(data, marker + 1)?);
        let content = data.get(marker + 3..(marker + 1).checked_add(length)?)?;
        at = marker + 1 + length;
        Some((code, content))
    })
}

fn components_of_first_scan(data: &[u8]) -> Option<u8> {
    let (_, scan) = segments(data).find(|(code, _)| *code == 0xda)?;
    scan.first().copied()
}

/// 0 where the height follows only after the first scan
fn height_in_frame(data: &[u8]) -> Option<u16> {
    let is_frame = |code: u8| (0xc0..=0xcf).contains(&code) && !matches!(code, 0xc4 | 0xc8 | 0xcc);
    let (_, frame) = segments(data).find(|(code, _)| is_frame(*code))?;
    be16(frame, 1)
}

/// Whether the marker for the end follows the last scan. In front of the scans it
/// can be the end of a small preview.
pub(super) fn has_end(data: &[u8]) -> bool {
    let last = |marker: [u8; 2]| data.windows(2).rposition(|bytes| bytes == marker);
    last([0xff, 0xd9]) > last([0xff, 0xda])
}

fn error(error: JpegError) -> ImageError {
    match error {
        JpegError::Unsupported(feature) => ImageError::unsupported(FORMAT, feature),
        JpegError::LimitExceeded(limit) => {
            ImageError::unsupported(FORMAT, format!("too large a {limit}"))
        }
        JpegError::AbbreviatedWithoutFrame => damaged("the header is missing"),
        error => damaged(error),
    }
}
