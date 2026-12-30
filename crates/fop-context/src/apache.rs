use fop_types::EventId;

/// The key of the event with which Apache FOP reports the same thing
///
/// `None` if Apache FOP has no such event, or if one of the two is much wider
/// than the other. The severities can differ.
///
/// The keys are what `Event.getEventKey()` returns there. They are the methods of
/// `FOValidationEventProducer`, `FontEventProducer` and `ResourceEventProducer`,
/// read in the sources of Apache FOP at commit 4029fff9b470.
///
/// ```
/// use fop_context::{apache_key, EventId};
///
/// let id = EventId::new("fonts.glyph-missing");
/// assert_eq!(apache_key(id), Some("glyphNotAvailable"));
/// ```
#[must_use = "the result should be used"]
pub fn apache_key(id: EventId) -> Option<&'static str> {
    Some(match id.as_str() {
        // FOValidationEventProducer
        "fo.invalid-property-value" => "invalidPropertyValue",
        "fo.unknown-property" => "invalidProperty",
        "fo.unknown-element" | "fo.unsupported-extension-element" => "unknownFormattingObject",
        "fo.unsupported-element" => "unimplementedFeature",
        "fo.duplicate-id" => "idNotUnique",
        "fo.missing-property" => "missingProperty",
        "fo.missing-destination" => "missingLinkDestination",
        // FontEventProducer. FontInfo reports another family and another style
        // of the same family alike.
        "fonts.family-not-found" | "fonts.style-substituted" => "fontSubstituted",
        "fonts.glyph-missing" => "glyphNotAvailable",
        "fonts.unreadable" => "fontLoadingErrorAtAutoDetection",
        // ResourceEventProducer. An unknown format is an ImageException too.
        "images.damaged" | "images.unsupported-format" => "imageError",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_types::DiagnosticCode;

    /// The names of the parser in `apache_key` are text, so a typing error in one
    /// would show as a missing key here.
    #[test]
    fn problems_of_the_parser_that_apache_fop_reports_too() {
        let keys: Vec<_> = DiagnosticCode::ALL
            .iter()
            .filter_map(|code| Some((*code, apache_key(code.event_id())?)))
            .collect();
        assert_eq!(
            keys,
            [
                (DiagnosticCode::InvalidPropertyValue, "invalidPropertyValue"),
                (DiagnosticCode::UnknownProperty, "invalidProperty"),
                (DiagnosticCode::UnknownElement, "unknownFormattingObject"),
                (DiagnosticCode::UnsupportedElement, "unimplementedFeature"),
                (
                    DiagnosticCode::UnsupportedExtensionElement,
                    "unknownFormattingObject"
                ),
                (DiagnosticCode::DuplicateId, "idNotUnique"),
                (DiagnosticCode::MissingProperty, "missingProperty"),
                (DiagnosticCode::MissingDestination, "missingLinkDestination"),
            ]
        );
        assert_eq!(apache_key(EventId::new("layout.keep-broken")), None);
    }
}
