//! Entries of the catalog that tell a reader how to show the document (ISO 32000-1, tables 28
//! and 150)

use super::object::{PdfDict, PdfValue};
use fop_core::tree::PdfEntryValue;

/// What a value may be, and the first version of PDF that has it
#[derive(Clone, Copy)]
enum Kind {
    Boolean,
    /// One of these names
    Names(&'static [&'static str]),
    /// An integer in this range
    Integer(i64, i64),
}

type Version = (u32, u32);

const BOXES: Kind = Kind::Names(&["MediaBox", "CropBox", "BleedBox", "TrimBox", "ArtBox"]);

const PAGE_MODE: Kind = Kind::Names(&[
    "UseNone",
    "UseOutlines",
    "UseThumbs",
    "FullScreen",
    "UseOC",
    "UseAttachments",
]);

const PAGE_LAYOUT: Kind = Kind::Names(&[
    "SinglePage",
    "OneColumn",
    "TwoColumnLeft",
    "TwoColumnRight",
    "TwoPageLeft",
    "TwoPageRight",
]);

/// The viewer preferences
const PREFERENCES: [(&str, Kind, Version); 16] = [
    ("HideToolbar", Kind::Boolean, (1, 0)),
    ("HideMenubar", Kind::Boolean, (1, 0)),
    ("HideWindowUI", Kind::Boolean, (1, 0)),
    ("FitWindow", Kind::Boolean, (1, 0)),
    ("CenterWindow", Kind::Boolean, (1, 0)),
    ("DisplayDocTitle", Kind::Boolean, (1, 4)),
    (
        "NonFullScreenPageMode",
        Kind::Names(&["UseNone", "UseOutlines", "UseThumbs", "UseOC"]),
        (1, 0),
    ),
    ("Direction", Kind::Names(&["L2R", "R2L"]), (1, 3)),
    ("ViewArea", BOXES, (1, 4)),
    ("ViewClip", BOXES, (1, 4)),
    ("PrintArea", BOXES, (1, 4)),
    ("PrintClip", BOXES, (1, 4)),
    ("PrintScaling", Kind::Names(&["None", "AppDefault"]), (1, 6)),
    (
        "Duplex",
        Kind::Names(&["Simplex", "DuplexFlipShortEdge", "DuplexFlipLongEdge"]),
        (1, 7),
    ),
    ("PickTrayByPDFSize", Kind::Boolean, (1, 7)),
    ("NumCopies", Kind::Integer(2, 5), (1, 7)),
];

/// How a reader shows the document when it opens it
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewerSettings {
    page_mode: Option<String>,
    page_layout: Option<String>,
    preferences: PdfDict,
    version: Version,
}

/// Checks a value, and gives it with the version it needs.
fn checked(kind: Kind, value: &PdfEntryValue) -> Result<(PdfValue, Version), String> {
    match (kind, value) {
        (Kind::Boolean, PdfEntryValue::Boolean(value)) => Ok(((*value).into(), (1, 0))),
        (Kind::Boolean, _) => Err("it has to be a pdf:boolean".to_string()),
        (Kind::Names(names), PdfEntryValue::Name(name)) if names.contains(&name.as_str()) => {
            let version = match name.as_str() {
                "UseOC" | "TwoPageLeft" | "TwoPageRight" => (1, 5),
                "UseAttachments" => (1, 6),
                _ => (1, 0),
            };
            Ok((PdfValue::name(name), version))
        }
        (Kind::Names(names), _) => Err(format!(
            "it has to be a pdf:name, one of {}",
            names.join(", ")
        )),
        (Kind::Integer(least, most), PdfEntryValue::Number(number))
            if number.fract() == 0.0 && (least as f64..=most as f64).contains(number) =>
        {
            Ok(((*number as i64).into(), (1, 0)))
        }
        (Kind::Integer(least, most), _) => {
            Err(format!("it has to be a pdf:number from {least} to {most}"))
        }
    }
}

impl ViewerSettings {
    /// Sets `PageMode` or `PageLayout`, such as `UseThumbs` or `TwoColumnRight`.
    ///
    /// # Errors
    ///
    /// Fails with a reason if there is no such entry, or if it cannot have this value.
    pub fn set(&mut self, key: &str, value: &PdfEntryValue) -> Result<(), String> {
        let (target, kind) = match key {
            "PageMode" => (&mut self.page_mode, PAGE_MODE),
            "PageLayout" => (&mut self.page_layout, PAGE_LAYOUT),
            _ => return Err("this entry is not supported".to_string()),
        };
        let (value, version) = checked(kind, value)?;
        *target = value.as_name().map(str::to_string);
        self.version = self.version.max(version);
        Ok(())
    }

    /// Sets an entry of the viewer preferences, such as `DisplayDocTitle`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::set`]
    pub fn set_preference(&mut self, key: &str, value: &PdfEntryValue) -> Result<(), String> {
        let known = PREFERENCES.iter().find(|(name, ..)| *name == key);
        let Some(&(_, kind, version)) = known else {
            return Err("there is no such viewer preference".to_string());
        };
        let (value, of_value) = checked(kind, value)?;
        self.preferences.insert(key, value);
        self.version = self.version.max(version).max(of_value);
        Ok(())
    }

    /// Lets readers show the title in place of the name of the file, unless the document says
    /// something else about it.
    pub(super) fn show_title(&mut self) {
        if self.preferences.get("DisplayDocTitle").is_none() {
            self.preferences.insert("DisplayDocTitle", true);
        }
    }

    /// Whether readers show the title
    pub(super) fn shows_title(&self) -> bool {
        self.preferences.get("DisplayDocTitle") == Some(&PdfValue::Boolean(true))
    }

    /// The first version of PDF that has everything that is set
    pub(super) fn required_version(&self) -> Version {
        self.version
    }

    /// Adds the entries to the catalog.
    pub(super) fn describe(&self, catalog: &mut PdfDict) {
        for (key, value) in [
            ("PageMode", &self.page_mode),
            ("PageLayout", &self.page_layout),
        ] {
            if let Some(value) = value {
                catalog.insert(key, PdfValue::name(value));
            }
        }
        if !self.preferences.is_empty() {
            catalog.insert("ViewerPreferences", self.preferences.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(name: &str) -> PdfEntryValue {
        PdfEntryValue::Name(name.to_string())
    }

    #[test]
    fn values_are_those_of_the_standard() {
        let mut settings = ViewerSettings::default();
        settings
            .set("PageMode", &name("UseThumbs"))
            .expect("test: known");
        settings
            .set("PageLayout", &name("TwoColumnRight"))
            .expect("test: known");
        settings
            .set_preference("DisplayDocTitle", &PdfEntryValue::Boolean(true))
            .expect("test: known");
        assert_eq!(settings.required_version(), (1, 4));
        settings
            .set_preference("NumCopies", &PdfEntryValue::Number(3.0))
            .expect("test: known");
        assert_eq!(settings.required_version(), (1, 7));
        let mut catalog = PdfDict::new();
        settings.describe(&mut catalog);
        assert_eq!(catalog.get("PageMode"), Some(&PdfValue::name("UseThumbs")));
        assert_eq!(
            catalog.get("PageLayout"),
            Some(&PdfValue::name("TwoColumnRight"))
        );
        let preferences = catalog.get("ViewerPreferences").and_then(PdfValue::as_dict);
        let preferences = preferences.expect("test: dictionary");
        assert_eq!(preferences.get("DisplayDocTitle"), Some(&true.into()));
        assert_eq!(preferences.get("NumCopies"), Some(&3.into()));
    }

    #[test]
    fn anything_else_is_refused_with_a_reason() {
        let mut settings = ViewerSettings::default();
        let before = settings.clone();
        for (result, reason) in [
            (settings.set("PageMode", &name("Everything")), "UseOutlines"),
            (settings.set("AA", &name("x")), "not supported"),
            (
                settings.set_preference("HideToolbar", &name("true")),
                "pdf:boolean",
            ),
            (
                settings.set_preference("NumCopies", &PdfEntryValue::Number(6.0)),
                "2 to 5",
            ),
            (
                settings.set_preference("NumCopies", &PdfEntryValue::Number(2.5)),
                "2 to 5",
            ),
            (
                settings.set_preference("Toolbar", &PdfEntryValue::Boolean(true)),
                "no such",
            ),
        ] {
            assert!(
                result.expect_err("test: wrong").contains(reason),
                "{reason}"
            );
        }
        assert_eq!(settings, before);
    }
}
