//! The finished index, which does not change during a job

use super::builder::Options;
use super::{normalise, FaceRecord, Origin};
use crate::{FaceId, FontKey, FontMetrics, GenericFamily, LanguageTag, LoadedFace};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

/// The available fonts
///
/// A set never changes, so a [`FontKey`] keeps its meaning. It can serve any
/// number of jobs and threads.
pub struct FontSet {
    faces: Vec<FaceRecord>,
    /// Fonts that the caller added
    own: Names,
    system: Names,
    /// Family names for display, by their normalised form
    display: BTreeMap<Box<str>, Box<str>>,
    options: Options,
}

/// Which fonts to search
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tier {
    /// Those that the caller added
    Own,
    /// Those of the system
    System,
}

/// The faces by normalised name
#[derive(Default)]
struct Names {
    families: HashMap<Box<str>, Vec<FaceId>>,
    full_names: HashMap<Box<str>, Vec<FaceId>>,
}

impl fmt::Debug for FontSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontSet")
            .field("faces", &self.faces.len())
            .field("families", &self.display.len())
            .finish_non_exhaustive()
    }
}

impl FontSet {
    pub(super) fn new(faces: Vec<FaceRecord>, options: Options) -> Self {
        let (mut own, mut system) = (Names::default(), Names::default());
        let mut display = BTreeMap::new();
        for (position, face) in faces.iter().enumerate() {
            let id = FaceId::new(position);
            let names = match face.origin {
                Origin::Explicit | Origin::Directory => &mut own,
                Origin::System => &mut system,
            };
            for (list, index) in [
                (&face.families, &mut names.families),
                (&face.full_names, &mut names.full_names),
            ] {
                for name in list {
                    let ids: &mut Vec<FaceId> = index.entry(normalise(name)).or_default();
                    // Several names of a face can have the same normalised form.
                    if ids.last() != Some(&id) {
                        ids.push(id);
                    }
                }
            }
            for name in &face.families {
                display
                    .entry(normalise(name))
                    .or_insert_with(|| name.clone());
            }
        }
        Self {
            faces,
            own,
            system,
            display,
            options,
        }
    }

    /// A set with the standard 14 fonts only
    #[must_use = "the result should be used"]
    pub fn standard_only() -> Arc<Self> {
        Arc::new(Self::new(Vec::new(), Options::default()))
    }

    /// The names of all families in all languages, sorted without regard to case.
    /// The standard fonts are not among them.
    pub fn families(&self) -> impl Iterator<Item = &str> {
        self.display.values().map(|name| &**name)
    }

    /// The faces in the order of their numbers
    pub fn faces(&self) -> impl ExactSizeIterator<Item = (FaceId, &FaceRecord)> {
        let ids = self.faces.iter().enumerate();
        ids.map(|(position, face)| (FaceId::new(position), face))
    }

    /// What the index knows about a face, or `None` for a key of another set
    #[must_use = "the result should be used"]
    pub fn record(&self, id: FaceId) -> Option<&FaceRecord> {
        self.faces.get(id.position())
    }

    /// Sizes of a font. A file that cannot be read any more has the default ones.
    #[must_use = "the result should be used"]
    pub fn metrics(&self, key: FontKey) -> FontMetrics {
        match key {
            FontKey::Standard(font) => FontMetrics::of_standard(font),
            FontKey::Face(id) => self
                .record(id)
                .map_or_else(FontMetrics::default, FaceRecord::metrics),
        }
    }

    /// The font itself, loaded at the first call. `None` for a key of another set,
    /// and if the file cannot be read any more.
    #[must_use = "the result should be used"]
    pub fn face(&self, key: FaceId) -> Option<Arc<LoadedFace>> {
        self.record(key)?.load()
    }

    /// The faces of a family, or else those with this full name. The second value
    /// tells whether it is the name of the family.
    pub(crate) fn find(&self, tier: Tier, name: &str) -> Option<(&[FaceId], bool)> {
        let names = match tier {
            Tier::Own => &self.own,
            Tier::System => &self.system,
        };
        let family = names.families.get(name).map(|ids| (&ids[..], true));
        family.or_else(|| names.full_names.get(name).map(|ids| (&ids[..], false)))
    }

    /// The family that replaces the one with this normalised name
    pub(crate) fn alias(&self, name: &str) -> Option<&str> {
        let mut aliases = self.options.aliases.iter();
        aliases
            .find(|(family, _)| **family == *name)
            .map(|(_, target)| target.as_str())
    }

    /// The families that the caller set for a generic one
    pub(crate) fn generic(&self, family: GenericFamily) -> impl Iterator<Item = &str> {
        let generics = self.options.generics.iter();
        generics
            .filter(move |(generic, _)| *generic == family)
            .flat_map(|(_, families)| families.iter().map(String::as_str))
    }

    /// The families that the caller set for missing characters; first those for a
    /// language that `matches`, then those for all languages.
    pub(crate) fn fallbacks(
        &self,
        matches: impl Fn(&LanguageTag) -> bool,
    ) -> impl Iterator<Item = &str> {
        let all = &self.options.fallbacks;
        let fitting = all
            .iter()
            .filter(move |(language, _)| language.as_ref().is_some_and(&matches));
        fitting
            .chain(all.iter().filter(|(language, _)| language.is_none()))
            .flat_map(|(_, families)| families.iter().map(String::as_str))
    }
}
