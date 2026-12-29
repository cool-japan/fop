//! Fonts of the computer, which the tests find in the same way as the program
//!
//! The directories depend on the system, and so does the name of a file.

use fop_fonts::{FontSet, FontSetBuilder, LoadedFace, Slant, Stretch};
use std::sync::Arc;

/// All fonts that are installed
#[must_use]
pub fn installed_fonts() -> Arc<FontSet> {
    let fonts = FontSetBuilder::new().system_fonts(true);
    let fonts = fonts.build(&fop_context::Context::default());
    fonts.expect("test: not stopped")
}

/// The upright face of a family with this weight that has a file of its own
#[must_use]
pub fn installed_face(family: &str, weight: u16) -> Option<Arc<LoadedFace>> {
    let fonts = installed_fonts();
    let mut faces = fonts.faces().filter(|(_, face)| {
        face.families.iter().any(|name| **name == *family)
            && (face.weight, face.slant, face.stretch) == (weight, Slant::Normal, Stretch::Normal)
    });
    let is_alone = |face: &Arc<LoadedFace>| !face.data().starts_with(b"ttcf");
    faces.find_map(|(id, _)| fonts.face(id).filter(is_alone))
}

/// The file of DejaVu Sans, which the package `fonts-dejavu-core` has. 400 is normal and 700
/// bold.
#[must_use]
pub fn dejavu_sans(weight: u16) -> Option<Arc<[u8]>> {
    let face = installed_face("DejaVu Sans", weight)?;
    Some(Arc::clone(face.data()))
}
