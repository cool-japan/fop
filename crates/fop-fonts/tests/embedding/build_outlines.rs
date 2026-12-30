//! Tables with outlines made by the test
//!
//! Written from the OpenType specification 1.9.1 and from Adobe's Technical Notes
//! 5176 (CFF) and 5177 (Type 2 charstrings).

/// A dictionary for font units, glyphs of one font dictionary and its subroutines
#[derive(Clone, Default)]
pub struct Private {
    /// Entries before the one for the subroutines
    pub entries: Vec<u8>,
    pub subroutines: Vec<Vec<u8>>,
}

/// Describes a CFF program.
#[derive(Clone)]
pub struct Cff {
    pub glyphs: Vec<Vec<u8>>,
    pub global: Vec<Vec<u8>>,
    pub private: Vec<Private>,
    /// Font dictionary and CID of each glyph; `None` for a program without CIDs
    pub cids: Option<Vec<(u8, u16)>>,
    /// More entries for the top dictionary
    pub top: Vec<u8>,
}

impl Cff {
    pub fn new(glyphs: Vec<Vec<u8>>) -> Self {
        Self {
            glyphs,
            global: Vec::new(),
            private: vec![Private::default()],
            cids: None,
            top: Vec::new(),
        }
    }

    pub fn build(&self) -> Vec<u8> {
        // All offsets take five bytes, so the length does not depend on them.
        let (first, _) = self.with_offsets([0; 5]);
        let (program, offsets) = self.with_offsets([0; 5].map(|_: i32| first.len() as i32));
        assert_eq!(program.len(), first.len());
        self.with_offsets(offsets).0
    }

    fn with_offsets(
        &self,
        [charset, glyphs, array, select, private]: [i32; 5],
    ) -> (Vec<u8>, [i32; 5]) {
        let mut top = Vec::new();
        if self.cids.is_some() {
            // Registry and ordering are the strings 391 and 392.
            top.extend([integer(391), integer(392), integer(0), vec![12, 30]].concat());
        }
        top.extend(&self.top);
        for (value, operator) in [(charset, vec![15]), (glyphs, vec![17])] {
            top.extend(integer(value));
            top.extend(operator);
        }
        if self.cids.is_some() {
            for (value, operator) in [(array, 36), (select, 37)] {
                top.extend(integer(value));
                top.extend([12, operator]);
            }
        } else {
            let size = self.private_dictionary(0).len() as i32;
            top.extend([integer(size), integer(private), vec![18]].concat());
        }
        let mut file = vec![1, 0, 4, 4];
        file.extend(index(&[b"Test".to_vec()]));
        file.extend(index(&[top]));
        file.extend(index(&[b"Adobe".to_vec(), b"Identity".to_vec()]));
        file.extend(index(&self.global));

        let charset = file.len() as i32;
        file.push(0);
        let mut select = vec![0];
        for glyph in 0..self.glyphs.len() {
            let given = self.cids.as_ref().map(|cids| cids[glyph]);
            let (dictionary, cid) = given.unwrap_or((0, glyph as u16));
            select.push(dictionary);
            if glyph > 0 {
                file.extend(cid.to_be_bytes());
            }
        }
        let glyphs = file.len() as i32;
        file.extend(index(&self.glyphs));
        let private = file.len() as i32;
        let mut dictionaries = Vec::new();
        for number in 0..self.private.len() {
            let dictionary = self.private_dictionary(number);
            let (size, start) = (dictionary.len() as i32, file.len() as i32);
            dictionaries.push([integer(size), integer(start), vec![18]].concat());
            file.extend(dictionary);
            file.extend(index(&self.private[number].subroutines));
        }
        let array = file.len() as i32;
        file.extend(index(&dictionaries));
        let select_at = file.len() as i32;
        file.extend(select);
        (file, [charset, glyphs, array, select_at, private])
    }

    /// The subroutines follow the dictionary.
    fn private_dictionary(&self, number: usize) -> Vec<u8> {
        let mut dictionary = self.private[number].entries.clone();
        let size = dictionary.len() as i32 + 6;
        dictionary.extend(integer(size));
        dictionary.push(19);
        dictionary
    }
}

/// An INDEX with offsets of three bytes
pub fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut list = (items.len() as u16).to_be_bytes().to_vec();
    if items.is_empty() {
        return list;
    }
    list.push(3);
    let mut offset = 1;
    for length in std::iter::once(0).chain(items.iter().map(Vec::len)) {
        offset += length;
        list.extend(&(offset as u32).to_be_bytes()[1..]);
    }
    list.extend(items.concat());
    list
}

/// An integer of a dictionary in five bytes
pub fn integer(value: i32) -> Vec<u8> {
    let mut bytes = vec![29];
    bytes.extend(value.to_be_bytes());
    bytes
}

/// A charstring: operands, then an operator, and so on
pub fn charstring(steps: &[(&[i16], &[u8])]) -> Vec<u8> {
    let mut code = Vec::new();
    for (operands, operator) in steps {
        for operand in *operands {
            code.push(28);
            code.extend(operand.to_be_bytes());
        }
        code.extend(*operator);
    }
    code
}

/// A CFF2 table without variations; its charstrings have no width and no
/// `endchar`.
pub fn cff2(glyphs: &[Vec<u8>]) -> Vec<u8> {
    let index = |items: &[Vec<u8>]| [vec![0, 0], self::index(items)].concat();
    let glyphs = index(glyphs);
    let top_length = 6 + 7;
    // The header, the top dictionary and an empty list of subroutines
    let glyphs_at = 5 + top_length + 4;
    let mut table = vec![2, 0, 5, 0, top_length as u8];
    table.extend([integer(glyphs_at), vec![17]].concat());
    table.extend([integer(glyphs_at + glyphs.len() as i32), vec![12, 36]].concat());
    table.extend([0; 4]);
    table.extend(glyphs);
    table.extend(index(&[[integer(0), integer(0), vec![18]].concat()]));
    table
}

/// `glyf` and `loca` with long offsets
pub fn glyf(glyphs: &[Vec<u8>]) -> (Vec<u8>, Vec<u8>) {
    let (mut data, mut offsets) = (Vec::new(), vec![0; 4]);
    for glyph in glyphs {
        data.extend(glyph);
        data.resize(data.len().next_multiple_of(4), 0);
        offsets.extend((data.len() as u32).to_be_bytes());
    }
    (data, offsets)
}

/// A rectangle, from the lower left corner clockwise or not, as TrueType allows
/// both
pub fn rectangle(left: i16, bottom: i16, right: i16, top: i16) -> Vec<u8> {
    let (width, height) = (right - left, top - bottom);
    let mut glyph = words(&[1, left, bottom, right, top, 3, 0]);
    glyph.extend([1; 4]); // points on the curve
    glyph.extend(words(&[left, width, 0, -width]));
    glyph.extend(words(&[bottom, 0, height, 0]));
    glyph
}

/// A glyph made of others, each moved by a distance. It starts at x = 50, which is
/// the left side bearing that `FontBuilder` writes; another start would move it.
pub fn composite(parts: &[(u16, i16, i16)]) -> Vec<u8> {
    let mut glyph = words(&[-1, 50, 0, 1000, 1000]);
    for (number, &(part, x, y)) in parts.iter().enumerate() {
        // Words, distances and "more parts"
        let more = if number + 1 < parts.len() { 0x20 } else { 0 };
        glyph.extend(words(&[0x0003 | more, part as i16, x, y]));
    }
    glyph
}

/// `fvar` with the axis "wght" from 400, the default, to 900
pub fn fvar() -> Vec<u8> {
    let mut table = words(&[1, 0, 16, 2, 1, 20, 0, 8]);
    table.extend(b"wght");
    table.extend(words(&[400, 0, 400, 0, 900, 0, 0, 2]));
    table
}

/// `gvar` that moves the four points of each glyph with an outline to the right
/// by 10 units at the end of the only axis
pub fn gvar(has_outline: &[bool]) -> Vec<u8> {
    let count = has_outline.len();
    let mut data = Vec::new();
    let mut offsets = vec![0; 4];
    for &has_outline in has_outline {
        if has_outline {
            // One tuple, its data after 10 bytes; 12 bytes with a peak and its
            // own points at 1.0; all points; 8 changes of x, 8 zeros for y
            data.extend(words(&[1, 10, 11, (0xA000u16) as i16, 0x4000]));
            data.extend([0, 7, 10, 10, 10, 10, 0, 0, 0, 0, 0x87]);
            data.push(0);
        }
        offsets.extend((data.len() as u32).to_be_bytes());
    }
    let start = 20 + offsets.len() as i16;
    let mut table = words(&[1, 0, 1, 0, 0, 20, count as i16, 1, 0, start]);
    table.extend(offsets);
    table.extend(data);
    table
}

fn words(values: &[i16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}
