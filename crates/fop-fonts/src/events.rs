//! Names of the events that this crate reports

use fop_context::EventId;

/// None of the font families of the text exists
pub const FAMILY_NOT_FOUND: EventId = EventId::new("fonts.family-not-found");
/// The family has no face with the weight or style of the text
pub const STYLE_SUBSTITUTED: EventId = EventId::new("fonts.style-substituted");
/// No font has a character of the text
pub const GLYPH_MISSING: EventId = EventId::new("fonts.glyph-missing");
/// The outline of a glyph is damaged, so that no document can contain it, or only its
/// colours are, and an image shows the outline
pub const GLYPH_DAMAGED: EventId = EventId::new("fonts.glyph-damaged");
/// Two fonts have the same name, weight and style; the first one is used
pub const DUPLICATE_FACE: EventId = EventId::new("fonts.duplicate-face");
/// A font file is damaged or cannot be read
pub const UNREADABLE: EventId = EventId::new("fonts.unreadable");
/// A font needs too much work to shape a text, which is set without ligatures, kerning and
/// joined letters
pub const NOT_SHAPED: EventId = EventId::new("fonts.not-shaped");
/// The licence of the font does not allow embedding, or its outlines are of a kind
/// that no document can contain (`CFF2`)
pub const EMBEDDING_FORBIDDEN: EventId = EventId::new("fonts.embedding-forbidden");
/// Only the default instance of a variable font is used
pub const VARIABLE_DEFAULT_ONLY: EventId = EventId::new("fonts.variable-default-only");
/// A standard font is drawn with one of the system, although the program that converts the
/// document does not use the fonts of the system
pub const SYSTEM_FONT_USED: EventId = EventId::new("fonts.system-font-used");

#[cfg(test)]
mod tests {
    use super::*;
    use fop_context::apache_key;

    /// `apache_key` knows the names as text only, so a typing error in either place
    /// would show as a missing key here.
    #[test]
    fn keys_of_apache_fop() {
        let keys = [
            FAMILY_NOT_FOUND,
            STYLE_SUBSTITUTED,
            GLYPH_MISSING,
            GLYPH_DAMAGED,
            DUPLICATE_FACE,
            UNREADABLE,
            NOT_SHAPED,
            EMBEDDING_FORBIDDEN,
            VARIABLE_DEFAULT_ONLY,
            SYSTEM_FONT_USED,
        ]
        .map(|id| (id.as_str(), apache_key(id)));
        assert_eq!(
            keys,
            [
                ("fonts.family-not-found", Some("fontSubstituted")),
                ("fonts.style-substituted", Some("fontSubstituted")),
                ("fonts.glyph-missing", Some("glyphNotAvailable")),
                ("fonts.glyph-damaged", None),
                ("fonts.duplicate-face", None),
                ("fonts.unreadable", Some("fontLoadingErrorAtAutoDetection")),
                ("fonts.not-shaped", None),
                ("fonts.embedding-forbidden", None),
                ("fonts.variable-default-only", None),
                ("fonts.system-font-used", None),
            ]
        );
    }
}
