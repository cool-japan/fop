//! Text in the standard fonts.
//!
//! The fonts name their glyphs, and an encoding vector says which glyph a byte
//! stands for. One vector has 256 places, so there are two of them: the first is
//! WinAnsiEncoding, the second holds the remaining glyphs that Adobe's metrics
//! list for the Latin standard fonts.

/// One of the two vectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Encoding {
    WinAnsi,
    Extended,
}

/// Glyphs of the first vector from code 32.
const WIN_ANSI: &str = "\
space exclam quotedbl numbersign dollar percent ampersand quotesingle \
parenleft parenright asterisk plus comma hyphen period slash \
zero one two three four five six seven eight nine colon semicolon less equal greater question \
at A B C D E F G H I J K L M N O P Q R S T U V W X Y Z \
bracketleft backslash bracketright asciicircum underscore \
grave a b c d e f g h i j k l m n o p q r s t u v w x y z \
braceleft bar braceright asciitilde .notdef \
Euro .notdef quotesinglbase florin quotedblbase ellipsis dagger daggerdbl \
circumflex perthousand Scaron guilsinglleft OE .notdef Zcaron .notdef \
.notdef quoteleft quoteright quotedblleft quotedblright bullet endash emdash \
tilde trademark scaron guilsinglright oe .notdef zcaron Ydieresis \
space exclamdown cent sterling currency yen brokenbar section \
dieresis copyright ordfeminine guillemotleft logicalnot hyphen registered macron \
degree plusminus twosuperior threesuperior acute mu paragraph periodcentered \
cedilla onesuperior ordmasculine guillemotright onequarter onehalf threequarters questiondown \
Agrave Aacute Acircumflex Atilde Adieresis Aring AE Ccedilla \
Egrave Eacute Ecircumflex Edieresis Igrave Iacute Icircumflex Idieresis \
Eth Ntilde Ograve Oacute Ocircumflex Otilde Odieresis multiply \
Oslash Ugrave Uacute Ucircumflex Udieresis Yacute Thorn germandbls \
agrave aacute acircumflex atilde adieresis aring ae ccedilla \
egrave eacute ecircumflex edieresis igrave iacute icircumflex idieresis \
eth ntilde ograve oacute ocircumflex otilde odieresis divide \
oslash ugrave uacute ucircumflex udieresis yacute thorn ydieresis";

/// Characters of the second vector from code 32 and their glyphs.
const EXTENDED: [(char, &str); 107] = [
    ('\u{0102}', "Abreve"),
    ('\u{0103}', "abreve"),
    ('\u{0100}', "Amacron"),
    ('\u{0101}', "amacron"),
    ('\u{0104}', "Aogonek"),
    ('\u{0105}', "aogonek"),
    ('\u{0106}', "Cacute"),
    ('\u{0107}', "cacute"),
    ('\u{010C}', "Ccaron"),
    ('\u{010D}', "ccaron"),
    ('\u{010E}', "Dcaron"),
    ('\u{010F}', "dcaron"),
    ('\u{0110}', "Dcroat"),
    ('\u{0111}', "dcroat"),
    ('\u{0112}', "Emacron"),
    ('\u{0113}', "emacron"),
    ('\u{0116}', "Edotaccent"),
    ('\u{0117}', "edotaccent"),
    ('\u{0118}', "Eogonek"),
    ('\u{0119}', "eogonek"),
    ('\u{011A}', "Ecaron"),
    ('\u{011B}', "ecaron"),
    ('\u{011E}', "Gbreve"),
    ('\u{011F}', "gbreve"),
    ('\u{0122}', "Gcommaaccent"),
    ('\u{0123}', "gcommaaccent"),
    ('\u{012A}', "Imacron"),
    ('\u{012B}', "imacron"),
    ('\u{012E}', "Iogonek"),
    ('\u{012F}', "iogonek"),
    ('\u{0130}', "Idotaccent"),
    ('\u{0131}', "dotlessi"),
    ('\u{0136}', "Kcommaaccent"),
    ('\u{0137}', "kcommaaccent"),
    ('\u{0139}', "Lacute"),
    ('\u{013A}', "lacute"),
    ('\u{013B}', "Lcommaaccent"),
    ('\u{013C}', "lcommaaccent"),
    ('\u{013D}', "Lcaron"),
    ('\u{013E}', "lcaron"),
    ('\u{0141}', "Lslash"),
    ('\u{0142}', "lslash"),
    ('\u{0143}', "Nacute"),
    ('\u{0144}', "nacute"),
    ('\u{0145}', "Ncommaaccent"),
    ('\u{0146}', "ncommaaccent"),
    ('\u{0147}', "Ncaron"),
    ('\u{0148}', "ncaron"),
    ('\u{014C}', "Omacron"),
    ('\u{014D}', "omacron"),
    ('\u{0150}', "Ohungarumlaut"),
    ('\u{0151}', "ohungarumlaut"),
    ('\u{0154}', "Racute"),
    ('\u{0155}', "racute"),
    ('\u{0156}', "Rcommaaccent"),
    ('\u{0157}', "rcommaaccent"),
    ('\u{0158}', "Rcaron"),
    ('\u{0159}', "rcaron"),
    ('\u{015A}', "Sacute"),
    ('\u{015B}', "sacute"),
    ('\u{015E}', "Scedilla"),
    ('\u{015F}', "scedilla"),
    ('\u{0218}', "Scommaaccent"),
    ('\u{0219}', "scommaaccent"),
    ('\u{0162}', "Tcommaaccent"),
    ('\u{0163}', "tcommaaccent"),
    ('\u{021A}', "Tcommaaccent"),
    ('\u{021B}', "tcommaaccent"),
    ('\u{0164}', "Tcaron"),
    ('\u{0165}', "tcaron"),
    ('\u{016A}', "Umacron"),
    ('\u{016B}', "umacron"),
    ('\u{016E}', "Uring"),
    ('\u{016F}', "uring"),
    ('\u{0170}', "Uhungarumlaut"),
    ('\u{0171}', "uhungarumlaut"),
    ('\u{0172}', "Uogonek"),
    ('\u{0173}', "uogonek"),
    ('\u{0179}', "Zacute"),
    ('\u{017A}', "zacute"),
    ('\u{017B}', "Zdotaccent"),
    ('\u{017C}', "zdotaccent"),
    ('\u{02C7}', "caron"),
    ('\u{02D8}', "breve"),
    ('\u{02D9}', "dotaccent"),
    ('\u{02DA}', "ring"),
    ('\u{02DB}', "ogonek"),
    ('\u{02DD}', "hungarumlaut"),
    ('\u{0394}', "Delta"),
    ('\u{2206}', "Delta"),
    ('\u{03BC}', "mu"),
    ('\u{2044}', "fraction"),
    ('\u{2202}', "partialdiff"),
    ('\u{2211}', "summation"),
    ('\u{2212}', "minus"),
    ('\u{221A}', "radical"),
    ('\u{2260}', "notequal"),
    ('\u{2264}', "lessequal"),
    ('\u{2265}', "greaterequal"),
    ('\u{25CA}', "lozenge"),
    ('\u{FB01}', "fi"),
    ('\u{FB02}', "fl"),
    ('\u{2215}', "fraction"),
    ('\u{2219}', "periodcentered"),
    ('\u{02C9}', "macron"),
    ('\u{2010}', "hyphen"),
    ('\u{2011}', "hyphen"),
];

/// Written instead of a character that the fonts do not have.
const REPLACEMENT: u8 = b'?';

impl Encoding {
    /// The name of the vector in the PostScript file.
    pub fn name(self) -> &'static str {
        match self {
            Self::WinAnsi => "FopWinAnsi",
            Self::Extended => "FopExtended",
        }
    }

    /// The glyph names for codes from 32.
    pub fn glyphs(self) -> Vec<&'static str> {
        match self {
            Self::WinAnsi => WIN_ANSI.split_whitespace().collect(),
            Self::Extended => EXTENDED.iter().map(|(_, glyph)| *glyph).collect(),
        }
    }
}

/// What to do with a character.
enum Code {
    Byte(Encoding, u8),
    /// Zero width characters have no glyph and need none.
    Nothing,
    Missing,
}

fn code(c: char) -> Code {
    if let Some(byte) = crate::pdf::win_ansi::encode_char(c) {
        return Code::Byte(Encoding::WinAnsi, byte);
    }
    if let Some(index) = EXTENDED.iter().position(|(known, _)| *known == c) {
        // At most 107 + 32
        return Code::Byte(Encoding::Extended, index as u8 + 32);
    }
    match c {
        '\t' | '\n' | '\r' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => {
            Code::Byte(Encoding::WinAnsi, b' ')
        }
        '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}' => Code::Nothing,
        _ => Code::Missing,
    }
}

/// Text as strings for one encoding vector each.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Encoded {
    pub parts: Vec<(Encoding, Vec<u8>)>,
    /// Characters that were replaced with a question mark
    pub missing: Vec<char>,
}

pub(super) fn encode(text: &str) -> Encoded {
    let mut encoded = Encoded::default();
    for c in text.chars() {
        let (encoding, byte) = match code(c) {
            Code::Byte(encoding, byte) => (encoding, byte),
            Code::Nothing => continue,
            Code::Missing => {
                encoded.missing.push(c);
                (Encoding::WinAnsi, REPLACEMENT)
            }
        };
        match encoded.parts.last_mut() {
            Some((last, bytes)) if *last == encoding => bytes.push(byte),
            _ => encoded.parts.push((encoding, vec![byte])),
        }
    }
    encoded
}

/// Write bytes as a PostScript string of printable ASCII characters, in lines
/// of at most 255 characters as the document structuring conventions demand.
pub(super) fn literal(bytes: &[u8]) -> String {
    const LINE: usize = 200;
    let mut out = String::with_capacity(bytes.len() + 2);
    out.push('(');
    let mut line = 0;
    for &byte in bytes {
        if line >= LINE {
            // Not part of the string
            out.push_str("\\\n");
            line = 0;
        }
        let before = out.len();
        match byte {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(char::from(byte));
            }
            b' '..=b'~' => out.push(char::from(byte)),
            _ => out.push_str(&format!("\\{byte:03o}")),
        }
        line += out.len() - before;
    }
    out.push(')');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The glyph names that a text is shown with.
    fn glyphs(text: &str) -> Vec<&'static str> {
        let encoded = encode(text);
        encoded
            .parts
            .iter()
            .flat_map(|(encoding, bytes)| {
                let names = encoding.glyphs();
                bytes.iter().map(move |b| names[usize::from(*b) - 32])
            })
            .collect()
    }

    #[test]
    fn the_vectors_have_the_right_length() {
        assert_eq!(Encoding::WinAnsi.glyphs().len(), 224);
        assert!(Encoding::Extended.glyphs().len() <= 224);
    }

    #[test]
    fn all_of_winansi_has_the_glyph_of_the_same_character() {
        // Spot checks in every row of ISO 32000-1, D.2
        assert_eq!(
            glyphs("A~\u{A0}'`-"),
            ["A", "asciitilde", "space", "quotesingle", "grave", "hyphen"]
        );
        assert_eq!(
            glyphs("€‚ƒ„…†‡ˆ‰Š‹ŒŽ‘’“”•–—˜™š›œžŸ").join(" "),
            "Euro quotesinglbase florin quotedblbase ellipsis dagger daggerdbl circumflex \
             perthousand Scaron guilsinglleft OE Zcaron quoteleft quoteright quotedblleft \
             quotedblright bullet endash emdash tilde trademark scaron guilsinglright oe \
             zcaron Ydieresis"
        );
        assert_eq!(
            glyphs("¡©®°µ·¿ÀÆÇßàæçéñ÷øüþÿ").join(" "),
            "exclamdown copyright registered degree mu periodcentered questiondown Agrave AE \
             Ccedilla germandbls agrave ae ccedilla eacute ntilde divide oslash udieresis \
             thorn ydieresis"
        );
        // Everything that Latin-1 and WinAnsi can show has a glyph.
        for c in (' '..='~').chain('\u{A0}'..='\u{FF}') {
            assert!(!glyphs(&c.to_string()).contains(&".notdef"), "{c:?}");
        }
    }

    #[test]
    fn central_european_letters_use_the_second_vector() {
        let encoded = encode("Łódź");
        assert!(encoded.missing.is_empty());
        let encodings: Vec<Encoding> = encoded.parts.iter().map(|(e, _)| *e).collect();
        assert_eq!(
            encodings,
            [Encoding::Extended, Encoding::WinAnsi, Encoding::Extended]
        );
        assert_eq!(glyphs("Łódź"), ["Lslash", "oacute", "d", "zacute"]);
        assert_eq!(
            glyphs("−5 ≤ x"),
            ["minus", "five", "space", "lessequal", "space", "x"]
        );
    }

    #[test]
    fn missing_characters_are_named_and_replaced() {
        let encoded = encode("a日b\u{200B}");
        assert_eq!(encoded.missing, ['日']);
        assert_eq!(encoded.parts, [(Encoding::WinAnsi, b"a?b".to_vec())]);
    }

    #[test]
    fn literals_are_ascii_in_short_lines() {
        assert_eq!(literal(b"(a\\b)\xE9"), r"(\(a\\b\)\351)");
        let long = literal(&[0xE9; 1000]);
        assert!(long.is_ascii());
        assert!(long.lines().all(|line| line.len() <= 255));
        assert_eq!(long.replace("\\\n", "").len(), 4002);
    }
}
