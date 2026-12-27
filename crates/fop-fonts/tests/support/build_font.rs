//! Small TrueType fonts made by the test, with known widths
//!
//! Every glyph is a box. No font file is in the repository, so there is no
//! question of licences, and a test can choose the numbers that it checks.
//! Written from the OpenType specification 1.9.1 alone.

use std::collections::BTreeMap;

/// Font units per em of all fonts made here
pub const UNITS_PER_EM: u16 = 1000;

/// Describes a font; [`FontBuilder::build`] writes the file.
#[derive(Clone)]
pub struct FontBuilder {
    /// Language ID of Windows, name ID, text
    names: Vec<(u16, u16, String)>,
    /// Character and advance. The glyphs are numbered in this order, from 1.
    chars: BTreeMap<char, u16>,
    /// Characters and the advance of the glyph that replaces them, numbered after
    /// the characters
    ligatures: Vec<(Vec<char>, u16)>,
    kerning: BTreeMap<(char, char), i16>,
    weight: u16,
    width_class: u16,
    selection: u16,
    fs_type: u16,
    panose: [u8; 2],
    typo: [i16; 3],
    hhea: [i16; 3],
    symbolic: bool,
    extra: Vec<([u8; 4], Vec<u8>)>,
    without: Vec<[u8; 4]>,
}

const ENGLISH: u16 = 0x0409;
const JAPANESE: u16 = 0x0411;

impl FontBuilder {
    /// A regular font without characters
    pub fn new(family: &str) -> Self {
        Self {
            names: vec![(ENGLISH, 1, family.into()), (ENGLISH, 4, family.into())],
            chars: BTreeMap::new(),
            ligatures: Vec::new(),
            kerning: BTreeMap::new(),
            weight: 400,
            width_class: 5,
            selection: 0,
            fs_type: 0,
            panose: [0, 0],
            typo: [750, -250, 0],
            hhea: [900, -300, 50],
            symbolic: false,
            extra: Vec::new(),
            without: Vec::new(),
        }
    }

    /// Adds a character of this width, or changes its width.
    pub fn char(mut self, c: char, advance: u16) -> Self {
        self.chars.insert(c, advance);
        self
    }

    /// Adds all characters of a text with the same width.
    pub fn chars(mut self, text: &str, advance: u16) -> Self {
        self.chars.extend(text.chars().map(|c| (c, advance)));
        self
    }

    /// Adds a glyph that replaces these characters (feature `liga`).
    pub fn ligature(mut self, text: &str, advance: u16) -> Self {
        self.ligatures.push((text.chars().collect(), advance));
        self
    }

    /// Changes the advance of `left` before `right` (feature `kern`).
    pub fn kern(mut self, left: char, right: char, change: i16) -> Self {
        self.kerning.insert((left, right), change);
        self
    }

    /// Adds a name. 16 is the typographic family, 6 the PostScript name.
    pub fn name(mut self, id: u16, text: &str) -> Self {
        self.names.push((ENGLISH, id, text.into()));
        self
    }

    /// Adds a name in another language, by the number that Windows gives it.
    pub fn name_in(mut self, language: u16, id: u16, text: &str) -> Self {
        self.names.push((language, id, text.into()));
        self
    }

    /// Adds the Japanese name of the family.
    pub fn japanese_family(mut self, text: &str) -> Self {
        self.names.push((JAPANESE, 1, text.into()));
        self
    }

    /// `usWeightClass`
    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    /// `usWidthClass`
    pub fn width_class(mut self, class: u16) -> Self {
        self.width_class = class;
        self
    }

    /// Sets the bit "italic".
    pub fn italic(mut self) -> Self {
        self.selection |= 1;
        self
    }

    /// Sets the bit "oblique".
    pub fn oblique(mut self) -> Self {
        self.selection |= 1 << 9;
        self
    }

    /// Sets the bit `USE_TYPO_METRICS`.
    pub fn use_typo_metrics(mut self) -> Self {
        self.selection |= 1 << 7;
        self
    }

    /// Ascender, descender and line gap of `OS/2`
    pub fn typo_line(mut self, line: [i16; 3]) -> Self {
        self.typo = line;
        self
    }

    /// Ascender, descender and line gap of `hhea`
    pub fn hhea_line(mut self, line: [i16; 3]) -> Self {
        self.hhea = line;
        self
    }

    /// The licence bits
    pub fn fs_type(mut self, bits: u16) -> Self {
        self.fs_type = bits;
        self
    }

    /// Marks the letters as having serifs, or having none, in PANOSE.
    pub fn serifs(mut self, serifs: bool) -> Self {
        self.panose = if serifs { [2, 2] } else { [2, 11] };
        self
    }

    /// Makes a symbol font: the characters are U+F000 to U+F0FF.
    pub fn symbolic(mut self) -> Self {
        self.symbolic = true;
        self
    }

    /// Adds or replaces a table.
    pub fn table(mut self, tag: &[u8; 4], data: Vec<u8>) -> Self {
        self.without.push(*tag);
        self.extra.push((*tag, data));
        self
    }

    /// Leaves a table out.
    pub fn without(mut self, tag: &[u8; 4]) -> Self {
        self.without.push(*tag);
        self
    }

    /// The glyph of a character, as [`FontBuilder::build`] numbers them
    pub fn glyph(&self, c: char) -> u16 {
        let position = self.chars.keys().position(|&known| known == c);
        position.expect("test: the font has the character") as u16 + 1
    }

    /// The glyph of a ligature by the order in which they were added
    pub fn ligature_glyph(&self, number: usize) -> u16 {
        (self.chars.len() + number) as u16 + 1
    }

    /// The file
    pub fn build(&self) -> Vec<u8> {
        sfnt(&self.tables())
    }

    fn tables(&self) -> Vec<([u8; 4], Vec<u8>)> {
        let mut advances = vec![500];
        advances.extend(self.chars.values().copied());
        advances.extend(self.ligatures.iter().map(|&(_, advance)| advance));
        let (glyf, loca) = boxes(&advances);
        let mut tables = vec![
            (*b"OS/2", self.os2()),
            (*b"cmap", self.cmap()),
            (*b"glyf", glyf),
            (*b"head", head()),
            (*b"hhea", self.hhea_table(&advances)),
            (*b"hmtx", be(advances.iter().flat_map(|&a| [a, 50]))),
            (*b"loca", loca),
            (*b"maxp", maxp(advances.len() as u16)),
            (*b"name", self.name_table()),
            (*b"post", post()),
        ];
        if !self.ligatures.is_empty() {
            tables.push((*b"GSUB", self.gsub()));
        }
        if !self.kerning.is_empty() {
            tables.push((*b"GPOS", self.gpos()));
        }
        tables.retain(|(tag, _)| !self.without.contains(tag));
        tables.extend(self.extra.iter().cloned());
        tables.sort_by_key(|&(tag, _)| tag);
        tables
    }

    fn hhea_table(&self, advances: &[u16]) -> Vec<u8> {
        let mut table = vec![0; 36];
        put(&mut table, 0, 1);
        for (i, value) in self.hhea.into_iter().enumerate() {
            put(&mut table, 4 + 2 * i, value as u16);
        }
        put(&mut table, 10, advances.iter().copied().max().unwrap_or(0));
        put(&mut table, 34, advances.len() as u16);
        table
    }

    /// Version 4
    fn os2(&self) -> Vec<u8> {
        let mut table = vec![0; 96];
        for (offset, value) in [
            (0, 4),
            (4, self.weight),
            (6, self.width_class),
            (8, self.fs_type),
            (26, 40),  // yStrikeoutSize
            (28, 300), // yStrikeoutPosition
            (62, self.selection),
            (68, self.typo[0] as u16),
            (70, self.typo[1] as u16),
            (72, self.typo[2] as u16),
            (74, 1000), // usWinAscent
            (76, 400),  // usWinDescent
            (86, 480),  // sxHeight
            (88, 690),  // sCapHeight
        ] {
            put(&mut table, offset, value);
        }
        table[32..34].copy_from_slice(&self.panose);
        table
    }

    /// Format 12 with a group per character
    fn cmap(&self) -> Vec<u8> {
        let encoding = if self.symbolic { 0 } else { 10 };
        let mut table = be([0, 1, 3, encoding, 0, 12, 12, 0]);
        let groups = self.chars.len() as u32;
        for value in [16 + 12 * groups, 0, groups] {
            table.extend(value.to_be_bytes());
        }
        for (glyph, &c) in (1u32..).zip(self.chars.keys()) {
            for value in [u32::from(c), u32::from(c), glyph] {
                table.extend(value.to_be_bytes());
            }
        }
        table
    }

    fn name_table(&self) -> Vec<u8> {
        let mut names = self.names.clone();
        names.sort();
        let mut records = Vec::new();
        let mut strings = Vec::new();
        for (language, id, text) in &names {
            let text = be(text.encode_utf16());
            let (length, offset) = (text.len() as u16, strings.len() as u16);
            records.extend([3, 1, *language, *id, length, offset]);
            strings.extend(text);
        }
        let count = names.len() as u16;
        let mut table = be([0, count, 6 + 12 * count]);
        table.extend(be(records));
        table.extend(strings);
        table
    }

    fn gsub(&self) -> Vec<u8> {
        // Ligatures by their first glyph
        let mut sets: BTreeMap<u16, Vec<Vec<u16>>> = BTreeMap::new();
        for (number, (chars, _)) in self.ligatures.iter().enumerate() {
            let mut ligature = vec![self.ligature_glyph(number), chars.len() as u16];
            ligature.extend(chars[1..].iter().map(|&c| self.glyph(c)));
            sets.entry(self.glyph(chars[0])).or_default().push(ligature);
        }
        let first: Vec<u16> = sets.keys().copied().collect();
        // The longest ligature has to come first.
        let sets: Vec<Vec<u16>> = sets
            .into_values()
            .map(|mut set| {
                set.sort_by_key(|ligature| std::cmp::Reverse(ligature.len()));
                with_offsets(&[], &set)
            })
            .collect();
        layout_table(b"liga", 4, subtable(&[], &first, &sets))
    }

    fn gpos(&self) -> Vec<u8> {
        let mut sets: BTreeMap<u16, Vec<(u16, u16)>> = BTreeMap::new();
        for (&(left, right), &change) in &self.kerning {
            let pair = (self.glyph(right), change as u16);
            sets.entry(self.glyph(left)).or_default().push(pair);
        }
        let first: Vec<u16> = sets.keys().copied().collect();
        let sets: Vec<Vec<u16>> = sets
            .into_values()
            .map(|pairs| {
                let mut set = vec![pairs.len() as u16];
                set.extend(
                    pairs
                        .into_iter()
                        .flat_map(|(glyph, change)| [glyph, change]),
                );
                set
            })
            .collect();
        // Only the advance of the first glyph changes: value formats 4 and 0.
        layout_table(b"kern", 2, subtable(&[4, 0], &first, &sets))
    }
}

/// Fonts in one file; none of the tables are shared.
pub fn collection(fonts: &[FontBuilder]) -> Vec<u8> {
    let mut file = b"ttcf\0\x01\0\0".to_vec();
    file.extend((fonts.len() as u32).to_be_bytes());
    let mut start = file.len() + 4 * fonts.len();
    let mut bodies = Vec::new();
    for font in fonts {
        file.extend((start as u32).to_be_bytes());
        let body = sfnt_at(&font.tables(), start);
        start += body.len();
        bodies.extend(body);
    }
    file.extend(bodies);
    file
}

/// A TrueType file with these tables
pub fn sfnt(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    sfnt_at(tables, 0)
}

fn sfnt_at(tables: &[([u8; 4], Vec<u8>)], start: usize) -> Vec<u8> {
    let count = tables.len() as u16;
    let selector = count.max(1).ilog2() as u16;
    let range = 16 << selector;
    let mut file = 0x0001_0000u32.to_be_bytes().to_vec();
    file.extend(be([count, range, selector, count * 16 - range]));
    let mut offset = start + 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, data) in tables {
        let mut data = data.clone();
        let length = data.len() as u32;
        data.resize(data.len().next_multiple_of(4), 0);
        let sum = data.chunks_exact(4).fold(0u32, |sum, word| {
            sum.wrapping_add(u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
        });
        file.extend(tag);
        for value in [sum, offset as u32, length] {
            file.extend(value.to_be_bytes());
        }
        offset += data.len();
        body.extend(data);
    }
    file.extend(body);
    file
}

fn be(values: impl IntoIterator<Item = u16>) -> Vec<u8> {
    values.into_iter().flat_map(u16::to_be_bytes).collect()
}

fn put(table: &mut [u8], offset: usize, value: u16) {
    table[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
}

fn head() -> Vec<u8> {
    let mut table = vec![0; 54];
    for (offset, value) in [
        (0, 1),
        (12, 0x5F0F),
        (14, 0x3CF5),
        (18, UNITS_PER_EM),
        (36, 0),                // xMin
        (38, (-200i16) as u16), // yMin
        (40, 1000),             // xMax
        (42, 800),              // yMax
        (50, 1),                // long offsets in loca
    ] {
        put(&mut table, offset, value);
    }
    table
}

fn maxp(glyphs: u16) -> Vec<u8> {
    let mut table = vec![0; 32];
    for (offset, value) in [(0, 1), (4, glyphs), (6, 4), (8, 1), (14, 2)] {
        put(&mut table, offset, value);
    }
    table
}

/// Version 3: without names of glyphs. The underline is at -90, 60 thick.
fn post() -> Vec<u8> {
    let mut table = vec![0; 32];
    for (offset, value) in [(0, 3), (8, (-90i16) as u16), (10, 60)] {
        put(&mut table, offset, value);
    }
    table
}

/// A box per glyph: from 50 to 50 before the advance, 0 to 700 high
fn boxes(advances: &[u16]) -> (Vec<u8>, Vec<u8>) {
    let (mut glyf, mut loca) = (Vec::new(), vec![0; 4]);
    for &advance in advances {
        if advance > 100 {
            let width = advance - 100;
            // One contour, the box, the last point, no instructions
            glyf.extend(be([1, 50, 0, width + 50, 700, 3, 0]));
            glyf.extend([1; 4]); // four points on the curve
            glyf.extend(be([50, 0, width, 0])); // changes of x
            glyf.extend(be([0, 700, 0, (-700i16) as u16])); // changes of y
        }
        glyf.resize(glyf.len().next_multiple_of(4), 0);
        loca.extend((glyf.len() as u32).to_be_bytes());
    }
    // An empty table would count as missing.
    glyf.resize(glyf.len().max(4), 0);
    (glyf, loca)
}

/// `header`, the number of parts, their offsets, the parts
fn with_offsets(header: &[u16], parts: &[Vec<u16>]) -> Vec<u16> {
    let mut table = header.to_vec();
    table.push(parts.len() as u16);
    let mut offset = 2 * (table.len() + parts.len()) as u16;
    for part in parts {
        table.push(offset);
        offset += 2 * part.len() as u16;
    }
    table.extend(parts.iter().flatten());
    table
}

/// Format 1 of a lookup for ligatures and pairs: format, coverage, `formats`,
/// then a set for each first glyph
fn subtable(formats: &[u16], first: &[u16], sets: &[Vec<u16>]) -> Vec<u16> {
    let mut header = vec![1, 0];
    header.extend(formats);
    let mut table = with_offsets(&header, sets);
    table[1] = 2 * table.len() as u16;
    table.extend([1, first.len() as u16]);
    table.extend(first);
    table
}

/// `GSUB` or `GPOS` with one lookup in one feature for all scripts
fn layout_table(feature: &[u8; 4], lookup_type: u16, subtable: Vec<u16>) -> Vec<u8> {
    let tag = |tag: &[u8; 4]| {
        [
            u16::from_be_bytes([tag[0], tag[1]]),
            u16::from_be_bytes([tag[2], tag[3]]),
        ]
    };
    let [d, f] = tag(b"DFLT");
    // One script, whose default language has the feature 0
    let scripts = [1, d, f, 8, 4, 0, 0, 0xFFFF, 1, 0];
    let [k, n] = tag(feature);
    let features = [1, k, n, 8, 0, 1, 0];
    let mut lookups = vec![1, 4, lookup_type, 0, 1, 8];
    lookups.extend(subtable);
    let features_at = 10 + 2 * scripts.len() as u16;
    let lookups_at = features_at + 2 * features.len() as u16;
    let mut table = vec![1, 0, 10, features_at, lookups_at];
    table.extend(scripts);
    table.extend(features);
    table.extend(lookups);
    be(table)
}
