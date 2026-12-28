use super::*;
pub(crate) use oxiarc_jpeg::InputColor;
use oxiarc_jpeg::{EncodeOptions, MarkerPolicy, Subsampling};

/// 16 x 8 pixels: a block of the colour `left` and one of `right`
pub(crate) fn two_blocks(left: &[u8], right: &[u8]) -> Vec<u8> {
    [left.repeat(8), right.repeat(8)].concat().repeat(8)
}

/// A JPEG file of 16 x 8 pixels. Quality 100 divides by 1, so blocks of one value are
/// stored without loss, except for the rounding of YCbCr.
pub(crate) fn jpeg_file(
    pixels: &[u8],
    color: InputColor,
    change: impl FnOnce(&mut EncodeOptions),
) -> Vec<u8> {
    let mut options = EncodeOptions {
        quality: 100,
        subsampling: Subsampling::S444,
        ..EncodeOptions::default()
    };
    change(&mut options);
    oxiarc_jpeg::encode_to_vec_with_options(pixels, 16, 8, color, &options).expect("test: JPEG")
}

/// The inks `left` and `right`, as Adobe stores them (inverted, with its marker) or
/// plainly
pub(crate) fn cmyk_file(left: [u8; 4], right: [u8; 4], adobe: bool) -> Vec<u8> {
    let stored = |ink: [u8; 4]| {
        if adobe {
            ink.map(|value| 255 - value)
        } else {
            ink
        }
    };
    let pixels = two_blocks(&stored(left), &stored(right));
    jpeg_file(&pixels, InputColor::Cmyk, |options| {
        options.write_adobe = if adobe {
            MarkerPolicy::Always
        } else {
            MarkerPolicy::Never
        };
    })
}

/// The same as Photoshop writes it: inverted, with the first three inks as YCbCr
pub(crate) fn ycck_file(left: [u8; 4], right: [u8; 4]) -> Vec<u8> {
    let stored = |ink: [u8; 4]| ink.map(|value| 255 - value);
    let pixels = two_blocks(&stored(left), &stored(right));
    jpeg_file(&pixels, InputColor::Cmyk, |options| {
        options.jpeg_color_space = Some(oxiarc_jpeg::ColorSpace::Ycck);
    })
}

/// The file with EXIF data that says how to turn it, as a camera writes it
pub(crate) fn with_orientation(jpeg: &[u8], orientation: u8) -> Vec<u8> {
    let exif = exif(orientation);
    let length = (exif.len() as u16 + 2).to_be_bytes();
    [&jpeg[..2], &[0xff, 0xe1], &length, &exif, &jpeg[2..]].concat()
}

fn exif(orientation: u8) -> Vec<u8> {
    // Big-endian TIFF: one entry of 12 bytes, number 0x0112, one value of 16 bits
    let mut exif = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    exif.extend([orientation, 0, 0, 0, 0, 0, 0]);
    exif
}

fn portable(file: &[u8]) -> (&'static str, Vec<u8>) {
    let images = DocumentImages::silent();
    let image = images.load(file).expect("test: load");
    portable_file(&images, &image).expect("test: file")
}

#[test]
fn cmyk_becomes_rgb() {
    // Full magenta, half black
    let ink = [0, 255, 0, 128];
    let files = [
        ("Adobe", cmyk_file(ink, ink, true)),
        ("plain", cmyk_file(ink, ink, false)),
        ("YCCK", ycck_file(ink, ink)),
    ];
    for (kind, file) in files {
        let (media_type, file) = portable(&file);
        assert_eq!(media_type, "image/png");
        let (channels, samples) = samples(&file);
        assert_eq!((channels, samples.len()), (3, 16 * 8 * 3));
        // 255 x (255 - 128) / 255 = 127
        // YCbCr is rounded.
        let near = samples[..3].iter().zip([127, 0, 127]);
        let near = near.map(|(a, b): (&u8, u8)| a.abs_diff(b)).max();
        let tolerance = u8::from(kind == "YCCK");
        assert!(near <= Some(tolerance), "{kind}: {:?}", &samples[..3]);
    }
}

#[test]
fn a_truncated_file_is_an_error() {
    let file = jpeg_file(
        &two_blocks(&[200, 10, 10], &[10, 200, 10]),
        InputColor::Rgb,
        |_| {},
    );
    let raster = decode(&file).expect("test: decode");
    assert_eq!((raster.width, raster.height), (16, 8));
    assert_eq!(raster.color, RasterColor::Rgb);
    assert_eq!(portable(&file), ("image/jpeg", file.clone()));
    assert!(decode(&file[..file.len() - 20]).is_err());
}

#[test]
fn browsers_get_no_second_reason_to_turn_a_picture() {
    let upright = jpeg_file(&two_blocks(&[0], &[255]), InputColor::Luma, |_| {});
    let turned = with_orientation(&upright, 6);
    let images = DocumentImages::silent();
    let image = images.load(&turned).expect("test: load");
    assert_eq!(image.info.orientation, Orientation::Rotate90);
    // What is left is the file without the EXIF data.
    assert_eq!(portable(&turned), ("image/jpeg", upright.clone()));

    // Fill bytes in front of a marker, and a file that ends in a segment
    let filled = [&turned[..2], &[0xff, 0xff], &turned[2..]].concat();
    assert_eq!(
        without_exif(&filled),
        [&upright[..2], &[0xff; 2], &upright[2..]].concat()
    );
    assert_eq!(without_exif(&turned[..12]), turned[..12]);
    // A length that does not even include itself
    let short = [0xff, 0xd8, 0xff, 0xe1, 0, 0, 0xff, 0xda, 0, 2];
    assert_eq!(without_exif(&short), short);
}
