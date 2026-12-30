//! What layout and renderers share: one set of fonts, and the services of a job
//!
//! ```
//! use fop_context::Context;
//! use fop_core::FoTreeBuilder;
//! use fop_fonts::{FontPolicy, FontSetBuilder, StandardFonts};
//! use fop_render::{Engine, PdfRenderer};
//!
//! # fn main() -> fop_types::Result<()> {
//! # let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
//! #   <fo:layout-master-set>
//! #     <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
//! #   </fo:layout-master-set>
//! #   <fo:page-sequence master-reference="page">
//! #     <fo:flow flow-name="xsl-region-body"><fo:block>Hello</fo:block></fo:flow>
//! #   </fo:page-sequence>
//! # </fo:root>"#;
//! // Once for the program; add files, directories or the fonts of the system here
//! let fonts = FontSetBuilder::new().build(&Context::default())?;
//! let engine = Engine::new(fonts);
//!
//! // For each document
//! let policy = FontPolicy {
//!     need_embedding: true,
//!     standard_fonts: StandardFonts::ByName,
//! };
//! let conversion = engine.conversion(Context::default(), policy);
//! let fo = FoTreeBuilder::new().parse_str(document)?;
//! let pdf = PdfRenderer::for_conversion(&conversion).convert(&fo)?;
//! assert!(pdf.starts_with(b"%PDF-"));
//! # Ok(())
//! # }
//! ```

use fop_context::{Context, ContextBuilder, Limits};
use fop_core::{FoTree, NodeId};
use fop_fonts::{FontPolicy, FontSession, FontSet, StandardFonts};
use fop_layout::area::PageSink;
use fop_layout::hyphenation::{Hyphenator, PatternFiles};
use fop_layout::{DocumentLayout, Services};
use fop_resources::{
    uri_specification, ImageStore, ImageStoreOptions, PolicyResolver, ResourceData, ResourceError,
    ResourceKind, ResourceRequest, ResourceResolver, Uri,
};
use fop_types::{FopError, Resource, Result};
use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};

/// What lives longer than a job: fonts, access to files, and default limits
///
/// It is shared between threads. Each document is a [`Conversion`].
pub struct Engine {
    fonts: RwLock<Arc<FontSet>>,
    resolver: Arc<dyn ResourceResolver>,
    limits: Limits,
    images: ImageStoreOptions,
    patterns: Arc<PatternFiles>,
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine")
            .field("faces", &self.fonts().faces().len())
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl Default for Engine {
    /// An engine with the standard 14 fonts only
    fn default() -> Self {
        Self::new(FontSet::standard_only())
    }
}

impl Engine {
    /// An engine with these fonts. It loads no files that a document names, apart
    /// from data in the document itself, until it gets a resolver.
    #[must_use = "the result should be used"]
    pub fn new(fonts: Arc<FontSet>) -> Self {
        Self {
            fonts: RwLock::new(fonts),
            resolver: Arc::new(PolicyResolver::default()),
            limits: Limits::default(),
            images: ImageStoreOptions::default(),
            patterns: Arc::default(),
        }
    }

    /// Sets what loads the files that documents name.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_resolver(mut self, resolver: Arc<dyn ResourceResolver>) -> Self {
        self.resolver = resolver;
        self
    }

    /// Sets the limits of [`Self::context`].
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets how images are kept, and the resolution of those that have none.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_image_options(mut self, options: ImageStoreOptions) -> Self {
        self.images = options;
        self
    }

    /// Sets files with patterns for hyphenation. The resolver loads them, and its policy
    /// counts for them as for the files that a document names.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_patterns(mut self, patterns: PatternFiles) -> Self {
        self.patterns = Arc::new(patterns);
        self
    }

    /// The fonts for the next job
    #[must_use = "the result should be used"]
    pub fn fonts(&self) -> Arc<FontSet> {
        // Exchanging the pointer cannot be left half done.
        let fonts = self.fonts.read().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(&fonts)
    }

    /// Uses other fonts for later jobs. Those that are running keep theirs.
    pub fn reload_fonts(&self, fonts: Arc<FontSet>) {
        *self.fonts.write().unwrap_or_else(PoisonError::into_inner) = fonts;
    }

    /// Starts the context of a job with the limits of this engine.
    pub fn context(&self) -> ContextBuilder {
        Context::builder().limits(self.limits.clone())
    }

    /// The services for one document in one format
    #[must_use = "the result should be used"]
    pub fn conversion(&self, ctx: Context, policy: FontPolicy) -> Conversion {
        self.conversion_of(ctx, policy, None)
    }

    /// Like [`Self::conversion`], for a document with this URI or base, to which its
    /// references are relative
    #[must_use = "the result should be used"]
    pub fn conversion_of(&self, ctx: Context, policy: FontPolicy, base: Option<Uri>) -> Conversion {
        self.conversion_with(self.fonts(), ctx, policy, base)
    }

    /// Like [`Self::conversion_of`], with other fonts than those of the engine
    #[must_use = "the result should be used"]
    pub fn conversion_with(
        &self,
        fonts: Arc<FontSet>,
        ctx: Context,
        policy: FontPolicy,
        base: Option<Uri>,
    ) -> Conversion {
        let inner = Inner {
            ctx,
            fonts: FontSession::new(fonts, policy),
            images: ImageStore::new(Arc::clone(&self.resolver), self.images),
            hyphenation: Hyphenator::new(Arc::clone(&self.resolver), Arc::clone(&self.patterns)),
            resolver: Loader(Arc::clone(&self.resolver)),
            base,
        };
        Conversion {
            inner: Arc::new(inner),
            #[cfg(feature = "raster")]
            draws_with_system: false,
        }
    }
}

/// The conversion of one document: its limits and events, fonts and images
///
/// Layout and renderer of a document have to get the same one: the lines of its pages
/// name their fonts by numbers that only this set of fonts knows. Copies share everything,
/// so that each problem is reported once.
#[derive(Clone, Debug)]
pub struct Conversion {
    inner: Arc<Inner>,
    /// Whether a standard font may be drawn with one of the system that is not in `fonts`
    #[cfg(feature = "raster")]
    draws_with_system: bool,
}

#[derive(Debug)]
struct Inner {
    ctx: Context,
    fonts: FontSession,
    images: ImageStore,
    hyphenation: Hyphenator,
    resolver: Loader,
    base: Option<Uri>,
}

/// What loads files
struct Loader(Arc<dyn ResourceResolver>);

impl fmt::Debug for Loader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Loader")
    }
}

impl Conversion {
    /// For a renderer that is used without an engine: the standard fonts, with
    /// problems in the log
    #[must_use]
    pub fn standard() -> Self {
        let policy = FontPolicy {
            need_embedding: true,
            standard_fonts: StandardFonts::ByName,
        };
        Engine::default().conversion(Context::default(), policy)
    }

    /// The same for a renderer that nobody has told which fonts it can use
    #[cfg(feature = "raster")]
    pub(crate) fn drawn_with_system_fonts(mut self) -> Self {
        self.draws_with_system = true;
        self
    }

    #[cfg(feature = "raster")]
    pub(crate) fn draws_with_system_fonts(&self) -> bool {
        self.draws_with_system
    }

    /// Lays out a document and gives each page to `sink` as soon as it is finished.
    ///
    /// The sinks are what the renderers return from `stream`, such as
    /// [`PdfRenderer::stream`](crate::PdfRenderer::stream). They have to be finished
    /// afterwards: until then, the output is not complete.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped or beyond its limits, if a page has no room for its
    /// content, and with the errors of `sink`.
    pub fn lay_out(&self, fo: &FoTree, sink: &mut dyn PageSink) -> Result<()> {
        DocumentLayout::new(fo, self.services()).run(sink)
    }

    /// Like [`Self::lay_out`], with `sink` in a thread of its own: the first pages are
    /// written while the next ones are made. The output is the same, but events of the two
    /// can come in another order.
    ///
    /// # Errors
    ///
    /// Those of [`Self::lay_out`]
    pub fn lay_out_in_two_threads(
        &self,
        fo: &FoTree,
        sink: &mut (dyn PageSink + Send),
    ) -> Result<()> {
        crate::parallel::with_writer(sink, |queue| self.lay_out(fo, queue))
    }

    /// What [`DocumentLayout::new`] takes
    #[must_use = "the result should be used"]
    pub fn services(&self) -> Services<'_> {
        Services {
            ctx: &self.inner.ctx,
            fonts: &self.inner.fonts,
            images: &self.inner.images,
            base: self.inner.base.as_ref(),
            hyphenation: &self.inner.hyphenation,
        }
    }

    /// Loads a file that becomes a part of the output. `src` is a URI with or without
    /// `url(...)`, relative to the `xml:base` around `node`.
    pub(crate) fn load_embedded(
        &self,
        fo: &FoTree,
        node: NodeId,
        src: &str,
    ) -> Result<ResourceData> {
        let failed = |error: ResourceError| FopError::Generic(error.to_string());
        let src = uri_specification(src);
        let base = Uri::base_for(src, self.inner.base.as_ref(), fo.base_uris(node));
        let base = base.map_err(|error| failed(error.into()))?;
        let uri = match &base {
            Some(base) => base.join(src),
            None => Uri::parse(src),
        };
        let uri = uri.map_err(|error| failed(error.into()))?;
        let context = self.context();
        context.charge(Resource::ResourceBytes, 0)?;
        let request = ResourceRequest {
            uri: &uri,
            kind: ResourceKind::EmbeddedFile,
            max_bytes: context.limits().max_resource_bytes.unwrap_or(u64::MAX),
        };
        let data = self.inner.resolver.0.resolve(&request).map_err(failed)?;
        context.charge(Resource::ResourceBytes, data.bytes.len() as u64)?;
        Ok(data)
    }

    /// Limits, cancellation and events
    #[must_use = "the result should be used"]
    pub fn context(&self) -> &Context {
        &self.inner.ctx
    }
}

// An engine serves several threads, and pages are painted in parallel.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Engine>();
    shared::<Conversion>();
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_engine_without_a_resolver_loads_what_is_in_the_document() {
        let conversion = Conversion::standard();
        let Services { ctx, images, .. } = conversion.services();
        let data = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNoAAAAggCBd81ytgAAAABJRU5ErkJggg==";
        assert!(images.load(ctx, None, data).is_ok());
        assert!(images.load(ctx, None, "file:///logo.png").is_err());
    }
}
