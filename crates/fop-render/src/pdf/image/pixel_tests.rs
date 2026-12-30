//! What is in the PDF, read back from its bytes, against the pixels that went in.

use super::*;
use crate::image_pixels::tests::{bmp_file, png_file};
use crate::pdf::compliance::srgb_icc_profile;
use crate::pdf::document::parse::SyntaxReader;
use crate::sheet::{pages as sheets, picture, Sheet};
use crate::PdfDocument;
use crate::{PdfCompliance, PdfRenderer};
use fop_core::FoTree;
use oxiarc_deflate::zlib_decompress;
use oxiarc_png::{BitDepth, ColorType};

/// Pages of 100 x 100 points with these images, each 40 points wide and 20 high
fn document(pages: &[&[&[u8]]]) -> FoTree {
    let pages: Vec<String> = (pages.iter())
        .map(|files| {
            let files = files.iter().enumerate();
            let place = |index| [10.0, 10.0 + 30.0 * index as f64, 40.0, 20.0];
            files
                .map(|(index, file)| picture(place(index), "", file))
                .collect()
        })
        .collect();
    let pages: Vec<_> = pages
        .iter()
        .map(|page| ((100.0, 100.0), page.as_str()))
        .collect();
    sheets(&pages)
}

/// The file with these settings
fn render_with(files: &[&[u8]], change: impl FnOnce(&mut PdfDocument)) -> Result<Vec<u8>> {
    let document = document(&[files]);
    let renderer = PdfRenderer::new();
    let mut settings = renderer.document(&document);
    change(&mut settings);
    renderer.convert_with(settings, &document)
}

fn render(files: &[&[u8]]) -> Vec<u8> {
    render_with(files, |_| {}).expect("test: render")
}

/// The objects of a file: their dictionaries and the bytes of their streams
struct Objects(Vec<(PdfDict, Vec<u8>)>);

impl Objects {
    fn read(file: &[u8]) -> Self {
        let find = |data: &[u8], what: &[u8]| data.windows(what.len()).position(|w| w == what);
        let table = find(file, b"\nxref\n0 ").expect("test: xref") + 6;
        let entries = &file[table + find(&file[table..], b"\n").expect("test: line") + 1..];
        let objects = entries
            .chunks(20)
            .take_while(|entry| entry.ends_with(b" \n"))
            .skip(1)
            .map(|entry| {
                let offset = String::from_utf8_lossy(&entry[..10]).into_owned();
                let mut reader = SyntaxReader::new(file, offset.parse().expect("test: offset"));
                reader.object_header().expect("test: object");
                let value = reader.value().expect("test: value");
                let dict = value.as_dict().cloned().unwrap_or_default();
                let mut data = Vec::new();
                if reader.take_keyword("stream") {
                    reader.stream_line_end().expect("test: stream");
                    let length = dict.get("Length").and_then(PdfValue::as_integer);
                    let start = reader.position();
                    let end = start + length.expect("test: length") as usize;
                    data = file[start..end].to_vec();
                }
                (dict, data)
            });
        Self(objects.collect())
    }

    /// That of the header or a later one in the catalog (ISO 32000-1, 7.5.2 and table 28).
    /// The header is written before the images are known.
    fn version(&self, file: &[u8]) -> String {
        let is_catalog = |dict: &PdfDict| dict.get("Type") == Some(&PdfValue::name("Catalog"));
        let mut dicts = self.0.iter().map(|(dict, _)| dict);
        let catalog = dicts.find(|dict| is_catalog(dict)).expect("test: catalog");
        let header = String::from_utf8_lossy(&file[5..8]).into_owned();
        let later = ["1.5", "1.6", "1.7"];
        let later = later.map(|version| (version, PdfValue::name(version)));
        let mut later = later.iter();
        let later = later.find(|(_, name)| catalog.get("Version") == Some(name));
        later.map_or(header.clone(), |(version, _)| {
            header.max(version.to_string())
        })
    }

    fn follow(&self, value: Option<&PdfValue>) -> &(PdfDict, Vec<u8>) {
        match value {
            Some(PdfValue::Reference(object)) => &self.0[object.number() as usize - 1],
            other => panic!("test: {other:?} is not a reference"),
        }
    }

    /// The images that are not soft masks
    fn images(&self) -> Vec<&(PdfDict, Vec<u8>)> {
        let is_mask = |image: &(PdfDict, Vec<u8>)| {
            (self.0.iter()).any(|(dict, _)| match dict.get("SMask") {
                Some(mask) => std::ptr::eq(self.follow(Some(mask)), image),
                None => false,
            })
        };
        let is_image = |dict: &PdfDict| dict.get("Subtype") == Some(&PdfValue::name("Image"));
        let images = self.0.iter().filter(|(dict, _)| is_image(dict));
        images.filter(|image| !is_mask(image)).collect()
    }
}

fn samples((dict, data): &(PdfDict, Vec<u8>)) -> Vec<u8> {
    assert_eq!(dict.get("Filter"), Some(&PdfValue::name("FlateDecode")));
    zlib_decompress(data).expect("test: samples")
}

/// The colours of a PNG file with 8 bits and one row, as they are in the PDF
pub(super) fn colors(color: ColorType, width: u32, row: &[u8]) -> Vec<u8> {
    let file = png_file((width, 1), color, BitDepth::Eight, None, row);
    let object = ImageXObject::from_bytes(&file).expect("test: PNG");
    zlib_decompress(&object.data).expect("test: samples")
}

/// Colour type, bits, rows, space in the PDF, and the bytes that a reader gets
type Case<'a> = (ColorType, BitDepth, &'a [u8], &'a str, i64, &'a [u8]);

#[test]
fn samples_of_png_files_are_equal() {
    let cases: [Case<'_>; 6] = [
        // Two pixels each. PNG and PDF have the same order of bytes.
        (
            ColorType::Rgb,
            BitDepth::Sixteen,
            &[0, 1, 2, 3, 4, 5, 250, 251, 252, 253, 254, 255],
            "DeviceRGB",
            16,
            &[0, 1, 2, 3, 4, 5, 250, 251, 252, 253, 254, 255],
        ),
        (
            ColorType::Grayscale,
            BitDepth::Sixteen,
            &[0x12, 0x34, 0xAB, 0xCD],
            "DeviceGray",
            16,
            &[0x12, 0x34, 0xAB, 0xCD],
        ),
        (
            ColorType::Rgb,
            BitDepth::Eight,
            &[9, 8, 7, 6, 5, 4],
            "DeviceRGB",
            8,
            &[9, 8, 7, 6, 5, 4],
        ),
        // 4 bits: 5 of 15 is 85 of 255
        (
            ColorType::Grayscale,
            BitDepth::Four,
            &[0x5F],
            "DeviceGray",
            8,
            &[85, 255],
        ),
        // 2 bits: thirds
        (
            ColorType::Grayscale,
            BitDepth::Two,
            &[0b0110_0000],
            "DeviceGray",
            8,
            &[85, 170],
        ),
        (
            ColorType::Grayscale,
            BitDepth::One,
            &[0b0100_0000],
            "DeviceGray",
            1,
            &[0b0100_0000],
        ),
    ];
    for (color, depth, rows, space, bits, expected) in cases {
        let file = png_file((2, 1), color, depth, None, rows);
        let document = render(&[&file]);
        let objects = Objects::read(&document);
        let images = objects.images();
        let [image] = images[..] else {
            panic!("test: {} images", images.len());
        };
        let name = format!("{color:?} {depth:?}");
        assert_eq!(
            image.0.get("ColorSpace"),
            Some(&PdfValue::name(space)),
            "{name}"
        );
        assert_eq!(
            image.0.get("BitsPerComponent"),
            Some(&bits.into()),
            "{name}"
        );
        assert_eq!(image.0.get("Width"), Some(&2.into()), "{name}");
        assert_eq!(image.0.get("Height"), Some(&1.into()), "{name}");
        assert_eq!(image.0.get("SMask"), None, "{name}");
        assert_eq!(samples(image), expected, "{name}");
        // 16 bits came with PDF 1.5 (ISO 32000-1, table 89).
        let version = if bits == 16 { "1.5" } else { "1.4" };
        assert_eq!(objects.version(&document), version, "{name}");
    }
}

#[test]
fn a_palette_stays_a_palette() {
    let palette = [255, 0, 0, 0, 0, 255, 0, 128, 0];
    let file = png_file(
        (3, 1),
        ColorType::Indexed,
        BitDepth::Two,
        Some((&palette, &[255, 128])),
        &[0b0001_1000],
    );
    let objects = Objects::read(&render(&[&file]));
    let image = objects.images()[0];
    let space = image.0.get("ColorSpace").and_then(PdfValue::as_array);
    let [indexed, base, last, table] = space.expect("test: array") else {
        panic!("test: {space:?}");
    };
    assert_eq!(indexed, &PdfValue::name("Indexed"));
    assert_eq!(base, &PdfValue::name("DeviceRGB"));
    let last = last.as_integer().expect("test: last") as usize;
    let table = table.as_bytes().expect("test: table");
    assert_eq!((last, table.len()), (2, 9));
    let shown: Vec<&[u8]> = (samples(image).iter())
        .map(|&number| &table[usize::from(number) * 3..][..3])
        .collect();
    assert_eq!(shown, [&palette[..3], &palette[3..6], &palette[6..]]);
    let mask = objects.follow(image.0.get("SMask"));
    assert_eq!(samples(mask), [255, 128, 255]);
}

#[test]
fn transparency_becomes_a_soft_mask_and_colours_stay() {
    let eight = (
        ColorType::Rgba,
        BitDepth::Eight,
        vec![10, 20, 30, 0, 40, 50, 60, 200],
    );
    // 0x8080 of 65535 is 128 of 255
    let sixteen = [1, 2, 0x80, 0x80, 3, 4, 0xFF, 0xFF].to_vec();
    let sixteen = (ColorType::GrayscaleAlpha, BitDepth::Sixteen, sixteen);
    let cases = [
        (eight, vec![10, 20, 30, 40, 50, 60], [0, 200]),
        (sixteen, vec![1, 2, 3, 4], [128, 255]),
    ];
    for ((color, depth, rows), colors, opacity) in cases {
        let file = png_file((2, 1), color, depth, None, &rows);
        let objects = Objects::read(&render(&[&file]));
        let image = objects.images()[0];
        assert_eq!(samples(image), colors);
        let mask = objects.follow(image.0.get("SMask"));
        for (key, value) in [("Width", 2), ("Height", 1), ("BitsPerComponent", 8)] {
            assert_eq!(mask.0.get(key), Some(&value.into()), "{key}");
        }
        assert_eq!(
            mask.0.get("ColorSpace"),
            Some(&PdfValue::name("DeviceGray"))
        );
        assert_eq!(samples(mask), opacity);
    }
}

#[test]
fn other_formats_are_shown_too() {
    let file = bmp_file(2, &[&[[1, 2, 3], [4, 5, 6]], &[[7, 8, 9], [10, 11, 12]]]);
    let objects = Objects::read(&render(&[&file]));
    let expected: Vec<u8> = (1..=12).collect();
    assert_eq!(samples(objects.images()[0]), expected);
}

#[test]
fn a_picture_is_stored_once_and_a_broken_one_is_left_out() {
    let gray = |value| {
        png_file(
            (1, 1),
            ColorType::Grayscale,
            BitDepth::Eight,
            None,
            &[value],
        )
    };
    let (dark, light) = (gray(10), gray(240));
    let pages: [&[&[u8]]; 2] = [&[&dark, b"broken", &dark], &[&light, &dark]];
    let mut settings = PdfDocument::new();
    settings.compress = false;
    let file = PdfRenderer::new().convert_with(settings, &document(&pages));
    let file = file.expect("test: render");
    let objects = Objects::read(&file);
    assert_eq!(objects.images().len(), 2);
    let is_page = |dict: &PdfDict| dict.get("Type") == Some(&PdfValue::name("Page"));
    let pages = objects.0.iter().filter(|(dict, _)| is_page(dict));
    // How often each page shows the images that it names
    let shown: Vec<Vec<usize>> = pages
        .map(|(page, _)| {
            let content =
                String::from_utf8_lossy(&objects.follow(page.get("Contents")).1).into_owned();
            let count = |image: &str| content.matches(image).count();
            vec![count("/Im0 Do"), count("/Im1 Do")]
        })
        .collect();
    assert_eq!(shown, [[2, 0], [1, 1]]);
}

/// An ICC profile of version `major`.`minor` with nothing but a header
fn profile(space: &[u8; 4], class: &[u8; 4], major: u8, minor: u8) -> Arc<[u8]> {
    let mut profile = vec![0; 132];
    profile[8..10].copy_from_slice(&[major, minor << 4]);
    profile[12..16].copy_from_slice(class);
    profile[16..20].copy_from_slice(space);
    profile[36..40].copy_from_slice(b"acsp");
    profile.into()
}

fn png_with_profile(value: u8, profile: &[u8]) -> Vec<u8> {
    let mut info = oxiarc_png::Info::with_size(1, 1);
    info.color_type = ColorType::Rgb;
    info.icc_profile = Some(profile.into());
    let mut file = Vec::new();
    let encoder = oxiarc_png::Encoder::with_info(&mut file, info).expect("test: PNG");
    let mut writer = encoder.write_header().expect("test: PNG");
    writer.write_image_data(&[value; 3]).expect("test: PNG");
    writer.finish().expect("test: PNG");
    file
}

#[test]
fn a_profile_is_embedded_once_for_all_images() {
    let srgb = srgb_icc_profile();
    let (one, two) = (png_with_profile(1, srgb), png_with_profile(2, srgb));
    for compliance in [PdfCompliance::Standard, PdfCompliance::PdfA1b] {
        let document = render_with(&[&one, &two], |settings| {
            settings.set_compliance(compliance).expect("test: PDF/A");
        });
        let document = document.expect("test: render");
        let objects = Objects::read(&document);
        let images = objects.images();
        assert_eq!(images.len(), 2);
        let spaces: Vec<_> = images.iter().map(|i| i.0.get("ColorSpace")).collect();
        assert_eq!(spaces[0], spaces[1]);
        let Some(PdfValue::Array(space)) = spaces[0] else {
            panic!("test: {:?}", spaces[0]);
        };
        assert_eq!(space[0], PdfValue::name("ICCBased"));
        let stream = objects.follow(space.get(1));
        assert_eq!(stream.0.get("N"), Some(&3.into()));
        assert_eq!(samples(stream), srgb);
    }
}

#[test]
fn the_version_of_the_file_has_the_profile() {
    let version_of = |profile: &[u8]| {
        let bytes = render(&[&png_with_profile(1, profile)]);
        let objects = Objects::read(&bytes);
        let space = objects.images()[0].0.get("ColorSpace").cloned();
        let has_profile = matches!(space, Some(PdfValue::Array(_)));
        (objects.version(&bytes), has_profile)
    };
    // ISO 32000-1, table 67
    let cases = [
        (b"mntr", 2, 1, "1.4", true),
        (b"scnr", 4, 0, "1.5", true),
        (b"prtr", 4, 1, "1.6", true),
        (b"spac", 4, 2, "1.7", true),
        // A profile between two devices, and one of a future version
        (b"link", 2, 1, "1.4", false),
        (b"mntr", 5, 0, "1.4", false),
    ];
    for (class, major, minor, version, embedded) in cases {
        let found = version_of(&profile(b"RGB ", class, major, minor));
        assert_eq!(found, (version.to_string(), embedded), "{major}.{minor}");
    }
}

/// ISO 19005-1: PDF 1.4, no transparency, and one profile for device colours
#[test]
fn pdf_a_refuses_what_it_does_not_have() {
    let obstacle = |file: &[u8]| {
        let file = render_with(&[file], |settings| {
            let compliance = settings.set_compliance(PdfCompliance::PdfA1b);
            compliance.expect("test: PDF/A");
        });
        file.map_err(|error| error.to_string())
    };
    let png = |color, depth, row: &[u8]| png_file((1, 1), color, depth, None, row);
    let error = obstacle(&png(ColorType::Rgba, BitDepth::Eight, &[1, 2, 3, 4]));
    assert!(error.is_err_and(|e| e.contains("image 1 has transparent parts (6.4)")));
    let error = obstacle(&png(ColorType::Grayscale, BitDepth::Sixteen, &[1, 2]));
    assert!(error.is_err_and(|e| e.contains("image 1 has 16 bits")));
    assert!(obstacle(&png(ColorType::Grayscale, BitDepth::Eight, &[1])).is_ok());
    // A profile that PDF 1.4 does not know is left out; the output intent is RGB.
    let file = obstacle(&png_with_profile(1, &profile(b"RGB ", b"mntr", 4, 2)));
    let file = file.expect("test: PDF/A");
    assert!(file.starts_with(b"%PDF-1.4"));
    let objects = Objects::read(&file);
    let space = objects.images()[0].0.get("ColorSpace");
    assert_eq!(space, Some(&PdfValue::name("DeviceRGB")));
}

/// The colours can change when the profile is left out, so that is reported, once for all.
#[test]
fn a_profile_that_is_left_out_is_reported() {
    let new = [1, 2].map(|value| png_with_profile(value, &profile(b"RGB ", b"mntr", 4, 2)));
    let old = png_with_profile(3, srgb_icc_profile());
    let place = [10.0, 10.0, 40.0, 20.0];
    let objects: String = (new.iter().chain([&old]))
        .map(|file| picture(place, "", file))
        .collect();
    for (compliance, expected) in [
        (
            PdfCompliance::PdfA1b,
            &["render.color-profile-left-out"][..],
        ),
        (PdfCompliance::PdfA2b, &[]),
    ] {
        let sheet = Sheet::of_objects((100.0, 100.0), &objects);
        let renderer = PdfRenderer::for_conversion(&sheet.conversion);
        let mut settings = renderer.document(&sheet.fo);
        settings.set_compliance(compliance).expect("test: PDF/A");
        let file = renderer.convert_with(settings, &sheet.fo);
        file.expect("test: conforms");
        let events = sheet.events.take().into_iter();
        let events: Vec<String> = events.map(|event| event.id.to_string()).collect();
        assert_eq!(events, expected, "{compliance:?}");
    }
}

#[test]
fn encrypted_images_have_encrypted_palettes_and_masks() {
    let palette = b"SECRETSEC";
    let file = png_file(
        (1, 1),
        ColorType::Indexed,
        BitDepth::Eight,
        Some((palette, &[7])),
        &[2],
    );
    let plain = render(&[&file]);
    let contains = |file: &[u8], text: &[u8]| file.windows(text.len()).any(|w| w == text);
    assert!(contains(&plain, palette));
    let encrypted = render_with(&[&file], |settings| {
        let security = crate::PdfSecurity::new("owner", "user", Default::default());
        settings.encrypt(security).expect("test: encryption");
    });
    let encrypted = encrypted.expect("test: render");
    assert!(!contains(&encrypted, palette));
    assert!(!contains(&encrypted, b"534543524554"));
}

#[cfg(feature = "raster")]
mod jpeg {
    use super::*;
    use crate::image_pixels::tests::jpeg::{cmyk_file, jpeg_file, two_blocks};
    use crate::image_pixels::tests::jpeg::{with_orientation, ycck_file};
    use oxiarc_jpeg::{ColorSpace, EncodeProcess, EntropyCoding, InputColor, MarkerPolicy};

    fn integers(values: &[i64]) -> PdfValue {
        PdfValue::Array(values.iter().copied().map(PdfValue::Integer).collect())
    }

    #[test]
    fn files_are_passed_through() {
        let gray = jpeg_file(&two_blocks(&[0], &[255]), InputColor::Luma, |_| {});
        let color = two_blocks(&[200, 10, 10], &[10, 10, 200]);
        let rgb = jpeg_file(&color, InputColor::Rgb, |_| {});
        let progressive = jpeg_file(&color, InputColor::Rgb, |options| {
            options.process = EncodeProcess::Progressive;
        });
        let turned = with_orientation(&gray, 6);
        let ink = ([255, 0, 0, 0], [0, 0, 0, 255]);
        let adobe = cmyk_file(ink.0, ink.1, true);
        let plain = cmyk_file(ink.0, ink.1, false);
        let ycck = ycck_file(ink.0, ink.1);
        let inverted = integers(&[1, 0, 1, 0, 1, 0, 1, 0]);
        let cases = [
            ("gray", &gray, "DeviceGray", None),
            ("RGB", &rgb, "DeviceRGB", None),
            ("progressive", &progressive, "DeviceRGB", None),
            ("turned", &turned, "DeviceGray", None),
            ("Adobe", &adobe, "DeviceCMYK", Some(&inverted)),
            ("YCCK", &ycck, "DeviceCMYK", Some(&inverted)),
            ("plain CMYK", &plain, "DeviceCMYK", None),
        ];
        for (name, file, space, decode) in cases {
            let objects = Objects::read(&render(&[file]));
            let (dict, data) = objects.images()[0];
            assert_eq!(data, file, "{name}");
            assert_eq!(
                dict.get("Filter"),
                Some(&PdfValue::name("DCTDecode")),
                "{name}"
            );
            assert_eq!(
                dict.get("ColorSpace"),
                Some(&PdfValue::name(space)),
                "{name}"
            );
            assert_eq!(dict.get("Decode"), decode, "{name}");
            assert_eq!(dict.get("DecodeParms"), None, "{name}");
            assert_eq!(dict.get("Width"), Some(&16.into()), "{name}");
        }
    }

    /// Three components without a marker that says what they are are taken for YCbCr
    /// by a reader of the PDF, unless the PDF says otherwise (ISO 32000-1, table 13).
    #[test]
    fn rgb_without_a_marker_is_declared() {
        let file = jpeg_file(
            &two_blocks(&[1, 2, 3], &[4, 5, 6]),
            InputColor::Rgb,
            |options| {
                options.jpeg_color_space = Some(ColorSpace::Rgb);
                options.write_adobe = MarkerPolicy::Never;
                options.write_jfif = MarkerPolicy::Never;
            },
        );
        let objects = Objects::read(&render(&[&file]));
        let (dict, data) = objects.images()[0];
        assert_eq!(data, &file);
        let parameters = PdfDict::new().with("ColorTransform", 0);
        assert_eq!(dict.get("DecodeParms"), Some(&parameters.into()));
    }

    /// PDF has no arithmetic coding (ISO 32000-1, 7.4.8), so the samples are stored.
    #[test]
    fn a_jpeg_that_pdf_does_not_have_is_decoded() {
        let (left, right) = ([200, 100, 50, 25], [0, 10, 255, 128]);
        for adobe in [true, false] {
            let stored = |ink: [u8; 4]| if adobe { ink.map(|v| 255 - v) } else { ink };
            let pixels = two_blocks(&stored(left), &stored(right));
            let file = jpeg_file(&pixels, InputColor::Cmyk, |options| {
                options.entropy = EntropyCoding::Arithmetic;
                options.write_adobe = match adobe {
                    true => MarkerPolicy::Always,
                    false => MarkerPolicy::Never,
                };
            });
            let objects = Objects::read(&render(&[&file]));
            let image = objects.images()[0];
            assert_eq!(
                image.0.get("ColorSpace"),
                Some(&PdfValue::name("DeviceCMYK"))
            );
            assert_eq!(image.0.get("Decode"), None);
            // The inks themselves, not what Adobe stores
            assert_eq!(samples(image), two_blocks(&left, &right), "Adobe: {adobe}");
        }
    }

    /// The page as poppler shows it: RGB samples of 100 x 100 pixels. `None` if it
    /// is not installed.
    fn poppler(name: &str, pdf: &[u8]) -> Option<Vec<u8>> {
        let file = format!("fop-{name}-{}.pdf", std::process::id());
        let path = std::env::temp_dir().join(file);
        std::fs::write(&path, pdf).expect("test: write");
        let result = std::process::Command::new("pdftoppm")
            .args(["-r", "72", "-aa", "no", "-aaVector", "no"])
            .arg(&path)
            .output();
        std::fs::remove_file(&path).expect("test: remove");
        let Ok(output) = result else {
            println!("SKIPPED: poppler is not installed");
            return None;
        };
        let messages = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success() && messages.is_empty(), "{messages}");
        let samples = output.stdout.strip_prefix(b"P6\n100 100\n255\n");
        Some(samples.expect("test: PPM").to_vec())
    }

    /// Cyan on the left and black on the right, whatever the file looks like
    #[test]
    fn poppler_shows_the_right_colours() {
        let (cyan, black) = ([255, 0, 0, 0], [0, 0, 0, 255]);
        let adobe = cmyk_file(cyan, black, true);
        let plain = cmyk_file(cyan, black, false);
        let ycck = ycck_file(cyan, black);
        let pdf = render(&[&adobe, &plain, &ycck]);
        let Some(samples) = poppler("cmyk", &pdf) else {
            return;
        };
        // Images 40 x 20 points at 10, 10, at 10, 40 and at 10, 70
        for (kind, y) in [("Adobe", 20), ("plain", 50), ("YCCK", 80)] {
            let pixel = |x: usize| &samples[(y * 100 + x) * 3..][..3];
            let (left, right) = (pixel(15), pixel(45));
            let is_cyan = left[0] < 60 && left[1] > 130 && left[2] > 180;
            assert!(is_cyan, "{kind}: {left:?}");
            assert!(right.iter().all(|&light| light < 60), "{kind}: {right:?}");
        }
    }

    /// The other kinds of samples, against what they mean
    #[test]
    fn poppler_shows_equal_pixels() {
        let red_and_blue = [255, 0, 0, 0, 0, 255];
        let palette = png_file(
            (2, 1),
            ColorType::Indexed,
            BitDepth::One,
            Some((&red_and_blue, &[])),
            &[0b0100_0000],
        );
        let sixteen: Vec<u8> = (red_and_blue.iter()).flat_map(|&v| [v, v]).collect();
        let sixteen = png_file((2, 1), ColorType::Rgb, BitDepth::Sixteen, None, &sixteen);
        // Red that covers nothing, and blue that covers a fifth of the white paper
        let row = [255, 0, 0, 0, 0, 0, 255, 51];
        let alpha = png_file((2, 1), ColorType::Rgba, BitDepth::Eight, None, &row);
        let files: [&[u8]; 3] = [&palette, &sixteen, &alpha];
        let pdf = render(&files);
        let Some(samples) = poppler("kinds", &pdf) else {
            return;
        };
        let white = [255; 3];
        let expected = [
            (20, [255, 0, 0], [0, 0, 255]),
            (50, [255, 0, 0], [0, 0, 255]),
            (80, white, [204, 204, 255]),
        ];
        for (y, left, right) in expected {
            for (x, color) in [(15, left), (45, right)] {
                let pixel = &samples[(y * 100 + x) * 3..][..3];
                let near = pixel.iter().zip(color).all(|(&a, b)| a.abs_diff(b) <= 1);
                assert!(near, "{x}, {y}: {pixel:?} instead of {color:?}");
            }
        }
    }

    /// Black, white; turned by 90 degrees, black is at the top.
    #[test]
    fn poppler_shows_a_turned_picture() {
        let upright = jpeg_file(&two_blocks(&[0], &[255]), InputColor::Luma, |_| {});
        let turned = with_orientation(&upright, 6);
        let pdf = render(&[&upright, &turned]);
        let Some(samples) = poppler("turned", &pdf) else {
            return;
        };
        let is_dark = |x: usize, y: usize| samples[(y * 100 + x) * 3] < 128;
        assert!(is_dark(20, 12) && is_dark(20, 28) && !is_dark(40, 12));
        assert!(is_dark(20, 43) && is_dark(40, 43) && !is_dark(20, 57));
    }

    /// The first pixel of the file is at the corner that EXIF says.
    #[test]
    fn orientation_is_in_the_matrix() {
        // The place of the picture on the page: 10 to 50 across, 70 to 90 up.
        // Corner of the first row and first column, and the end of the first row
        let cases = [
            ((10.0, 90.0), (50.0, 90.0)),
            ((50.0, 90.0), (10.0, 90.0)),
            ((50.0, 70.0), (10.0, 70.0)),
            ((10.0, 70.0), (50.0, 70.0)),
            ((10.0, 90.0), (10.0, 70.0)),
            ((50.0, 90.0), (50.0, 70.0)),
            ((50.0, 70.0), (50.0, 90.0)),
            ((10.0, 70.0), (10.0, 90.0)),
        ];
        let upright = jpeg_file(&two_blocks(&[0], &[255]), InputColor::Luma, |_| {});
        for (orientation, (first, end_of_row)) in (1..).zip(cases) {
            let file = with_orientation(&upright, orientation);
            let file = render_with(&[&file], |settings| settings.compress = false);
            let file = file.expect("test: render");
            let content = String::from_utf8_lossy(&file);
            let (before, _) = content.split_once(" cm\n/Im0 Do").expect("test: matrix");
            let numbers = before.rsplit('\n').next().expect("test: matrix");
            let numbers = numbers
                .split(' ')
                .map(|number| number.parse().expect("test: number"));
            let numbers: Vec<f64> = numbers.collect();
            let [a, b, c, d, e, f] = numbers[..] else {
                panic!("test: {numbers:?}");
            };
            // The first row of an image is at the top of the unit square.
            let point = |x: f64, y: f64| (a * x + c * y + e, b * x + d * y + f);
            assert_eq!(point(0.0, 1.0), first, "{orientation}");
            assert_eq!(point(1.0, 1.0), end_of_row, "{orientation}");
        }
    }
}
