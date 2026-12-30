//! Fonts of the computer, which the tests find in the same way as the program
//!
//! The directories depend on the system, and so do the fonts in them. Tests that need a certain
//! font take it from the crate `dejavu` or make one.

use fop_fonts::{FontSet, FontSetBuilder};
use std::sync::Arc;

/// All fonts that are installed
#[must_use]
pub fn installed_fonts() -> Arc<FontSet> {
    let fonts = FontSetBuilder::new().system_fonts(true);
    let fonts = fonts.build(&fop_context::Context::default());
    fonts.expect("test: not stopped")
}
