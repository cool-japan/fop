//! A finished line: glyphs from left to right, with their places

use crate::itemize::follows_the_line;
use crate::paragraph::{glyphs_in, halves, scaled, units, RunInfo};
use crate::shape::{ClusterInfo, ClusterKind};
use crate::{
    FontError, FontKey, FontMetrics, FontSession, GlyphFlags, GlyphId, JustifyRule, LineEnd,
    RunKind, ShapedGlyph, ShapedParagraph, ShapedRun,
};
use fop_types::{Length, Mpt};
use std::ops::Range;
use std::sync::Arc;
use unicode_bidi::{BidiInfo, Level};

const SOFT_HYPHEN: char = '\u{AD}';

/// Heights of a font at a size. All of them are positive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LineMetrics {
    /// From the baseline to the top
    pub ascent: Length,
    /// From the baseline down to the bottom. Positive, unlike
    /// [`FontMetrics::descent`].
    pub descent: Length,
    /// Height of the letter x, the unit `ex`
    pub x_height: Length,
    /// Height of capital letters
    pub cap_height: Length,
}

impl LineMetrics {
    pub(crate) fn of(metrics: &FontMetrics, size: Length) -> Self {
        let at_size =
            |units: i32| Length::from_mpt(scaled(units.into(), size, metrics.units_per_em));
        Self {
            ascent: at_size(metrics.ascent),
            descent: at_size(metrics.descent.saturating_neg()),
            x_height: at_size(metrics.x_height),
            cap_height: at_size(metrics.cap_height),
        }
    }

    fn max(self, other: Self) -> Self {
        Self {
            ascent: self.ascent.max(other.ascent),
            descent: self.descent.max(other.descent),
            x_height: self.x_height.max(other.x_height),
            cap_height: self.cap_height.max(other.cap_height),
        }
    }
}

/// A line of text that is ready to paint
///
/// Its glyphs are shared with the paragraph where they are the same.
#[derive(Clone, Debug)]
pub struct ShapedLine {
    /// The text of the whole paragraph, to which the ranges of the runs refer
    pub text: Arc<str>,
    /// The runs from left to right
    pub runs: Vec<ShapedRun>,
    /// What else belongs to each run
    details: Vec<Arc<Detail>>,
}

#[derive(Clone, Debug, Default)]
struct Detail {
    /// Width with the rooms
    width: Mpt,
    /// Number of a glyph, and room to its left; the number of glyphs stands for
    /// the end of the run. Sorted, each number once.
    rooms: Vec<(u32, Mpt)>,
    /// Where justification adds room, in the same way, from left to right
    gaps: Vec<(u32, Gap)>,
    metrics: LineMetrics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gap {
    Space,
    Ideograph,
}

/// A glyph with its place in the line
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedGlyph<'a> {
    /// The font
    pub font: FontKey,
    /// The font size
    pub size: Length,
    /// The glyph
    pub glyph: GlyphId,
    /// Distance from the left end of the line
    pub x: Length,
    /// Height above the baseline
    pub y: Length,
    /// The room of the glyph itself: what the font says, with kerning, but without
    /// letter-spacing, word-spacing and justification. This is the width of the mark
    /// for a [`missing`](Self::missing) glyph.
    pub advance: Length,
    /// The characters that this glyph, or a group of glyphs, stands for. U+00AD for
    /// a hyphen that is there because the line ends.
    pub cluster_text: &'a str,
    /// The first glyph of a group with the same `cluster_text`, from the left
    pub first_of_cluster: bool,
    /// The font has no glyph for the character, and a mark has to be painted. Its
    /// width is part of the line.
    pub missing: bool,
}

impl ShapedLine {
    /// A line of one run whose glyphs were placed by someone else, as those of a text
    /// in an SVG image. `places` are the distances of the glyphs from the left end of the
    /// line; those of glyphs beyond its end follow from the advances. `metrics` are
    /// those of the font of the run.
    ///
    /// ```
    /// use fop_fonts::{GlyphFlags, GlyphId, FontKey, FontMetrics, RunKind, ShapedGlyph};
    /// use fop_fonts::{ShapedLine, ShapedRun};
    /// use fop_types::{font_metrics::StandardFont, Length};
    ///
    /// let glyph = |code, cluster| ShapedGlyph {
    ///     glyph: GlyphId(code),
    ///     cluster,
    ///     x_advance: 600,
    ///     y_advance: 0,
    ///     x_offset: 0,
    ///     y_offset: 0,
    ///     flags: GlyphFlags::default(),
    /// };
    /// let run = ShapedRun {
    ///     kind: RunKind::Text,
    ///     font: FontKey::Standard(StandardFont::Courier),
    ///     primary: FontKey::Standard(StandardFont::Courier),
    ///     size: Length::from_pt(10.0),
    ///     units_per_em: 1000,
    ///     range: 0..2,
    ///     level: 0,
    ///     span: 0,
    ///     letter_spacing: Length::ZERO,
    ///     word_spacing: Length::ZERO,
    ///     glyphs: [glyph(65, 0), glyph(66, 1)].into(),
    /// };
    /// let places = [Length::from_pt(1.0), Length::from_pt(20.0)];
    /// let line = ShapedLine::of_glyphs("AB".into(), run, &places, &FontMetrics::default());
    /// let xs: Vec<f64> = line.positions().map(|glyph| glyph.x.to_pt()).collect();
    /// assert_eq!(xs, [1.0, 20.0]);
    /// assert_eq!(line.width().to_pt(), 26.0);
    /// ```
    #[must_use = "the result should be used"]
    pub fn of_glyphs(
        text: Arc<str>,
        run: ShapedRun,
        places: &[Length],
        metrics: &FontMetrics,
    ) -> Self {
        let at_size = |units| scaled(units, run.size, run.units_per_em);
        let (mut rooms, mut room, mut before) = (Vec::new(), 0, 0);
        for ((number, glyph), place) in (0..).zip(run.glyphs.iter()).zip(places) {
            let natural = at_size(before + i64::from(glyph.x_offset));
            let wanted = place.to_mpt() - natural;
            if wanted != room {
                rooms.push((number, wanted - room));
                room = wanted;
            }
            before += i64::from(glyph.x_advance);
        }
        let detail = Detail {
            width: at_size(units(&run.glyphs)) + room,
            rooms,
            gaps: Vec::new(),
            metrics: LineMetrics::of(metrics, run.size),
        };
        Self {
            text,
            runs: vec![run],
            details: vec![Arc::new(detail)],
        }
    }

    /// The width with all spacing; objects count as 0
    #[must_use = "the result should be used"]
    pub fn width(&self) -> Length {
        let widths = self.details.iter().map(|detail| detail.width);
        Length::from_mpt(widths.fold(0, Mpt::saturating_add))
    }

    /// The width of one run, 0 for objects
    #[must_use = "the result should be used"]
    pub fn run_width(&self, run: usize) -> Length {
        let detail = self.details.get(run);
        detail.map_or(Length::ZERO, |detail| Length::from_mpt(detail.width))
    }

    /// Some of the runs as a line of their own. The glyphs are shared.
    #[must_use = "the result should be used"]
    pub fn part(&self, runs: Range<usize>) -> Self {
        Self {
            text: Arc::clone(&self.text),
            runs: self.runs.get(runs.clone()).unwrap_or_default().to_vec(),
            details: self.details.get(runs).unwrap_or_default().to_vec(),
        }
    }

    /// The greatest heights of the fonts in the line. They are for boxes around the
    /// ink. The height of a line comes from [`FontSession::primary_metrics`], so
    /// that a character from another font does not change it.
    #[must_use = "the result should be used"]
    pub fn metrics(&self) -> LineMetrics {
        let metrics = self.details.iter().map(|detail| detail.metrics);
        metrics.fold(LineMetrics::default(), LineMetrics::max)
    }

    /// Spreads `extra` over the gaps in proportion to `rule` and returns what could
    /// not be placed: all of it if there is no gap, and else nothing.
    ///
    /// The gaps are those of [`ShapedParagraph::gaps`] for the range of the line. A
    /// negative `extra` makes the gaps narrower. Room from an earlier call stays.
    pub fn justify(&mut self, extra: Length, rule: JustifyRule) -> Length {
        let weight = |gap: Gap| -> i128 {
            let room = match gap {
                Gap::Space => rule.space,
                Gap::Ideograph => rule.ideograph,
            };
            room.to_mpt().max(0).into()
        };
        let gaps = self.details.iter().flat_map(|detail| &detail.gaps);
        let total: i128 = gaps.map(|&(_, gap)| weight(gap)).sum();
        if total == 0 || extra == Length::ZERO {
            return extra;
        }
        // Rounded sums, so that nothing is left over
        let (mut before, mut placed) = (0, 0);
        for detail in &mut self.details {
            if detail.gaps.is_empty() {
                continue;
            }
            let detail = Arc::make_mut(detail);
            for &(glyph, gap) in &detail.gaps {
                before += weight(gap);
                let share = i128::from(extra.to_mpt()) * before / total;
                // Not beyond `extra`, which is an `i32`
                let share = share as Mpt;
                detail.rooms.push((glyph, share - placed));
                detail.width += share - placed;
                placed = share;
            }
            join_rooms(&mut detail.rooms);
        }
        Length::ZERO
    }

    /// The glyphs from left to right with their places
    ///
    /// Every renderer takes the places from here, so that what is painted is what
    /// was measured. Invisible characters have glyphs without width, so that no text
    /// is lost. Objects have none, and the runs after them begin at the same place;
    /// layout paints a run by [`Self::part`].
    pub fn positions(&self) -> impl Iterator<Item = PlacedGlyph<'_>> + '_ {
        let runs = self.runs.iter().zip(&self.details);
        let runs = runs.scan(0, |x, (run, detail)| {
            let start = *x;
            *x = detail.width.saturating_add(*x);
            Some(RunGlyphs::new(&self.text, run, detail, start))
        });
        runs.flatten()
    }
}

/// Sorts the rooms and adds up those at the same place.
fn join_rooms(rooms: &mut Vec<(u32, Mpt)>) {
    rooms.sort_by_key(|&(glyph, _)| glyph);
    rooms.dedup_by(|next, kept| {
        let same = next.0 == kept.0;
        if same {
            kept.1 += next.1;
        }
        same
    });
}

/// The glyphs of a run with their places
struct RunGlyphs<'a> {
    text: &'a str,
    run: &'a ShapedRun,
    rooms: &'a [(u32, Mpt)],
    next: usize,
    start: Mpt,
    /// Sum of the rooms so far
    room: Mpt,
    /// Font units so far
    units: i64,
    cluster: Option<u32>,
    cluster_text: &'a str,
}

impl<'a> RunGlyphs<'a> {
    fn new(text: &'a str, run: &'a ShapedRun, detail: &'a Detail, start: Mpt) -> Self {
        Self {
            text,
            run,
            rooms: &detail.rooms,
            next: 0,
            start,
            room: 0,
            units: 0,
            cluster: None,
            cluster_text: "",
        }
    }

    /// The text of the cluster that begins with the glyph `number`
    fn text_of(&self, number: usize, cluster: u32) -> &'a str {
        let range = &self.run.range;
        if range.is_empty() {
            return "\u{AD}";
        }
        let glyphs = &self.run.glyphs;
        let end = if self.run.level % 2 == 1 {
            // The text goes on to the left.
            number.checked_sub(1).and_then(|before| glyphs.get(before))
        } else {
            let rest = glyphs.get(number..).unwrap_or_default();
            rest.iter().find(|glyph| glyph.cluster != cluster)
        };
        let end = end.map_or(range.end, |glyph| glyph.cluster);
        let text = self.text.get(cluster as usize..end as usize);
        text.unwrap_or("")
    }
}

impl<'a> Iterator for RunGlyphs<'a> {
    type Item = PlacedGlyph<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let glyph = self.run.glyphs.get(self.next)?;
        while let Some((&(at, room), rest)) = self.rooms.split_first() {
            if at as usize > self.next {
                break;
            }
            self.room += room;
            self.rooms = rest;
        }
        let first = self.cluster != Some(glyph.cluster);
        if first {
            self.cluster = Some(glyph.cluster);
            self.cluster_text = self.text_of(self.next, glyph.cluster);
        }
        let at_size = |units| scaled(units, self.run.size, self.run.units_per_em);
        let x = at_size(self.units + i64::from(glyph.x_offset));
        let after = self.units + i64::from(glyph.x_advance);
        let placed = PlacedGlyph {
            font: self.run.font,
            size: self.run.size,
            glyph: glyph.glyph,
            x: Length::from_mpt(self.start.saturating_add(x + self.room)),
            y: Length::from_mpt(at_size(glyph.y_offset.into())),
            advance: Length::from_mpt(at_size(after) - at_size(self.units)),
            cluster_text: self.cluster_text,
            first_of_cluster: first,
            missing: glyph.flags.contains(GlyphFlags::MISSING),
        };
        self.units = after;
        self.next += 1;
        Some(placed)
    }
}

/// Makes lines from a paragraph
pub(crate) struct LineBuilder<'a> {
    paragraph: &'a ShapedParagraph,
    session: &'a FontSession,
}

/// The hyphen at the end of a line
pub(crate) struct Hyphen<'a> {
    pub run: ShapedRun,
    pub info: &'a RunInfo,
}

impl Hyphen<'_> {
    pub(crate) fn width(&self) -> Mpt {
        scaled(
            units(&self.run.glyphs),
            self.run.size,
            self.run.units_per_em,
        )
    }

    /// The letter-spacing on both sides
    pub(crate) fn halves(&self) -> (Mpt, Mpt) {
        halves(ClusterKind::Other, &self.info.style)
    }
}

/// A run of the line with what is known about its characters, in their order
struct Piece<'a> {
    run: ShapedRun,
    info: &'a RunInfo,
    clusters: Vec<ClusterInfo>,
}

impl Piece<'_> {
    fn is_backwards(&self) -> bool {
        self.run.level % 2 == 1
    }

    /// The same with other clusters, a part of the present ones, and another level
    fn with(&self, clusters: &[ClusterInfo], range: Range<u32>, level: u8) -> Self {
        let mut clusters = clusters.to_vec();
        let mut glyphs: Vec<ShapedGlyph> = Vec::new();
        let turned = level % 2 != self.run.level % 2;
        let mut take = |cluster: &mut ClusterInfo| {
            let old = cluster.glyphs.start as usize..cluster.glyphs.end as usize;
            let start = glyphs.len() as u32;
            glyphs.extend_from_slice(self.run.glyphs.get(old).unwrap_or_default());
            if turned {
                // A space with a joiner has a glyph for each of them.
                glyphs[start as usize..].reverse();
            }
            cluster.glyphs = start..glyphs.len() as u32;
        };
        if level % 2 == 1 {
            clusters.iter_mut().rev().for_each(&mut take);
        } else {
            clusters.iter_mut().for_each(&mut take);
        }
        Piece {
            run: ShapedRun {
                range,
                level,
                glyphs: glyphs.into(),
                ..self.run.clone()
            },
            info: self.info,
            clusters,
        }
    }
}

impl<'a> LineBuilder<'a> {
    pub(crate) fn new(paragraph: &'a ShapedParagraph, session: &'a FontSession) -> Self {
        Self { paragraph, session }
    }

    /// A hyphen in the style of the character before `offset`: U+2010, or else the
    /// hyphen of the keyboard, from the font of that character if it has one
    pub(crate) fn hyphen(&self, offset: u32) -> Option<Hyphen<'a>> {
        let before = offset.checked_sub(1)?..offset;
        let number = self.paragraph.runs_in(&before).start;
        let run = self.paragraph.runs().get(number)?;
        let info = self.paragraph.info(number)?;
        let (font, glyph) = self.session.hyphen(run.font, &info.style);
        let metrics = self.session.fonts().set().metrics(font);
        let text = self.paragraph.text().get(..offset as usize)?;
        let start = if text.ends_with(SOFT_HYPHEN) {
            offset - SOFT_HYPHEN.len_utf8() as u32
        } else {
            offset
        };
        let glyph = ShapedGlyph {
            cluster: start,
            ..glyph
        };
        Some(Hyphen {
            run: ShapedRun {
                kind: RunKind::Text,
                font,
                units_per_em: metrics.units_per_em,
                range: start..offset,
                glyphs: Arc::new([glyph]),
                ..run.clone()
            },
            info,
        })
    }

    /// The end of the text of a line: a soft hyphen makes way for a visible one.
    pub(crate) fn text_end(&self, range: &Range<u32>, hyphen: bool) -> u32 {
        let text = self.paragraph.text();
        let text = text.get(range.start as usize..range.end as usize);
        let text = text.unwrap_or("");
        let kept = if hyphen {
            text.strip_suffix(SOFT_HYPHEN).unwrap_or(text)
        } else {
            text
        };
        range.start + kept.len() as u32
    }

    pub(crate) fn build(&self, range: Range<u32>, end: LineEnd) -> Result<ShapedLine, FontError> {
        let hyphen = match end {
            LineEnd::Plain => None,
            LineEnd::Hyphen => self.hyphen(range.end),
        };
        let range = range.start..self.text_end(&range, hyphen.is_some());
        let mut pieces = Vec::new();
        for number in self.paragraph.runs_in(&range) {
            pieces.extend(self.piece(number, &range)?);
        }
        self.move_spaces_to_the_end(&range, &mut pieces);
        if let Some(hyphen) = hyphen {
            let start = hyphen.run.range.start;
            let mut piece = Piece {
                clusters: vec![ClusterInfo {
                    start,
                    glyphs: 0..1,
                    advance: units(&hyphen.run.glyphs),
                    kind: ClusterKind::Other,
                    safe: true,
                    continues: false,
                }],
                run: hyphen.run,
                info: hyphen.info,
            };
            if let Some(last) = pieces.last() {
                piece.run.level = last.run.level;
            }
            pieces.push(piece);
        }
        Ok(self.order(pieces))
    }

    /// The part of a run that is in the line
    fn piece(&self, number: usize, line: &Range<u32>) -> Result<Option<Piece<'a>>, FontError> {
        let runs = self.paragraph.runs();
        let (Some(run), Some(info)) = (runs.get(number), self.paragraph.info(number)) else {
            return Ok(None);
        };
        let range = run.range.start.max(line.start)..run.range.end.min(line.end);
        let mut run = run.clone();
        let backwards = run.level % 2 == 1;
        let mut clusters = Vec::new();
        if run.kind == RunKind::Object {
            clusters.push(ClusterInfo {
                start: range.start,
                glyphs: 0..0,
                advance: 0,
                kind: ClusterKind::Object,
                safe: true,
                continues: false,
            });
        } else {
            if range != run.range {
                let cut = self.paragraph.cut(self.session, number, range.clone())?;
                let kept = glyphs_in(&run.glyphs, &cut.middle, backwards);
                let mut glyphs = if backwards {
                    [&cut.tail, kept, &cut.head].concat()
                } else {
                    [&cut.head, kept, &cut.tail].concat()
                };
                begin_at(range.start, &mut glyphs);
                run.glyphs = glyphs.into();
            }
            let analyse = &self.paragraph;
            analyse.analyse(range.clone(), &run.glyphs, backwards, &mut clusters);
        }
        run.range = range;
        Ok(Some(Piece {
            run,
            info,
            clusters,
        }))
    }

    /// Spaces and marks of direction at the end of a line have the level of the
    /// paragraph (UAX #9, L1).
    fn move_spaces_to_the_end(&self, line: &Range<u32>, pieces: &mut Vec<Piece<'a>>) {
        let text = self.paragraph.text();
        let part = text.get(line.start as usize..line.end as usize);
        let kept = part.unwrap_or("").trim_end_matches(follows_the_line).len();
        let start = line.start + kept as u32;
        let level = self.paragraph.base_level(line.start);
        let first = pieces.partition_point(|piece| piece.run.range.end <= start);
        if first >= pieces.len() {
            return;
        }
        for piece in pieces.split_off(first) {
            let range = piece.run.range.clone();
            if piece.run.level == level {
                pieces.push(piece);
                continue;
            }
            let split = piece.clusters.partition_point(|c| c.start < start);
            let (words, spaces) = piece.clusters.split_at(split);
            let middle = spaces.first().map_or(range.end, |c| c.start);
            if !words.is_empty() {
                pieces.push(piece.with(words, range.start..middle, piece.run.level));
            }
            if !spaces.is_empty() {
                pieces.push(piece.with(spaces, middle..range.end, level));
            }
        }
    }

    /// Spacing and gaps, then the order from left to right
    fn order(&self, pieces: Vec<Piece<'a>>) -> ShapedLine {
        // Letter-spacing vanishes at the first and the last visible cluster.
        let numbers = |(piece, of): (usize, &Piece<'_>)| {
            let clusters = of.clusters.iter().enumerate();
            let visible = clusters.filter(|(_, cluster)| cluster.kind != ClusterKind::Invisible);
            let mut visible = visible.map(|(cluster, _)| (piece, cluster));
            let first = visible.next()?;
            Some((first, visible.next_back().unwrap_or(first)))
        };
        let first = pieces.iter().enumerate().find_map(numbers);
        let last = pieces.iter().enumerate().rev().find_map(numbers);
        let (first, last) = (first.map(|(first, _)| first), last.map(|(_, last)| last));
        let mut before = None;
        let details: Vec<Arc<Detail>> = pieces
            .iter()
            .enumerate()
            .map(|(number, piece)| {
                let at = |place: Option<(usize, usize)>| {
                    place.filter(|&(n, _)| n == number).map(|(_, c)| c)
                };
                Arc::new(detail(piece, at(first), at(last), &mut before))
            })
            .collect();
        let levels: Vec<Level> = pieces
            .iter()
            .map(|piece| Level::new(piece.run.level).unwrap_or(Level::ltr()))
            .collect();
        let order = BidiInfo::reorder_visual(&levels);
        let get = |&number: &usize| Some((pieces.get(number)?, details.get(number)?));
        let (runs, details) = order
            .iter()
            .filter_map(get)
            .map(|(piece, detail)| (piece.run.clone(), Arc::clone(detail)))
            .unzip();
        ShapedLine {
            text: Arc::clone(self.paragraph.text()),
            runs,
            details,
        }
    }
}

/// `first` and `last` are the clusters at the ends of the line, if they are in this
/// piece. `before` is the kind of the last visible cluster of the line so far.
fn detail(
    piece: &Piece<'_>,
    first: Option<usize>,
    last: Option<usize>,
    before: &mut Option<ClusterKind>,
) -> Detail {
    let run = &piece.run;
    let mut detail = Detail {
        width: scaled(units(&run.glyphs), run.size, run.units_per_em),
        metrics: piece.info.metrics,
        ..Detail::default()
    };
    for (number, cluster) in piece.clusters.iter().enumerate() {
        if cluster.kind == ClusterKind::Invisible {
            continue;
        }
        // Where the text before the cluster ends, and where the text after begins
        let (start, end) = if piece.is_backwards() {
            (cluster.glyphs.end, cluster.glyphs.start)
        } else {
            (cluster.glyphs.start, cluster.glyphs.end)
        };
        let (room_before, room_after) = halves(cluster.kind, &piece.info.style);
        for (dropped, place, room) in [
            (first == Some(number), start, room_before),
            (last == Some(number), end, room_after),
        ] {
            if room != 0 && !dropped {
                detail.rooms.push((place, room));
                detail.width += room;
            }
        }
        match cluster.kind {
            ClusterKind::Space => detail.gaps.push((end, Gap::Space)),
            ClusterKind::Ideograph if *before == Some(ClusterKind::Ideograph) => {
                detail.gaps.push((start, Gap::Ideograph));
            }
            _ => {}
        }
        *before = Some(cluster.kind);
    }
    join_rooms(&mut detail.rooms);
    detail.gaps.sort_by_key(|&(glyph, _)| glyph);
    detail
}

/// Lets the first cluster begin at the start of the text. In a font without a space
/// an invisible character has no glyph, and its text would be lost.
fn begin_at(start: u32, glyphs: &mut [ShapedGlyph]) {
    let first = glyphs.iter().map(|glyph| glyph.cluster).min();
    let all = glyphs.iter_mut();
    all.filter(|glyph| Some(glyph.cluster) == first)
        .for_each(|glyph| glyph.cluster = start);
}
