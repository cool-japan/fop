//! A shaped paragraph: its widths, and its lines

use crate::itemize::{itemize, BidiParagraph, Item, Itemized};
use crate::line::LineBuilder;
use crate::segment::{belongs_together, opportunities};
use crate::shape::{analyse, grapheme_starts, ClusterInfo, ClusterKind, Script};
use crate::{
    BreakKind, BreakOpportunity, FontError, FontFeature, FontKey, FontRequest, FontSession,
    GlyphFlags, LineBreakRule, LineMetrics, ShapedGlyph, ShapedLine,
};
use fop_context::Context;
use fop_types::{Length, Mpt};
use std::iter::Peekable;
use std::ops::Range;
use std::sync::Arc;

/// The direction in which a paragraph begins: `writing-mode` or `direction`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BaseDirection {
    /// As in Latin
    #[default]
    LeftToRight,
    /// As in Arabic
    RightToLeft,
    /// That of the first letter (UAX #9, P2 and P3)
    Auto,
}

/// How a piece of text looks
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TextStyle {
    /// The fonts, and the language
    pub font: FontRequest,
    /// `font-size`
    pub size: Length,
    /// Room between two characters in addition to that of the font
    pub letter_spacing: Length,
    /// Room at each space between words in addition to that of the font
    pub word_spacing: Length,
    /// Features to switch on or off
    pub features: Vec<FontFeature>,
    /// What stands at the end of a line that ends inside of a word
    /// (`hyphenation-character`). `None` is a hyphen that suits the letters: U+2010, or
    /// U+002D where the font has a U+2010 that is made for ideographs, more than one and a
    /// half times as wide. `-` and U+2010 stand for each other in a font that has only one of
    /// them.
    pub hyphen: Option<char>,
}

impl TextStyle {
    /// A style without spacing and features
    #[must_use = "the result should be used"]
    pub fn new(font: FontRequest, size: Length) -> Self {
        Self {
            font,
            size,
            letter_spacing: Length::ZERO,
            word_spacing: Length::ZERO,
            features: Vec::new(),
            hyphen: None,
        }
    }
}

/// The hyphen of typesetting
pub(crate) const HYPHEN: char = '\u{2010}';

/// A part of a paragraph with one style
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSpan {
    /// Bytes of the paragraph
    pub range: Range<u32>,
    /// Its style
    pub style: Arc<TextStyle>,
}

/// The text of a paragraph with its styles
#[derive(Clone, Copy, Debug)]
pub struct ParagraphInput<'a> {
    /// The text after the treatment of white space. U+FFFC stands for an image or
    /// another object.
    pub text: &'a str,
    /// The styles in the order of the text, without gaps. No glyph belongs to two
    /// spans, so ligatures end where a span ends.
    pub spans: &'a [TextSpan],
    /// Direction of the paragraph
    pub base_direction: BaseDirection,
    /// Rules for line ends
    pub line_break: LineBreakRule,
    /// Bytes inside of words before which lines can end with a hyphen, in their order.
    /// Those after soft hyphens are known without this.
    pub word_breaks: &'a [u32],
}

/// What a run holds
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RunKind {
    /// Glyphs
    Text,
    /// One U+FFFC, without glyphs. Only layout knows its width.
    Object,
}

/// Glyphs in one font, size and direction
#[derive(Clone, Debug)]
pub struct ShapedRun {
    /// Text or an object
    pub kind: RunKind,
    /// The font of the glyphs
    pub font: FontKey,
    /// The first available font of the style, whichever font the glyphs are from
    /// (XSL-FO 1.1, 7.9.1). Its metrics decide on the place of the baseline and on
    /// underlines, so that they are even across characters of other fonts.
    pub primary: FontKey,
    /// The font size
    pub size: Length,
    /// Font units per em, the unit of the glyphs
    pub units_per_em: u16,
    /// Bytes of the paragraph. A hyphen that [`LineEnd::Hyphen`] adds has the range
    /// of the soft hyphen, or else an empty one at the end of the line.
    pub range: Range<u32>,
    /// Level of UAX #9; odd is from right to left
    pub level: u8,
    /// Number of the [`TextSpan`] that the run belongs to
    pub span: u32,
    /// Room between two characters
    pub letter_spacing: Length,
    /// Additional room at each word space
    pub word_spacing: Length,
    /// The glyphs from left to right
    pub glyphs: Arc<[ShapedGlyph]>,
    /// [`TextStyle::hyphen`] if the run is the hyphen at the end of a line, which is not in
    /// the text
    pub hyphen: Option<char>,
}

/// Characters that belong together: a letter with its accents, or a ligature
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cluster {
    /// Bytes of the paragraph
    pub range: Range<u32>,
    /// Number of the run
    pub run: u32,
    /// The text before and after this place looks the same if a line ends here.
    /// Else [`ShapedParagraph::line`] shapes it again.
    pub safe_to_break: bool,
}

/// What stands at the end of a line
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineEnd {
    /// The text as it is
    #[default]
    Plain,
    /// A hyphen, for [`BreakKind::Hyphen`]
    Hyphen,
}

/// Places where justification can add or take room
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Gaps {
    /// Spaces between words
    pub spaces: u32,
    /// Places between two Han or kana, also where no line can end
    pub ideographs: u32,
}

/// The room for one gap at the ratio 1 of the line breaker, chosen by layout
///
/// The breaker and [`ShapedLine::justify`] have to use the same values, so that
/// the line that was judged is the one that is painted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct JustifyRule {
    /// For [`Gaps::spaces`]
    pub space: Length,
    /// For [`Gaps::ideographs`]
    pub ideograph: Length,
}

/// What a line has at a break, in addition to differences of
/// [`ShapedParagraph::position`]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BreakEdges {
    /// To add to the line that ends: the hyphen, less letter-spacing
    pub before: Mpt,
    /// To add to the line that begins: less letter-spacing
    pub after: Mpt,
}

/// What is needed to shape a part of a run again
#[derive(Clone, Debug)]
pub(crate) struct RunInfo {
    pub style: Arc<TextStyle>,
    pub script: Script,
    pub metrics: LineMetrics,
    /// Position of the run without letter-spacing and word-spacing
    origin: Mpt,
    /// Sum of the advances in font units
    units: i64,
}

/// Sums over all clusters before one
#[derive(Clone, Copy, Debug, Default)]
struct Sums {
    /// Font units since the start of the run
    advance: i64,
    /// Letter-spacing and word-spacing since the start of the paragraph
    spacing: Mpt,
    spaces: u32,
    ideographs: u32,
    /// Clusters that are not invisible
    visible: u32,
}

/// A paragraph with its glyphs, before it is divided into lines
///
/// It does not change, and any number of threads can use it at once. The methods
/// that shape again need the session that made it.
///
/// Offsets are bytes of the text and have to be at the start of a character.
#[derive(Debug)]
pub struct ShapedParagraph {
    text: Arc<str>,
    runs: Vec<ShapedRun>,
    infos: Vec<RunInfo>,
    clusters: Vec<Cluster>,
    kinds: Vec<ClusterKind>,
    /// The cluster continues a grapheme of the run before.
    continues: Vec<bool>,
    /// One more than there are clusters
    sums: Vec<Sums>,
    /// Numbers of the clusters that are not invisible
    visible: Vec<u32>,
    breaks: Vec<BreakOpportunity>,
    paragraphs: Vec<BidiParagraph>,
    /// Width of all runs without spacing
    total: Mpt,
    /// The hyphens of the runs that a line can end inside of with one
    hyphens: Vec<Option<HyphenGlyph>>,
}

/// The hyphen for text in a style
#[derive(Clone, Debug)]
pub(crate) struct HyphenGlyph {
    pub font: FontKey,
    pub units_per_em: u16,
    pub glyph: ShapedGlyph,
}

/// The glyphs for a part of a run: whole, or put together
pub(crate) struct Cut {
    /// Shaped again
    pub head: Vec<ShapedGlyph>,
    /// Bytes for which the glyphs of the run stay
    pub middle: Range<u32>,
    /// Shaped again
    pub tail: Vec<ShapedGlyph>,
}

/// Letter-spacing and word-spacing of a part of a line
#[derive(Clone, Copy, Debug, Default)]
struct Spacing {
    sum: Mpt,
    /// The room before the first visible cluster, and after the last one
    ends: Option<(Mpt, Mpt)>,
}

impl Spacing {
    fn then(self, next: Self) -> Self {
        Self {
            sum: self.sum + next.sum,
            ends: match (self.ends, next.ends) {
                (Some((first, _)), Some((_, last))) => Some((first, last)),
                (ends, None) | (None, ends) => ends,
            },
        }
    }

    fn of(clusters: &[ClusterInfo], style: &TextStyle) -> Self {
        let each = clusters
            .iter()
            .filter(|cluster| cluster.kind != ClusterKind::Invisible)
            .map(|cluster| {
                let (before, after) = halves(cluster.kind, style);
                Self {
                    sum: before + after,
                    ends: Some((before, after)),
                }
            });
        each.fold(Self::default(), Self::then)
    }

    /// The room that is left in a line of its own
    fn in_line(self) -> Mpt {
        let (first, last) = self.ends.unwrap_or_default();
        self.sum - first - last
    }
}

/// The room on both sides of a cluster (XSL-FO 1.1, 7.17.2 and 7.17.8): a half of
/// the letter-spacing, or at a word space a half of the word-spacing.
pub(crate) fn halves(kind: ClusterKind, style: &TextStyle) -> (Mpt, Mpt) {
    let spacing = match kind {
        ClusterKind::Other | ClusterKind::Ideograph => style.letter_spacing.to_mpt(),
        ClusterKind::Space => style.word_spacing.to_mpt(),
        ClusterKind::Invisible | ClusterKind::Object => 0,
    };
    let before = spacing.div_euclid(2);
    (before, spacing - before)
}

/// The one conversion from font units: `size * units / units_per_em`, rounded half
/// away from zero
pub(crate) fn scaled(units: i64, size: Length, units_per_em: u16) -> Mpt {
    let product = i128::from(units) * i128::from(size.to_mpt());
    let em = i128::from(units_per_em.max(1));
    let half = if product < 0 { -em } else { em };
    let rounded = (2 * product + half) / (2 * em);
    // Only from a hostile font at a hostile size
    Mpt::try_from(rounded).unwrap_or(if rounded < 0 {
        Mpt::MIN / 4
    } else {
        Mpt::MAX / 4
    })
}

pub(crate) fn units(glyphs: &[ShapedGlyph]) -> i64 {
    glyphs.iter().map(|glyph| i64::from(glyph.x_advance)).sum()
}

/// How many clusters next to a break are searched for one at which a run can be divided
const NEAR: usize = 16;

impl ShapedParagraph {
    pub(crate) fn new(
        session: &FontSession,
        ctx: &Context,
        input: &ParagraphInput<'_>,
        with_breaks: bool,
    ) -> Result<Self, FontError> {
        check(input)?;
        let Itemized { items, paragraphs } = itemize(session, ctx, input)?;
        let breaks = if with_breaks {
            opportunities(input.text, input.line_break, input.word_breaks)
        } else {
            Vec::new()
        };
        let mut shaped = Self {
            text: input.text.into(),
            runs: Vec::with_capacity(items.len()),
            infos: Vec::with_capacity(items.len()),
            clusters: Vec::new(),
            kinds: Vec::new(),
            continues: Vec::new(),
            sums: vec![Sums::default()],
            visible: Vec::new(),
            breaks,
            paragraphs,
            total: 0,
            hyphens: Vec::new(),
        };
        let mut graphemes = grapheme_starts(input.text, 0).peekable();
        for item in items {
            ctx.checkpoint()?;
            let Some(span) = input.spans.get(item.span) else {
                continue;
            };
            shaped.add(session, ctx, item, &span.style, &mut graphemes)?;
        }
        shaped.find_hyphens(session, ctx)?;
        Ok(shaped)
    }

    fn add(
        &mut self,
        session: &FontSession,
        ctx: &Context,
        item: Item,
        style: &Arc<TextStyle>,
        graphemes: &mut Peekable<impl Iterator<Item = u32>>,
    ) -> Result<(), FontError> {
        let range = item.range.start as u32..item.range.end as u32;
        let metrics = session.fonts().set().metrics(item.font);
        let mut info = RunInfo {
            style: Arc::clone(style),
            script: item.script,
            metrics: LineMetrics::of(&metrics, style.size),
            origin: self.total,
            units: 0,
        };
        let mut run = ShapedRun {
            kind: if item.object {
                RunKind::Object
            } else {
                RunKind::Text
            },
            font: item.font,
            primary: item.primary,
            size: style.size,
            units_per_em: metrics.units_per_em,
            range: range.clone(),
            level: item.level,
            span: item.span as u32,
            letter_spacing: style.letter_spacing,
            word_spacing: style.word_spacing,
            glyphs: Arc::new([]),
            hyphen: None,
        };
        let mut clusters = Vec::new();
        if item.object {
            clusters.push(ClusterInfo {
                start: range.start,
                glyphs: 0..0,
                advance: 0,
                kind: ClusterKind::Object,
                safe: true,
                continues: false,
            });
        } else {
            session.report_unreadable(ctx, run.font)?;
            let glyphs = session.shape(&self.text, &run, &info, range.clone())?;
            session.report_not_shaped(ctx, run.font, &glyphs)?;
            if !item.missing {
                session.report_missing(ctx, &self.text, style, &glyphs)?;
            }
            let backwards = run.level % 2 == 1;
            analyse(
                &self.text,
                range.clone(),
                &glyphs,
                backwards,
                graphemes,
                &mut clusters,
            );
            info.units = units(&glyphs);
            // Bounded, because hostile fonts and sizes could go beyond an `i64`
            let width = scaled(info.units, run.size, run.units_per_em);
            let sum = self.total.saturating_add(width);
            self.total = sum.clamp(Mpt::MIN / 4, Mpt::MAX / 4);
            run.glyphs = glyphs.into();
        }
        self.add_clusters(&clusters, &range, style);
        self.runs.push(run);
        self.infos.push(info);
        Ok(())
    }

    /// Finds the hyphens that can appear at line ends. The search for the fonts of the text
    /// does not ask for them, so what is missing is reported here.
    fn find_hyphens(&mut self, session: &FontSession, ctx: &Context) -> Result<(), FontError> {
        let mut hyphens = Vec::new();
        for at in self.breaks.iter().filter(|at| at.kind == BreakKind::Hyphen) {
            let number = self.run_before(at.offset);
            let (Some(run), Some(info)) = (self.runs.get(number), self.infos.get(number)) else {
                continue;
            };
            if hyphens.len() > number {
                continue;
            }
            hyphens.resize(number, None);
            let hyphen = session.hyphen(run.font, &info.style);
            if hyphen.glyph.flags.contains(GlyphFlags::MISSING) {
                session.report_character(ctx, info.style.hyphen.unwrap_or(HYPHEN), &info.style)?;
            }
            hyphens.push(Some(hyphen));
        }
        self.hyphens = hyphens;
        Ok(())
    }

    /// The number of the run with the character before a place
    fn run_before(&self, offset: u32) -> usize {
        self.runs_in(&(offset.saturating_sub(1)..offset)).start
    }

    /// The run with the character before a place, and its hyphen
    pub(crate) fn hyphen_after(
        &self,
        session: &FontSession,
        offset: u32,
    ) -> Option<(&ShapedRun, &RunInfo, HyphenGlyph)> {
        if offset == 0 {
            return None;
        }
        let number = self.run_before(offset);
        let (run, info) = (self.runs.get(number)?, self.infos.get(number)?);
        let known = self.hyphens.get(number).cloned().flatten();
        let hyphen = known.unwrap_or_else(|| session.hyphen(run.font, &info.style));
        Some((run, info, hyphen))
    }

    fn add_clusters(&mut self, clusters: &[ClusterInfo], range: &Range<u32>, style: &TextStyle) {
        let number = self.runs.len() as u32;
        let mut sums = self.sums.pop().unwrap_or_default();
        self.sums.reserve(clusters.len() + 1);
        self.visible.reserve(clusters.len());
        self.clusters.reserve(clusters.len());
        self.kinds.reserve(clusters.len());
        self.continues.reserve(clusters.len());
        sums.advance = 0;
        let ends = clusters.iter().skip(1).map(|next| next.start);
        let ends = ends.chain([range.end]);
        for (cluster, end) in clusters.iter().zip(ends) {
            self.sums.push(sums);
            if cluster.kind != ClusterKind::Invisible {
                let before = self
                    .visible
                    .last()
                    .and_then(|&v| self.kinds.get(v as usize));
                if (before, cluster.kind) == (Some(&ClusterKind::Ideograph), ClusterKind::Ideograph)
                {
                    sums.ideographs += 1;
                }
                self.visible.push(self.clusters.len() as u32);
                sums.visible += 1;
                sums.spaces += u32::from(cluster.kind == ClusterKind::Space);
                let (before, after) = halves(cluster.kind, style);
                sums.spacing += before + after;
            }
            sums.advance += cluster.advance;
            self.clusters.push(Cluster {
                range: cluster.start..end,
                run: number,
                safe_to_break: cluster.safe || cluster.start == range.start,
            });
            self.kinds.push(cluster.kind);
            self.continues.push(cluster.continues);
        }
        self.sums.push(sums);
    }

    /// The text
    #[must_use = "the result should be used"]
    pub fn text(&self) -> &Arc<str> {
        &self.text
    }

    /// The runs in the order of the text
    #[must_use = "the result should be used"]
    pub fn runs(&self) -> &[ShapedRun] {
        &self.runs
    }

    /// The places where a line can end, in the order of the text. The last one is
    /// the end of the text; a text without characters has none.
    #[must_use = "the result should be used"]
    pub fn breaks(&self) -> &[BreakOpportunity] {
        &self.breaks
    }

    /// The clusters in the order of the text, without gaps
    #[must_use = "the result should be used"]
    pub fn clusters(&self) -> &[Cluster] {
        &self.clusters
    }

    /// Places inside of a range where a word that is longer than a line can be
    /// broken: before each cluster except the first
    pub fn emergency_breaks(&self, range: Range<u32>) -> impl Iterator<Item = u32> + '_ {
        let first = self
            .clusters
            .partition_point(|cluster| cluster.range.start <= range.start);
        let rest = self.clusters.iter().enumerate().skip(first);
        rest.take_while(move |(_, cluster)| cluster.range.start < range.end)
            .filter(|&(number, _)| {
                self.kinds.get(number) != Some(&ClusterKind::Invisible)
                    && self.continues.get(number) != Some(&true)
                    && !self.belongs_to_letter_before(number)
            })
            .map(|(_, cluster)| cluster.range.start)
    }

    fn belongs_to_letter_before(&self, cluster: usize) -> bool {
        let start = self.clusters.get(cluster);
        let start = start.map_or(0, |cluster| cluster.range.start as usize);
        let Some((before, after)) = self.text.split_at_checked(start) else {
            return false;
        };
        let letters = before.chars().next_back().zip(after.chars().next());
        letters.is_some_and(|(before, after)| belongs_together(before, after))
    }

    /// Number of the first cluster that begins at `offset` or after it
    fn cluster_at(&self, offset: u32) -> usize {
        // No cluster is empty, so as many begin before a place as there are bytes, less one
        // for every byte that does not begin a cluster. In most texts there are few of these.
        let more = self.text.len().saturating_sub(self.clusters.len());
        let end = (offset as usize).min(self.clusters.len());
        let start = (offset as usize).saturating_sub(more).min(end);
        let is_before = |cluster: &Cluster| cluster.range.start < offset;
        let found = start + self.clusters[start..end].partition_point(is_before);
        debug_assert_eq!(found, self.clusters.partition_point(is_before));
        found
    }

    /// The sums before the cluster `number`
    fn sums_at(&self, number: usize) -> Sums {
        let last = self.sums.last().copied().unwrap_or_default();
        self.sums.get(number).copied().unwrap_or(last)
    }

    /// Both halves of the spacing of the visible cluster `number`, counted among
    /// the visible ones, with its kind
    fn visible(&self, number: Option<u32>) -> Option<(usize, ClusterKind, (Mpt, Mpt))> {
        let cluster = *self.visible.get(number? as usize)? as usize;
        let kind = *self.kinds.get(cluster)?;
        let run = self.clusters.get(cluster)?.run;
        let style = &self.infos.get(run as usize)?.style;
        Some((cluster, kind, halves(kind, style)))
    }

    /// The spacing between the visible clusters on both sides of the cluster
    /// `number`: that of the one before, that of the one after, and the part of it
    /// that [`Self::position`] counts to the text before
    fn spacing_at(&self, number: usize) -> [Option<Mpt>; 3] {
        let next = self.sums_at(number).visible;
        let before = self.visible(next.checked_sub(1));
        let after = self.visible(Some(next));
        let counted = match (before, after) {
            (None, _) | (_, None) => None,
            (_, Some((_, ClusterKind::Space, _))) => Some(0),
            (Some((_, ClusterKind::Space, (_, room))), Some((.., (more, _)))) => Some(room + more),
            (Some((.., (_, room))), _) => Some(room),
        };
        [
            before.map(|(.., (_, room))| room),
            after.map(|(.., (room, _))| room),
            counted,
        ]
    }

    /// Distance from the start of the paragraph in the direction of reading, if it
    /// were one line, with kerning and spacing. Takes O(log n).
    ///
    /// Between two characters there is a half of the spacing of each. A place next
    /// to a word space lies at the word, so that the spacing belongs to the space;
    /// any other place lies between the two halves. A place inside of a ligature
    /// divides it in proportion.
    ///
    /// Differences add up exactly. The width of a line is such a difference, up to
    /// 1 millipoint for each run that begins or ends inside of the line, if both
    /// ends are safe to break and if [`Self::edges`] is taken into account.
    #[must_use = "the result should be used"]
    pub fn position(&self, offset: u32) -> Mpt {
        let next = self.cluster_at(offset);
        let begins = self
            .clusters
            .get(next)
            .is_some_and(|cluster| cluster.range.start == offset);
        // The cluster that has the character before the place
        let last = next.checked_sub(1).and_then(|last| self.clusters.get(last));
        let Some(cluster) = last else {
            return 0;
        };
        let first_room = self.visible(Some(0)).map_or(0, |(.., (room, _))| room);
        let run = cluster.run as usize;
        let (Some(info), Some(run)) = (self.infos.get(run), self.runs.get(run)) else {
            return 0;
        };
        let start = self.sums_at(next - 1);
        let end = self.advance_after(next - 1);
        let length = cluster.range.end - cluster.range.start;
        let inside = offset.min(cluster.range.end) - cluster.range.start;
        if !begins && inside < length {
            let part = (end - start.advance) * i64::from(inside) / i64::from(length);
            let visible = self.kinds.get(next - 1) != Some(&ClusterKind::Invisible);
            let before = Some(start.visible).filter(|_| visible);
            let room = self.visible(before).map_or(0, |(.., (room, _))| room);
            return info.origin
                + scaled(start.advance + part, run.size, run.units_per_em)
                + start.spacing
                + room
                - first_room;
        }
        let spacing = self.sums_at(next).spacing;
        let room = match self.spacing_at(next) {
            [Some(before), _, Some(counted)] => counted - before,
            [Some(before), None, _] => -before,
            [None, Some(after), _] => after,
            _ => 0,
        };
        let empty = self.visible.is_empty();
        info.origin + scaled(end, run.size, run.units_per_em) + spacing + room
            - if empty { 0 } else { first_room }
    }

    /// Font units from the start of the run to the end of the cluster `number`
    fn advance_after(&self, number: usize) -> i64 {
        let run = self.clusters.get(number).map(|cluster| cluster.run);
        let next = self.clusters.get(number + 1).map(|cluster| cluster.run);
        if run == next {
            return self.sums_at(number + 1).advance;
        }
        let info = run.and_then(|run| self.infos.get(run as usize));
        info.map_or(0, |info| info.units)
    }

    /// Places in a range where justification can change the distance. Takes
    /// O(log n).
    ///
    /// A place between two ideographs belongs to a range that has both of them. A
    /// range without visible characters, such as an empty one, stands for the place
    /// where it is: 1 if that is between two ideographs. So the gaps of a line are
    /// the sum over its boxes and what is between them, up to `content_end` and
    /// from there to `offset` of each opportunity.
    #[must_use = "the result should be used"]
    pub fn gaps(&self, range: Range<u32>) -> Gaps {
        let first = self.cluster_at(range.start);
        let after = self.cluster_at(range.end.max(range.start));
        let (from, to) = (self.sums_at(first), self.sums_at(after));
        // Whether there is a gap before the first visible cluster
        let gap = self.visible(Some(from.visible)).is_some_and(|(next, ..)| {
            self.sums_at(next + 1).ideographs > self.sums_at(next).ideographs
        });
        let gap = u32::from(gap);
        Gaps {
            spaces: to.spaces - from.spaces,
            ideographs: if to.visible == from.visible {
                gap
            } else {
                to.ideographs - from.ideographs - gap
            },
        }
    }

    /// What a line has at a break, in addition to a difference of
    /// [`Self::position`]: the width of the line from `a` to `b` is
    /// `edges(a).after + position(b.content_end) - position(a.offset) +
    /// edges(b).before`.
    ///
    /// Letter-spacing at the start and the end of a line is dropped. The position
    /// of a place without a space has a half of it on either side; next to a space
    /// there is nothing to drop. The kerning with what is on the other side of the break
    /// is taken back. If a long row of characters depends on each other, as in very long
    /// Arabic words, this is left out; [`Self::width`] is exact there, too.
    ///
    /// # Errors
    ///
    /// Fails like [`Self::line`].
    pub fn edges(
        &self,
        session: &FontSession,
        at: &BreakOpportunity,
    ) -> Result<BreakEdges, FontError> {
        let mut edges = BreakEdges::default();
        let place = |offset| self.spacing_at(self.cluster_at(offset));
        if let [Some(_), _, Some(counted)] = place(at.content_end) {
            edges.before = -counted;
        }
        if let [Some(before), Some(after), Some(counted)] = place(at.offset) {
            edges.after = counted - before - after;
        }
        edges.before += self.change_at_end(session, at.content_end)?;
        edges.after += self.change_at_start(session, at.offset)?;
        if at.kind == BreakKind::Hyphen {
            if let Some((run, info, hyphen)) = self.hyphen_after(session, at.offset) {
                let advance = i64::from(hyphen.glyph.x_advance);
                edges.before += scaled(advance, run.size, hyphen.units_per_em);
                // The room between the last letter and the hyphen stays.
                if let [Some(room), ..] = place(at.content_end) {
                    edges.before += room + halves(ClusterKind::Other, &info.style).0;
                }
            }
        }
        Ok(edges)
    }

    /// How much wider the text before a place is if a line ends there, such as by kerning with
    /// the next character. Spacing does not count.
    fn change_at_end(&self, session: &FontSession, offset: u32) -> Result<Mpt, FontError> {
        let last = self.runs_in(&(offset.saturating_sub(1)..offset)).last();
        let Some((number, run)) = last.and_then(|n| Some((n, self.runs.get(n)?))) else {
            return Ok(0);
        };
        if self.is_safe(run, offset) {
            return Ok(0);
        }
        // Ligatures and kerning go across invisible characters. The second place counts, as
        // the kerning at the first one can be with another ligature.
        let near = self.cluster_at(offset).saturating_sub(NEAR)..self.cluster_at(offset);
        let near = near.rev().filter(|&at| self.is_visible(at));
        let starts = near.filter_map(|at| Some(self.clusters.get(at)?.range.start));
        let mut starts = starts.filter(|&from| from < offset && self.is_safe(run, from));
        let next = starts.next();
        let from = starts.next().or(next).unwrap_or(run.range.start);
        let from = from.max(run.range.start);
        if self.cluster_at(offset) - self.cluster_at(from) > NEAR {
            return Ok(0);
        }
        self.change(session, number, from..offset)
    }

    /// The same for the text after a place where a line begins
    fn change_at_start(&self, session: &FontSession, offset: u32) -> Result<Mpt, FontError> {
        let first = self.runs_in(&(offset..offset.saturating_add(1))).next();
        let Some((number, run)) = first.and_then(|n| Some((n, self.runs.get(n)?))) else {
            return Ok(0);
        };
        if self.is_safe(run, offset) {
            return Ok(0);
        }
        let near = self.cluster_at(offset)..self.cluster_at(run.range.end);
        let near = near.take(NEAR).filter(|&at| self.is_visible(at));
        let ends = near.filter_map(|at| Some(self.clusters.get(at)?.range.start));
        let mut ends = ends.filter(|&to| to > offset && self.is_safe(run, to));
        let next = ends.next();
        let to = ends.next().or(next).unwrap_or(run.range.end);
        if self.cluster_at(to) - self.cluster_at(offset) > NEAR {
            return Ok(0);
        }
        self.change(session, number, offset..to)
    }

    fn is_visible(&self, cluster: usize) -> bool {
        self.kinds.get(cluster) != Some(&ClusterKind::Invisible)
    }

    /// How much wider a part of a run is if it is shaped without the text around it
    fn change(
        &self,
        session: &FontSession,
        number: usize,
        range: Range<u32>,
    ) -> Result<Mpt, FontError> {
        let Some(run) = self.runs.get(number) else {
            return Ok(0);
        };
        let whole = self.units_before(run, range.end) - self.units_before(run, range.start);
        let (alone, _) = self.part(session, number, range)?;
        Ok(scaled(alone - whole, run.size, run.units_per_em))
    }

    /// Font units from the start of a run to a place in it, as [`Self::position`] has them
    fn units_before(&self, run: &ShapedRun, offset: u32) -> i64 {
        if offset <= run.range.start {
            return 0;
        }
        let Some(last) = self.cluster_at(offset).checked_sub(1) else {
            return 0;
        };
        let end = self.advance_after(last);
        let Some(cluster) = self.clusters.get(last) else {
            return end;
        };
        let length = cluster.range.end - cluster.range.start;
        let inside = offset.min(cluster.range.end) - cluster.range.start;
        if inside >= length {
            return end;
        }
        let start = self.sums_at(last).advance;
        start + (end - start) * i64::from(inside) / i64::from(length)
    }

    fn check(&self, range: &Range<u32>) -> Result<(), FontError> {
        let valid = |at: u32| self.text.is_char_boundary(at as usize);
        if range.start > range.end || !valid(range.start) || !valid(range.end) {
            return Err(FontError::Other(format!(
                "bytes {range:?} are not a part of a paragraph of {} bytes",
                self.text.len()
            )));
        }
        Ok(())
    }

    /// Numbers of the runs that have characters in a range
    pub(crate) fn runs_in(&self, range: &Range<u32>) -> Range<usize> {
        let first = self
            .runs
            .partition_point(|run| run.range.end <= range.start);
        let after = self.runs.partition_point(|run| run.range.start < range.end);
        first..after.max(first)
    }

    pub(crate) fn info(&self, run: usize) -> Option<&RunInfo> {
        self.infos.get(run)
    }

    /// The level of the paragraph of UAX #9 at a place
    pub(crate) fn base_level(&self, offset: u32) -> u8 {
        let number = self.paragraphs.partition_point(|p| p.end <= offset);
        let last = self.paragraphs.last();
        let paragraph = self.paragraphs.get(number).or(last);
        paragraph.map_or(0, |paragraph| paragraph.level)
    }

    /// Whether the text of a run looks the same if a line begins or ends here
    fn is_safe(&self, run: &ShapedRun, offset: u32) -> bool {
        offset == run.range.start
            || offset == run.range.end
            || self
                .clusters
                .get(self.cluster_at(offset))
                .is_some_and(|cluster| cluster.range.start == offset && cluster.safe_to_break)
    }

    /// The glyphs of a run for a range inside of it. Only the text between an end
    /// and a safe place near it is shaped again.
    ///
    /// A safe place is one where the run can be divided. That does not say that the
    /// text before it can be exchanged: `fff` can be a ligature `ff` and an `f`, with
    /// a safe place between them, but a line that begins with the second `f` has the
    /// ligature of the last two. So some of the text behind the safe place is shaped
    /// as well, and the glyphs of the run count only from where both agree.
    pub(crate) fn cut(
        &self,
        session: &FontSession,
        number: usize,
        range: Range<u32>,
    ) -> Result<Cut, FontError> {
        let whole = Cut {
            head: Vec::new(),
            middle: range.clone(),
            tail: Vec::new(),
        };
        let (Some(run), Some(info)) = (self.runs.get(number), self.infos.get(number)) else {
            return Ok(whole);
        };
        if run.kind == RunKind::Object || range.is_empty() {
            return Ok(whole);
        }
        let shape = |part: Range<u32>| session.shape(&self.text, run, info, part);
        let backwards = run.level % 2 == 1;
        let agree = |new: &[ShapedGlyph], part: &Range<u32>| {
            let new = glyphs_in(new, part, backwards);
            let old = glyphs_in(&run.glyphs, part, backwards);
            new.len() == old.len() && new.iter().zip(old).all(|(a, b)| a.is_like(b))
        };
        // Ligatures and kerning go across invisible characters, so that these cannot
        // tell whether the glyphs agree.
        let place = |number: usize| {
            let visible = self.kinds.get(number) != Some(&ClusterKind::Invisible);
            let cluster = self.clusters.get(number)?;
            (cluster.safe_to_break && visible).then_some(cluster.range.start)
        };
        let inside = self.cluster_at(range.start + 1)..self.cluster_at(range.end);

        let mut cut = whole;
        if !self.is_safe(run, range.start) {
            let mut places = inside.clone().filter_map(place);
            let mut start = places.next();
            // More places each time, so that there are few attempts
            let mut more = 0;
            loop {
                let end = places.nth(more);
                let (Some(from), Some(to)) = (start, end) else {
                    // Shaping all of it is right in any case.
                    return Ok(Cut {
                        head: shape(range.clone())?,
                        middle: range.end..range.end,
                        tail: Vec::new(),
                    });
                };
                let new = shape(range.start..to)?;
                if agree(&new, &(from..to)) {
                    cut.head = glyphs_in(&new, &(range.start..from), backwards).to_vec();
                    cut.middle.start = from;
                    break;
                }
                start = Some(to);
                more = 2 * more + 1;
            }
        }
        if !self.is_safe(run, range.end) {
            let mut places = inside.rev().filter_map(place);
            let mut end = places.next();
            let mut more = 0;
            loop {
                // The start of the line is a safe place, too, unless there is a head.
                let start = places.nth(more);
                let start = start.or(Some(range.start).filter(|_| cut.head.is_empty()));
                let start = start.filter(|&start| start >= cut.middle.start);
                let (Some(from), Some(to)) = (start, end.filter(|&end| Some(end) > start)) else {
                    return Ok(Cut {
                        head: shape(range.clone())?,
                        middle: range.end..range.end,
                        tail: Vec::new(),
                    });
                };
                let new = shape(from..range.end)?;
                if agree(&new, &(from..to)) {
                    cut.tail = glyphs_in(&new, &(to..range.end), backwards).to_vec();
                    cut.middle.end = to;
                    break;
                }
                end = Some(from);
                more = 2 * more + 1;
            }
        }
        Ok(cut)
    }

    /// Font units and spacing of a part of a run
    fn part(
        &self,
        session: &FontSession,
        number: usize,
        range: Range<u32>,
    ) -> Result<(i64, Spacing), FontError> {
        let (Some(run), Some(info)) = (self.runs.get(number), self.infos.get(number)) else {
            return Ok((0, Spacing::default()));
        };
        let style = &info.style;
        let cut = self.cut(session, number, range.clone())?;
        // Also without spacing in this run: what is visible here keeps the room next to
        // it in another run inside of the line.
        let new = |glyphs: &[ShapedGlyph], range: Range<u32>| {
            let mut clusters = Vec::new();
            if !range.is_empty() {
                self.analyse(range, glyphs, run.level % 2 == 1, &mut clusters);
            }
            Spacing::of(&clusters, style)
        };
        let middle = self.cluster_at(cut.middle.start)..self.cluster_at(cut.middle.end);
        let units_before = if cut.middle.is_empty() {
            0
        } else {
            let last = self.advance_after(middle.end.saturating_sub(1));
            last - self.sums_at(middle.start).advance
        };
        let spacing = new(&cut.head, range.start..cut.middle.start)
            .then(self.spacing(middle))
            .then(new(&cut.tail, cut.middle.end..range.end));
        Ok((units(&cut.head) + units_before + units(&cut.tail), spacing))
    }

    /// Clusters of glyphs that were shaped again
    pub(crate) fn analyse(
        &self,
        range: Range<u32>,
        glyphs: &[ShapedGlyph],
        right_to_left: bool,
        out: &mut Vec<ClusterInfo>,
    ) {
        let part = self.text.get(range.start as usize..range.end as usize);
        let mut graphemes = grapheme_starts(part.unwrap_or(""), range.start).peekable();
        analyse(
            &self.text,
            range.clone(),
            glyphs,
            right_to_left,
            &mut graphemes,
            out,
        );
    }

    /// The spacing of clusters by their numbers, in O(1)
    fn spacing(&self, clusters: Range<usize>) -> Spacing {
        let (from, to) = (self.sums_at(clusters.start), self.sums_at(clusters.end));
        if from.visible >= to.visible {
            return Spacing::default();
        }
        let first = self.visible(Some(from.visible));
        let last = self.visible(to.visible.checked_sub(1));
        Spacing {
            sum: to.spacing - from.spacing,
            ends: first
                .zip(last)
                .map(|((.., (before, _)), (.., (_, after)))| (before, after)),
        }
    }

    /// The width of a range as a line of its own, the same as that of
    /// [`Self::line`]. Objects count as 0.
    ///
    /// It takes O(log n) if both ends are safe to break. Otherwise the text between
    /// each end and a safe place near it in the range is shaped again.
    ///
    /// # Errors
    ///
    /// Fails like [`Self::line`].
    pub fn width(
        &self,
        session: &FontSession,
        range: Range<u32>,
        end: LineEnd,
    ) -> Result<Mpt, FontError> {
        self.check(&range)?;
        let builder = LineBuilder::new(self, session);
        let hyphen = match end {
            LineEnd::Plain => None,
            LineEnd::Hyphen => builder.hyphen(range.end),
        };
        let range = range.start..builder.text_end(&range, hyphen.is_some());
        let runs = self.runs_in(&range);
        let mut width = 0;
        let mut spacing = Spacing::default();
        // Runs in the middle are known; the first and the last can be cut.
        let last = runs.end.saturating_sub(1);
        let ends = [
            Some(runs.start),
            Some(last).filter(|&last| last > runs.start),
        ];
        for number in ends.into_iter().flatten().filter(|_| !runs.is_empty()) {
            let Some(run) = self.runs.get(number) else {
                continue;
            };
            if number == last && last > runs.start {
                let first = self.runs.get(runs.start).map_or(0, |run| run.range.end);
                let middle = self.cluster_at(first)..self.cluster_at(run.range.start);
                spacing = spacing.then(self.spacing(middle));
                let origin = |run: usize| self.infos.get(run).map_or(0, |info| info.origin);
                width += origin(last) - origin(runs.start + 1);
            }
            let part = run.range.start.max(range.start)..run.range.end.min(range.end);
            let (units, room) = self.part(session, number, part)?;
            width += scaled(units, run.size, run.units_per_em);
            spacing = spacing.then(room);
        }
        if let Some(hyphen) = hyphen {
            width += hyphen.width();
            let (before, after) = hyphen.halves();
            spacing = spacing.then(Spacing {
                sum: before + after,
                ends: Some((before, after)),
            });
        }
        Ok(width + spacing.in_line())
    }

    /// A range as a line of its own, from left to right (UAX #9, L1 and L2).
    ///
    /// Text at the ends is shaped again as in [`Self::width`]. The text around the
    /// line still decides on the forms of Arabic letters, so a word that is broken
    /// keeps them. Letter-spacing before the first character of the range and after
    /// the last one is dropped.
    ///
    /// # Errors
    ///
    /// Fails if the ends are not inside of the text or not at the start of a
    /// character, or if the text cannot be shaped.
    pub fn line(
        &self,
        session: &FontSession,
        range: Range<u32>,
        end: LineEnd,
    ) -> Result<ShapedLine, FontError> {
        self.check(&range)?;
        LineBuilder::new(self, session).build(range, end)
    }
}

/// The glyphs for some bytes, whose ends are starts of clusters
pub(crate) fn glyphs_in<'g>(
    glyphs: &'g [ShapedGlyph],
    bytes: &Range<u32>,
    right_to_left: bool,
) -> &'g [ShapedGlyph] {
    let range = if right_to_left {
        glyphs.partition_point(|glyph| glyph.cluster >= bytes.end)
            ..glyphs.partition_point(|glyph| glyph.cluster >= bytes.start)
    } else {
        glyphs.partition_point(|glyph| glyph.cluster < bytes.start)
            ..glyphs.partition_point(|glyph| glyph.cluster < bytes.end)
    };
    glyphs.get(range).unwrap_or_default()
}

/// The spans have to cover the text without gaps.
fn check(input: &ParagraphInput<'_>) -> Result<(), FontError> {
    let length = u32::try_from(input.text.len());
    let length = length.map_err(|_| FontError::Other("a paragraph has over 4 GiB".into()))?;
    let mut end = 0;
    for span in input.spans {
        let range = &span.range;
        let valid = range.start == end
            && range.end >= range.start
            && input.text.is_char_boundary(range.end as usize);
        if !valid {
            return Err(FontError::Other(format!(
                "the style for bytes {range:?} does not continue the one that ends at {end}"
            )));
        }
        end = range.end;
    }
    if end != length {
        return Err(FontError::Other(format!(
            "there are styles for {end} of {length} bytes"
        )));
    }
    Ok(())
}
