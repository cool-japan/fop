//! Page numbers and their formats

use crate::flow::tree::{Visit, Walk};
use fop_core::style::{ForcePageCount, InitialPageNumber, LetterValue, Page};
use fop_core::{FoNodeData, FoTree, NodeId};
use std::sync::Arc;

/// Which numbers the pages of a sequence have, and how many pages there have to be
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Numbering {
    first: u64,
    end: End,
}

/// What `force-page-count` asks for
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Any,
    /// An even or an odd number of pages
    Count {
        odd: bool,
    },
    /// A last page with an even or an odd number
    Number {
        odd: bool,
    },
}

impl Numbering {
    /// The numbers of a page sequence with these properties. `previous` is the last number
    /// of the sequence before it, and `following` the `initial-page-number` of the one
    /// after it.
    #[must_use]
    pub fn new(style: &Page, previous: Option<u64>, following: Option<InitialPageNumber>) -> Self {
        let next = previous.map_or(1, |previous| previous.saturating_add(1));
        let first = match style.initial_page_number {
            InitialPageNumber::Auto => next,
            InitialPageNumber::AutoOdd => next | 1,
            InitialPageNumber::AutoEven => next + next % 2,
            InitialPageNumber::Number(number) => number.into(),
        };
        let end = match style.force_page_count {
            // 7.27.6: the page before one with an odd number has an even one. Whether that
            // is the number before it does not matter.
            ForcePageCount::Auto => match following {
                None | Some(InitialPageNumber::Auto) => End::Any,
                Some(InitialPageNumber::AutoOdd) => End::Number { odd: false },
                Some(InitialPageNumber::AutoEven) => End::Number { odd: true },
                Some(InitialPageNumber::Number(number)) => End::Number {
                    odd: number.is_multiple_of(2),
                },
            },
            ForcePageCount::Even => End::Count { odd: false },
            ForcePageCount::Odd => End::Count { odd: true },
            ForcePageCount::EndOnEven => End::Number { odd: false },
            ForcePageCount::EndOnOdd => End::Number { odd: true },
            ForcePageCount::NoForce => End::Any,
        };
        Self { first, end }
    }

    /// The number of a page, counted from 0 in the sequence
    #[must_use]
    pub fn number(&self, page: u32) -> u64 {
        self.first.saturating_add(page.into())
    }

    /// Whether the number of a page is odd
    #[must_use]
    pub fn is_odd(&self, page: u32) -> bool {
        self.number(page) % 2 == 1
    }

    /// Whether a sequence whose text ends on a page gets another page, which is blank
    #[must_use]
    pub fn adds_page_after(&self, page: u32) -> bool {
        match self.end {
            End::Any => false,
            // There is one page more than its index says.
            End::Count { odd } => page.is_multiple_of(2) != odd,
            End::Number { odd } => self.is_odd(page) != odd,
        }
    }
}

/// How numbers are written (7.26, and 7.7.1 of XSLT 1.0)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumberFormat {
    /// What stands before the number: `fo:folio-prefix` and the start of `format`
    before: String,
    /// What stands after it
    after: String,
    sequence: Sequence,
    /// Whether [`Sequence`] is another one than `format` asks for
    is_replaced: bool,
    /// `grouping-separator` and `grouping-size`, if both are given
    grouping: Option<(char, usize)>,
    /// `initial-page-number`, if it is a number
    first: Option<u32>,
}

impl Default for NumberFormat {
    /// The initial values of all properties
    fn default() -> Self {
        Self::from_style(&Page::default())
    }
}

/// A numbering sequence
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sequence {
    /// Decimal numbers, with the digit zero and the least number of digits
    Decimal { zero: char, digits: usize },
    /// `i`, `ii`, `iii`, `iv`, and the same with capitals
    Roman { capitals: bool },
    /// Letters: `a` to `z`, then `aa`, `ab`
    Letters(Letters),
    /// U+4E00, U+4E8C, U+4E09, and U+5341 for ten
    Ideographs,
}

/// The letters that are used for numbers
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Letters(&'static str);

/// Every alphabet begins with its format token. The orders of kana are those of
/// `hiragana`, `katakana` and their `-iroha` variants in CSS Counter Styles.
const ALPHABETS: [&str; 8] = [
    "abcdefghijklmnopqrstuvwxyz",
    "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
    "αβγδεζηθικλμνξοπρστυφχψω",
    "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩ",
    "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわゐゑをん",
    "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヰヱヲン",
    "いろはにほへとちりぬるをわかよたれそつねならむうゐのおくやまけふこえてあさきゆめみしゑひもせす",
    "イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセス",
];

/// The digits zero of the scripts that have decimal digits of their own
const ZEROS: [char; 20] = [
    '0', '\u{660}', '\u{6F0}', '\u{7C0}', '\u{966}', '\u{9E6}', '\u{A66}', '\u{AE6}', '\u{B66}',
    '\u{BE6}', '\u{C66}', '\u{CE6}', '\u{D66}', '\u{E50}', '\u{ED0}', '\u{F20}', '\u{1040}',
    '\u{17E0}', '\u{1810}', '\u{FF10}',
];

/// Longer format tokens are not taken for numbers.
const MOST_DIGITS: usize = 100;

impl Sequence {
    const ARABIC: Self = Self::Decimal {
        zero: '0',
        digits: 1,
    };

    /// The sequence for a format token; `None` if there is none that begins with it
    fn of(token: &str, letter_value: LetterValue) -> Option<Self> {
        let last = token.chars().next_back()?;
        let zero = ZEROS.into_iter().find(|zero| digit(*zero, 1) == last);
        if let Some(zero) = zero {
            let digits = token.chars().count();
            let is_padded = token.chars().take(digits - 1).all(|c| c == zero);
            return (is_padded && digits <= MOST_DIGITS).then_some(Self::Decimal { zero, digits });
        }
        match token {
            "i" => return Some(Self::Roman { capitals: false }),
            "I" => return Some(Self::Roman { capitals: true }),
            "\u{4E00}" => return Some(Self::Ideographs),
            _ => {}
        }
        // Greek numerals are the traditional sequence that begins with an alpha. For the
        // other letters there is only one.
        if matches!(token, "α" | "Α") && letter_value == LetterValue::Traditional {
            return None;
        }
        let starts =
            |letters: &&str| letters.strip_prefix(token).is_some() && token.chars().count() == 1;
        ALPHABETS
            .into_iter()
            .find(starts)
            .map(|letters| Self::Letters(Letters(letters)))
    }

    fn write(self, number: u64, grouping: Option<(char, usize)>) -> String {
        let written = match self {
            Self::Decimal { zero, digits } => return decimal(number, zero, digits, grouping),
            Self::Roman { capitals } => roman(number, capitals),
            Self::Letters(Letters(letters)) => alphabetic(number, letters),
            Self::Ideographs => Some(ideographic(number)),
        };
        written.unwrap_or_else(|| decimal(number, '0', 1, grouping))
    }
}

impl NumberFormat {
    /// The format for the pages of an `fo:page-sequence`
    #[must_use]
    pub fn new(tree: &FoTree, sequence: NodeId) -> Self {
        let initial = Page::default();
        let style = tree.get(sequence).map_or(&initial, |node| &node.style.page);
        let mut format = Self::from_style(style);
        for child in tree.children(sequence) {
            match tree.get(child).map(|node| &node.data) {
                Some(FoNodeData::FolioPrefix) => {
                    let prefix = text(tree, child);
                    format.before.insert_str(0, prefix.trim_start_matches(' '));
                }
                Some(FoNodeData::FolioSuffix) => {
                    format
                        .after
                        .push_str(text(tree, child).trim_end_matches(' '));
                }
                _ => {}
            }
        }
        format
    }

    fn from_style(style: &Page) -> Self {
        let format = &*style.format;
        // What stands around the first token and after the last one belongs to the number.
        let first = format.find(char::is_alphanumeric).unwrap_or(format.len());
        let rest = &format[first..];
        let end = rest.find(|c: char| !c.is_alphanumeric());
        let token = &rest[..end.unwrap_or(rest.len())];
        // Without a token it is all of both.
        let last = format.rfind(char::is_alphanumeric).unwrap_or(0);
        let after = format[last..].trim_start_matches(char::is_alphanumeric);
        let sequence = Sequence::of(token, style.letter_value);
        Self {
            before: format[..first].to_owned(),
            after: after.to_owned(),
            is_replaced: sequence.is_none() && !token.is_empty(),
            sequence: sequence.unwrap_or(Sequence::ARABIC),
            // One without the other has no effect.
            grouping: style.grouping_separator.zip(
                style
                    .grouping_size
                    .and_then(|size| usize::try_from(size).ok()),
            ),
            first: match style.initial_page_number {
                InitialPageNumber::Number(first) => Some(first),
                _ => None,
            },
        }
    }

    /// The widest number that is likely, for lines that are broken before the number is
    /// known: one of three digits, or of as many as the first page has
    #[must_use]
    pub fn widest(&self) -> String {
        let number = match self.sequence {
            Sequence::Decimal { zero, digits } => {
                let first = self.first.map_or(0, |first| first.to_string().len());
                decimal(0, zero, digits.max(first).max(3), self.grouping)
            }
            Sequence::Roman { capitals: false } => "xxxviii".into(),
            Sequence::Roman { capitals: true } => "XXXVIII".into(),
            Sequence::Letters(Letters(letters)) => match letters.chars().next() {
                Some('a') => "mm".into(),
                Some('A') => "WW".into(),
                first => String::from_iter([first; 3].into_iter().flatten()),
            },
            Sequence::Ideographs => "\u{4E00}".repeat(3),
        };
        format!("{}{number}{}", self.before, self.after)
    }

    /// Whether there is no numbering sequence for the format token, so that the numbers
    /// are arabic
    #[must_use]
    pub fn is_replaced(&self) -> bool {
        self.is_replaced
    }

    /// A number with all that belongs to it
    #[must_use]
    pub fn label(&self, number: u64) -> Arc<str> {
        let number = self.sequence.write(number, self.grouping);
        format!("{}{number}{}", self.before, self.after).into()
    }
}

/// The text of an `fo:folio-prefix` or `fo:folio-suffix`. White space becomes single spaces,
/// as by the initial values of its properties.
fn text(tree: &FoTree, affix: NodeId) -> String {
    let mut text = String::new();
    for step in Walk::inside(tree, affix) {
        if let Visit::Enter(_, node) = step {
            match &node.data {
                FoNodeData::Text(part) => text.push_str(part),
                FoNodeData::Character { character } => text.push(*character),
                _ => {}
            }
        }
    }
    let mut collapsed = String::with_capacity(text.len());
    for c in text.chars() {
        let c = if matches!(c, '\t' | '\r' | '\n') {
            ' '
        } else {
            c
        };
        if c != ' ' || !collapsed.ends_with(' ') {
            collapsed.push(c);
        }
    }
    collapsed
}

/// The first object in an `fo:folio-prefix` or `fo:folio-suffix` that is more than text.
/// It is `affix` itself if this has another style than the page sequence.
#[must_use]
pub fn more_than_text(tree: &FoTree, sequence: NodeId, affix: NodeId) -> Option<NodeId> {
    let around = tree.get(affix)?;
    let (own, given) = (&around.style, &tree.get(sequence)?.style);
    // The other properties do not apply to it, and the parser has reported them.
    if own.font != given.font || own.text != given.text {
        return Some(affix);
    }
    Walk::inside(tree, affix).find_map(|step| match step {
        Visit::Enter(id, node) => {
            let is_text = match &node.data {
                FoNodeData::Text(_) => true,
                FoNodeData::Character { .. } | FoNodeData::Wrapper => node.style == around.style,
                _ => false,
            };
            (!is_text).then_some(id)
        }
        Visit::Leave(..) => None,
    })
}

/// The digit for a value below ten
fn digit(zero: char, value: u32) -> char {
    char::from_u32(u32::from(zero) + value).unwrap_or(zero)
}

fn decimal(number: u64, zero: char, digits: usize, grouping: Option<(char, usize)>) -> String {
    let number = number.to_string();
    let number = "0".repeat(digits.saturating_sub(number.len())) + &number;
    let mut written = String::new();
    for (at, c) in number.chars().enumerate() {
        if let Some((separator, size)) = grouping {
            if at > 0 && (number.len() - at).is_multiple_of(size) {
                written.push(separator);
            }
        }
        written.push(digit(zero, c.to_digit(10).unwrap_or(0)));
    }
    written
}

/// `None` for numbers that roman numerals cannot express
fn roman(mut number: u64, capitals: bool) -> Option<String> {
    const NUMERALS: [(u64, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    if !(1..4000).contains(&number) {
        return None;
    }
    let mut written = String::new();
    for (value, numeral) in NUMERALS {
        while number >= value {
            written.push_str(numeral);
            number -= value;
        }
    }
    Some(if capitals {
        written.to_uppercase()
    } else {
        written
    })
}

/// Numbers whose digits are the letters, without a zero; `None` for zero itself
fn alphabetic(mut number: u64, letters: &str) -> Option<String> {
    let letters: Vec<char> = letters.chars().collect();
    let base = letters.len() as u64;
    let mut written = Vec::new();
    while number > 0 {
        number -= 1;
        written.push(*letters.get((number % base) as usize)?);
        number /= base;
    }
    (!written.is_empty()).then(|| written.iter().rev().collect())
}

/// Japanese numbers: ten and its powers have signs of their own, and a one before them is
/// left out, except before ten thousand and what is above it.
fn ideographic(number: u64) -> String {
    const DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    const UNITS: [&str; 4] = ["", "十", "百", "千"];
    const GROUPS: [&str; 5] = ["", "万", "億", "兆", "京"];
    if number == 0 {
        return DIGITS[0].to_string();
    }
    let mut parts = Vec::new();
    let mut rest = number;
    for group in GROUPS {
        let four = rest % 10_000;
        rest /= 10_000;
        if four == 0 {
            continue;
        }
        let mut part = String::new();
        for (unit, value) in UNITS.into_iter().zip([1, 10, 100, 1000]).rev() {
            let digit = four / value % 10;
            if digit > 1 || digit == 1 && value == 1 {
                part.push(DIGITS[digit as usize]);
            }
            if digit > 0 {
                part.push_str(unit);
            }
        }
        part.push_str(group);
        parts.push(part);
    }
    parts.into_iter().rev().collect()
}
