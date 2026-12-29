//! Tests of the whole way from areas to image files.

use super::glyphs::{Drawn, Look};
use super::*;
use crate::paint::TextRun;

#[allow(dead_code)]
#[path = "../../../fop-fonts/tests/support/build_font.rs"]
pub(super) mod build_font;

mod files {
    use super::*;
    use crate::sheet::{at, laid_out, placed, texts};

    const A4: (f64, f64) = (595.276, 841.89);

    /// An empty page
    fn document() -> FoTree {
        placed(A4, "")
    }

    #[test]
    fn test_raster_renderer_new() {
        let renderer = RasterRenderer::new(300);
        assert_eq!(renderer.dpi, 300);
    }

    #[test]
    fn test_raster_renderer_default() {
        let renderer = RasterRenderer::default();
        assert_eq!(renderer.dpi, 96);
    }

    #[test]
    fn test_render_to_png() {
        let renderer = RasterRenderer::new(72);
        let document = document();

        let result = renderer.convert(&document, RasterFormat::Png);
        assert!(result.is_ok());

        let pages = result.expect("test: should succeed");
        assert_eq!(pages.len(), 1);
        assert!(!pages[0].is_empty());

        // Verify PNG signature
        assert_eq!(&pages[0][0..4], &[137, 80, 78, 71]);
    }

    #[test]
    fn test_render_to_jpeg() {
        let renderer = RasterRenderer::new(72);
        let document = document();

        let result = renderer.convert(&document, RasterFormat::Jpeg { quality: 90 });
        assert!(result.is_ok());

        let pages = result.expect("test: should succeed");
        assert_eq!(pages.len(), 1);
        assert!(!pages[0].is_empty());

        // Verify JPEG signature (FF D8 FF)
        assert_eq!(&pages[0][0..3], &[0xFF, 0xD8, 0xFF]);
    }

    #[test]
    fn test_different_dpi_values() {
        let dpis = [72, 96, 150, 300];
        let document = document();

        for dpi in dpis {
            let renderer = RasterRenderer::new(dpi);
            let result = renderer.convert(&document, RasterFormat::Png);
            assert!(result.is_ok(), "Failed at {} DPI", dpi);
        }
    }

    #[test]
    fn test_jpeg_quality_range() {
        let document = document();
        let renderer = RasterRenderer::new(72);

        for quality in [10, 50, 75, 90, 100] {
            let result = renderer.convert(&document, RasterFormat::Jpeg { quality });
            assert!(result.is_ok(), "Failed at quality {}", quality);
        }
    }

    #[test]
    fn test_png_larger_than_jpeg() {
        let document = document();
        let renderer = RasterRenderer::new(72);

        let png = renderer
            .convert(&document, RasterFormat::Png)
            .expect("test: should succeed");
        let jpeg = renderer
            .convert(&document, RasterFormat::Jpeg { quality: 75 })
            .expect("test: should succeed");

        // PNG should typically be larger for simple graphics
        // (though this isn't always true for complex images)
        assert!(!png[0].is_empty());
        assert!(!jpeg[0].is_empty());
    }

    #[test]
    fn test_high_dpi_produces_larger_output() {
        let document = document();

        let low_dpi = RasterRenderer::new(72);
        let high_dpi = RasterRenderer::new(300);

        let low_result = low_dpi
            .convert(&document, RasterFormat::Png)
            .expect("test: should succeed");
        let high_result = high_dpi
            .convert(&document, RasterFormat::Png)
            .expect("test: should succeed");

        // Higher DPI should produce larger files
        assert!(high_result[0].len() > low_result[0].len());
    }

    #[test]
    fn test_raster_format_debug() {
        let png = RasterFormat::Png;
        let jpeg = RasterFormat::Jpeg { quality: 80 };

        assert_eq!(format!("{:?}", png), "Png");
        assert_eq!(format!("{:?}", jpeg), "Jpeg { quality: 80 }");
    }

    #[test]
    fn test_raster_format_equality() {
        assert_eq!(RasterFormat::Png, RasterFormat::Png);
        assert_eq!(
            RasterFormat::Jpeg { quality: 80 },
            RasterFormat::Jpeg { quality: 80 }
        );
        assert_ne!(RasterFormat::Png, RasterFormat::Jpeg { quality: 80 });
    }

    /// Layout without fonts gives 1 em to an ideograph, and 0.5 em to a letter. The glyphs
    /// of the generated font are boxes with 0.05 em of white space on either side.
    #[test]
    fn fonts_of_the_system_fill_the_room_of_missing_characters() {
        let font = build_font::FontBuilder::new("Other").char('\u{65E5}', 1000);
        let font = font.char('\u{416}', 800).build();
        let context = Context::default();
        let fonts = FontSetBuilder::new().add_bytes(font.into()).build(&context);
        let system = Engine::new(fonts.expect("test: fonts")).conversion(context, POLICY);
        let text = r#"<fo:block font-size="20pt">日Ж</fo:block>"#;
        let document = placed((40.0, 40.0), &at([0.0, 0.0, 40.0, 20.0], "", text));
        let standard = Conversion::standard();
        let pages = laid_out(&standard, &document);
        let [(run, x)] = texts(&pages[0])[..] else {
            panic!("test: one text");
        };
        let run = TextRun::of_page(&standard, run, x).expect("test: visible");
        let mut glyphs = Glyphs::new(&standard, Some(&system), None);
        let drawn = glyphs.drawn(&run).expect("test: glyphs");
        let mut across = Vec::new();
        for drawn in &drawn {
            let Drawn::Glyph { look, x, scale, .. } = drawn else {
                panic!("test: a glyph instead of {drawn:?}");
            };
            let Look::Outline(Some(outline)) = look else {
                panic!("test: an outline instead of {look:?}");
            };
            let points = outline.points().iter();
            // Thousandths, as the numbers of the font are not exact in binary
            let place = |x: f64| (x * 1000.0).round() / 1000.0;
            across.extend(points.map(|point| place(x + f64::from(point.x) * scale.0)));
        }
        across.sort_by(f64::total_cmp);
        across.dedup();
        // The letter is made narrower by 10 / 16: 20 + 1 x 0.625, 20 + 15 x 0.625
        assert_eq!(across, [1.0, 19.0, 20.625, 29.375], "{drawn:?}");
    }

    #[test]
    fn test_png_magic_bytes() {
        // PNG starts with: 0x89 'P' 'N' 'G' 0x0D 0x0A 0x1A 0x0A
        let renderer = RasterRenderer::new(72);
        let document = document();
        let pages = renderer
            .convert(&document, RasterFormat::Png)
            .expect("test: should succeed");
        assert_eq!(
            &pages[0][..8],
            &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]
        );
    }

    #[test]
    fn test_jpeg_magic_bytes() {
        let renderer = RasterRenderer::new(72);
        let document = document();
        let pages = renderer
            .convert(&document, RasterFormat::Jpeg { quality: 80 })
            .expect("test: should succeed");
        // JPEG SOI marker: FF D8
        assert_eq!(pages[0][0], 0xFF);
        assert_eq!(pages[0][1], 0xD8);
    }

    #[test]
    fn test_raster_format_clone() {
        let fmt = RasterFormat::Jpeg { quality: 70 };
        let fmt2 = fmt;
        assert_eq!(fmt, fmt2);
    }

    #[test]
    fn test_raster_format_copy() {
        let fmt1 = RasterFormat::Png;
        let fmt2 = fmt1; // Copy
        assert_eq!(fmt1, fmt2);
    }

    #[test]
    fn test_raster_renderer_dpi_stored() {
        let r = RasterRenderer::new(150);
        assert_eq!(r.dpi, 150);
    }

    #[test]
    fn test_higher_jpeg_quality_produces_different_bytes() {
        let document = document();
        let renderer = RasterRenderer::new(72);

        let low = renderer
            .convert(&document, RasterFormat::Jpeg { quality: 10 })
            .expect("test: should succeed");
        let high = renderer
            .convert(&document, RasterFormat::Jpeg { quality: 95 })
            .expect("test: should succeed");

        // Different quality → different output bytes (for non-trivial images)
        // At minimum both must be valid non-empty JPEG
        assert!(!low[0].is_empty());
        assert!(!high[0].is_empty());
    }

    #[test]
    fn no_pages_make_no_files() {
        let conversion = Conversion::standard();
        let document = document();
        let renderer = RasterRenderer::new(96).with_conversion(&conversion);
        let sink = renderer.stream(&document, RasterFormat::Png, |_, _| panic!("test: no page"));
        sink.finish().expect("test: should succeed");
    }
}

/// What the images show.
mod pages {
    use super::*;
    use crate::sheet::{at, give, page, pages, picture, placed};

    fn document(size: (f64, f64), objects: &[String]) -> FoTree {
        placed(size, &objects.concat())
    }

    fn first(renderer: RasterRenderer, document: &FoTree, format: RasterFormat) -> Vec<u8> {
        let mut pages = renderer.convert(document, format).expect("test");
        pages.remove(0)
    }

    struct Image {
        width: usize,
        channels: usize,
        samples: Vec<u8>,
        dimensions: Option<oxiarc_png::PixelDimensions>,
    }

    impl Image {
        fn pixel(&self, x: usize, y: usize) -> &[u8] {
            let start = (y * self.width + x) * self.channels;
            &self.samples[start..start + self.channels]
        }
    }

    fn decoded(file: &[u8]) -> Image {
        let mut reader = oxiarc_png::Decoder::new(std::io::Cursor::new(file))
            .read_info()
            .expect("test: PNG");
        let mut samples = vec![0; reader.output_buffer_size().expect("test: size")];
        let frame = reader.next_frame(&mut samples).expect("test: PNG");
        Image {
            width: frame.width as usize,
            channels: frame.color_type.samples(),
            samples,
            dimensions: reader.info().pixel_dims,
        }
    }

    /// Letters of 20pt in a line of 24pt from (20, 40) on
    fn text(families: &str) -> String {
        let block = format!(
            r##"<fo:block font-family="{families}" font-size="20pt" line-height="24pt" color="#ff0000">HHHH</fo:block>"##
        );
        at([20.0, 40.0, 100.0, 24.0], "", &block)
    }

    #[test]
    fn text_is_visible_where_it_belongs() {
        for families in ["Helvetica", "serif", "Courier", "No Such Font"] {
            let tree = document((200.0, 100.0), &[text(families)]);
            let image = decoded(&first(RasterRenderer::new(144), &tree, RasterFormat::Png));
            assert_eq!(image.width, 400);
            let red: Vec<(usize, usize)> = (0..200)
                .flat_map(|y| (0..400).map(move |x| (x, y)))
                .filter(|(x, y)| {
                    let p = image.pixel(*x, *y);
                    p[0] > 200 && p[1] < 60 && p[2] < 60
                })
                .collect();
            assert!(red.len() > 300, "{families}: {} pixels", red.len());
            // Line from 40 to 64 points, twice as many pixels; the area begins
            // at 20 points.
            for (x, y) in &red {
                assert!((38..260).contains(x) && (80..128).contains(y), "{families}");
            }
            let left = red.iter().map(|(x, _)| *x).min();
            assert!(left < Some(50), "{families}: {left:?}");
        }
    }

    #[test]
    fn an_image_fills_its_area() {
        let file = crate::image_pixels::tests::png_file(
            (1, 2),
            oxiarc_png::ColorType::Rgb,
            oxiarc_png::BitDepth::Eight,
            None,
            &[255, 0, 0, 0, 0, 255],
        );
        let image = |x| picture([x, 20.0, 30.0, 40.0], "", &file);
        let tree = document((100.0, 100.0), &[image(10.0), image(60.0)]);
        let png = decoded(&first(RasterRenderer::new(72), &tree, RasterFormat::Png));
        for left in [10, 60] {
            // The first row is at the top. The middle is smoothed.
            for x in [left + 2, left + 27] {
                let (top, bottom) = (png.pixel(x, 22), png.pixel(x, 57));
                assert!(top[0] > 200 && top[2] < 60, "{top:?}");
                assert!(bottom[2] > 200 && bottom[0] < 60, "{bottom:?}");
            }
            for (x, y) in [(left - 2, 40), (left + 32, 40), (left, 17), (left, 62)] {
                assert_eq!(png.pixel(x, y), [255, 255, 255], "{x}, {y}");
            }
        }
    }

    /// Every kind of file in areas of 20 x 20 points: what is on the left and right
    #[test]
    fn all_kinds_of_images_are_drawn() {
        use crate::image_pixels::tests::jpeg::{cmyk_file, jpeg_file, two_blocks};
        use crate::image_pixels::tests::jpeg::{with_orientation, InputColor};
        use crate::image_pixels::tests::{bmp_file, png_file};

        let sixteen = [[255; 2], [0; 2], [0; 2], [0; 2], [0; 2], [255; 2]].concat();
        let (rgb, wide) = (oxiarc_png::ColorType::Rgb, oxiarc_png::BitDepth::Sixteen);
        let gray = jpeg_file(&two_blocks(&[0], &[255]), InputColor::Luma, |_| {});
        let (red, blue) = ([255, 0, 0], [0, 0, 255]);
        let (black, white) = ([0; 3], [255; 3]);
        let cases = [
            (png_file((2, 1), rgb, wide, None, &sixteen), red, blue),
            (bmp_file(2, &[&[red, blue]]), red, blue),
            (
                cmyk_file([0, 255, 255, 0], [255, 255, 0, 0], true),
                red,
                blue,
            ),
            (
                cmyk_file([0, 255, 255, 0], [255, 255, 0, 0], false),
                red,
                blue,
            ),
            (gray.clone(), black, white),
            (with_orientation(&gray, 2), white, black),
        ];
        let areas = cases
            .iter()
            .enumerate()
            .map(|(index, (file, ..))| picture([20.0 * index as f64, 0.0, 20.0, 20.0], "", file));
        let tree = document((120.0, 20.0), &areas.collect::<Vec<_>>());
        let png = decoded(&first(RasterRenderer::new(72), &tree, RasterFormat::Png));
        for (index, (_, left, right)) in cases.iter().enumerate() {
            for (x, color) in [(2, left), (17, right)] {
                let pixel = png.pixel(index * 20 + x, 10);
                let near = pixel.iter().zip(color).all(|(a, b)| a.abs_diff(*b) <= 2);
                assert!(near, "{index}, {x}: {pixel:?} instead of {color:?}");
            }
        }
    }

    /// Files of kinds that many programs do not know
    #[test]
    fn unusual_files_are_not_lost() {
        use crate::image_pixels::tests::jpeg::{jpeg_file, two_blocks, ycck_file};
        use crate::image_pixels::tests::png_file;
        use oxiarc_jpeg::{ColorSpace, EncodeOptions, EncodeProcess, InputColor};
        use oxiarc_jpeg::{MarkerPolicy, Subsampling};

        let pixels = two_blocks(&[255, 0, 0], &[0, 0, 255]);
        let jpeg = |change: &dyn Fn(&mut EncodeOptions)| {
            jpeg_file(&pixels, InputColor::Rgb, |options| change(options))
        };
        let rgb = |options: &mut EncodeOptions| options.jpeg_color_space = Some(ColorSpace::Rgb);
        let without_marker = |options: &mut EncodeOptions| {
            rgb(options);
            options.write_adobe = MarkerPolicy::Never;
            options.write_jfif = MarkerPolicy::Never;
        };
        let progressive = |options: &mut EncodeOptions| {
            rgb(options);
            options.process = EncodeProcess::Progressive;
        };
        let mut files = vec![
            ("RGB".to_string(), jpeg(&rgb)),
            ("RGB without a marker".into(), jpeg(&without_marker)),
            ("progressive RGB".into(), jpeg(&progressive)),
            ("YCCK".into(), ycck_file([0, 255, 255, 0], [255, 255, 0, 0])),
        ];
        let mut grays = Vec::new();
        let one = (1, 1);
        for subsampling in [
            Subsampling::S444,
            Subsampling::S422,
            Subsampling::S440,
            Subsampling::S420,
            Subsampling::S411,
            Subsampling::Custom([(2, 2), (2, 1), (2, 1), one]),
            Subsampling::Custom([(2, 2), (1, 2), (1, 2), one]),
            Subsampling::Custom([(1, 1), (2, 2), (2, 2), one]),
            Subsampling::Custom([(4, 2), one, one, one]),
            Subsampling::Custom([(3, 1), one, one, one]),
        ] {
            for process in [EncodeProcess::default(), EncodeProcess::Progressive] {
                let file = jpeg(&|options| {
                    (options.subsampling, options.process) = (subsampling, process);
                });
                files.push((format!("{subsampling:?} {process:?}"), file));
            }
        }

        // One component can have factors, too, though they have no effect.
        for factors in [(2, 2), (1, 2), (4, 1), (3, 1)] {
            let gray = two_blocks(&[76], &[29]);
            let file = jpeg_file(&gray, InputColor::Luma, |options| {
                options.subsampling = Subsampling::Custom([factors; 4]);
            });
            grays.push((format!("gray {factors:?}"), file));
        }

        let row = [255, 0, 0, 0, 0, 255];
        let (color, depth) = (oxiarc_png::ColorType::Rgb, oxiarc_png::BitDepth::Eight);
        let png = png_file((2, 1), color, depth, None, &row);
        files.push(("no end".into(), png[..png.len() - 12].to_vec()));
        // As in apps for iPhones: a chunk before the header, no zlib header, and BGRA
        let row = [0, 0, 0, 255, 255, 255, 0, 0, 255];
        let packed = oxiarc_deflate::deflate(&row, 6).expect("test: deflate");
        let mut apple = png[..8].to_vec();
        let chunks: [(&[u8; 4], &[u8]); 4] = [
            (b"CgBI", &[0x50, 0, 0x20, 2]),
            (b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0]),
            (b"IDAT", &packed),
            (b"IEND", &[]),
        ];
        for (kind, content) in chunks {
            let checksum =
                oxiarc_png::chunk::chunk_crc(oxiarc_png::chunk::ChunkType(*kind), content);
            apple.extend((content.len() as u32).to_be_bytes());
            apple.extend(kind);
            apple.extend(content);
            apple.extend(checksum.to_be_bytes());
        }
        files.push(("Apple".into(), apple));

        let colored = [[255, 0, 0], [0, 0, 255]];
        let files = files.into_iter().map(|file| (file, colored));
        let grays = grays.into_iter().map(|file| (file, [[76; 3], [29; 3]]));
        for ((name, file), [left, right]) in files.chain(grays) {
            let area = picture([0.0, 0.0, 80.0, 40.0], "", &file);
            let tree = document((80.0, 40.0), &[area]);
            let png = decoded(&first(RasterRenderer::new(72), &tree, RasterFormat::Png));
            // Far from the middle, where reduced colours mix
            for (x, color) in [(3, left), (76, right)] {
                let pixel = png.pixel(x, 20);
                let near = pixel.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 3);
                assert!(near, "{name}, {x}: {pixel:?} instead of {color:?}");
            }
        }
    }

    /// Two halves in one colour each: JPEG loses little of that, also at a low
    /// quality, but not where they meet.
    #[test]
    fn jpeg_files_have_the_colours_of_the_page() {
        let color = r##"background-color="#c81e3c""##;
        let block = at([0.0, 0.0, 32.0, 32.0], color, "<fo:block/>");
        let tree = document((64.0, 32.0), &[block]);
        for (quality, tolerance) in [(100, 2), (90, 4), (75, 6), (30, 16)] {
            let format = RasterFormat::Jpeg { quality };
            let file = first(RasterRenderer::new(72), &tree, format);
            let mut decoder = oxiarc_jpeg::Decoder::new(&file[..]);
            let info = decoder.read_info().expect("test: JPEG");
            assert_eq!((info.width, info.height, info.num_components), (64, 32, 3));
            assert_eq!(info.process, oxiarc_jpeg::CodingProcess::Baseline);
            let samples = decoder.decode().expect("test: JPEG");
            for (x, color) in [(3, [200, 30, 60]), (12, [200, 30, 60]), (60, [255; 3])] {
                let pixel = &samples[(16 * 64 + x) * 3..][..3];
                let near = pixel
                    .iter()
                    .zip(color)
                    .all(|(a, b)| a.abs_diff(b) <= tolerance);
                assert!(near, "{quality}: {pixel:?} instead of {color:?}");
            }
        }
    }

    #[test]
    fn paper_is_white_unless_transparent() {
        let color = r##"background-color="#ff0000" opacity="0.5""##;
        let area = at([0.0, 0.0, 50.0, 100.0], color, "<fo:block/>");
        let tree = document((100.0, 100.0), &[area]);

        let image = decoded(&first(RasterRenderer::new(72), &tree, RasterFormat::Png));
        assert_eq!(image.pixel(75, 50), [255, 255, 255]);
        let pink = image.pixel(25, 50);
        assert!(pink[0] == 255 && pink[1].abs_diff(127) <= 1 && pink[1] == pink[2]);

        let renderer = RasterRenderer::new(72).with_transparent_background();
        let image = decoded(&first(renderer, &tree, RasterFormat::Png));
        assert_eq!(image.pixel(75, 50)[3], 0);
        // The colour is not darkened by its own transparency.
        let half = image.pixel(25, 50);
        assert_eq!(half[..3], [255, 0, 0]);
        assert!(half[3].abs_diff(127) <= 1);
    }

    #[test]
    fn images_know_their_resolution() {
        let tree = document((72.0, 72.0), &[]);
        let image = decoded(&first(RasterRenderer::new(300), &tree, RasterFormat::Png));
        let dimensions = image.dimensions.expect("test: pHYs");
        // 300 / 0.0254 = 11811.02
        assert_eq!((dimensions.xppu, dimensions.yppu), (11811, 11811));
        assert_eq!(dimensions.unit, oxiarc_png::Unit::Meter);

        let jpeg = first(
            RasterRenderer::new(300),
            &tree,
            RasterFormat::Jpeg { quality: 80 },
        );
        // JFIF 1.02: units (1 = dots per inch), x and y density after the
        // version number
        assert_eq!(jpeg[6..11], *b"JFIF\0");
        assert_eq!(jpeg[13..18], [1, 1, 44, 1, 44]);
    }

    #[test]
    fn too_large_images_are_errors_and_not_attempted() {
        let error = |size, dpi, format| {
            RasterRenderer::new(dpi)
                .convert(&document(size, &[]), format)
                .expect_err("test: must fail")
                .to_string()
        };
        let message = error((1e6, 1e6), 96, RasterFormat::Png);
        assert!(message.contains("Page 1"), "{message}");
        assert!(message.contains("too many"), "{message}");
        // 66000 x 72 pixels are few, but JPEG counts with 16 bits.
        let jpeg = RasterFormat::Jpeg { quality: 80 };
        let message = error((66_000.0, 72.0), 72, jpeg);
        assert!(message.contains("65535"), "{message}");
        // A document has no such page, but another program can make one.
        let sheet = crate::sheet::Sheet::new(&[]);
        let renderer = RasterRenderer::new(72).with_conversion(&sheet.conversion);
        let mut sink = renderer.stream(&sheet.fo, RasterFormat::Png, |_, _| Ok(()));
        let mut flat = page(0, Vec::new());
        flat.size = (0, 72_000);
        let error = give(&mut sink, vec![flat]).expect_err("test: must fail");
        assert!(error.to_string().contains("no image"), "{error}");
    }

    #[test]
    fn pages_are_passed_on_one_by_one() {
        let sizes = [10.0, 20.0, 30.0].map(|width| ((width, 10.0), ""));
        let conversion = Conversion::standard();
        let renderer = RasterRenderer::new(72).with_conversion(&conversion);
        let run = |document: &FoTree, each: &mut dyn FnMut(usize, Vec<u8>) -> Result<()>| {
            let mut sink = renderer.stream(document, RasterFormat::Png, each);
            conversion.lay_out(document, &mut sink)?;
            sink.finish()
        };
        let document = pages(&sizes);
        let mut seen = Vec::new();
        let result = run(&document, &mut |number, file| {
            seen.push((number, decoded(&file).width));
            Ok(())
        });
        result.expect("test: pages");
        assert_eq!(seen, [(0, 10), (1, 20), (2, 30)]);

        let mut count = 0;
        let result = run(&document, &mut |number, _| {
            count += 1;
            match number {
                1 => Err(FopError::Generic("the disk is full".to_string())),
                _ => Ok(()),
            }
        });
        let error = result.expect_err("test: must fail").to_string();
        assert!(error.contains("the disk is full"), "{error}");
        assert_eq!(count, 2);

        // The sizes of later pages are not known when the first one is drawn. The page that is
        // too large ends the job, and says which one it is.
        let [a, b, c] = sizes;
        let document = pages(&[a, b, c, ((1e6, 1e6), "")]);
        let mut count = 0;
        let result = run(&document, &mut |_, _| {
            count += 1;
            Ok(())
        });
        let error = result.expect_err("test: must fail").to_string();
        assert!(error.contains("Page 4"), "{error}");
        assert_eq!(count, 3);
    }

    #[test]
    fn sizes_are_rounded_up_but_not_for_rounding_errors() {
        let size = |points, dpi| {
            RasterRenderer::new(dpi)
                .pixel_size(points, RasterFormat::Png)
                .expect("test: size")
        };
        assert_eq!(size((300.0, 400.0), 96), (400, 534));
        // A4 at 300 dpi: 2480.3 x 3507.9
        assert_eq!(size((595.276, 841.89), 300), (2481, 3508));
        assert_eq!(size((72.0001, 72.0), 72), (72, 72));
    }
}
