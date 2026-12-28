//! Area types and traits
//!
//! Defines the different types of areas and their associated traits.

use crate::layout::{properties::OverflowBehavior, TextAlign};
use fop_fonts::{RunKind, ShapedLine};
use fop_types::{Color, Length, Rect};
use std::sync::Arc;

/// Content stored in an area
#[derive(Debug, Clone)]
pub enum AreaContent {
    /// Text whose font has not been chosen
    Text(String),

    /// Text with its glyphs and their places
    Line(TextLine),

    /// Binary image data (raw bytes)
    ImageData(Vec<u8>),
}

/// A line, or a part of one, that is ready to paint
///
/// Its glyphs and their places are in [`TextLine::shaped`]; its beginning is at the
/// left edge of the area, and spacing and justification are part of the places.
#[derive(Debug, Clone)]
pub struct TextLine {
    shaped: Arc<ShapedLine>,
    text: Arc<str>,
}

impl TextLine {
    /// The glyphs
    pub fn shaped(&self) -> &Arc<ShapedLine> {
        &self.shaped
    }

    /// The characters in the order of reading, with U+2010 for a hyphen that is
    /// there because the line ends. [`ShapedLine::text`] is the text of the whole
    /// paragraph instead.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// A line with all of the text that was shaped. In text of the user U+FFFC is a
    /// character like others, although it has no glyph, and must not be lost.
    pub(crate) fn whole(shaped: Arc<ShapedLine>) -> Self {
        let text = Arc::clone(&shaped.text);
        Self { shaped, text }
    }

    /// A part of a line without images and leaders. Every U+FFFC in it comes from the
    /// user, and stays in the text as in [`Self::whole`].
    pub(crate) fn with_objects(shaped: Arc<ShapedLine>) -> Self {
        if shaped.runs.iter().all(|run| run.kind == RunKind::Text) {
            return shaped.into();
        }
        let text = text_of_runs(&shaped, true).into();
        Self { shaped, text }
    }
}

impl From<Arc<ShapedLine>> for TextLine {
    fn from(shaped: Arc<ShapedLine>) -> Self {
        let covers_all = |run: &fop_fonts::ShapedRun| {
            run.kind == RunKind::Text && run.range == (0..shaped.text.len() as u32)
        };
        let text = match &shaped.runs[..] {
            [run] if covers_all(run) => Arc::clone(&shaped.text),
            _ => text_of_runs(&shaped, false).into(),
        };
        Self { shaped, text }
    }
}

/// The characters of a [`TextRun`](super::page::TextRun) of a finished page in the order of
/// reading, as in [`TextLine::text`]
pub fn page_text(line: &ShapedLine) -> String {
    text_of_runs(line, true)
}

/// The characters of the runs of a line in the order of the paragraph
fn text_of_runs(line: &ShapedLine, objects: bool) -> String {
    let runs = line.runs.iter().enumerate();
    let mut runs: Vec<_> = runs
        .filter(|(_, run)| objects || run.kind == RunKind::Text)
        .collect();
    runs.sort_by_key(|(_, run)| (run.range.start, run.range.end));
    let mut text = String::new();
    for (number, run) in runs {
        let range = run.range.start as usize..run.range.end as usize;
        match line.text.get(range).unwrap_or_default() {
            // The hyphen of a line end is a run of its own.
            "" | "\u{AD}" if line.run_width(number) > Length::ZERO => text.push('\u{2010}'),
            part => text.push_str(part),
        }
    }
    text
}

/// How an area's children are arranged, which determines where the area may be
/// broken across pages or columns
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChildFlow {
    /// Line boxes; the area may be broken between them
    #[default]
    Lines,

    /// Block-level areas (possibly mixed with line boxes) stacked top to bottom
    Stacked,

    /// Areas next to each other, broken together at the same height
    SideBySide,
}

/// An area represents a rectangular region on a page
#[derive(Debug, Clone)]
pub struct Area {
    /// Area type
    pub area_type: AreaType,

    /// Position and size
    pub geometry: Rect,

    /// Rendering traits (color, background, borders, etc.)
    pub traits: TraitSet,

    /// Content (text or image data)
    pub content: Option<AreaContent>,

    /// Keep constraints for page breaking
    pub keep_constraint: Option<crate::layout::KeepConstraint>,

    /// Break-before property value
    pub break_before: Option<crate::layout::BreakValue>,

    /// Break-after property value
    pub break_after: Option<crate::layout::BreakValue>,

    /// Widows constraint - minimum lines at top of page after break
    pub widows: i32,

    /// Orphans constraint - minimum lines at bottom of page before break
    pub orphans: i32,

    /// Arrangement of the children, for breaking the area across pages
    pub child_flow: ChildFlow,
}

impl Area {
    /// Create a new area
    pub fn new(area_type: AreaType, geometry: Rect) -> Self {
        Self {
            area_type,
            geometry,
            traits: TraitSet::default(),
            content: None,
            keep_constraint: None,
            break_before: None,
            break_after: None,
            widows: 2,
            orphans: 2,
            child_flow: ChildFlow::default(),
        }
    }

    /// Create a text area
    pub fn text(geometry: Rect, content: String) -> Self {
        Self {
            area_type: AreaType::Text,
            geometry,
            traits: TraitSet::default(),
            content: Some(AreaContent::Text(content)),
            keep_constraint: None,
            break_before: None,
            break_after: None,
            widows: 2,
            orphans: 2,
            child_flow: ChildFlow::default(),
        }
    }

    /// Create a text area with glyphs
    pub fn line(geometry: Rect, line: impl Into<TextLine>) -> Self {
        let mut area = Self::new(AreaType::Text, geometry);
        area.content = Some(AreaContent::Line(line.into()));
        area
    }

    /// Create a viewport area for an image
    pub fn viewport_with_image(geometry: Rect, image_data: Vec<u8>) -> Self {
        Self {
            area_type: AreaType::Viewport,
            geometry,
            traits: TraitSet::default(),
            content: Some(AreaContent::ImageData(image_data)),
            keep_constraint: None,
            break_before: None,
            break_after: None,
            widows: 2,
            orphans: 2,
            child_flow: ChildFlow::default(),
        }
    }

    /// Set the area's traits
    pub fn with_traits(mut self, traits: TraitSet) -> Self {
        self.traits = traits;
        self
    }

    /// Set the area's keep constraint
    pub fn with_keep_constraint(mut self, keep_constraint: crate::layout::KeepConstraint) -> Self {
        self.keep_constraint = Some(keep_constraint);
        self
    }

    /// Set the area's break-before value
    pub fn with_break_before(mut self, break_before: crate::layout::BreakValue) -> Self {
        self.break_before = Some(break_before);
        self
    }

    /// Set the area's break-after value
    pub fn with_break_after(mut self, break_after: crate::layout::BreakValue) -> Self {
        self.break_after = Some(break_after);
        self
    }

    /// Set the arrangement of the area's children
    pub fn with_child_flow(mut self, child_flow: ChildFlow) -> Self {
        self.child_flow = child_flow;
        self
    }

    /// Set the area's widows constraint
    pub fn with_widows(mut self, widows: i32) -> Self {
        self.widows = widows;
        self
    }

    /// Set the area's orphans constraint
    pub fn with_orphans(mut self, orphans: i32) -> Self {
        self.orphans = orphans;
        self
    }

    /// Check if this area contains text
    pub fn has_text(&self) -> bool {
        matches!(
            self.content,
            Some(AreaContent::Text(_) | AreaContent::Line(_))
        )
    }

    /// Check if this area contains image data
    pub fn has_image_data(&self) -> bool {
        matches!(self.content, Some(AreaContent::ImageData(_)))
    }

    /// Get text content if this is a text area, with or without glyphs
    pub fn text_content(&self) -> Option<&str> {
        match &self.content {
            Some(AreaContent::Text(s)) => Some(s),
            Some(AreaContent::Line(line)) => Some(line.text()),
            _ => None,
        }
    }

    /// Get the glyphs and their places if the text of this area has them
    pub fn shaped_line(&self) -> Option<&Arc<ShapedLine>> {
        match &self.content {
            Some(AreaContent::Line(line)) => Some(line.shaped()),
            _ => None,
        }
    }

    /// Get image data if this is an image area
    pub fn image_data(&self) -> Option<&[u8]> {
        match &self.content {
            Some(AreaContent::ImageData(data)) => Some(data),
            _ => None,
        }
    }

    /// Get the area's width
    pub fn width(&self) -> Length {
        self.geometry.width
    }

    /// Get the area's height
    pub fn height(&self) -> Length {
        self.geometry.height
    }
}

/// Types of areas in the area tree
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaType {
    /// Page area - represents a physical page
    Page,

    /// Region area - represents a page region (body, before, after, start, end)
    Region,

    /// Header area - static content at top of page
    Header,

    /// Footer area - static content at bottom of page
    Footer,

    /// Block area - block-level formatting context
    Block,

    /// Line area - contains inline areas
    Line,

    /// Inline area - inline-level content
    Inline,

    /// Text area - actual text content
    Text,

    /// Space area - whitespace
    Space,

    /// Viewport area - for images, SVG, etc.
    Viewport,

    /// Footnote area - footnote content
    Footnote,

    /// Footnote separator area - line above footnotes
    FootnoteSeparator,

    /// Column area - represents a column in multi-column layout
    Column,

    /// Float area - floating element (like CSS floats)
    FloatArea,

    /// Sidebar start area - static content on the start (left) side of the page
    SidebarStart,

    /// Sidebar end area - static content on the end (right) side of the page
    SidebarEnd,
}

/// Rendering traits for an area
///
/// These are the properties that affect rendering (color, background, borders, etc.)
#[derive(Debug, Clone, Default)]
pub struct TraitSet {
    /// Text color
    pub color: Option<Color>,

    /// Background color
    pub background_color: Option<Color>,

    /// Font family
    pub font_family: Option<String>,

    /// Font size
    pub font_size: Option<Length>,

    /// Font weight (100-900, 400 = normal, 700 = bold)
    pub font_weight: Option<u16>,

    /// Font style (normal, italic, oblique)
    pub font_style: Option<FontStyle>,

    /// Text decoration
    pub text_decoration: Option<TextDecoration>,

    /// Border widths (top, right, bottom, left)
    pub border_width: Option<[Length; 4]>,

    /// Border colors (top, right, bottom, left)
    pub border_color: Option<[Color; 4]>,

    /// Border styles (top, right, bottom, left)
    pub border_style: Option<[BorderStyle; 4]>,

    /// Padding (top, right, bottom, left)
    pub padding: Option<[Length; 4]>,

    /// Text alignment
    pub text_align: Option<TextAlign>,

    /// Link destination (for hyperlinks)
    pub link_destination: Option<String>,

    /// Leader pattern (dots, rule, space, use-content)
    pub is_leader: Option<String>,

    /// Rule thickness (for rule leaders)
    pub rule_thickness: Option<Length>,

    /// Rule style (for rule leaders: solid, dashed, dotted)
    pub rule_style: Option<String>,

    /// Line height
    pub line_height: Option<Length>,

    /// Letter spacing (extra space between characters)
    pub letter_spacing: Option<Length>,

    /// Word spacing (extra space between words)
    pub word_spacing: Option<Length>,

    /// Border radius for rounded corners (top-left, top-right, bottom-right, bottom-left)
    /// Each corner can have independent radius values
    pub border_radius: Option<[Length; 4]>,

    /// Overflow behavior - controls clipping of content
    pub overflow: Option<OverflowBehavior>,

    /// Opacity - transparency level (0.0 = transparent, 1.0 = opaque)
    pub opacity: Option<f64>,

    /// Text transformation
    pub text_transform: Option<TextTransform>,

    /// Font variant
    pub font_variant: Option<FontVariant>,

    /// Display alignment (vertical alignment)
    pub display_align: Option<DisplayAlign>,

    /// Baseline shift for inline positioning (positive = up, negative = down, as fraction of font-size)
    pub baseline_shift: Option<f64>,

    /// Whether hyphenation is enabled
    pub hyphenate: Option<bool>,

    /// Minimum word length before hyphenation (hyphenation-minimum-word-count)
    pub hyphenation_min_word_chars: Option<u32>,

    /// Characters before hyphen (hyphenation-push-character-count)
    pub hyphenation_push_chars: Option<u32>,

    /// Characters after hyphen (hyphenation-remain-character-count)
    pub hyphenation_remain_chars: Option<u32>,

    /// Font stretch (condensed/expanded)
    pub font_stretch: Option<FontStretch>,

    /// Text alignment for last line (used with justify)
    pub text_align_last: Option<TextAlign>,

    /// Change bar color (for margin rule rendering)
    pub change_bar_color: Option<fop_types::Color>,

    /// Span property (none or all columns)
    pub span: Span,

    /// Role attribute for accessibility tagging (PDF/UA)
    pub role: Option<String>,

    /// Language attribute (xml:lang) for language tagging
    pub xml_lang: Option<String>,

    /// Writing mode (lr-tb, rl-tb, tb-rl, tb-lr)
    pub writing_mode: WritingMode,

    /// Text direction (ltr, rtl)
    pub direction: Direction,
}

impl TraitSet {
    /// The traits that the text inside a box with these traits is painted with.
    ///
    /// Background, border, padding, clipping and opacity belong to the box; were
    /// its text to repeat them, they would be painted twice.
    pub fn for_text(&self) -> Self {
        Self {
            background_color: None,
            border_width: None,
            border_color: None,
            border_style: None,
            border_radius: None,
            padding: None,
            overflow: None,
            opacity: None,
            ..self.clone()
        }
    }
}

/// Writing mode values for XSL-FO
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WritingMode {
    /// Left-to-right, top-to-bottom (default Western text)
    #[default]
    LrTb,
    /// Right-to-left, top-to-bottom (Arabic/Hebrew)
    RlTb,
    /// Top-to-bottom, right-to-left (Traditional CJK vertical)
    TbRl,
    /// Top-to-bottom, left-to-right (Modern CJK vertical)
    TbLr,
}

/// Text direction values
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    /// Left-to-right (default)
    #[default]
    Ltr,
    /// Right-to-left (Arabic/Hebrew)
    Rtl,
}

/// Span values for fo:block column spanning
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Span {
    /// Block stays in current column (default)
    #[default]
    None,
    /// Block spans all columns
    All,
}

/// Font style values
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontStyle {
    Normal,
    Italic,
    Oblique,
}

/// Border style values (XSL-FO and CSS compatible)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderStyle {
    /// No border
    None,
    /// Solid line
    Solid,
    /// Dashed line
    Dashed,
    /// Dotted line
    Dotted,
    /// Double line
    Double,
    /// 3D grooved border
    Groove,
    /// 3D ridged border
    Ridge,
    /// 3D inset border
    Inset,
    /// 3D outset border
    Outset,
    /// Hidden border (same as none, but for border conflict resolution)
    Hidden,
}

/// Text decoration values
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextDecoration {
    pub underline: bool,
    pub overline: bool,
    pub line_through: bool,
}

impl TextDecoration {
    pub const NONE: Self = Self {
        underline: false,
        overline: false,
        line_through: false,
    };

    pub const UNDERLINE: Self = Self {
        underline: true,
        overline: false,
        line_through: false,
    };
}

/// Text transformation mode
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextTransform {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

/// Font variant
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontVariant {
    #[default]
    Normal,
    SmallCaps,
}

/// Font stretch values
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontStretch {
    UltraCondensed,
    ExtraCondensed,
    Condensed,
    SemiCondensed,
    #[default]
    Normal,
    SemiExpanded,
    Expanded,
    ExtraExpanded,
    UltraExpanded,
}

/// Display alignment (vertical alignment within a block area)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplayAlign {
    #[default]
    Before,
    Center,
    After,
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_context::Context;
    use fop_fonts::{
        BaseDirection, FontPolicy, FontRequest, FontSession, FontSet, LineBreakRule, LineEnd,
        ParagraphInput, ShapedParagraph, StandardFonts, TextSpan, TextStyle,
    };
    use fop_types::{Length, Point, Size};

    #[test]
    fn test_area_creation() {
        let rect = Rect::from_point_size(
            Point::new(Length::from_pt(10.0), Length::from_pt(20.0)),
            Size::new(Length::from_pt(100.0), Length::from_pt(50.0)),
        );

        let area = Area::new(AreaType::Block, rect);

        assert_eq!(area.area_type, AreaType::Block);
        assert_eq!(area.width(), Length::from_pt(100.0));
        assert_eq!(area.height(), Length::from_pt(50.0));
        assert!(!area.has_text());
    }

    #[test]
    fn test_text_area() {
        let rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(50.0), Length::from_pt(12.0)),
        );

        let area = Area::text(rect, "Hello".to_string());

        assert_eq!(area.area_type, AreaType::Text);
        assert!(area.has_text());
        assert_eq!(area.text_content().expect("test: should succeed"), "Hello");
    }

    /// A paragraph in Courier 10pt
    fn paragraph(text: &str) -> (FontSession, ShapedParagraph) {
        let policy = FontPolicy {
            need_embedding: false,
            standard_fonts: StandardFonts::ByName,
        };
        let session = FontSession::new(FontSet::standard_only(), policy);
        let style = TextStyle::new(FontRequest::new("Courier"), Length::from_pt(10.0));
        let input = ParagraphInput {
            text,
            spans: &[TextSpan {
                range: 0..text.len() as u32,
                style: Arc::new(style),
            }],
            base_direction: BaseDirection::Auto,
            line_break: LineBreakRule::Strict,
        };
        let shaped = session.shape_paragraph(&Context::default(), &input);
        (session, shaped.expect("test: paragraph"))
    }

    fn line_of(text: &str, range: std::ops::Range<u32>, end: LineEnd) -> Arc<ShapedLine> {
        let (session, paragraph) = paragraph(text);
        let line = paragraph.line(&session, range, end);
        Arc::new(line.expect("test: line"))
    }

    #[test]
    fn a_line_with_glyphs_can_be_read_as_text() {
        let rect = Rect::from_point_size(Point::ZERO, Size::new(Length::ZERO, Length::ZERO));
        let read = |line: &Arc<ShapedLine>| {
            let area = Area::line(rect, Arc::clone(line));
            assert!(area.has_text() && area.shaped_line().is_some());
            area.text_content().expect("test: text").to_string()
        };
        // Only the part of the paragraph that is on the line
        let line = line_of("one two three", 4..7, LineEnd::Plain);
        assert_eq!(read(&line), "two");
        // A hyphen at a soft one, and inside of a word
        let line = line_of("co\u{ad}op", 0..4, LineEnd::Hyphen);
        assert_eq!(read(&line), "co\u{2010}");
        let line = line_of("coop", 0..2, LineEnd::Hyphen);
        assert_eq!(read(&line), "co\u{2010}");
        // A soft hyphen that does not show stays, and an image is no text.
        let line = line_of("co\u{ad}op", 0..6, LineEnd::Plain);
        assert_eq!(read(&line), "co\u{ad}op");
        let line = line_of("a\u{fffc}b", 0..5, LineEnd::Plain);
        assert_eq!(read(&line), "ab");
    }

    /// The runs of a line with Hebrew are in the order of the page, its text in that
    /// of reading.
    #[test]
    fn text_is_in_the_order_of_reading() {
        let text = "\u{5d0}\u{5d1} one \u{5d2}\u{5d3}";
        let line = line_of(text, 0..text.len() as u32, LineEnd::Plain);
        assert!(line.runs.len() > 1);
        assert!(line.runs[0].range.start > 0);
        assert_eq!(TextLine::from(Arc::clone(&line)).text(), text);
        let first = Arc::new(line.part(0..1));
        let range = first.runs[0].range.start as usize..first.runs[0].range.end as usize;
        assert_eq!(TextLine::from(first).text(), &text[range]);
    }

    #[test]
    fn test_traits() {
        let traits = TraitSet {
            color: Some(Color::RED),
            font_size: Some(Length::from_pt(12.0)),
            ..Default::default()
        };

        assert_eq!(traits.color, Some(Color::RED));
        assert_eq!(traits.font_size, Some(Length::from_pt(12.0)));
    }
}

#[cfg(test)]
mod extended_tests {
    use super::*;
    use fop_types::{Length, Point, Rect, Size};

    // ---- Area builder method tests ----

    #[test]
    fn test_area_with_traits() {
        let rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(100.0), Length::from_pt(50.0)),
        );
        let traits = TraitSet {
            font_size: Some(Length::from_pt(14.0)),
            ..Default::default()
        };
        let area = Area::new(AreaType::Block, rect).with_traits(traits);
        assert_eq!(area.traits.font_size, Some(Length::from_pt(14.0)));
    }

    #[test]
    fn test_area_widows_orphans_defaults() {
        let rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(100.0), Length::from_pt(50.0)),
        );
        let area = Area::new(AreaType::Block, rect);
        assert_eq!(area.widows, 2);
        assert_eq!(area.orphans, 2);
    }

    #[test]
    fn test_area_with_widows_and_orphans() {
        let rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(100.0), Length::from_pt(50.0)),
        );
        let area = Area::new(AreaType::Block, rect)
            .with_widows(4)
            .with_orphans(3);
        assert_eq!(area.widows, 4);
        assert_eq!(area.orphans, 3);
    }

    #[test]
    fn test_area_break_before_none_by_default() {
        let rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(100.0), Length::from_pt(50.0)),
        );
        let area = Area::new(AreaType::Block, rect);
        assert!(area.break_before.is_none());
        assert!(area.break_after.is_none());
    }

    #[test]
    fn test_area_with_break_before() {
        use crate::layout::BreakValue;
        let rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(100.0), Length::from_pt(50.0)),
        );
        let area = Area::new(AreaType::Block, rect).with_break_before(BreakValue::Page);
        assert!(area.break_before.is_some());
    }

    #[test]
    fn test_area_with_break_after() {
        use crate::layout::BreakValue;
        let rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(100.0), Length::from_pt(50.0)),
        );
        let area = Area::new(AreaType::Block, rect).with_break_after(BreakValue::Page);
        assert!(area.break_after.is_some());
    }

    #[test]
    fn test_area_viewport_with_image() {
        let rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(50.0), Length::from_pt(50.0)),
        );
        let image_data = vec![0u8, 1, 2, 3, 4];
        let area = Area::viewport_with_image(rect, image_data.clone());
        assert_eq!(area.area_type, AreaType::Viewport);
        assert!(area.has_image_data());
        assert_eq!(
            area.image_data().expect("test: should succeed"),
            image_data.as_slice()
        );
    }

    #[test]
    fn test_area_text_content_none_for_non_text() {
        let rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(100.0), Length::from_pt(50.0)),
        );
        let area = Area::new(AreaType::Block, rect);
        assert!(area.text_content().is_none());
        assert!(!area.has_text());
        assert!(!area.has_image_data());
    }

    #[test]
    fn test_area_image_data_none_for_text_area() {
        let rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(50.0), Length::from_pt(12.0)),
        );
        let area = Area::text(rect, "Test".to_string());
        assert!(area.image_data().is_none());
    }

    // ---- TraitSet field tests ----

    #[test]
    fn test_traitset_default_all_none() {
        let traits = TraitSet::default();
        assert!(traits.color.is_none());
        assert!(traits.background_color.is_none());
        assert!(traits.font_family.is_none());
        assert!(traits.font_size.is_none());
        assert!(traits.font_weight.is_none());
        assert!(traits.font_style.is_none());
        assert!(traits.text_decoration.is_none());
        assert!(traits.border_width.is_none());
        assert!(traits.padding.is_none());
        assert!(traits.text_align.is_none());
        assert!(traits.line_height.is_none());
        assert!(traits.letter_spacing.is_none());
        assert!(traits.word_spacing.is_none());
    }

    #[test]
    fn test_traitset_writing_mode_default_lr_tb() {
        let traits = TraitSet::default();
        assert_eq!(traits.writing_mode, WritingMode::LrTb);
    }

    #[test]
    fn test_traitset_direction_default_ltr() {
        let traits = TraitSet::default();
        assert_eq!(traits.direction, Direction::Ltr);
    }

    #[test]
    fn test_traitset_span_default_none() {
        let traits = TraitSet::default();
        assert_eq!(traits.span, Span::None);
    }

    #[test]
    fn test_traitset_display_align_default_before() {
        let traits = TraitSet::default();
        // display_align is Option<DisplayAlign>, defaults to None
        assert_eq!(traits.display_align, None);
    }

    #[test]
    fn test_traitset_font_variant_default_normal() {
        let traits = TraitSet::default();
        // font_variant is Option<FontVariant>, defaults to None
        assert_eq!(traits.font_variant, None);
    }

    #[test]
    fn test_traitset_text_transform_default_none() {
        let traits = TraitSet::default();
        // text_transform is Option<TextTransform>, defaults to None
        assert_eq!(traits.text_transform, None);
    }

    #[test]
    fn test_traitset_font_stretch_default_normal() {
        let traits = TraitSet::default();
        // font_stretch is Option<FontStretch>, defaults to None
        assert_eq!(traits.font_stretch, None);
    }

    // ---- AreaType coverage tests ----

    #[test]
    fn test_area_types_are_distinct() {
        assert_ne!(AreaType::Page, AreaType::Region);
        assert_ne!(AreaType::Block, AreaType::Line);
        assert_ne!(AreaType::Inline, AreaType::Text);
        assert_ne!(AreaType::Header, AreaType::Footer);
        assert_ne!(AreaType::Column, AreaType::Footnote);
    }

    #[test]
    fn test_area_width_and_height() {
        let rect = Rect::from_point_size(
            Point::new(Length::from_pt(5.0), Length::from_pt(10.0)),
            Size::new(Length::from_pt(200.0), Length::from_pt(100.0)),
        );
        let area = Area::new(AreaType::Page, rect);
        assert_eq!(area.width(), Length::from_pt(200.0));
        assert_eq!(area.height(), Length::from_pt(100.0));
    }

    // ---- TextDecoration tests ----

    #[test]
    fn test_text_decoration_none() {
        let td = TextDecoration::NONE;
        assert!(!td.underline);
        assert!(!td.overline);
        assert!(!td.line_through);
    }

    #[test]
    fn test_text_decoration_underline() {
        let td = TextDecoration::UNDERLINE;
        assert!(td.underline);
        assert!(!td.overline);
        assert!(!td.line_through);
    }

    #[test]
    fn test_text_decoration_custom() {
        let td = TextDecoration {
            underline: false,
            overline: true,
            line_through: true,
        };
        assert!(!td.underline);
        assert!(td.overline);
        assert!(td.line_through);
    }

    // ---- FontStyle / BorderStyle enum tests ----

    #[test]
    fn test_font_style_variants() {
        assert_ne!(FontStyle::Normal, FontStyle::Italic);
        assert_ne!(FontStyle::Italic, FontStyle::Oblique);
        assert_ne!(FontStyle::Normal, FontStyle::Oblique);
    }

    #[test]
    fn test_border_style_variants() {
        assert_ne!(BorderStyle::None, BorderStyle::Solid);
        assert_ne!(BorderStyle::Dashed, BorderStyle::Dotted);
        assert_ne!(BorderStyle::Hidden, BorderStyle::None);
    }
}
