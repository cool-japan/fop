use super::*;

/// A PNG file with the given raw rows.
pub(crate) fn png_file(
    size: (u32, u32),
    color: oxiarc_png::ColorType,
    depth: oxiarc_png::BitDepth,
    palette: Option<(&[u8], &[u8])>,
    rows: &[u8],
) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = oxiarc_png::Encoder::new(&mut file, size.0, size.1);
    encoder.set_color(color);
    encoder.set_depth(depth);
    if let Some((palette, transparency)) = palette {
        encoder.set_palette(palette.to_vec());
        encoder.set_trns(transparency.to_vec());
    }
    let mut writer = encoder.write_header().expect("test: PNG header");
    writer.write_image_data(rows).expect("test: PNG data");
    drop(writer);
    file
}

/// Everything that a renderer does with the file of an area
fn decode(file: &[u8]) -> Result<Arc<Raster>> {
    let images = DocumentImages::silent();
    images.decode(&images.load(file)?)
}

fn samples(file: &[u8]) -> (u8, Vec<u8>) {
    let images = DocumentImages::silent();
    let image = images.load(file).expect("test: load");
    let raster = images.decode(&image).expect("test: decode");
    let pixels = Pixels::on_paper(&raster).expect("test: pixels");
    (pixels.channels, pixels.samples.into_owned())
}

#[test]
fn palettes_are_expanded_and_transparency_shows_the_paper() {
    let file = png_file(
        (3, 1),
        oxiarc_png::ColorType::Indexed,
        oxiarc_png::BitDepth::Two,
        Some((&[255, 0, 0, 0, 0, 255, 0, 0, 0], &[255, 255, 0])),
        // Pixels 0, 1, 2
        &[0b0001_1000],
    );
    assert_eq!(
        samples(&file),
        (3, vec![255, 0, 0, 0, 0, 255, 255, 255, 255])
    );
}

#[test]
fn all_bit_depths_become_eight_bits() {
    use oxiarc_png::BitDepth::{Four, One, Sixteen};
    use oxiarc_png::ColorType::{Grayscale, Rgb};
    let gray = |depth, rows: &[u8]| png_file((2, 1), Grayscale, depth, None, rows);
    assert_eq!(samples(&gray(One, &[0b0100_0000])), (1, vec![0, 255]));
    assert_eq!(samples(&gray(Four, &[0x5F])), (1, vec![0x55, 255]));
    assert_eq!(
        samples(&gray(Sixteen, &[0x12, 0x34, 0xAB, 0xCD])),
        (1, vec![0x12, 0xAB])
    );
    let rgb = png_file((1, 1), Rgb, Sixteen, None, &[1, 9, 2, 9, 3, 9]);
    assert_eq!(samples(&rgb), (3, vec![1, 2, 3]));
}

#[test]
fn alpha_is_blended_with_white() {
    let file = png_file(
        (2, 1),
        oxiarc_png::ColorType::Rgba,
        oxiarc_png::BitDepth::Eight,
        None,
        &[255, 0, 0, 255, 0, 0, 0, 0],
    );
    assert_eq!(samples(&file), (3, vec![255, 0, 0, 255, 255, 255]));
}

#[test]
fn unusable_files_are_errors() {
    let rows: Vec<u8> = (0..64 * 64 * 3).map(|i| (i * 7 % 251) as u8).collect();
    let png = png_file(
        (64, 64),
        oxiarc_png::ColorType::Rgb,
        oxiarc_png::BitDepth::Eight,
        None,
        &rows,
    );
    assert!(decode(&png).is_ok());
    for bad in [&png[..png.len() / 2], b"GIF89a", b"", b"\xff\xd8\xff"] {
        assert!(decode(bad).is_err());
    }
    // Only the header claims to be large.
    let mut large = png;
    large[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
    let checksum = crc32(&large[12..29]);
    large[29..33].copy_from_slice(&checksum.to_be_bytes());
    let error = decode(&large).expect_err("test: too large").to_string();
    assert!(error.contains("65536 x 65536"), "{error}");
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0, |crc: u32, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 * (crc & 1))
        })
    })
}

#[cfg(feature = "raster")]
pub(crate) mod jpeg;

/// A BMP file with 24 bits for each pixel, whose rows go from the bottom to the top
pub(crate) fn bmp_file(width: u32, rows_from_top: &[&[[u8; 3]]]) -> Vec<u8> {
    let mut pixels = Vec::new();
    for row in rows_from_top.iter().rev() {
        pixels.extend(row.iter().flat_map(|&[r, g, b]| [b, g, r]));
        pixels.resize(pixels.len().next_multiple_of(4), 0);
    }
    let height = rows_from_top.len() as u32;
    let mut file = b"BM".to_vec();
    for value in [54 + pixels.len() as u32, 0, 54, 40, width, height] {
        file.extend(value.to_le_bytes());
    }
    file.extend([1, 0, 24, 0]);
    file.extend([0; 24]);
    file.extend(pixels);
    file
}

#[test]
fn equal_files_are_converted_once_and_broken_ones_are_left_out() {
    use fop_layout::Area;
    use fop_types::{Length, Rect};

    let pt = Length::from_pt;
    let mut tree = AreaTree::new();
    let red = bmp_file(1, &[&[[255, 0, 0]]]);
    let blue = bmp_file(1, &[&[[0, 0, 255]]]);
    let areas: Vec<AreaId> = [
        red.clone(),
        b"broken".to_vec(),
        blue,
        red,
        b"broken".to_vec(),
    ]
    .into_iter()
    .map(|file| {
        let rect = Rect::new(pt(0.0), pt(0.0), pt(1.0), pt(1.0));
        tree.add_area(Area::viewport_with_image(rect, file))
    })
    .collect();

    let sink = Arc::new(CollectSink::default());
    let context = Context::builder().sink(sink.clone()).build();
    let images = DocumentImages::new(context.expect("test: context"));
    let mut calls = 0;
    let found = images
        .convert(&tree, &mut HashMap::new(), |_, _| {
            calls += 1;
            Ok(calls)
        })
        .expect("test: images");
    let found: Vec<Option<i32>> = areas.iter().map(|id| found.get(id).copied()).collect();
    assert_eq!(found, [Some(1), None, Some(2), Some(1), None]);
    let events = sink.take();
    let ids: Vec<&str> = events.iter().map(|event| event.id.as_str()).collect();
    assert_eq!(ids, ["images.unsupported-format"], "one for both uses");
}

#[test]
fn a_cancelled_job_ends_instead_of_leaving_images_out() {
    use fop_context::CancelToken;
    use fop_layout::Area;
    use fop_types::{Length, Rect};

    let mut tree = AreaTree::new();
    let side = Length::from_pt(1.0);
    let rect = Rect::new(Length::ZERO, Length::ZERO, side, side);
    tree.add_area(Area::viewport_with_image(rect, bmp_file(1, &[&[[0; 3]]])));
    let token = CancelToken::default();
    token.cancel();
    let context = Context::builder().cancel_token(token).build();
    let images = DocumentImages::new(context.expect("test: context"));
    let result = images.convert(&tree, &mut HashMap::new(), |_, _| Ok(()));
    assert!(matches!(result, Err(FopError::Stopped(_))), "{result:?}");
}

/// The corners of a picture whose pixels tell where they are, against the words of
/// the EXIF standard for its orientations: which side of the shown picture the first
/// row is, and which one the first column.
#[test]
fn pictures_are_turned_as_exif_says() {
    let sides: [(Orientation, &str, &str); 8] = [
        (Orientation::Normal, "top", "left"),
        (Orientation::FlipHorizontal, "top", "right"),
        (Orientation::Rotate180, "bottom", "right"),
        (Orientation::FlipVertical, "bottom", "left"),
        (Orientation::Transpose, "left", "top"),
        (Orientation::Rotate90, "right", "top"),
        (Orientation::Transverse, "right", "bottom"),
        (Orientation::Rotate270, "left", "bottom"),
    ];
    let is_on = |side: &str, (x, y): (f64, f64)| match side {
        "top" => y == 0.0,
        "bottom" => y == 1.0,
        "left" => x == 0.0,
        _ => x == 1.0,
    };
    for (orientation, first_row, first_column) in sides {
        let apply = |[a, b, c, d, e, f]: [f64; 6], (x, y): (f64, f64)| {
            (a * x + c * y + e, b * x + d * y + f)
        };
        for along in [0.0, 1.0] {
            let row = apply(turn(orientation), (along, 0.0));
            let column = apply(turn(orientation), (0.0, along));
            assert!(is_on(first_row, row), "{orientation:?}: {row:?}");
            assert!(is_on(first_column, column), "{orientation:?}: {column:?}");
            for other in [0.0, 1.0] {
                // The same point with y upwards on both sides
                let (x, y) = apply(turn(orientation), (along, other));
                let up = apply(turn_upwards(orientation), (along, 1.0 - other));
                assert_eq!(up, (x, 1.0 - y), "{orientation:?}");
            }
        }
    }
}

/// What is written as PNG reads back as the same picture.
#[test]
fn rasters_survive_as_png() {
    let raster = |samples, color, alpha| Raster {
        width: 3,
        height: 1,
        samples,
        color,
        alpha,
        icc: None,
    };
    let bits = || Samples::Bits1(vec![0b1010_0000]);
    let palette = || RasterColor::Indexed(vec![[1, 2, 3], [4, 5, 6]]);
    let alpha = || Some(vec![0, 128, 255]);
    let wide: Vec<u16> = vec![0, 1, 256, 257, 4660, 43981, 65534, 65535, 9];
    let same = [
        raster(bits(), RasterColor::Gray, None),
        raster(bits(), palette(), None),
        raster(Samples::U8(vec![1, 0, 1]), palette(), None),
        raster(Samples::U8(vec![7, 0, 255]), RasterColor::Gray, alpha()),
        raster(Samples::U8((1..10).collect()), RasterColor::Rgb, None),
        raster(Samples::U8((1..10).collect()), RasterColor::Rgb, alpha()),
        raster(Samples::U16(wide.clone()), RasterColor::Rgb, alpha()),
        raster(Samples::U16(wide[..3].to_vec()), RasterColor::Gray, None),
    ];
    for raster in same {
        let file = write_png(&raster).expect("test: PNG");
        assert_eq!(*decode(&file).expect("test: decode"), raster);
    }

    // PNG has no transparency next to a palette in this form: the colours follow.
    let colors = [[4, 5, 6], [1, 2, 3], [4, 5, 6]].concat();
    let file = write_png(&raster(bits(), palette(), alpha())).expect("test: PNG");
    let read = decode(&file).expect("test: decode");
    assert_eq!(
        *read,
        raster(Samples::U8(colors), RasterColor::Rgb, alpha())
    );
    // A table may be longer than one bit can count, but not in PNG.
    let long = RasterColor::Indexed(vec![[1, 2, 3], [4, 5, 6], [7, 8, 9]]);
    let file = write_png(&raster(bits(), long, None)).expect("test: PNG");
    let read = decode(&file).expect("test: decode");
    assert_eq!(*read, raster(bits(), palette(), None));
    // Inks become light: 255 - ink, darkened by black
    let inks = vec![0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 255];
    let file = write_png(&raster(Samples::U8(inks), RasterColor::Cmyk, None)).expect("test: PNG");
    let light = vec![255, 255, 255, 0, 255, 255, 0, 0, 0];
    let read = decode(&file).expect("test: decode");
    assert_eq!(*read, raster(Samples::U8(light), RasterColor::Rgb, None));
}

#[test]
fn ink_fades_to_nothing_where_an_image_is_transparent() {
    let raster = Raster {
        width: 2,
        height: 1,
        samples: Samples::U16(vec![65535, 0, 0, 32896, 65535, 0, 0, 0]),
        color: RasterColor::Cmyk,
        alpha: Some(vec![255, 51]),
        icc: None,
    };
    let pixels = Pixels::on_paper(&raster).expect("test: pixels");
    // 32896 = 128 x 257; 51 is a fifth of 255
    assert_eq!(*pixels.samples, [255, 0, 0, 128, 51, 0, 0, 0]);
}
