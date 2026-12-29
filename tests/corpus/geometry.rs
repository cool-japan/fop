//! Backgrounds, borders and images are at the places of the page model in PDF, SVG and
//! PostScript.

use crate::formats::{Files, POLICY};
use crate::runner::{documents, parse, tree_of};
use crate::support::content::{interpret_page, Painted};
use crate::support::object::Document;
use crate::written::{applied, corners, ps_pages, svg_filled, then, Filled, NONE};
use fop_context::Context;
use fop_core::style::{BorderStyle, CornerRadius, Visibility};
use fop_core::FoTree;
use fop_layout::area::{Decoration, PageArea, PageNode, PageNodeKind, PageSink};
use fop_render::{Conversion, Engine};
use fop_resources::ImageId;

/// Two numbers with three decimals make a corner, and sines of `f32` a turned one.
const NEAR: f64 = 0.0025;

/// What has to be on a page
#[derive(Debug, Default)]
struct Expected {
    /// With the part that a clip leaves of each, which is what the reader of PDF has
    filled: Vec<(Filled, Option<[f64; 4]>)>,
    images: Vec<[f64; 4]>,
    /// The number of turned viewports
    turned: usize,
}

/// The pages of the engine without what comes later
#[derive(Default)]
pub struct Pages(pub Vec<PageArea>);

impl PageSink for Pages {
    fn page(&mut self, page: PageArea) -> fop_types::Result<()> {
        self.0.push(page);
        Ok(())
    }

    // Such content is text.
    fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> fop_types::Result<()> {
        Ok(())
    }
}

pub fn intersection(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let both = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (both[0] < both[2] && both[1] < both[3]).then_some(both)
}

/// 4.2.3: the background fills the padding rectangle. Of the borders only solid ones in one
/// colour on all sides are checked here.
fn boxes(decoration: &Decoration, [x, y, width, height]: [f64; 4]) -> Vec<([f64; 3], [f64; 4])> {
    let style = &decoration.style;
    let radii = style.border.radii;
    let corners = [
        radii.before_start,
        radii.before_end,
        radii.after_end,
        radii.after_start,
    ];
    let is_visible = style.stacking.visibility == Visibility::Visible;
    if !is_visible
        || corners
            .iter()
            .any(|radius| *radius != CornerRadius::default())
    {
        return Vec::new();
    }
    let color = |c: fop_types::Color| [c.r, c.g, c.b].map(|part| f64::from(part) / 255.0);
    let sides = style.border.sides.physical(style.language.writing_mode);
    let mut widths = [0.0; 4];
    for (index, side) in sides.iter().enumerate() {
        let is_there = !matches!(side.style, BorderStyle::None | BorderStyle::Hidden);
        if is_there && !decoration.open[index] {
            widths[index] = side.width.length.as_length().map_or(0.0, |w| w.to_pt());
        }
    }
    let [top, right, bottom, left] = widths;
    let mut found = Vec::new();
    let background = style.background.color;
    if background.a == 255 {
        let padding = [
            x + left,
            y + top,
            width - left - right,
            height - top - bottom,
        ];
        if padding[2] > 0.0 && padding[3] > 0.0 {
            found.push((color(background), padding));
        }
    }
    let first = &sides[0];
    let is_ring = sides.iter().zip(widths).all(|(side, width)| {
        side.style == BorderStyle::Solid && side.color == first.color && width > 0.0
    });
    if is_ring && first.color.a == 255 {
        found.push((color(first.color), [x, y, width, height]));
    }
    found
}

/// Calls `each` with every node of a page, the matrix around it, and what can be seen there,
/// as `[left, bottom, right, top]` from the lower left corner of the page. The function maps
/// a rectangle of the node to the page.
pub fn visit(
    page: &PageArea,
    mut each: impl FnMut(&PageNode, &dyn Fn([f64; 4]) -> [f64; 4], Option<[f64; 4]>),
) {
    let points = |rect: [i32; 4]| rect.map(|side| f64::from(side) / 1000.0);
    let height = f64::from(page.size.1) / 1000.0;
    let whole = [0.0, 0.0, f64::from(page.size.0) / 1000.0, height];
    // The end, the matrix and the visible part for each area around the present one
    let mut around = vec![(usize::MAX, NONE, Some(whole))];
    for (number, node) in page.nodes.iter().enumerate() {
        while around.last().is_some_and(|(end, ..)| *end <= number) {
            around.pop();
        }
        let (_, mut matrix, mut clip) = *around.last().expect("test: the page");
        let on_page = |[x, y, width, h]: [f64; 4]| {
            let corners = corners(x, y, width, h).map(|corner| applied(matrix, corner));
            Filled::new([0.0; 3], corners.map(|(x, y)| (x, height - y))).bounds
        };
        each(node, &on_page, clip);
        if let PageNodeKind::Viewport {
            transform,
            clip: clips,
        } = &node.kind
        {
            if *clips {
                clip = clip.and_then(|clip| intersection(clip, on_page(points(node.rect))));
            }
            if let Some(own) = transform {
                let mut own = own.map(f64::from);
                own[4] /= 1000.0;
                own[5] /= 1000.0;
                matrix = then(own, matrix);
            }
        }
        around.push((node.end as usize, matrix, clip));
    }
}

/// SVG images are no images in the files but shapes.
fn is_vector(conversion: &Conversion, image: ImageId) -> bool {
    let info = conversion.services().images.info(image);
    info.is_some_and(|info| info.vector.is_some())
}

fn expected(conversion: &Conversion, page: &PageArea) -> Expected {
    let mut out = Expected::default();
    visit(page, |node, on_page, clip| {
        let rect = node.rect.map(|side| f64::from(side) / 1000.0);
        match &node.kind {
            PageNodeKind::Viewport { transform, .. } => {
                out.turned += usize::from(transform.is_some());
            }
            PageNodeKind::Block(decoration) | PageNodeKind::InlineBox(decoration) => {
                assert!(decoration.style.background.opacity >= 1.0);
                for (color, rect) in boxes(decoration, rect) {
                    let bounds = on_page(rect);
                    let visible = clip.and_then(|clip| intersection(clip, bounds));
                    out.filled.push((Filled { color, bounds }, visible));
                }
            }
            PageNodeKind::Image(image) if is_vector(conversion, *image) => {}
            PageNodeKind::Image(_) => out.images.push(on_page(rect)),
            _ => {}
        }
    });
    out
}

fn is_near(a: &[f64], b: &[f64]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < NEAR)
}

pub fn is_among(filled: &[Filled], color: [f64; 3], bounds: [f64; 4]) -> bool {
    let is_it = |found: &Filled| is_near(&found.color, &color) && is_near(&found.bounds, &bounds);
    filled.iter().any(is_it)
}

/// Whether four rectangles are the sides of a border around `bounds`: the reader of PDF has
/// each side for itself.
fn is_joined(filled: &[Filled], color: [f64; 3], bounds: [f64; 4]) -> bool {
    filled.windows(4).any(|sides| {
        let is_color = sides.iter().all(|side| is_near(&side.color, &color));
        let corners = sides.iter().flat_map(|side| {
            let [left, bottom, right, top] = side.bounds;
            [(left, bottom), (right, top)]
        });
        is_color && is_near(&Filled::new(color, corners).bounds, &bounds)
    })
}

fn bounds([x, y, width, height]: [f64; 4]) -> [f64; 4] {
    [x, y, x + width, y + height]
}

/// Compares every page and returns the numbers of shapes, images and turned viewports.
pub fn compare(conversion: &Conversion, files: &Files, pages: &[PageArea]) -> [usize; 3] {
    let document = Document::load(&files.pdf).expect("test: read");
    let objects = document.pages().expect("test: pages");
    let ps = ps_pages(&files.ps);
    assert_eq!([objects.len(), ps.len(), files.svg.len()], [pages.len(); 3]);
    let mut counts = [0; 3];
    for (index, page) in pages.iter().enumerate() {
        let expected = expected(conversion, page);
        let painted = interpret_page(&document, index, &objects[index]).expect("test: content");
        let mut pdf = Vec::new();
        let mut images = Vec::new();
        for item in painted {
            match item {
                Painted::Rect {
                    fill: color, rect, ..
                }
                | Painted::Shape {
                    fill: color, rect, ..
                } => pdf.push(Filled {
                    color,
                    bounds: bounds(rect),
                }),
                Painted::Image { rect, .. } => images.push(bounds(rect)),
                Painted::Line { .. } | Painted::Text(_) => {}
            }
        }
        // The reader does not end what is painted at the edges of the page.
        let [width, height] = [page.size.0, page.size.1].map(|side| f64::from(side) / 1000.0);
        pdf.retain_mut(|filled| {
            let seen = intersection(filled.bounds, [0.0, 0.0, width, height]);
            filled.bounds = seen.unwrap_or_default();
            seen.is_some()
        });
        let svg = svg_filled(&files.svg[index]);
        for (filled, visible) in &expected.filled {
            let (color, bounds) = (filled.color, filled.bounds);
            assert!(is_among(&svg, color, bounds), "SVG {filled:?} {svg:#?}");
            let ps = &ps[index].filled;
            assert!(is_among(ps, color, bounds), "PostScript {filled:?} {ps:#?}");
            let is_in_pdf = visible.is_none_or(|visible| {
                is_among(&pdf, color, visible) || is_joined(&pdf, color, visible)
            });
            assert!(is_in_pdf, "PDF {filled:?} {pdf:#?}");
        }
        assert_eq!(images.len(), expected.images.len());
        for (found, expected) in images.iter().zip(&expected.images) {
            assert!(is_near(found, expected), "{found:?} {expected:?}");
        }
        counts[0] += expected.filled.len();
        counts[1] += images.len();
        counts[2] += expected.turned;
    }
    counts
}

fn check(fo: &FoTree) -> [usize; 3] {
    let conversion = Engine::default().conversion(Context::default(), POLICY);
    let mut pages = Pages::default();
    let files = Files::and_pages(&conversion, fo, &mut pages);
    let files = files.expect("test: files");
    compare(&conversion, &files, &pages.0)
}

#[test]
fn boxes_and_images_of_the_corpus_are_at_their_places() {
    let mut all = [0; 3];
    for name in documents() {
        let Some(fo) = tree_of(&name) else { continue };
        let counts = check(&fo);
        all = std::array::from_fn(|index| all[index] + counts[index]);
    }
    assert!(all[0] > 30 && all[1] > 0 && all[2] > 0, "{all:?}");
}

/// Regions turned to every side, on pages turned to every side, with boxes in each other
#[test]
fn boxes_of_turned_regions_are_at_their_places() {
    for page in [0, 90, 180, 270] {
        for region in [0, 90, 180, 270] {
            let source = format!(
                r##"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="p" page-width="200pt" page-height="320pt"
        reference-orientation="{page}">
      <fo:region-body margin="10pt 20pt 30pt 40pt" background-color="#eeeeee"
          reference-orientation="{region}" overflow="hidden"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="p">
    <fo:flow flow-name="xsl-region-body" font="10pt Helvetica">
      <fo:block background-color="#ff0000" border="3pt solid #00ff00" padding="5pt"
          margin="9pt">
        <fo:block background-color="#0000ff" margin-left="11pt" border-top="2pt solid #123456">a
          <fo:inline background-color="#ffff00" border="1pt solid #654321">b</fo:inline>
        </fo:block>
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##
            );
            let [filled, _, turned] = check(&parse(&source).expect("test: parsed"));
            // The region, two blocks, an inline area, and two rings
            assert_eq!(filled, 6);
            // The page model has one matrix for both turns.
            assert_eq!(
                turned,
                usize::from((page + region) % 360 != 0),
                "{page} {region}"
            );
        }
    }
}
