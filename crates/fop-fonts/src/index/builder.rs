//! Collecting fonts from files, bytes and directories

#[cfg(feature = "system-fonts")]
use super::scan::{system_font_dirs, Scanner};
use super::sfnt::FontData;
use super::{normalise, FaceRecord, FontSet, FontSource, Origin};
use crate::events::{DUPLICATE_FACE, UNREADABLE};
use crate::{FontTriplet, GenericFamily, LanguageTag};
use fop_context::{Context, Event, Resource, Severity};
use fop_types::StopReason;
use std::collections::{HashMap, HashSet};
use std::io::Result as IoResult;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Collects the fonts of a [`FontSet`]
///
/// Fonts that are added one by one precede those of directories, and those
/// precede the fonts of the system, in whatever order the methods are called.
#[derive(Debug, Default)]
pub struct FontSetBuilder {
    explicit: Vec<Added>,
    names: Vec<(Arc<[u8]>, String)>,
    #[cfg(feature = "system-fonts")]
    directories: Vec<(PathBuf, bool)>,
    #[cfg(feature = "system-fonts")]
    system: bool,
    options: Options,
}

#[derive(Debug)]
struct Added {
    source: FontSource,
    /// The name and the index of the only face that is wanted
    mapped: Option<(FontTriplet, u32)>,
}

/// Rules for choosing among the fonts
#[derive(Debug, Default)]
pub(super) struct Options {
    /// Normalised name and the family to use instead
    pub(super) aliases: Vec<(Box<str>, String)>,
    pub(super) generics: Vec<(GenericFamily, Vec<String>)>,
    pub(super) fallbacks: Vec<(Option<LanguageTag>, Vec<String>)>,
}

impl FontSetBuilder {
    /// A builder without fonts; the standard 14 are always there
    #[must_use = "this returns a new value without modifying anything"]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds all faces of a font file or a collection.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn add_file(self, path: &Path) -> Self {
        self.add(FontSource::File(path.to_path_buf()), None)
    }

    /// Adds all faces of a font file or a collection that is in memory.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn add_bytes(self, bytes: Arc<[u8]>) -> Self {
        self.add(FontSource::Memory(bytes), None)
    }

    /// Sets the name of a file in memory for events, such as its URI. Without one, it is
    /// known by its position among all fonts.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn name_bytes(mut self, bytes: Arc<[u8]>, name: impl Into<String>) -> Self {
        self.names.push((bytes, name.into()));
        self
    }

    /// Adds one face under a name of the caller's choice, and only under that.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn map_face(self, triplet: FontTriplet, source: FontSource, index: u32) -> Self {
        self.add(source, Some((triplet, index)))
    }

    fn add(mut self, source: FontSource, mapped: Option<(FontTriplet, u32)>) -> Self {
        self.explicit.push(Added { source, mapped });
        self
    }

    /// Adds the files `*.ttf`, `*.otf`, `*.ttc` and `*.otc` of a directory.
    #[cfg(feature = "system-fonts")]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn add_directory(mut self, dir: &Path, recursive: bool) -> Self {
        self.directories.push((dir.to_path_buf(), recursive));
        self
    }

    /// Whether to add the fonts that are installed on this machine; they are not
    /// added unless this is called.
    #[cfg(feature = "system-fonts")]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn system_fonts(mut self, enabled: bool) -> Self {
        self.system = enabled;
        self
    }

    /// Uses the family `target` wherever `family` is asked for. If there is no
    /// `target`, the alias has no effect.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn alias(mut self, family: &str, target: &str) -> Self {
        let alias = (normalise(family), target.to_owned());
        self.options.aliases.push(alias);
        self
    }

    /// Sets the families for a generic one. The first that exists is used; without
    /// any, the standard fonts are.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn generic(mut self, family: GenericFamily, families: Vec<String>) -> Self {
        self.options.generics.push((family, families));
        self
    }

    /// Adds families for characters that the fonts of a text lack. They precede
    /// the built-in list. With a language, such as `ja` or `zh-Hant`, they are for
    /// text in that language only.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn fallback(mut self, language: Option<&str>, families: Vec<String>) -> Self {
        let language = language.and_then(LanguageTag::parse);
        self.options.fallbacks.push((language, families));
        self
    }

    /// Reads the names and styles of all fonts.
    ///
    /// A font that cannot be read is reported as an event and left out.
    ///
    /// # Errors
    ///
    /// Fails only if the job is stopped.
    pub fn build(self, ctx: &Context) -> Result<Arc<FontSet>, StopReason> {
        let mut faces = Faces {
            ctx,
            records: Vec::new(),
            seen: HashSet::new(),
            files: HashMap::new(),
            names: self.names,
        };
        #[cfg(feature = "system-fonts")]
        let mut scanner = Scanner::default();
        for (number, added) in (1..).zip(self.explicit) {
            // The directory of a file that is added as a whole has nothing to add. A
            // mapped face is known by the name of the caller only.
            #[cfg(feature = "system-fonts")]
            if let (FontSource::File(path), None) = (&added.source, &added.mapped) {
                scanner.is_new(path);
            }
            faces.add(added, Origin::Explicit, number)?;
        }
        faces.files.clear();
        #[cfg(feature = "system-fonts")]
        {
            let own = self.directories.into_iter();
            let own = own.map(|(dir, recursive)| (dir, recursive, Origin::Directory));
            let system = system_font_dirs().into_iter().filter(|_| self.system);
            let system = system.map(|dir| (dir, true, Origin::System));
            for (dir, recursive, origin) in own.chain(system) {
                if origin == Origin::Directory && !dir.is_dir() {
                    let source = FontSource::File(dir);
                    faces.unreadable(&source, origin, 0, "there is no such directory")?;
                    continue;
                }
                for path in scanner.files(&dir, recursive, &|| ctx.checkpoint())? {
                    let added = Added {
                        source: FontSource::File(path),
                        mapped: None,
                    };
                    faces.add(added, origin, 0)?;
                }
                for (dir, error) in scanner.unreadable.drain(..) {
                    faces.unreadable(&FontSource::File(dir), origin, 0, &error.to_string())?;
                }
            }
        }
        Ok(Arc::new(FontSet::new(faces.records, self.options)))
    }
}

struct Faces<'a> {
    ctx: &'a Context,
    records: Vec<FaceRecord>,
    /// Family, weight, stretch and slant of the faces that the caller added
    seen: HashSet<(Box<str>, u16, u16, crate::Slant)>,
    /// Files that the caller added; several mapped faces can be in one of them.
    files: HashMap<PathBuf, Arc<FontData>>,
    /// Those of fonts in memory
    names: Vec<(Arc<[u8]>, String)>,
}

impl Faces<'_> {
    /// `number` is for fonts in memory without a name.
    fn add(&mut self, added: Added, origin: Origin, number: usize) -> Result<(), StopReason> {
        self.ctx.checkpoint()?;
        let Added { source, mapped } = added;
        let data = match self.open(&source, origin) {
            Ok(data) => data,
            Err(error) => return self.unreadable(&source, origin, number, &error.to_string()),
        };
        let (records, result) = match mapped {
            None => FaceRecord::read_all(&data, origin, || self.ctx.charge(Resource::Fonts, 1))?,
            Some((name, index)) => {
                self.ctx.charge(Resource::Fonts, 1)?;
                match FaceRecord::read_mapped(&data, index, &name) {
                    Ok(record) => (vec![record], Ok(())),
                    Err(error) => (Vec::new(), Err(error)),
                }
            }
        };
        for record in records {
            if origin != Origin::System {
                self.check_duplicate(&record)?;
            }
            self.records.push(record);
        }
        match result {
            Ok(()) => Ok(()),
            Err(error) => self.unreadable(&source, origin, number, &error.to_string()),
        }
    }

    fn open(&mut self, source: &FontSource, origin: Origin) -> IoResult<Arc<FontData>> {
        let path = match source {
            FontSource::File(path) if origin == Origin::Explicit => path,
            _ => return self.read(source.clone()).map(Arc::new),
        };
        if let Some(data) = self.files.get(path) {
            return Ok(Arc::clone(data));
        }
        let data = Arc::new(self.read(source.clone())?);
        self.files.insert(path.clone(), Arc::clone(&data));
        Ok(data)
    }

    fn read(&self, source: FontSource) -> IoResult<FontData> {
        let maximum = self.ctx.limits().max_resource_bytes;
        let data = FontData::new(source, maximum)?;
        #[cfg(feature = "woff")]
        if data.is_woff()? {
            let bytes = data.complete().map(|bytes| &**bytes).unwrap_or_default();
            if let Some(font) = super::woff::decode(bytes, maximum) {
                return FontData::new(FontSource::Memory(font?.into()), maximum);
            }
        }
        Ok(data)
    }

    fn unreadable(
        &self,
        source: &FontSource,
        origin: Origin,
        number: usize,
        reason: &str,
    ) -> Result<(), StopReason> {
        // The user did not ask for the fonts of the system and cannot mend them.
        let severity = match origin {
            Origin::System => Severity::Info,
            Origin::Explicit | Origin::Directory => Severity::Warning,
        };
        let event = match source {
            FontSource::File(path) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                let message = format!("cannot use the font {}: {reason}", name.display());
                Event::new(UNREADABLE, severity, message)
                    .with_param("path", path.display().to_string())
            }
            FontSource::Memory(bytes) => {
                let mut names = self.names.iter();
                let name = names.find(|(named, _)| Arc::ptr_eq(named, bytes));
                let name =
                    name.map_or_else(|| format!("number {number}"), |(_, name)| name.clone());
                let message = format!("cannot use the font {name}: {reason}");
                Event::new(UNREADABLE, severity, message).with_param("font", name)
            }
        };
        self.ctx.report(event.with_param("reason", reason))
    }

    fn check_duplicate(&mut self, record: &FaceRecord) -> Result<(), StopReason> {
        let (weight, slant) = (record.weight, record.slant);
        let mut duplicate = None;
        for family in &record.families {
            let width = record.stretch.width_class();
            if !self.seen.insert((normalise(family), weight, width, slant)) {
                duplicate = duplicate.or(Some(family));
            }
        }
        let Some(family) = duplicate else {
            return Ok(());
        };
        let face = format!("{family}, weight {weight}, {slant:?}, {:?}", record.stretch);
        let message = format!("two fonts are \"{face}\"; the first one is used");
        self.ctx
            .report(Event::new(DUPLICATE_FACE, Severity::Warning, message).with_param("face", face))
    }
}
