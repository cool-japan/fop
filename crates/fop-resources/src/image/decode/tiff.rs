//! TIFF, through `oxiarc-tiff`

use crate::image::raster::{pack_bits, separate, stretch, unpremultiply, Sample};
use crate::image::{ColorModel, Density, ImageError, ImageFormat, ImageInfo, Orientation};
use crate::image::{Raster, RasterColor, Samples};
use oxiarc_tiff::{
    ChunkGeometry, Decoder, ExtraSamples, Limits, PhotometricInterpretation as Photometric,
    ResolutionUnit, SampleType, Tag, TiffError,
};
use std::io::Cursor;

const FORMAT: ImageFormat = ImageFormat::Tiff;
/// No picture that is supported has more: five samples of 16 bits, or a
/// conversion with four of 8.
const MOST_BYTES_PER_PIXEL: u64 = 10;
const MIB: u64 = 1024 * 1024;

type Reader<'a> = Decoder<Cursor<&'a [u8]>>;

fn damaged(reason: impl ToString) -> ImageError {
    ImageError::damaged(FORMAT, reason)
}

fn unsupported(reason: impl ToString) -> ImageError {
    ImageError::unsupported(FORMAT, reason)
}

fn error(error: TiffError) -> ImageError {
    match error {
        TiffError::Unsupported(feature) => unsupported(feature),
        TiffError::Limits(limit) => unsupported(limit),
        error => damaged(error),
    }
}

fn open(data: &[u8]) -> Result<Reader<'_>, ImageError> {
    // An entry cannot be longer than the file.
    let limits = Limits::default()
        .with_ifd_value_size(data.len())
        .with_max_dimension(u32::MAX);
    let decoder = Decoder::new(Cursor::new(data)).map_err(error)?;
    Ok(decoder.with_limits(limits))
}

/// How the samples of a pixel are made into colours
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Conversion {
    Gray {
        white_is_zero: bool,
    },
    Rgb,
    Cmyk,
    Indexed,
    /// By `oxiarc-tiff`, to RGB with 8 bits
    ToRgb,
}

/// What decides how to read the samples
struct Layout {
    conversion: Conversion,
    /// Samples for each pixel
    stride: usize,
    bits: u16,
    /// Position of the transparency, and whether the colours are multiplied by it
    alpha: Option<(usize, bool)>,
}

impl Layout {
    fn read(decoder: &mut Reader<'_>) -> Result<Self, ImageError> {
        let color_type = decoder.color_type().map_err(error)?;
        let sample_type = decoder.sample_type().map_err(error)?;
        let ink_set = decoder.get_tag_u32(Tag::InkSet).map_err(error)?;
        let info = decoder.info().map_err(error)?;
        let stride = usize::from(info.samples_per_pixel);
        let bits = color_type.bit_depth().into();
        let conversion = match info.photometric {
            Photometric::WhiteIsZero => Conversion::Gray {
                white_is_zero: true,
            },
            Photometric::BlackIsZero => Conversion::Gray {
                white_is_zero: false,
            },
            Photometric::Rgb => Conversion::Rgb,
            Photometric::Palette if bits <= 8 => Conversion::Indexed,
            Photometric::Separated if ink_set.is_none_or(|set| set == 1) => Conversion::Cmyk,
            Photometric::Separated => return Err(unsupported("its inks are not CMYK")),
            Photometric::YCbCr | Photometric::CieLab | Photometric::IccLab => Conversion::ToRgb,
            other => return Err(unsupported(format!("photometric interpretation {other}"))),
        };
        if !matches!(sample_type, SampleType::U8 | SampleType::U16) {
            return Err(unsupported(format!("samples of the type {sample_type:?}")));
        }
        let colors = conversion.components();
        if stride < colors {
            let reason = format!("{stride} samples for each pixel are too few");
            return Err(damaged(reason));
        }
        // The list describes the last samples.
        let extra = &info.extra_samples;
        let alpha = extra
            .iter()
            .position(|kind| {
                matches!(
                    kind,
                    ExtraSamples::AssociatedAlpha | ExtraSamples::UnassociatedAlpha
                )
            })
            .and_then(|index| {
                let position = (index + stride).checked_sub(extra.len())?;
                let associated = extra[index] == ExtraSamples::AssociatedAlpha;
                (position >= colors).then_some((position, associated))
            })
            .filter(|_| conversion != Conversion::ToRgb);
        Ok(Self {
            conversion,
            stride,
            bits,
            alpha,
        })
    }
}

impl Conversion {
    fn components(self) -> usize {
        match self {
            Self::Gray { .. } | Self::Indexed => 1,
            Self::Rgb | Self::ToRgb => 3,
            Self::Cmyk => 4,
        }
    }
}

/// Reads the directories, but no pixels.
pub(super) fn probe(data: &[u8]) -> Result<ImageInfo, ImageError> {
    let mut decoder = open(data)?;
    let layout = Layout::read(&mut decoder)?;
    let has_icc = decoder
        .directory()
        .map_err(error)?
        .contains(Tag::InterColorProfile);
    let header = decoder.info().map_err(error)?;
    let color = match layout.conversion {
        Conversion::Gray { .. } => ColorModel::Gray,
        Conversion::Rgb | Conversion::ToRgb => ColorModel::Rgb,
        Conversion::Cmyk => ColorModel::Cmyk,
        Conversion::Indexed => ColorModel::Indexed,
    };
    let size = (header.width, header.height);
    let mut info = ImageInfo::new(FORMAT, size, color, layout.bits as u8);
    info.alpha = layout.alpha.is_some();
    info.has_icc = has_icc;
    info.orientation = Orientation::from_number(header.orientation.to_u16());
    let (x, y, unit) = header.resolution;
    let factor = match unit {
        ResolutionUnit::Inch => 1.0,
        ResolutionUnit::Centimeter => Density::CENTIMETRES_PER_INCH,
        _ => 0.0,
    };
    let dots = |value: Option<oxiarc_tiff::Rational>| {
        value.map_or(0.0, |v| f64::from(v.num) / f64::from(v.den) * factor)
    };
    info.density = Density::per_inch(dots(x), dots(y));
    // The first page can be used, whatever is wrong with the others.
    info.pages = decoder.image_count().map_or(1, |count| count.max(1) as u32);
    Ok(info)
}

pub(super) fn decode(data: &[u8]) -> Result<Raster, ImageError> {
    let mut decoder = open(data)?;
    let layout = Layout::read(&mut decoder)?;
    let header = decoder.info().map_err(error)?.clone();
    let unpacked = check_chunks(&header, data.len())?;

    let size = (header.width, header.height);
    let pixels = u64::from(header.width) * u64::from(header.height);
    let bytes = pixels.max(unpacked).saturating_mul(MOST_BYTES_PER_PIXEL);
    let bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
    let default = Limits::default();
    let limits = Limits::default()
        .with_ifd_value_size(data.len())
        .with_max_dimension(u32::MAX)
        .with_max_image_bytes(bytes)
        .with_decoding_buffer_size(bytes.max(default.decoding_buffer_size))
        .with_intermediate_buffer_size(bytes.max(default.intermediate_buffer_size));
    let mut decoder = decoder.with_limits(limits);
    let decoded = decoder.read_image().map_err(error)?;
    // A profile that cannot be read is no reason to leave the picture out.
    let icc = decoder
        .get_tag_bytes(Tag::InterColorProfile)
        .unwrap_or_default();

    let mut alpha = None;
    let (samples, color) = match layout.conversion {
        Conversion::ToRgb => {
            let rgb = oxiarc_tiff::colour::to_rgb8(&header, &decoded).map_err(error)?;
            (Samples::U8(rgb), RasterColor::Rgb)
        }
        conversion => {
            let samples = match decoded {
                oxiarc_tiff::Samples::U8(mut samples) => {
                    alpha = arrange(&mut samples, &layout);
                    // White is 255 now, and its lowest bit is 1.
                    if layout.bits == 1 && conversion.components() == 1 {
                        Samples::Bits1(pack_bits(&samples, header.width))
                    } else {
                        Samples::U8(samples)
                    }
                }
                oxiarc_tiff::Samples::U16(mut samples) => {
                    alpha = arrange(&mut samples, &layout);
                    Samples::U16(samples)
                }
                _ => return Err(unsupported("the type of its samples")),
            };
            let color = match conversion {
                Conversion::Gray { .. } => RasterColor::Gray,
                Conversion::Cmyk => RasterColor::Cmyk,
                Conversion::Indexed => {
                    palette(header.color_map.as_deref().unwrap_or_default(), layout.bits)?
                }
                _ => RasterColor::Rgb,
            };
            (samples, color)
        }
    };
    Ok(Raster::new(size, samples, color, alpha, icc))
}

/// Refuses files whose parts are much larger than the picture or than the file. A
/// small file could otherwise keep the decoder busy for hours, since every part is
/// unpacked as a whole. Returns the number of pixels in all tiles.
fn check_chunks(header: &oxiarc_tiff::ImageInfo, file: usize) -> Result<u64, ImageError> {
    // Equal parts may be stored once.
    const REPEATS: u64 = 64;
    let stored = header.chunks.byte_counts().iter();
    let stored = stored.fold(0u64, |sum, &count| sum.saturating_add(count));
    if stored > (file as u64).saturating_mul(REPEATS).saturating_add(MIB) {
        return Err(damaged("its parts are longer than the file"));
    }
    if let ChunkGeometry::Tiles {
        tile_width,
        tile_length,
        offsets,
        ..
    } = &header.chunks
    {
        // A tile can be larger than a small picture, or stand out at the edges.
        let tiles = offsets.len() as u64;
        let tile = u64::from(*tile_width) * u64::from(*tile_length);
        let pixels = u64::from(header.width)
            * u64::from(header.height)
            * u64::from(header.samples_per_pixel);
        let unpacked = tiles.saturating_mul(tile);
        if unpacked > pixels.saturating_mul(4).saturating_add(16 * MIB) {
            return Err(damaged("its tiles are much larger than the picture"));
        }
        return Ok(unpacked);
    }
    Ok(0)
}

/// Brings colours to the full range with 0 as black or as no ink, and returns the
/// transparency
fn arrange<T: Sample>(samples: &mut Vec<T>, layout: &Layout) -> Option<Vec<u8>> {
    let colors = layout.conversion.components();
    let greatest = u32::MAX >> (32 - u32::from(layout.bits));
    let is_indexed = layout.conversion == Conversion::Indexed;
    let stride = layout.stride;
    if let (true, Some((position, _))) = (is_indexed, layout.alpha) {
        // Only the transparency is a value on a scale.
        for pixel in samples.chunks_exact_mut(stride) {
            stretch(&mut pixel[position..=position], greatest);
        }
    }
    if !is_indexed {
        stretch(samples, greatest);
        if let Some((position, true)) = layout.alpha {
            unpremultiply(samples, stride, colors, position);
        }
    }
    let alpha = separate(samples, stride, colors, layout.alpha.map(|(at, _)| at));
    if let Conversion::Gray {
        white_is_zero: true,
    } = layout.conversion
    {
        for sample in samples {
            *sample = T::of(T::MAX - sample.get());
        }
    }
    alpha
}

/// The table has all values of red, then green, then blue, with 16 bits each.
fn palette(table: &[u16], bits: u16) -> Result<RasterColor, ImageError> {
    let colors = 1 << bits;
    if table.len() < colors * 3 {
        return Err(damaged("the colour table is too short"));
    }
    // Some programs write values with 8 bits.
    let shift = if table.iter().all(|&value| value < 256) {
        0
    } else {
        8
    };
    let value = |at: usize| (table[at] >> shift) as u8;
    let color = |index| {
        [
            value(index),
            value(index + colors),
            value(index + colors * 2),
        ]
    };
    Ok(RasterColor::Indexed((0..colors).map(color).collect()))
}
