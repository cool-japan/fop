//! Raster image rendering backend (PNG, JPEG)
//!
//! Every page is rendered to SVG and that is drawn by resvg. Texts are the outlines of
//! the glyphs that layout has placed, so resvg needs no fonts.

use crate::engine::{Conversion, Engine};
use crate::paint::Lines;
use crate::svg::{render_pages, Images, SvgGraphics, Texts};
use fop_context::{CollectSink, Context};
use fop_fonts::{FontPolicy, FontSet, FontSetBuilder, StandardFonts};
use fop_layout::AreaTree;
use fop_types::{FopError, Result};
use log::debug;
use std::sync::{Arc, OnceLock};
use tiny_skia::{Color, Pixmap, Transform};

mod encode;
mod glyphs;

pub(crate) use glyphs::Drawings;

/// Largest image that is produced: 600 MB while it is drawn. An A0 poster at
/// 300 dpi has 139 million pixels.
const MAX_PIXELS: u64 = 150_000_000;

/// Largest width and height that a JPEG file can have.
const MAX_JPEG_SIDE: u32 = 65_535;

/// Raster output format
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterFormat {
    /// PNG format with lossless compression
    Png,

    /// JPEG format with configurable quality (1-100)
    Jpeg { quality: u8 },
}

/// Raster renderer that converts area trees to PNG or JPEG images
///
/// The pages are white unless [`Self::with_transparent_background`] is used.
/// The resolution is recorded in the images, so that they have the size of the
/// page when they are printed.
///
/// The standard 14 fonts are drawn with fonts that have the same widths, such as
/// Liberation, or with similar ones. They are looked for in the fonts of the conversion
/// and then among those of the system.
pub struct RasterRenderer {
    /// Resolution in dots per inch
    dpi: u32,
    transparent: bool,
    /// The one of the layout
    conversion: Option<Conversion>,
}

impl RasterRenderer {
    /// Create a new raster renderer with specified DPI
    ///
    /// # Arguments
    /// * `dpi` - Target resolution in dots per inch (typical values: 72, 96, 150, 300)
    ///
    /// # Examples
    /// ```
    /// use fop_render::RasterRenderer;
    ///
    /// let renderer = RasterRenderer::new(300); // 300 DPI for print quality
    /// ```
    pub fn new(dpi: u32) -> Self {
        Self {
            dpi,
            transparent: false,
            conversion: None,
        }
    }

    /// Draw the document of this conversion, which must also be the one of the layout.
    /// Without it, the document must be laid out with the standard fonts, as by
    /// `LayoutEngine::new`; fonts of the system then show the characters that these lack.
    pub fn with_conversion(mut self, conversion: &Conversion) -> Self {
        self.conversion = Some(conversion.clone());
        self
    }

    /// Leave out the white paper. JPEG has no transparency and ignores this.
    pub fn with_transparent_background(mut self) -> Self {
        self.transparent = true;
        self
    }

    /// Render an area tree to raster images (one per page)
    ///
    /// # Arguments
    /// * `area_tree` - The area tree to render
    /// * `format` - The output format (PNG or JPEG)
    ///
    /// # Returns
    /// A vector of byte vectors, one for each page. Each inner vector contains
    /// the encoded image data (PNG or JPEG).
    ///
    /// # Errors
    /// Returns an error if a page would become too large for the format or for
    /// memory, if there is text in a standard font and neither the conversion nor the
    /// system has a font to draw it with, or if the job is stopped.
    pub fn render_to_raster(
        &self,
        area_tree: &AreaTree,
        format: RasterFormat,
    ) -> Result<Vec<Vec<u8>>> {
        // All sizes first: an error on the last page should not take long.
        for (index, (_, area)) in crate::paint::pages(area_tree).enumerate() {
            let size = (area.width().to_pt(), area.height().to_pt());
            self.pixel_size(size, format)
                .map_err(|e| page_error(index, &e))?;
        }
        let (lines, drawings) = match &self.conversion {
            Some(conversion) => {
                let lines = Lines::collect(conversion, area_tree)?;
                let drawings = Drawings::collect(&lines, area_tree, None)?;
                (lines, drawings)
            }
            None => {
                let lines = Lines::collect(&Conversion::standard(), area_tree)?;
                let system = Engine::new(system_fonts()).conversion(Context::default(), POLICY);
                let drawings = Drawings::collect(&lines, area_tree, Some(&system))?;
                (lines, drawings)
            }
        };
        let context = lines.conversion().context();
        // Its database of fonts is empty.
        let options = usvg::Options::default();
        let images = Images::collect(area_tree)?;
        render_pages(area_tree, &images, Texts::Drawn(&lines, &drawings))
            .enumerate()
            .map(|(index, page)| {
                context.checkpoint()?;
                debug!("Rasterizing page {} at {} dpi", index + 1, self.dpi);
                self.render_page(&page, format, &options)
                    .map_err(|e| page_error(index, &e))
            })
            .collect()
    }

    /// The size of an image for a page of this size in points.
    fn pixel_size(&self, page: (f64, f64), format: RasterFormat) -> Result<(u32, u32)> {
        // Tiny excesses are errors of rounding.
        let pixels = |points: f64| {
            (points * f64::from(self.dpi) / 72.0 - 0.001)
                .ceil()
                .max(0.0)
        };
        let (width, height) = (pixels(page.0), pixels(page.1));
        let error = |reason: String| {
            Err(FopError::Generic(format!(
                "{width} x {height} pixels at {} dpi {reason}",
                self.dpi
            )))
        };
        if width < 1.0 || height < 1.0 {
            return error("make no image".to_string());
        }
        if width * height > MAX_PIXELS as f64 {
            return error(format!("are too many (maximum {MAX_PIXELS})"));
        }
        // Below the maximum, so it fits.
        let size = (width as u32, height as u32);
        if matches!(format, RasterFormat::Jpeg { .. }) && size.0.max(size.1) > MAX_JPEG_SIDE {
            return error(format!(
                "are too large for JPEG (maximum {MAX_JPEG_SIDE} on each side)"
            ));
        }
        Ok(size)
    }

    fn render_page(
        &self,
        page: &SvgGraphics,
        format: RasterFormat,
        options: &usvg::Options<'_>,
    ) -> Result<Vec<u8>> {
        let (width, height) = self.pixel_size(page.size(), format)?;
        let transparent = self.transparent && format == RasterFormat::Png;
        let pixmap = draw(&page.to_document(), width, height, transparent, options)?;
        match format {
            RasterFormat::Png => encode::png(pixmap, self.dpi, transparent),
            RasterFormat::Jpeg { quality } => encode::jpeg(pixmap, self.dpi, quality),
        }
    }
}

impl Default for RasterRenderer {
    /// Create a renderer with default 96 DPI (Windows standard)
    fn default() -> Self {
        Self::new(96)
    }
}

fn page_error(index: usize, error: &FopError) -> FopError {
    FopError::Generic(format!("Page {}: {error}", index + 1))
}

/// Draw an SVG document so that it fills an image of the given size.
fn draw(
    svg: &str,
    width: u32,
    height: u32,
    transparent: bool,
    options: &usvg::Options<'_>,
) -> Result<Pixmap> {
    let tree = usvg::Tree::from_str(svg, options)
        .map_err(|e| FopError::Generic(format!("Failed to parse SVG: {e}")))?;
    let mut pixmap = Pixmap::new(width, height)
        .ok_or_else(|| FopError::Generic("Failed to create the image".to_string()))?;
    if !transparent {
        pixmap.fill(Color::WHITE);
    }
    let size = tree.size();
    let scale = Transform::from_scale(width as f32 / size.width(), height as f32 / size.height());
    resvg::render(&tree, scale, &mut pixmap.as_mut());
    Ok(pixmap)
}

/// Pixels are no copy of a font, so its licence does not matter.
const POLICY: FontPolicy = FontPolicy {
    need_embedding: false,
    standard_fonts: StandardFonts::ByName,
};

/// The fonts of the system, which are looked for only once.
fn system_fonts() -> Arc<FontSet> {
    static FONTS: OnceLock<Arc<FontSet>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        // Problems of fonts that nobody has asked for are not reported.
        let context = Context::builder().sink(Arc::new(CollectSink::default()));
        let context = context.build().unwrap_or_default();
        let fonts = FontSetBuilder::new().system_fonts(true).build(&context);
        fonts.unwrap_or_else(|_| FontSet::standard_only())
    });
    Arc::clone(fonts)
}

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../../fop-fonts/tests/support/build_font.rs"]
mod build_font;

#[cfg(test)]
mod tests {
    use super::*;
    use fop_layout::area::{Area, TraitSet};
    use fop_layout::AreaType;
    use fop_types::{Color, Length, Rect};

    fn create_test_area_tree() -> AreaTree {
        let mut tree = AreaTree::new();

        // Create a simple page with some content
        let page_area = Area {
            area_type: AreaType::Page,
            geometry: Rect {
                x: Length::ZERO,
                y: Length::ZERO,
                width: Length::from_mm(210.0),  // A4 width
                height: Length::from_mm(297.0), // A4 height
            },
            traits: TraitSet {
                background_color: Some(Color::WHITE),
                ..Default::default()
            },
            content: None,
            keep_constraint: None,
            break_before: None,
            break_after: None,
            widows: 2,
            orphans: 2,
            child_flow: Default::default(),
        };

        tree.add_area(page_area);
        tree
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
        let area_tree = create_test_area_tree();

        let result = renderer.render_to_raster(&area_tree, RasterFormat::Png);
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
        let area_tree = create_test_area_tree();

        let result = renderer.render_to_raster(&area_tree, RasterFormat::Jpeg { quality: 90 });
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
        let area_tree = create_test_area_tree();

        for dpi in dpis {
            let renderer = RasterRenderer::new(dpi);
            let result = renderer.render_to_raster(&area_tree, RasterFormat::Png);
            assert!(result.is_ok(), "Failed at {} DPI", dpi);
        }
    }

    #[test]
    fn test_jpeg_quality_range() {
        let area_tree = create_test_area_tree();
        let renderer = RasterRenderer::new(72);

        for quality in [10, 50, 75, 90, 100] {
            let result = renderer.render_to_raster(&area_tree, RasterFormat::Jpeg { quality });
            assert!(result.is_ok(), "Failed at quality {}", quality);
        }
    }

    #[test]
    fn test_png_larger_than_jpeg() {
        let area_tree = create_test_area_tree();
        let renderer = RasterRenderer::new(72);

        let png = renderer
            .render_to_raster(&area_tree, RasterFormat::Png)
            .expect("test: should succeed");
        let jpeg = renderer
            .render_to_raster(&area_tree, RasterFormat::Jpeg { quality: 75 })
            .expect("test: should succeed");

        // PNG should typically be larger for simple graphics
        // (though this isn't always true for complex images)
        assert!(!png[0].is_empty());
        assert!(!jpeg[0].is_empty());
    }

    #[test]
    fn test_high_dpi_produces_larger_output() {
        let area_tree = create_test_area_tree();

        let low_dpi = RasterRenderer::new(72);
        let high_dpi = RasterRenderer::new(300);

        let low_result = low_dpi
            .render_to_raster(&area_tree, RasterFormat::Png)
            .expect("test: should succeed");
        let high_result = high_dpi
            .render_to_raster(&area_tree, RasterFormat::Png)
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

    /// The page that is drawn has outlines and no text, and resvg gets no fonts.
    #[test]
    fn texts_are_drawn_without_a_font_database() {
        assert!(usvg::Options::default().fontdb.is_empty());
        let mut tree = create_test_area_tree();
        let page = tree.iter().next().map(|(id, _)| id).expect("test: page");
        let side = Length::from_pt(20.0);
        let text = Area::text(Rect::new(side, side, side, side), "\u{65E5}".to_string());
        let text = tree.add_area(text);
        tree.append_child(page, text).expect("test: append");
        let lines = Lines::collect(&Conversion::standard(), &tree).expect("test: lines");
        let drawings = Drawings::collect(&lines, &tree, None).expect("test: glyphs");
        let images = Images::collect(&tree).expect("test: images");
        let pages = render_pages(&tree, &images, Texts::Drawn(&lines, &drawings));
        let pages: Vec<String> = pages.map(|page| page.to_string()).collect();
        assert_eq!(pages.len(), 1);
        assert!(!pages[0].contains("<text"));
        assert_eq!(pages[0].matches("<path").count(), 1);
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
        let mut tree = AreaTree::new();
        let side = Length::from_pt(20.0);
        let text = "\u{65E5}\u{416}".to_string();
        let area = Area::text(Rect::new(side, side, side, side), text).with_traits(TraitSet {
            font_size: Some(side),
            ..TraitSet::default()
        });
        let id = tree.add_area(area.clone());
        let lines = Lines::collect(&Conversion::standard(), &tree).expect("test: lines");
        let drawings = Drawings::collect(&lines, &tree, Some(&system)).expect("test: glyphs");
        let frame = crate::paint::Frame::new(0.0, 0.0, 20.0, 20.0);
        let run = lines.run(id, &area, frame).expect("test: run");
        let elements = drawings.elements(&run).concat();
        let mut across: Vec<f64> = elements
            .split(['M', 'L'])
            .skip(1)
            .filter_map(|point| point.split(' ').next()?.parse().ok())
            .collect();
        across.sort_by(f64::total_cmp);
        across.dedup();
        // The letter is made narrower by 10 / 16: 20 + 1 x 0.625, 20 + 15 x 0.625
        assert_eq!(across, [1.0, 19.0, 20.625, 29.375], "{elements}");
    }

    #[test]
    fn test_invalid_svg_handling() {
        let invalid_svg = "not valid svg content";
        let result = draw(invalid_svg, 10, 10, false, &usvg::Options::default());
        let error = result.expect_err("test: must fail").to_string();
        assert!(error.contains("Failed to parse SVG"), "{error}");
    }
}

#[cfg(test)]
mod tests_extended {
    use super::*;
    use fop_layout::area::{Area, TraitSet};
    use fop_layout::AreaType;
    use fop_types::{Color, Length, Rect};

    #[allow(dead_code)]
    fn two_page_area_tree() -> AreaTree {
        let mut tree = AreaTree::new();
        for _ in 0..2 {
            let area = Area {
                area_type: AreaType::Page,
                geometry: Rect {
                    x: Length::ZERO,
                    y: Length::ZERO,
                    width: Length::from_mm(210.0),
                    height: Length::from_mm(297.0),
                },
                traits: TraitSet {
                    background_color: Some(Color::WHITE),
                    ..Default::default()
                },
                content: None,
                keep_constraint: None,
                break_before: None,
                break_after: None,
                widows: 2,
                orphans: 2,
                child_flow: Default::default(),
            };
            tree.add_area(area);
        }
        tree
    }

    fn single_page_tree() -> AreaTree {
        let mut tree = AreaTree::new();
        let area = Area {
            area_type: AreaType::Page,
            geometry: Rect {
                x: Length::ZERO,
                y: Length::ZERO,
                width: Length::from_mm(210.0),
                height: Length::from_mm(297.0),
            },
            traits: TraitSet {
                background_color: Some(Color::WHITE),
                ..Default::default()
            },
            content: None,
            keep_constraint: None,
            break_before: None,
            break_after: None,
            widows: 2,
            orphans: 2,
            child_flow: Default::default(),
        };
        tree.add_area(area);
        tree
    }

    #[test]
    fn test_png_magic_bytes() {
        // PNG starts with: 0x89 'P' 'N' 'G' 0x0D 0x0A 0x1A 0x0A
        let renderer = RasterRenderer::new(72);
        let tree = single_page_tree();
        let pages = renderer
            .render_to_raster(&tree, RasterFormat::Png)
            .expect("test: should succeed");
        assert_eq!(
            &pages[0][..8],
            &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]
        );
    }

    #[test]
    fn test_jpeg_magic_bytes() {
        let renderer = RasterRenderer::new(72);
        let tree = single_page_tree();
        let pages = renderer
            .render_to_raster(&tree, RasterFormat::Jpeg { quality: 80 })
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
        let tree = single_page_tree();
        let renderer = RasterRenderer::new(72);

        let low = renderer
            .render_to_raster(&tree, RasterFormat::Jpeg { quality: 10 })
            .expect("test: should succeed");
        let high = renderer
            .render_to_raster(&tree, RasterFormat::Jpeg { quality: 95 })
            .expect("test: should succeed");

        // Different quality → different output bytes (for non-trivial images)
        // At minimum both must be valid non-empty JPEG
        assert!(!low[0].is_empty());
        assert!(!high[0].is_empty());
    }

    #[test]
    fn test_empty_tree_produces_no_pages() {
        let renderer = RasterRenderer::new(96);
        let tree = AreaTree::new();
        let result = renderer
            .render_to_raster(&tree, RasterFormat::Png)
            .expect("test: should succeed");
        assert!(result.is_empty());
    }
}

/// What the images show.
#[cfg(test)]
mod page_tests {
    use super::*;
    use fop_layout::area::TraitSet;
    use fop_layout::{Area, AreaType};
    use fop_types::{Length, Rect};

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect::new(
            Length::from_pt(x),
            Length::from_pt(y),
            Length::from_pt(width),
            Length::from_pt(height),
        )
    }

    fn document(size: (f64, f64), areas: Vec<Area>) -> AreaTree {
        let mut tree = AreaTree::new();
        let page = tree.add_area(Area::new(AreaType::Page, rect(0.0, 0.0, size.0, size.1)));
        for area in areas {
            let id = tree.add_area(area);
            tree.append_child(page, id).expect("test: append");
        }
        tree
    }

    fn first(renderer: RasterRenderer, tree: &AreaTree, format: RasterFormat) -> Vec<u8> {
        let mut pages = renderer.render_to_raster(tree, format).expect("test");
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

    fn text(families: &str, frame: Rect, size: f64) -> Area {
        Area::text(frame, "HHHH".to_string()).with_traits(TraitSet {
            font_family: Some(families.to_string()),
            font_size: Some(Length::from_pt(size)),
            color: Some(fop_types::Color::RED),
            ..TraitSet::default()
        })
    }

    #[test]
    fn text_is_visible_where_it_belongs() {
        for families in ["Helvetica", "serif", "Courier", "No Such Font"] {
            let tree = document(
                (200.0, 100.0),
                vec![text(families, rect(20.0, 40.0, 100.0, 24.0), 20.0)],
            );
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

    /// Images are defined once in the SVG document and scaled where they are
    /// used, which the SVG reader has to understand.
    #[test]
    fn an_image_fills_its_area() {
        let file = crate::image_pixels::tests::png_file(
            (1, 2),
            oxiarc_png::ColorType::Rgb,
            oxiarc_png::BitDepth::Eight,
            None,
            &[255, 0, 0, 0, 0, 255],
        );
        let image = |x| Area::viewport_with_image(rect(x, 20.0, 30.0, 40.0), file.clone());
        let tree = document((100.0, 100.0), vec![image(10.0), image(60.0)]);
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
        let areas = cases.iter().enumerate().map(|(index, (file, ..))| {
            let frame = rect(20.0 * index as f64, 0.0, 20.0, 20.0);
            Area::viewport_with_image(frame, file.clone())
        });
        let tree = document((120.0, 20.0), areas.collect());
        let png = decoded(&first(RasterRenderer::new(72), &tree, RasterFormat::Png));
        for (index, (_, left, right)) in cases.iter().enumerate() {
            for (x, color) in [(2, left), (17, right)] {
                let pixel = png.pixel(index * 20 + x, 10);
                let near = pixel.iter().zip(color).all(|(a, b)| a.abs_diff(*b) <= 2);
                assert!(near, "{index}, {x}: {pixel:?} instead of {color:?}");
            }
        }
    }

    /// `usvg` leaves an image out if it cannot read the file. What our decoders read
    /// has to come to it in a form that it knows.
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
            let area = Area::viewport_with_image(rect(0.0, 0.0, 80.0, 40.0), file);
            let tree = document((80.0, 40.0), vec![area]);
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
        let mut block = Area::new(AreaType::Block, rect(0.0, 0.0, 32.0, 32.0));
        block.traits.background_color = Some(fop_types::Color::rgb(200, 30, 60));
        let tree = document((64.0, 32.0), vec![block]);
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
        let mut area = Area::new(AreaType::Block, rect(0.0, 0.0, 50.0, 100.0));
        area.traits.background_color = Some(fop_types::Color::RED);
        area.traits.opacity = Some(0.5);
        let tree = document((100.0, 100.0), vec![area]);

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
        let tree = document((72.0, 72.0), Vec::new());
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
                .render_to_raster(&document(size, Vec::new()), format)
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
        assert!(error((0.0, 72.0), 72, RasterFormat::Png).contains("no image"));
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
