use super::*;
use crate::image::{ColorModel, Density, JpegProcess, Orientation};
use oxiarc_jpeg::{
    encode_to_vec_with_options, encode_u16_to_vec_with_options, ColorSpace, ComponentIds,
    EncodeOptions, EncodeProcess, Encoder, EntropyCoding, InputColor, MarkerPolicy, Subsampling,
};
use std::sync::Arc;

/// Quality 100 divides by 1, so a picture whose blocks have one value each is
/// stored without loss.
fn options() -> EncodeOptions {
    EncodeOptions {
        quality: 100,
        subsampling: Subsampling::S444,
        ..EncodeOptions::default()
    }
}

/// 16 x 8 pixels: a block of the colour `left` and one of `right`
fn two_blocks(left: &[u8], right: &[u8]) -> Vec<u8> {
    let row = [left.repeat(8), right.repeat(8)].concat();
    row.repeat(8)
}

fn encode(left: &[u8], right: &[u8], input: InputColor, options: &EncodeOptions) -> Vec<u8> {
    encode_to_vec_with_options(&two_blocks(left, right), 16, 8, input, options)
        .expect("test: encode")
}

/// The two colours of a picture from [`encode`]
#[track_caller]
fn check(file: &[u8], color: RasterColor, left: &[u8], right: &[u8]) {
    let raster = load(file).expect("test: decode");
    assert_eq!(raster.color, color);
    assert_eq!(raster.samples, Samples::U8(two_blocks(left, right)));
}

/// CMYK as Adobe writes it: with its marker, and inverted
fn adobe_cmyk() -> Vec<u8> {
    let options = EncodeOptions {
        write_adobe: MarkerPolicy::Always,
        ..options()
    };
    encode(
        &[55, 155, 205, 230],
        &[255, 245, 0, 127],
        InputColor::Cmyk,
        &options,
    )
}

fn arithmetic() -> Vec<u8> {
    let options = EncodeOptions {
        entropy: EntropyCoding::Arithmetic,
        ..options()
    };
    encode(&[10], &[250], InputColor::Luma, &options)
}

/// Written by Pillow 12.1.1 (libjpeg-turbo): CMYK with 200, 100, 50, 25 on the left
/// and 0, 10, 255, 128 on the right, progressive, with quality 95
const PILLOW_CMYK: &str = "
ffd8ffee000e41646f626500640000000000ffdb0043000201010101010201010102020202020403020202020504040304060506
060605060606070908060709070606080b08090a0a0a0a0a06080b0c0b0a0c090a0a0affc200140800080010044311004d110059
11004b1100ffc400160001010100000000000000000000000000080906ffda000e0443004d0059004b0000000136ed934ccb20b4
8ca31fffc40014100100000000000000000000000000000010ffda00080143000105023fffc40014100100000000000000000000
000000000010ffda0008014d000105023fffc40014100100000000000000000000000000000010ffda00080159000105023fffc4
0014100100000000000000000000000000000010ffda0008014b000105023fffc400141001000000000000000000000000000000
10ffda0008014300063f023fffc40014100100000000000000000000000000000010ffda0008014d00063f023fffc40014100100
000000000000000000000000000010ffda0008015900063f023fffc40014100100000000000000000000000000000010ffda0008
014b00063f023fffc40014100100000000000000000000000000000010ffda0008014300013f213fffc400141001000000000000
00000000000000000010ffda0008014d00013f213fffc40014100100000000000000000000000000000010ffda00080159000
13f213fffc40014100100000000000000000000000000000010ffda0008014b00013f213fffda000e0443004d0059004b0000001
000ffc40014100100000000000000000000000000000010ffda0008014300013f103fffc400141001000000000000000000000000
00000010ffda0008014d00013f103fffc40014100100000000000000000000000000000010ffda0008015900013f103fffc40014
100100000000000000000000000000000010ffda0008014b00013f103fffd9";

pub(super) fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let progressive = EncodeOptions {
        process: EncodeProcess::Progressive,
        subsampling: Subsampling::S420,
        ..options()
    };
    let ramp: Vec<u8> = (0..=255).cycle().take(16 * 16 * 3).collect();
    let rgb = encode_to_vec_with_options(&ramp, 16, 16, InputColor::Rgb, &progressive)
        .expect("test: encode");
    vec![
        (
            "grey JPEG",
            encode(&[1], &[200], InputColor::Luma, &options()),
        ),
        ("progressive JPEG", rgb),
        ("CMYK JPEG", adobe_cmyk()),
        ("arithmetic JPEG", arithmetic()),
        ("JPEG by Pillow", from_hex(PILLOW_CMYK)),
    ]
}

#[test]
fn grey_and_rgb() {
    for process in [EncodeProcess::Sequential, EncodeProcess::Progressive] {
        let options = EncodeOptions {
            process,
            ..options()
        };
        let file = encode(&[0], &[201], InputColor::Luma, &options);
        check(&file, RasterColor::Gray, &[0], &[201]);
        let info = probe(&file).expect("test: probe");
        assert_eq!((info.color, info.bits), (ColorModel::Gray, 8));
        let expected = match process {
            EncodeProcess::Progressive => JpegProcess::Progressive,
            _ => JpegProcess::Baseline,
        };
        assert_eq!(info.jpeg.map(|jpeg| jpeg.process), Some(expected));

        // R = Y + 1.402 (Cr - 128), B = Y + 1.772 (Cb - 128) and
        // G = Y - 0.344136 (Cb - 128) - 0.714136 (Cr - 128)
        let left = [100, 128, 178]; // 100 + 70.1; 100 - 35.7; 100
        let right = [100, 178, 128]; // 100; 100 - 17.2; 100 + 88.6
        let file = encode(&left, &right, InputColor::Ycbcr, &options);
        check(&file, RasterColor::Rgb, &[170, 64, 100], &[100, 83, 189]);
        assert_eq!(probe(&file).expect("test: probe").color, ColorModel::Rgb);
    }
}

#[test]
fn rgb_without_a_transform() {
    let mut options = EncodeOptions {
        jpeg_color_space: Some(ColorSpace::Rgb),
        write_adobe: MarkerPolicy::Always,
        ..options()
    };
    let (left, right) = ([10, 20, 30], [200, 100, 0]);
    let file = encode(&left, &right, InputColor::Rgb, &options);
    check(&file, RasterColor::Rgb, &left, &right);
    let stream = jpeg_stream(&Arc::from(file)).expect("test: stream");
    assert_eq!(stream.color_transform, None, "Adobe's marker says it");

    options.write_adobe = MarkerPolicy::Never;
    options.component_ids = ComponentIds::Rgb;
    let file = encode(&left, &right, InputColor::Rgb, &options);
    check(&file, RasterColor::Rgb, &left, &right);
    let stream = jpeg_stream(&Arc::from(file)).expect("test: stream");
    assert_eq!(
        stream.color_transform,
        Some(0),
        "a PDF reader has to know it"
    );
}

#[test]
fn cmyk_has_0_for_no_ink_whatever_the_file_stores() {
    let (left, right) = ([200, 100, 50, 25], [0, 10, 255, 128]);
    let file = adobe_cmyk();
    check(&file, RasterColor::Cmyk, &left, &right);
    let inverted = |file: Vec<u8>| {
        let stream = jpeg_stream(&Arc::from(file)).expect("test: stream");
        assert_eq!(stream.color, ColorModel::Cmyk);
        (stream.inverted, stream.color_transform)
    };
    assert_eq!(inverted(file), (true, None));

    // Without the marker, the values are not inverted.
    let options = EncodeOptions {
        write_adobe: MarkerPolicy::Never,
        ..options()
    };
    let file = encode(&left, &right, InputColor::Cmyk, &options);
    check(&file, RasterColor::Cmyk, &left, &right);
    let info = probe(&file).expect("test: probe");
    assert_eq!(info.jpeg.and_then(|jpeg| jpeg.adobe_transform), None);
    assert_eq!(inverted(file), (false, None));

    check(&from_hex(PILLOW_CMYK), RasterColor::Cmyk, &left, &right);
}

#[test]
fn ycck() {
    let options = EncodeOptions {
        write_adobe: MarkerPolicy::Always,
        ..options()
    };
    // With 128 for both differences of colour, red, green and blue are equal to
    // the luminance. They are the inverted inks 255 - Y, which Adobe inverts
    // again; so the inks are Y, and black is 255 - K.
    let file = encode(
        &[90, 128, 128, 255],
        &[0, 128, 128, 5],
        InputColor::Ycck,
        &options,
    );
    check(&file, RasterColor::Cmyk, &[90, 90, 90, 0], &[0, 0, 0, 250]);
    let info = probe(&file).expect("test: probe");
    assert_eq!(info.jpeg.and_then(|jpeg| jpeg.adobe_transform), Some(2));
    let stream = jpeg_stream(&Arc::from(file)).expect("test: stream");
    assert!(stream.inverted);
}

#[test]
fn more_than_8_bits() {
    let encode = |process, precision, values: &[u16]| {
        let options = EncodeOptions {
            process,
            precision,
            ..options()
        };
        let pixels: Vec<u16> = values.iter().flat_map(|&v| [v; 64]).collect();
        let height = 8 * values.len() as u16;
        encode_u16_to_vec_with_options(&pixels, 8, height, InputColor::Luma, &options)
            .expect("test: encode")
    };
    let decoded = |file: &[u8]| match load(file).expect("test: decode").samples {
        Samples::U16(samples) => samples.into_iter().step_by(64).collect::<Vec<_>>(),
        other => panic!("test: {} bits", other.bits()),
    };
    let twelve = encode(EncodeProcess::Sequential, 12, &[0, 1000, 4095]);
    assert_eq!(probe(&twelve).expect("test: probe").bits, 12);
    // 1000 * 65535 / 4095 = 16003.66
    assert_eq!(decoded(&twelve), [0, 16004, 65535]);
    let lossless = EncodeProcess::Lossless {
        predictor: 1,
        point_transform: 0,
    };
    let sixteen = encode(lossless, 16, &[3, 12345, 65535]);
    assert_eq!(decoded(&sixteen), [3, 12345, 65535]);
    for file in [twelve, sixteen] {
        assert_eq!(jpeg_stream(&Arc::from(file)), None);
    }
}

#[test]
fn arithmetic_coding() {
    let file = arithmetic();
    check(&file, RasterColor::Gray, &[10], &[250]);
    let info = probe(&file).expect("test: probe");
    assert_eq!(info.jpeg.map(|jpeg| jpeg.arithmetic), Some(true));
    assert_eq!(jpeg_stream(&Arc::from(file)), None);
}

/// A grey picture with these segments
fn with_segments(segments: &[(u8, &[u8])], jfif: MarkerPolicy) -> Vec<u8> {
    let mut encoder = Encoder::new(Vec::new());
    encoder.set_write_jfif(jfif);
    for (number, data) in segments {
        encoder
            .add_app_segment(*number, data)
            .expect("test: segment");
    }
    encoder
        .encode(&[100; 64], 8, 8, InputColor::Luma)
        .expect("test: encode");
    encoder.finish().expect("test: finish")
}

#[test]
fn resolution_and_orientation() {
    let density = |file: &[u8]| probe(file).expect("test: probe").density;
    let jfif = |units, x, y| {
        let mut options = options();
        options.density = oxiarc_jpeg::Density { units, x, y };
        density(&encode(&[1], &[2], InputColor::Luma, &options))
    };
    assert_eq!(jfif(1, 300, 150), Density::per_inch(300.0, 150.0));
    let metric = jfif(2, 100, 50).expect("test: density");
    assert!((metric.x - 254.0).abs() < 1e-9 && (metric.y - 127.0).abs() < 1e-9);
    assert_eq!(jfif(0, 1, 1), None);
    assert_eq!(jfif(1, 0, 0), None);

    let exif = [&b"Exif\0\0"[..], &exif::tests::exif(6, 200, 2)].concat();
    let file = with_segments(&[(1, &exif)], MarkerPolicy::Never);
    let info = probe(&file).expect("test: probe");
    assert_eq!(info.orientation, Orientation::Rotate90);
    assert_eq!(info.density, Density::per_inch(200.0, 200.0));

    // Photoshop: a resource with an odd name and an odd length in front of the
    // resolution, which is in 1/65536 dots per inch
    let photoshop = [
        &b"Photoshop 3.0\0"[..],
        b"8BIM\x04\x04\x02ab\0\0\0\0\x03xyz\0",
        b"8BIM\x03\xed\0\0\0\0\0\x10",
        b"\x01\x2c\x80\0\0\x01\0\x01\0\x96\0\0\0\x01\0\x01",
    ]
    .concat();
    let file = with_segments(&[(13, &photoshop), (1, &exif)], MarkerPolicy::Never);
    assert_eq!(density(&file), Density::per_inch(300.5, 150.0));
    for end in 14..photoshop.len() - 4 {
        let file = with_segments(&[(13, &photoshop[..end])], MarkerPolicy::Never);
        let found = density(&file);
        assert!(found.is_none() || end >= photoshop.len() - 8, "{end} bytes");
    }
}

#[test]
fn profiles() {
    let profile = |space: &[u8; 4]| {
        let mut profile = vec![7; 300];
        profile[16..20].copy_from_slice(space);
        profile[36..40].copy_from_slice(b"acsp");
        profile
    };
    let part = |number: u8, count: u8, data: &[u8]| {
        [&b"ICC_PROFILE\0"[..], &[number, count], data].concat()
    };
    let gray = profile(b"GRAY");
    // The parts can be in any order.
    let (first, second) = (part(1, 2, &gray[..100]), part(2, 2, &gray[100..]));
    let file = with_segments(&[(2, &second), (2, &first)], MarkerPolicy::Auto);
    assert!(probe(&file).expect("test: probe").has_icc);
    let raster = load(&file).expect("test: decode");
    assert_eq!(raster.icc.as_deref(), Some(&gray[..]));
    let stream = jpeg_stream(&Arc::from(file)).expect("test: stream");
    assert_eq!(stream.icc.as_deref(), Some(&gray[..]));

    // A part is missing, and a profile for other colours: the picture remains.
    let rgb = part(1, 1, &profile(b"RGB "));
    for segment in [first, rgb] {
        let file = with_segments(&[(2, &segment)], MarkerPolicy::Auto);
        assert_eq!(load(&file).expect("test: decode").icc, None);
        let stream = jpeg_stream(&Arc::from(file)).expect("test: stream");
        assert_eq!(stream.icc, None);
    }
}

#[test]
fn contradictions_are_not_passed_to_a_pdf() {
    // JFIF means YCbCr, but transform 0 in Adobe's marker means RGB.
    let options = EncodeOptions {
        write_jfif: MarkerPolicy::Always,
        ..options()
    };
    let file = encode(&[100, 128, 128], &[0; 3], InputColor::Ycbcr, &options);
    assert!(jpeg_stream(&Arc::from(&file[..])).is_some());
    let marker = b"\xff\xee\0\x0eAdobe\0\x64\0\0\0\0\0";
    let file = [&file[..2], marker, &file[2..]].concat();
    assert_eq!(probe(&file).expect("test: probe").color, ColorModel::Rgb);
    assert_eq!(jpeg_stream(&Arc::from(file)), None);
}

/// Only decoding shows whether the pixels are complete, so a PDF does not get a
/// file that lacks its end.
#[test]
fn a_file_without_its_end_is_not_passed_to_a_pdf() {
    let file = adobe_cmyk();
    assert!(jpeg_stream(&Arc::from(&file[..])).is_some());
    let cut = &file[..file.len() - 2];
    assert!(load(cut).is_ok(), "all pixels are there");
    assert_eq!(jpeg_stream(&Arc::from(cut)), None);
}

#[test]
fn two_components_are_not_supported() {
    let options = EncodeOptions {
        jpeg_color_space: Some(ColorSpace::Unknown(2)),
        ..options()
    };
    let file = encode(&[1, 2], &[3, 4], InputColor::LumaAlpha, &options);
    let error = probe(&file).expect_err("test: two components");
    assert!(matches!(error, ImageError::UnsupportedFeature { .. }));
}
