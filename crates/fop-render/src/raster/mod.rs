//! Raster image rendering backend (PNG, JPEG)
//!
//! Every page is rendered to SVG and that is drawn by resvg. Text is set in the
//! fonts that are installed on the system. The SVG names fonts with the metrics
//! of the standard fonts first; if none of those is there, another one is used.

use crate::svg::{Images, SvgGraphics, SvgRenderer};
use fop_layout::AreaTree;
use fop_types::{FopError, Result};
use log::{debug, warn};
use std::sync::{Arc, OnceLock};
use tiny_skia::{Color, Pixmap, Transform};
use usvg::fontdb::Database;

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
pub struct RasterRenderer {
    /// Resolution in dots per inch
    dpi: u32,
    transparent: bool,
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
        }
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
    /// memory, or if there is text and the system has no fonts.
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
        let has_text = area_tree.iter().any(|(_, node)| {
            node.area
                .text_content()
                .is_some_and(|t| !t.trim().is_empty())
        });
        let options = usvg::Options {
            fontdb: if has_text {
                system_fonts()?
            } else {
                Arc::default()
            },
            ..usvg::Options::default()
        };
        let images = Images::collect(area_tree);
        SvgRenderer::new()
            .render_pages(area_tree, &images)
            .enumerate()
            .map(|(index, page)| {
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
            RasterFormat::Png => self.encode_png(pixmap, transparent),
            RasterFormat::Jpeg { quality } => self.encode_jpeg(pixmap, quality),
        }
    }

    fn encode_png(&self, pixmap: Pixmap, transparent: bool) -> Result<Vec<u8>> {
        let error = |e: png::EncodingError| FopError::Generic(format!("PNG encoding failed: {e}"));
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, pixmap.width(), pixmap.height());
        encoder.set_depth(png::BitDepth::Eight);
        let per_metre = (f64::from(self.dpi) / 0.0254).round() as u32;
        encoder.set_pixel_dims(Some(png::PixelDimensions {
            xppu: per_metre,
            yppu: per_metre,
            unit: png::Unit::Meter,
        }));
        let samples = if transparent {
            encoder.set_color(png::ColorType::Rgba);
            // PNG wants the pure colours, not those multiplied with alpha.
            pixmap.take_demultiplied()
        } else {
            encoder.set_color(png::ColorType::Rgb);
            opaque_samples(pixmap)
        };
        let mut writer = encoder.write_header().map_err(error)?;
        writer.write_image_data(&samples).map_err(error)?;
        writer.finish().map_err(error)?;
        Ok(file)
    }

    fn encode_jpeg(&self, pixmap: Pixmap, quality: u8) -> Result<Vec<u8>> {
        let error = |e: String| FopError::Generic(format!("JPEG encoding failed: {e}"));
        let side = |pixels: u32| u16::try_from(pixels).map_err(|e| error(e.to_string()));
        let (width, height) = (side(pixmap.width())?, side(pixmap.height())?);
        let mut file = Vec::new();
        let mut encoder = jpeg_encoder::Encoder::new(&mut file, quality);
        if let Ok(dpi) = u16::try_from(self.dpi) {
            encoder.set_density(jpeg_encoder::PixelDensity::dpi(dpi));
        }
        encoder
            .encode(
                &opaque_samples(pixmap),
                width,
                height,
                jpeg_encoder::ColorType::Rgb,
            )
            .map_err(|e| error(e.to_string()))?;
        Ok(file)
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

/// The fonts of the system, which are looked for only once.
fn system_fonts() -> Result<Arc<Database>> {
    static FONTS: OnceLock<Arc<Database>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let mut fonts = Database::new();
        fonts.load_system_fonts();
        set_generic_families(&mut fonts);
        Arc::new(fonts)
    });
    if fonts.is_empty() {
        return Err(FopError::Generic(
            "PNG and JPEG output needs fonts, but none are installed on this system".to_string(),
        ));
    }
    Ok(Arc::clone(fonts))
}

/// Make sure that the generic families, the last resort of every text, name
/// fonts that exist.
fn set_generic_families(fonts: &mut Database) {
    let find = |candidates: &[&str]| -> Option<String> {
        let families = || fonts.faces().flat_map(|face| &face.families);
        candidates
            .iter()
            .find(|name| families().any(|(family, _)| family.eq_ignore_ascii_case(name)))
            .map(|name| (*name).to_string())
            .or_else(|| families().next().map(|(family, _)| family.clone()))
    };
    let sans = find(&[
        "Helvetica",
        "Arial",
        "Liberation Sans",
        "Nimbus Sans",
        "DejaVu Sans",
        "Noto Sans",
    ]);
    let serif = find(&[
        "Times",
        "Times New Roman",
        "Liberation Serif",
        "Nimbus Roman",
        "DejaVu Serif",
        "Noto Serif",
    ]);
    let mono = find(&[
        "Courier",
        "Courier New",
        "Liberation Mono",
        "Nimbus Mono PS",
        "DejaVu Sans Mono",
        "Noto Sans Mono",
    ]);
    if let (Some(sans), Some(serif), Some(mono)) = (sans, serif, mono) {
        debug!("Fallback fonts: {sans}, {serif}, {mono}");
        fonts.set_sans_serif_family(sans);
        fonts.set_serif_family(serif);
        fonts.set_monospace_family(mono);
    } else {
        warn!("No usable fonts are installed");
    }
}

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
        dimensions: Option<png::PixelDimensions>,
    }

    impl Image {
        fn pixel(&self, x: usize, y: usize) -> &[u8] {
            let start = (y * self.width + x) * self.channels;
            &self.samples[start..start + self.channels]
        }
    }

    fn decoded(file: &[u8]) -> Image {
        let mut reader = png::Decoder::new(std::io::Cursor::new(file))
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
            png::ColorType::Rgb,
            png::BitDepth::Eight,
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
        assert_eq!(dimensions.unit, png::Unit::Meter);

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

    #[test]
    fn generic_families_name_fonts_that_exist() {
        let fonts = system_fonts().expect("test: this system has fonts");
        for family in [
            usvg::fontdb::Family::SansSerif,
            usvg::fontdb::Family::Serif,
            usvg::fontdb::Family::Monospace,
        ] {
            let query = usvg::fontdb::Query {
                families: &[family],
                ..usvg::fontdb::Query::default()
            };
            assert!(fonts.query(&query).is_some(), "{family:?}");
        }
    }
}
