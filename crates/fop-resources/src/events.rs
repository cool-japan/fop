//! Names of the events that this crate reports

use fop_context::EventId;

/// The access policy does not allow the resource
pub const DENIED: EventId = EventId::new("resources.denied");
/// The resource does not exist, or its URI is relative and there is no base
pub const NOT_FOUND: EventId = EventId::new("resources.not-found");
/// The resource has more bytes than allowed
pub const TOO_LARGE: EventId = EventId::new("resources.too-large");
/// Nothing can load URIs with this scheme
pub const UNSUPPORTED_SCHEME: EventId = EventId::new("resources.unsupported-scheme");

/// The format of the image is unknown or cannot be decoded
pub const IMAGE_UNSUPPORTED_FORMAT: EventId = EventId::new("images.unsupported-format");
/// The data of the image is damaged
pub const IMAGE_DAMAGED: EventId = EventId::new("images.damaged");
/// The image has more pixels than allowed
pub const IMAGE_TOO_LARGE: EventId = EventId::new("images.too-large");
/// The output cannot show transparency; the image is painted on white
pub const IMAGE_ALPHA_FLATTENED: EventId = EventId::new("images.alpha-flattened");

#[cfg(test)]
mod tests {
    use super::*;
    use fop_context::apache_key;

    /// `apache_key` knows the names as text only, so a typing error in either place
    /// would show as a missing key here.
    #[test]
    fn keys_of_apache_fop() {
        let keys = [
            DENIED,
            NOT_FOUND,
            TOO_LARGE,
            UNSUPPORTED_SCHEME,
            IMAGE_UNSUPPORTED_FORMAT,
            IMAGE_DAMAGED,
            IMAGE_TOO_LARGE,
            IMAGE_ALPHA_FLATTENED,
        ]
        .map(|id| (id.as_str(), apache_key(id)));
        assert_eq!(
            keys,
            [
                ("resources.denied", None),
                ("resources.not-found", None),
                ("resources.too-large", None),
                ("resources.unsupported-scheme", None),
                ("images.unsupported-format", Some("imageError")),
                ("images.damaged", Some("imageError")),
                ("images.too-large", None),
                ("images.alpha-flattened", None),
            ]
        );
    }
}
