//! Page labels (ISO 32000-1, 12.4.2): what a reader shows as the number of a page
//!
//! They are made from the numbers as they are printed, so prefixes, suffixes and restarted
//! numbers are the same in both places.

use super::object::{PdfDict, PdfValue};

/// A numbering style (table 159)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Decimal,
    Roman {
        capitals: bool,
    },
    Letters {
        capitals: bool,
    },
    /// Only a prefix
    Fixed,
}

impl Style {
    fn name(self) -> Option<&'static str> {
        Some(match self {
            Self::Decimal => "D",
            Self::Roman { capitals: true } => "R",
            Self::Roman { capitals: false } => "r",
            Self::Letters { capitals: true } => "A",
            Self::Letters { capitals: false } => "a",
            Self::Fixed => return None,
        })
    }

    fn write(self, number: u32) -> String {
        match self {
            Self::Decimal => number.to_string(),
            Self::Roman { capitals: false } => roman(number),
            Self::Roman { capitals: true } => roman(number).to_ascii_uppercase(),
            // A to Z, then AA to ZZ: the same letter again and again
            Self::Letters { capitals } => {
                let first = if capitals { b'A' } else { b'a' };
                let (rounds, letter) = ((number - 1) / 26 + 1, ((number - 1) % 26) as u8);
                char::from(first + letter)
                    .to_string()
                    .repeat(rounds as usize)
            }
            Self::Fixed => String::new(),
        }
    }
}

fn roman(mut number: u32) -> String {
    const PARTS: [(u32, &str); 13] = [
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
    let mut text = String::new();
    for (value, letters) in PARTS {
        while number >= value {
            text.push_str(letters);
            number -= value;
        }
    }
    text
}

/// The value of a numeral in small letters, if it is written as [`roman`] writes it
fn roman_value(text: &str) -> Option<u32> {
    let value = |letter| {
        Some(match letter {
            b'i' => 1,
            b'v' => 5,
            b'x' => 10,
            b'l' => 50,
            b'c' => 100,
            b'd' => 500,
            b'm' => 1000,
            _ => return None,
        })
    };
    let values: Option<Vec<i32>> = text.bytes().map(value).collect();
    let values = values?;
    let after = values.iter().skip(1).copied().chain([0]);
    let signed = |(value, next): (&i32, i32)| if *value < next { -value } else { *value };
    let sum: i32 = values.iter().zip(after).map(signed).sum();
    let sum = u32::try_from(sum)
        .ok()
        .filter(|sum| (1..4000).contains(sum))?;
    (roman(sum) == text).then_some(sum)
}

/// A way to read a label
#[derive(Debug, Clone, PartialEq)]
struct Reading {
    style: Style,
    prefix: String,
    /// The number of the first page of the range
    start: u32,
}

impl Reading {
    /// The label of a page of the range, counted from 0
    fn label(&self, page: u32) -> Option<String> {
        let number = self.start.checked_add(page)?;
        Some(format!("{}{}", self.prefix, self.style.write(number)))
    }

    /// All ways to read a label, the most likely one first
    fn all(label: &str) -> Vec<Self> {
        let mut found = Vec::new();
        let mut add = |style: Style, at: usize, start: u32| {
            found.push(Self {
                style,
                prefix: label[..at].to_owned(),
                start,
            });
        };
        let suffix = |fits: fn(char) -> bool| label.trim_end_matches(fits).len();

        let at = suffix(|c| c.is_ascii_digit());
        // A number has no zeros in front; those are a part of the prefix.
        let at = label.len() - label[at..].trim_start_matches('0').len();
        if let Ok(number) = label[at..].parse() {
            add(Style::Decimal, at, number);
        }
        for capitals in [false, true] {
            let at = if capitals {
                suffix(|c| "IVXLCDM".contains(c))
            } else {
                suffix(|c| "ivxlcdm".contains(c))
            };
            // The longest one, for `Div` can end with `iv` as well as with `v`.
            let numeral = (at..label.len()).find_map(|at| {
                let value = roman_value(&label.get(at..)?.to_ascii_lowercase());
                value.map(|value| (at, value))
            });
            if let Some((at, number)) = numeral {
                add(Style::Roman { capitals }, at, number);
            }
        }
        if let Some(last) = label.bytes().last().filter(u8::is_ascii_alphabetic) {
            let at = label.trim_end_matches(char::from(last)).len();
            let rounds = u32::try_from(label.len() - at - 1).unwrap_or(u32::MAX);
            let capitals = last.is_ascii_uppercase();
            let letter = u32::from(last.to_ascii_lowercase() - b'a') + 1;
            let number = rounds.checked_mul(26).and_then(|n| n.checked_add(letter));
            if let Some(number) = number {
                add(Style::Letters { capitals }, at, number);
            }
        }
        add(Style::Fixed, label.len(), 1);
        found
    }

    fn to_dict(&self) -> PdfDict {
        let mut dict = PdfDict::new();
        if let Some(style) = self.style.name() {
            dict.insert("S", PdfValue::name(style));
        }
        if !self.prefix.is_empty() {
            dict.insert("P", PdfValue::text(&self.prefix));
        }
        if self.start != 1 {
            dict.insert("St", i64::from(self.start));
        }
        dict
    }
}

/// The labels of the pages, collected page by page
#[derive(Debug, Default)]
pub(super) struct PageLabels {
    /// The first page and the way to read it, for each range that has ended
    ended: Vec<(u32, Reading)>,
    /// The first page of the last range, and all ways to read all of its labels
    first: u32,
    open: Vec<Reading>,
    count: u32,
}

impl PageLabels {
    /// Adds the label of the next page.
    pub fn add(&mut self, label: &str) {
        let page = self.count - self.first;
        let fits = |reading: &Reading| reading.label(page).as_deref() == Some(label);
        if self.open.iter().any(fits) {
            self.open.retain(fits);
        } else {
            self.end_range();
            self.first = self.count;
            self.open = Reading::all(label);
        }
        self.count = self.count.saturating_add(1);
    }

    fn end_range(&mut self) {
        let open = std::mem::take(&mut self.open);
        if let Some(reading) = open.into_iter().next() {
            self.ended.push((self.first, reading));
        }
    }

    /// The entries of the number tree, or none if the pages are numbered as readers do
    /// without any: 1, 2, 3
    pub fn finish(mut self) -> Vec<(PdfValue, PdfValue)> {
        self.end_range();
        let plain = Reading {
            style: Style::Decimal,
            prefix: String::new(),
            start: 1,
        };
        if matches!(self.ended.as_slice(), [(_, only)] if *only == plain) {
            return Vec::new();
        }
        let entry = |(page, reading): &(u32, Reading)| {
            (PdfValue::Integer((*page).into()), reading.to_dict().into())
        };
        self.ended.iter().map(entry).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ranges as page, style, prefix and first number
    fn ranges(labels: &[&str]) -> Vec<(u32, &'static str, String, u32)> {
        let mut collected = PageLabels::default();
        labels.iter().for_each(|label| collected.add(label));
        collected.end_range();
        let ranges = collected.ended.into_iter();
        ranges
            .map(|(page, r)| (page, r.style.name().unwrap_or(""), r.prefix, r.start))
            .collect()
    }

    fn range(
        page: u32,
        style: &'static str,
        prefix: &str,
        start: u32,
    ) -> (u32, &'static str, String, u32) {
        (page, style, prefix.to_string(), start)
    }

    #[test]
    fn numbers_from_one_need_no_labels() {
        let mut labels = PageLabels::default();
        (1..=12).for_each(|n| labels.add(&n.to_string()));
        assert!(labels.finish().is_empty());
        assert!(PageLabels::default().finish().is_empty());
    }

    /// The example of 12.4.2: i to iv, 1 to 3, A-8 and on
    #[test]
    fn the_example_of_the_standard() {
        let labels = ["i", "ii", "iii", "iv", "1", "2", "3", "A-8", "A-9"];
        assert_eq!(
            ranges(&labels),
            [
                range(0, "r", "", 1),
                range(4, "D", "", 1),
                range(7, "D", "A-", 8)
            ]
        );
        let mut collected = PageLabels::default();
        labels.iter().for_each(|label| collected.add(label));
        let entries = collected.finish();
        let dict = |entry: usize| entries[entry].1.as_dict().expect("test: dictionary");
        assert_eq!(entries[2].0, PdfValue::Integer(7));
        assert_eq!(dict(0).get("St"), None);
        assert_eq!(dict(0).get("P"), None);
        assert_eq!(dict(2).get("P"), Some(&PdfValue::text("A-")));
        assert_eq!(dict(2).get("St"), Some(&PdfValue::Integer(8)));
    }

    /// Table 159: after Z comes AA, then BB. XSLT goes on with AB.
    #[test]
    fn letters_after_z() {
        assert_eq!(Style::Letters { capitals: true }.write(28), "BB");
        let labels = ["y", "z", "aa", "ab", "ac"];
        assert_eq!(
            ranges(&labels),
            [range(0, "a", "", 25), range(3, "a", "a", 2)]
        );
        // `h` is no numeral and `i` is one, but both are letters.
        assert_eq!(ranges(&["h", "i", "j"]), [range(0, "a", "", 8)]);
        assert_eq!(ranges(&["C", "CI", "CII"]), [range(0, "R", "", 100)]);
    }

    #[test]
    fn whatever_a_label_is_it_comes_out_again() {
        let labels = [
            "",
            "- 1 -",
            "- 2 -",
            "007",
            "008",
            "0",
            "1",
            "1,999",
            "2,000",
            "一",
            "Div",
            "Dv",
            "mmxx",
            "99999999999",
            "iiii",
            "Teil é",
            "9",
            "10",
            "10",
            "MMMM",
        ];
        let mut found = Vec::new();
        let all = ranges(&labels);
        for (index, (page, ..)) in all.iter().enumerate() {
            let next = all
                .get(index + 1)
                .map_or(labels.len() as u32, |next| next.0);
            let mut collected = PageLabels::default();
            labels.iter().for_each(|label| collected.add(label));
            collected.end_range();
            let reading = &collected.ended[index].1;
            found.extend((0..next - page).filter_map(|page| reading.label(page)));
        }
        assert_eq!(found, labels);
    }

    #[test]
    fn numerals() {
        for (number, text) in [(1994, "mcmxciv"), (49, "xlix"), (3999, "mmmcmxcix")] {
            assert_eq!(roman(number), text);
            assert_eq!(roman_value(text), Some(number));
        }
        for text in ["", "iiii", "vx", "ic", "mmmm"] {
            assert_eq!(roman_value(text), None, "{text}");
        }
    }
}
