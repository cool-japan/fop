use fop_types::Resource;

const MIB: u64 = 1024 * 1024;

/// How much a job may use; `None` means no limit
///
/// The defaults suit a person who converts their own documents. A service that
/// takes documents from strangers starts with [`Limits::strict`].
///
/// ```
/// use fop_context::Limits;
///
/// let limits = Limits::strict().with_max_pages(Some(50)).with_max_areas(None);
/// assert_eq!(limits.max_pages, Some(50));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// Size of the document in bytes
    pub max_input_bytes: Option<u64>,
    /// Number of nodes in the formatting object tree
    pub max_nodes: Option<u64>,
    /// Number of elements that may be open at once
    pub max_depth: Option<u64>,
    /// Number of pages
    pub max_pages: Option<u64>,
    /// Number of areas made by layout
    pub max_areas: Option<u64>,
    /// Width times height of a single image
    pub max_image_pixels: Option<u64>,
    /// Size in bytes of a single image, font or other external resource
    pub max_resource_bytes: Option<u64>,
    /// Size of the output in bytes
    pub max_output_bytes: Option<u64>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_input_bytes: None,
            max_nodes: None,
            // The default of `ParseLimits` in fop-core
            max_depth: Some(200),
            max_pages: None,
            max_areas: None,
            max_image_pixels: Some(100_000_000),
            max_resource_bytes: Some(256 * MIB),
            max_output_bytes: None,
        }
    }
}

impl Limits {
    /// Limits for documents from strangers
    ///
    /// The values are estimates, not the result of measurements.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn strict() -> Self {
        Self {
            max_input_bytes: Some(50 * MIB),
            max_nodes: Some(2_000_000),
            max_pages: Some(10_000),
            max_areas: Some(10_000_000),
            max_image_pixels: Some(50_000_000),
            max_resource_bytes: Some(32 * MIB),
            max_output_bytes: Some(512 * MIB),
            ..Self::default()
        }
    }

    /// The greatest amount of a resource, or `None` if it is not limited
    ///
    /// [`Resource::Fonts`] has no limit; fonts are only counted.
    #[must_use = "the result should be used"]
    pub fn maximum(&self, resource: Resource) -> Option<u64> {
        match resource {
            Resource::InputBytes => self.max_input_bytes,
            Resource::Nodes => self.max_nodes,
            Resource::Depth => self.max_depth,
            Resource::Pages => self.max_pages,
            Resource::Areas => self.max_areas,
            Resource::ImagePixels => self.max_image_pixels,
            Resource::ResourceBytes => self.max_resource_bytes,
            Resource::OutputBytes => self.max_output_bytes,
            _ => None,
        }
    }

    /// Set [`Limits::max_input_bytes`]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_max_input_bytes(mut self, maximum: Option<u64>) -> Self {
        self.max_input_bytes = maximum;
        self
    }

    /// Set [`Limits::max_nodes`]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_max_nodes(mut self, maximum: Option<u64>) -> Self {
        self.max_nodes = maximum;
        self
    }

    /// Set [`Limits::max_depth`]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_max_depth(mut self, maximum: Option<u64>) -> Self {
        self.max_depth = maximum;
        self
    }

    /// Set [`Limits::max_pages`]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_max_pages(mut self, maximum: Option<u64>) -> Self {
        self.max_pages = maximum;
        self
    }

    /// Set [`Limits::max_areas`]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_max_areas(mut self, maximum: Option<u64>) -> Self {
        self.max_areas = maximum;
        self
    }

    /// Set [`Limits::max_image_pixels`]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_max_image_pixels(mut self, maximum: Option<u64>) -> Self {
        self.max_image_pixels = maximum;
        self
    }

    /// Set [`Limits::max_resource_bytes`]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_max_resource_bytes(mut self, maximum: Option<u64>) -> Self {
        self.max_resource_bytes = maximum;
        self
    }

    /// Set [`Limits::max_output_bytes`]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_max_output_bytes(mut self, maximum: Option<u64>) -> Self {
        self.max_output_bytes = maximum;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_depth_is_that_of_the_parser() {
        let parser = fop_core::xml::ParseLimits::default().max_element_depth as u64;
        assert_eq!(Limits::default().max_depth, Some(parser));
        assert_eq!(Limits::strict().max_depth, Some(parser));
    }

    #[test]
    fn the_values_are_those_of_the_design() {
        let values = |limits: Limits| {
            [
                limits.max_input_bytes,
                limits.max_nodes,
                limits.max_pages,
                limits.max_areas,
                limits.max_image_pixels,
                limits.max_resource_bytes,
                limits.max_output_bytes,
            ]
        };
        assert_eq!(
            values(Limits::default()),
            [
                None,
                None,
                None,
                None,
                Some(100_000_000),
                Some(268_435_456),
                None
            ]
        );
        assert_eq!(
            values(Limits::strict()),
            [
                52_428_800,
                2_000_000,
                10_000,
                10_000_000,
                50_000_000,
                33_554_432,
                536_870_912
            ]
            .map(Some)
        );
    }

    #[test]
    fn every_setter_sets_the_limit_of_its_resource() {
        let limits = Limits::default()
            .with_max_input_bytes(Some(1))
            .with_max_nodes(Some(2))
            .with_max_depth(Some(3))
            .with_max_pages(Some(4))
            .with_max_areas(Some(5))
            .with_max_image_pixels(Some(6))
            .with_max_resource_bytes(Some(7))
            .with_max_output_bytes(Some(8));
        let maxima = [
            Resource::InputBytes,
            Resource::Nodes,
            Resource::Depth,
            Resource::Pages,
            Resource::Areas,
            Resource::ImagePixels,
            Resource::ResourceBytes,
            Resource::OutputBytes,
        ]
        .map(|resource| limits.maximum(resource));
        assert_eq!(maxima, [1, 2, 3, 4, 5, 6, 7, 8].map(Some));
        assert_eq!(limits.maximum(Resource::Fonts), None);
    }
}
