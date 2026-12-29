//! Document information: what `/Info` and the XMP packet say, from one source

use fop_types::{FopError, Result};
use std::time::{SystemTime, UNIX_EPOCH};

use super::object::{PdfDict, PdfValue};
use super::types::PdfInfo;
use super::xmp::PacketFields;

/// What this software calls itself in `/Producer` and `/Creator`
pub(crate) const PRODUCER: &str = concat!("COOLJAPAN FOP ", env!("CARGO_PKG_VERSION"));

/// Date and time with the precision it was given in
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PdfDate {
    /// Year, month, day, hour, minute, second
    fields: [u16; 6],
    /// How many of the fields were given (at least 1)
    precision: usize,
    /// Offset from UTC in minutes, `None` when it is unknown
    offset: Option<i16>,
}

impl PdfDate {
    /// Parse `D:YYYYMMDDHHmmSSOHH'mm'` (ISO 32000-1, 7.9.4), where everything after
    /// the year may be missing
    pub fn parse_pdf(text: &str) -> Option<Self> {
        let digits = text.strip_prefix("D:")?;
        let length = digits
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(digits.len());
        let (digits, zone) = digits.split_at(length);
        if !matches!(length, 4 | 6 | 8 | 10 | 12 | 14) {
            return None;
        }
        let mut fields = [digits.get(..4)?.parse().ok()?, 1, 1, 0, 0, 0];
        let mut precision = 1;
        while let Some(field) = digits.get(2 + 2 * precision..4 + 2 * precision) {
            fields[precision] = field.parse().ok()?;
            precision += 1;
        }
        // Both HH'mm' and, since PDF 2.0, HH'mm
        let zone = zone.replacen('\'', ":", 1);
        let zone = zone.strip_suffix(['\'', ':']).unwrap_or(&zone);
        Self::checked(fields, precision, zone)
    }

    /// Parse the ISO 8601 profile of XMP, such as `2026-02-20T12:00:00+09:00`
    pub fn parse_xmp(text: &str) -> Option<Self> {
        let (date, time) = match text.split_once('T') {
            Some((date, time)) => (date, Some(time)),
            None => (text, None),
        };
        let mut fields = [0, 1, 1, 0, 0, 0];
        let mut precision = 0;
        for (index, part) in date.split('-').enumerate() {
            let width = if index == 0 { 4 } else { 2 };
            if index > 2 || part.len() != width || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            fields[index] = part.parse().ok()?;
            precision = index + 1;
        }
        let Some(time) = time else {
            return Self::checked(fields, precision, "");
        };
        if precision != 3 {
            return None;
        }
        let (time, zone) = time.split_at(time.find(['Z', '+', '-']).unwrap_or(time.len()));
        // PDF dates have no fraction of a second.
        let time = time.split_once('.').map_or(time, |(time, _)| time);
        for (index, part) in time.split(':').enumerate() {
            if index > 2 || part.len() != 2 || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            fields[3 + index] = part.parse().ok()?;
            precision = 4 + index;
        }
        (precision >= 5).then(|| Self::checked(fields, precision, zone))?
    }

    fn checked(fields: [u16; 6], precision: usize, zone: &str) -> Option<Self> {
        let [year, month, day, hour, minute, second] = fields;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => return None,
        };
        if day == 0 || day > days || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        let offset = match zone {
            "" => None,
            _ if precision < 4 => return None,
            "Z" | "Z00:00" | "Z00" => Some(0),
            _ => {
                let sign = if zone.starts_with('-') { -1 } else { 1 };
                let zone = zone.strip_prefix(['+', '-'])?;
                let (hours, minutes) = zone.split_once(':').unwrap_or((zone, "00"));
                let two_digits = |text: &str| {
                    (text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit()))
                        .then(|| text.parse::<i16>().ok())
                        .flatten()
                };
                let (hours, minutes) = (two_digits(hours)?, two_digits(minutes)?);
                if hours > 23 || minutes > 59 {
                    return None;
                }
                Some(sign * (hours * 60 + minutes))
            }
        };
        Some(Self {
            fields,
            precision,
            offset,
        })
    }

    /// The time a number of seconds after 1970-01-01, in UTC
    pub fn from_unix(seconds: u64) -> Option<Self> {
        let days = seconds / 86_400;
        let time = seconds % 86_400;
        // Civil date from a day number, in years that begin on 1 March so that the
        // leap day comes last; 719468 days lie between 0000-03-01 and 1970-01-01.
        let days = days + 719_468;
        let era = days / 146_097;
        let day_of_era = days % 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        let year = year_of_era + era * 400 + u64::from(month <= 2);
        if year > 9999 {
            return None;
        }
        let fields = [year, month, day, time / 3600, time / 60 % 60, time % 60];
        Some(Self {
            fields: fields.map(|field| field as u16),
            precision: 6,
            offset: Some(0),
        })
    }

    /// The form of `/CreationDate` and `/ModDate`
    pub fn to_pdf(self) -> String {
        let mut text = format!("D:{:04}", self.fields[0]);
        for field in &self.fields[1..self.precision] {
            text.push_str(&format!("{field:02}"));
        }
        match self.offset {
            None => {}
            Some(0) => text.push('Z'),
            Some(offset) => {
                let sign = if offset < 0 { '-' } else { '+' };
                let offset = offset.unsigned_abs();
                text.push_str(&format!("{sign}{:02}'{:02}'", offset / 60, offset % 60));
            }
        }
        text
    }

    /// The form of `xmp:CreateDate` and `xmp:ModifyDate`
    pub fn to_xmp(self) -> String {
        let [year, month, day, hour, minute, second] = self.fields;
        let mut text = format!("{year:04}");
        if self.precision > 1 {
            text.push_str(&format!("-{month:02}"));
        }
        if self.precision > 2 {
            text.push_str(&format!("-{day:02}"));
        }
        if self.precision > 3 {
            // XMP has no time without minutes.
            text.push_str(&format!("T{hour:02}:{minute:02}"));
            if self.precision > 5 {
                text.push_str(&format!(":{second:02}"));
            }
            match self.offset {
                None => {}
                Some(0) => text.push('Z'),
                Some(offset) => {
                    let sign = if offset < 0 { '-' } else { '+' };
                    let offset = offset.unsigned_abs();
                    text.push_str(&format!("{sign}{:02}:{:02}", offset / 60, offset % 60));
                }
            }
        }
        text
    }

    /// The time that a file is produced at.
    ///
    /// `SOURCE_DATE_EPOCH` takes the place of the clock
    /// (<https://reproducible-builds.org/specs/source-date-epoch/>), whose
    /// specification asks for an error when the value is malformed. `None` where
    /// there is no clock.
    pub fn now() -> Result<Option<Self>> {
        match std::env::var_os("SOURCE_DATE_EPOCH") {
            Some(value) => Self::from_epoch_variable(&value.to_string_lossy()).map(Some),
            None => Ok(Self::from_clock()),
        }
    }

    fn from_time(time: SystemTime) -> Option<Self> {
        let elapsed = time.duration_since(UNIX_EPOCH).ok()?;
        Self::from_unix(elapsed.as_secs())
    }

    fn from_epoch_variable(value: &str) -> Result<Self> {
        Some(value)
            .filter(|value| value.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|value| value.parse().ok())
            .and_then(Self::from_unix)
            .ok_or_else(|| {
                FopError::Generic(format!(
                    "SOURCE_DATE_EPOCH must be a number of seconds since 1970-01-01, \
                     not \"{value}\""
                ))
            })
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    fn from_clock() -> Option<Self> {
        Self::from_time(SystemTime::now())
    }

    /// `SystemTime::now` panics on this target.
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    fn from_clock() -> Option<Self> {
        None
    }
}

/// Whether `SOURCE_DATE_EPOCH` asks for output that can be reproduced
pub(crate) fn reproducible() -> bool {
    std::env::var_os("SOURCE_DATE_EPOCH").is_some()
}

/// The properties that `/Info` and the XMP packet have in common
#[derive(Debug, Clone, Default)]
pub(crate) struct Metadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub created: Option<PdfDate>,
    pub modified: Option<PdfDate>,
    pub trapped: Option<String>,
    pub custom: Vec<(String, String)>,
}

/// The entries of the document information that the standard has (table 317)
pub(crate) const STANDARD_ENTRIES: [&str; 9] = [
    "Title",
    "Author",
    "Subject",
    "Keywords",
    "Creator",
    "Producer",
    "CreationDate",
    "ModDate",
    "Trapped",
];

/// Whether this is a value of `/Trapped`
pub(crate) fn is_trapped(value: &str) -> bool {
    matches!(value, "True" | "False" | "Unknown")
}

impl Metadata {
    /// Combine what the document says with what its XMP packet says.
    ///
    /// Explicit entries win; the packet supplies what they leave out.
    pub fn new(info: &PdfInfo, packet: &PacketFields) -> Result<Self> {
        let pick = |explicit: &Option<String>, packet: &Option<String>| {
            explicit.clone().or_else(|| packet.clone())
        };
        let date = |explicit: &Option<String>, packet: &Option<String>, entry: &str| match explicit
        {
            Some(text) => PdfDate::parse_pdf(text).map(Some).ok_or_else(|| {
                FopError::Generic(format!(
                    "{entry} \"{text}\" is not a PDF date such as D:20260220120000Z \
                         (ISO 32000-1, 7.9.4)"
                ))
            }),
            None => Ok(packet.as_deref().and_then(|text| {
                let date = PdfDate::parse_xmp(text);
                if date.is_none() {
                    log::warn!("PDF: the {entry} \"{text}\" of the XMP packet is not a date");
                }
                date
            })),
        };
        let created = match date(&info.creation_date, &packet.created, "creation date")? {
            Some(created) => Some(created),
            None => match info.produced_at {
                Some(time) => Some(PdfDate::from_time(time).ok_or_else(|| {
                    FopError::Generic(
                        "the time of the conversion is not between the years 1970 and 9999".into(),
                    )
                })?),
                None => PdfDate::now()?,
            },
        };
        Ok(Self {
            title: pick(&info.title, &packet.title),
            author: pick(&info.author, &packet.author),
            subject: pick(&info.subject, &packet.subject),
            keywords: pick(&info.keywords, &packet.keywords),
            creator: pick(&info.creator, &packet.creator_tool)
                .or_else(|| Some(PRODUCER.to_string())),
            producer: Some(
                info.producer
                    .clone()
                    .unwrap_or_else(|| PRODUCER.to_string()),
            ),
            created,
            modified: date(
                &info.modification_date,
                &packet.modified,
                "modification date",
            )?,
            trapped: match &info.trapped {
                Some(value) if !is_trapped(value) => {
                    return Err(FopError::Generic(format!(
                        "the entry Trapped can be True, False or Unknown, not \"{value}\" (ISO \
                         32000-1, table 317)"
                    )))
                }
                Some(value) => Some(value.clone()),
                None => packet.trapped.clone().filter(|value| is_trapped(value)),
            },
            custom: {
                let is_own = |(key, _): &&(String, String)| {
                    !key.is_empty() && !STANDARD_ENTRIES.contains(&key.as_str())
                };
                info.custom.iter().filter(is_own).cloned().collect()
            },
        })
    }

    /// The document information dictionary (14.3.3)
    pub fn to_dict(&self) -> PdfDict {
        let mut dict = PdfDict::new();
        for (key, value) in [
            ("Title", &self.title),
            ("Author", &self.author),
            ("Subject", &self.subject),
            ("Keywords", &self.keywords),
            ("Creator", &self.creator),
            ("Producer", &self.producer),
            ("CreationDate", &self.created.map(PdfDate::to_pdf)),
            ("ModDate", &self.modified.map(PdfDate::to_pdf)),
        ] {
            if let Some(value) = value {
                dict.insert(key, PdfValue::text(value));
            }
        }
        if let Some(value) = &self.trapped {
            dict.insert("Trapped", PdfValue::name(value));
        }
        for (key, value) in &self.custom {
            dict.insert(key, PdfValue::text(value));
        }
        dict
    }
}

/// Whether a text has the syntax of a BCP 47 language tag, which `/Lang` must have
/// (14.9.2)
pub(crate) fn is_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let primary = parts.next().unwrap_or_default();
    (primary.len() <= 8 && !primary.is_empty() && primary.bytes().all(|b| b.is_ascii_alphabetic()))
        && parts.all(|part| {
            (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_become_civil_dates() {
        for (seconds, expected) in [
            (0, "D:19700101000000Z"),
            (951_782_399, "D:20000228235959Z"),
            (951_782_400, "D:20000229000000Z"),
            (1_704_067_200, "D:20240101000000Z"),
            (4_107_542_400, "D:21000301000000Z"),
            (253_402_300_799, "D:99991231235959Z"),
        ] {
            let date = PdfDate::from_unix(seconds).expect("test: in range");
            assert_eq!(date.to_pdf(), expected);
        }
        assert_eq!(PdfDate::from_unix(253_402_300_800), None);
    }

    #[test]
    fn pdf_dates_become_xmp_dates() {
        for (pdf, xmp) in [
            ("D:2026", "2026"),
            ("D:202602", "2026-02"),
            ("D:20260220", "2026-02-20"),
            ("D:2026022012", "2026-02-20T12:00"),
            ("D:202602201234Z", "2026-02-20T12:34Z"),
            ("D:20260220123456", "2026-02-20T12:34:56"),
            ("D:20260220123456+09'00'", "2026-02-20T12:34:56+09:00"),
            ("D:20260220123456-03'30", "2026-02-20T12:34:56-03:30"),
            ("D:20260220123456Z00'00'", "2026-02-20T12:34:56Z"),
        ] {
            let date = PdfDate::parse_pdf(pdf).unwrap_or_else(|| panic!("test: {pdf}"));
            assert_eq!(date.to_xmp(), xmp);
            assert_eq!(
                PdfDate::parse_xmp(xmp).map(PdfDate::to_xmp).as_deref(),
                Some(xmp)
            );
        }
    }

    #[test]
    fn malformed_dates_are_refused() {
        for text in [
            "2026",
            "D:",
            "D:20261",
            "D:20261301",
            "D:20260230",
            "D:20260101250000",
            "D:20260101120000+9",
            "D:20260101Z",
            "D:yesterday",
            "D:20260101120000 ",
        ] {
            assert_eq!(PdfDate::parse_pdf(text), None, "{text}");
        }
        for text in [
            "26-01-01",
            "2026-1-1",
            "2026-01-01T12",
            "2026-01T12:00",
            "now",
        ] {
            assert_eq!(PdfDate::parse_xmp(text), None, "{text}");
        }
        for text in ["", "-1", "1.5", "tomorrow", "99999999999999999999"] {
            if text.is_empty() {
                assert!(PdfDate::from_epoch_variable(text).is_err());
                continue;
            }
            let error = PdfDate::from_epoch_variable(text).expect_err("test: malformed");
            assert!(error.to_string().contains("SOURCE_DATE_EPOCH"));
        }
    }

    #[test]
    fn explicit_entries_win_over_the_packet() {
        let info = PdfInfo {
            title: Some("Explicit".to_string()),
            creation_date: Some("D:20260101000000Z".to_string()),
            ..Default::default()
        };
        let packet = PacketFields {
            title: Some("Packet".to_string()),
            author: Some("Ann".to_string()),
            created: Some("2020-01-01".to_string()),
            ..Default::default()
        };
        let metadata = Metadata::new(&info, &packet).expect("test: valid");
        assert_eq!(metadata.title.as_deref(), Some("Explicit"));
        assert_eq!(metadata.author.as_deref(), Some("Ann"));
        let dict = metadata.to_dict();
        assert_eq!(
            dict.get("CreationDate"),
            Some(&PdfValue::text("D:20260101000000Z"))
        );
        assert_eq!(dict.get("Producer"), Some(&PdfValue::text(PRODUCER)));
        assert_eq!(dict.get("ModDate"), None);
    }

    /// The time of the conversion is the last choice.
    #[test]
    fn the_time_of_the_conversion_is_the_date_of_a_file_without_one() {
        // 20454 days and 3:04:05 after 1970-01-01, which is 2026-01-01
        let seconds = 20_454 * 86_400 + 3 * 3600 + 4 * 60 + 5;
        let mut info = PdfInfo {
            produced_at: Some(UNIX_EPOCH + std::time::Duration::from_millis(seconds * 1000 + 999)),
            ..Default::default()
        };
        let mut packet = PacketFields::default();
        let date = |info: &PdfInfo, packet: &PacketFields| {
            let dict = Metadata::new(info, packet).expect("test: valid").to_dict();
            dict.get("CreationDate").cloned()
        };
        let text = |text| Some(PdfValue::text(text));
        assert_eq!(date(&info, &packet), text("D:20260101030405Z"));
        packet.created = Some("2020-01-01".to_string());
        assert_eq!(date(&info, &packet), text("D:20200101"));
        info.creation_date = Some("D:2019".to_string());
        assert_eq!(date(&info, &packet), text("D:2019"));

        info.produced_at = Some(UNIX_EPOCH - std::time::Duration::from_secs(1));
        assert_eq!(date(&info, &packet), text("D:2019"));
        info.creation_date = None;
        packet.created = None;
        let error = Metadata::new(&info, &packet).expect_err("test: too early");
        assert!(error.to_string().contains("1970"), "{error}");
    }

    #[test]
    fn trapped_is_a_name_and_other_entries_are_texts() {
        let mut info = PdfInfo {
            trapped: Some("False".to_string()),
            custom: vec![
                ("Order".to_string(), "4711".to_string()),
                ("Title".to_string(), "Not this way".to_string()),
            ],
            ..Default::default()
        };
        let packet = PacketFields {
            trapped: Some("True".to_string()),
            ..Default::default()
        };
        let dict = Metadata::new(&info, &packet)
            .expect("test: valid")
            .to_dict();
        assert_eq!(dict.get("Trapped"), Some(&PdfValue::name("False")));
        assert_eq!(dict.get("Order"), Some(&PdfValue::text("4711")));
        assert_eq!(dict.get("Title"), None);
        info.trapped = None;
        let dict = Metadata::new(&info, &packet)
            .expect("test: valid")
            .to_dict();
        assert_eq!(dict.get("Trapped"), Some(&PdfValue::name("True")));
        info.trapped = Some("yes".to_string());
        let error = Metadata::new(&info, &packet).expect_err("test: no such value");
        assert!(error.to_string().contains("not \"yes\""), "{error}");
    }

    #[test]
    fn language_tags() {
        for tag in ["en", "de-CH", "zh-Hant-TW", "x-klingon", "es-419"] {
            assert!(is_language_tag(tag), "{tag}");
        }
        for tag in ["", "en_US", "de-", "e n", "toolonglanguage", "1a", "en)"] {
            assert!(!is_language_tag(tag), "{tag}");
        }
    }
}
