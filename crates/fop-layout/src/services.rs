//! What layout takes from the rest of the program

use crate::hyphenation::Hyphenator;
use fop_context::{Context, Event, Severity};
use fop_core::{FoTree, NodeId};
use fop_fonts::FontSession;
use fop_resources::{
    uri_specification, ImageError, ImageFormat, ImageId, ImageStore, ResourceError, Uri,
};

/// The services of one job: limits and events, fonts and images
///
/// All of it is borrowed, so copies are cheap and any number of threads can have
/// one. What lives longer than a job, the
/// [`FontSet`](fop_fonts::FontSet) and the
/// [`ResourceResolver`](fop_resources::ResourceResolver), is shared by the
/// sessions and stores of all jobs. A session and a store are for one job, because
/// they report each problem once.
///
/// ```
/// use fop_context::Context;
/// use fop_fonts::{FontPolicy, FontRequest, FontSession, FontSet, StandardFonts, TextStyle};
/// use fop_layout::hyphenation::Hyphenator;
/// use fop_layout::Services;
/// use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
/// use fop_types::Length;
/// use std::sync::Arc;
///
/// let policy = FontPolicy {
///     need_embedding: true,
///     standard_fonts: StandardFonts::ByName,
/// };
/// let services = Services {
///     ctx: &Context::default(),
///     fonts: &FontSession::new(FontSet::standard_only(), policy),
///     images: &ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
///     base: None,
///     hyphenation: Hyphenator::built_in(),
/// };
///
/// // Courier has 600 units for each character.
/// let style = TextStyle::new(FontRequest::new("Courier"), Length::from_pt(10.0));
/// let line = services.fonts.shape_line(services.ctx, "text", &style)?;
/// assert_eq!(line.width(), Length::from_pt(24.0));
/// # Ok::<(), fop_types::FopError>(())
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Services<'a> {
    /// Limits, cancellation and events
    pub ctx: &'a Context,
    /// Fonts and shaping
    pub fonts: &'a FontSession,
    /// Images
    pub images: &'a ImageStore,
    /// The URI of the document, or the base that the caller has set instead. Without
    /// it, relative references work only below an absolute `xml:base`.
    pub base: Option<&'a Uri>,
    /// Patterns for `hyphenate="true"`
    pub hyphenation: &'a Hyphenator,
}

impl Services<'_> {
    /// Loads the image that `src` names in a place of the document: a URI with or
    /// without `url(...)`, which may be relative to the `xml:base` around `node`
    ///
    /// # Errors
    ///
    /// Those of [`ImageStore::load`], and an unusable `xml:base` if `src` is
    /// relative to it. Every problem is reported as an event, so the caller only
    /// has to go on without the image. [`ImageError::Stopped`] means that the whole
    /// job has to stop.
    pub fn load_image(
        &self,
        tree: &FoTree,
        node: NodeId,
        src: &str,
    ) -> Result<ImageId, ImageError> {
        let src = uri_specification(src);
        let ctx = &self.context_at(tree, node);
        match Uri::base_for(src, self.base, tree.base_uris(node)) {
            Ok(base) => {
                let image = self.images.load(ctx, base.as_ref(), src)?;
                // One that no page can show must not take the room of its size.
                self.images.admit(ctx, image)?;
                Ok(image)
            }
            Err(error) => {
                let error = ResourceError::from(error);
                let source: String = src.chars().take(MAX_SOURCE).collect();
                // As in the events of the store, a path is a parameter that a service
                // can drop, and the message has only the name of the file.
                let is_path = source.starts_with(['/', '\\']);
                let (parameter, name) = if is_path {
                    let name = source.rsplit(['/', '\\']).next();
                    ("path", name.unwrap_or_default())
                } else {
                    ("uri", source.as_str())
                };
                let message = format!("the image {name} cannot be shown: {error}");
                let event = Event::new(error.event_id(), Severity::Error, message)
                    .with_param(parameter, source.as_str());
                ctx.report(event)?;
                Err(error.into())
            }
        }
    }

    /// The image in an `fo:instream-foreign-object`, whose content is `xml`. `None` if it
    /// is not SVG, which is not reported here.
    ///
    /// # Errors
    ///
    /// Those of [`Self::load_image`]
    pub fn foreign_image(
        &self,
        tree: &FoTree,
        node: NodeId,
        xml: &str,
    ) -> Option<Result<ImageId, ImageError>> {
        if ImageFormat::detect(xml.as_bytes()) != ImageFormat::Svg {
            return None;
        }
        // Without a base that can be used, relative references in it find nothing.
        let base = Uri::base_in_scope(self.base, tree.base_uris(node));
        let base = base.ok().flatten();
        let ctx = &self.context_at(tree, node);
        Some(
            self.images
                .insert_at(ctx, xml.as_bytes().into(), base.as_ref()),
        )
    }

    /// The context for work on a node, whose place its events get
    fn context_at(&self, tree: &FoTree, node: NodeId) -> Context {
        match tree.get(node) {
            Some(node) => self.ctx.at(node.location),
            None => self.ctx.clone(),
        }
    }
}

/// Characters of a reference that an event shows
const MAX_SOURCE: usize = 200;

// Several threads can lay out with the same services.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Services<'static>>();
};

#[cfg(test)]
mod tests {
    use super::*;
    use fop_context::{CancelToken, CollectSink, StopReason};
    use fop_core::{FoNodeData, FoTreeBuilder};
    use fop_fonts::{
        FontPolicy, FontRequest, FontSet, GlyphFlags, ShapedLine, StandardFonts, TextStyle,
    };
    use fop_resources::{ImageStoreOptions, MemoryResolver, ResourceResolver};
    use fop_types::Length;
    use std::sync::{Arc, Barrier};

    /// A bitmap of `width` x 1 black pixels
    fn bmp(width: u8) -> Vec<u8> {
        let row = usize::from(width) * 3;
        let mut file = b"BM".to_vec();
        for field in [
            0_u32,
            0,
            54,
            40,
            width.into(),
            1,
            24 << 16 | 1,
            0,
            0,
            0,
            0,
            0,
            0,
        ] {
            file.extend(field.to_le_bytes());
        }
        file.resize(54 + row.next_multiple_of(4), 0);
        file
    }

    fn document(root: &str, content: &str) -> FoTree {
        let document = format!(
            r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" {root}>
              <fo:layout-master-set>
                <fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master>
              </fo:layout-master-set>
              <fo:page-sequence master-reference="p">
                <fo:flow flow-name="xsl-region-body">{content}</fo:flow>
              </fo:page-sequence>
            </fo:root>"#
        );
        FoTreeBuilder::new().parse_str(&document).unwrap()
    }

    /// The images of a document, and the line in the font of each of its texts
    fn work(services: Services<'_>, tree: &FoTree) -> Vec<Found> {
        tree.iter()
            .filter_map(|(id, node)| match &node.data {
                FoNodeData::ExternalGraphic { src, .. } => {
                    Some(Found::Image(services.load_image(tree, id, src)))
                }
                FoNodeData::Text(text) if !text.trim().is_empty() => {
                    let style = TextStyle::new(FontRequest::new("Courier"), node.style.font.size);
                    let line = services.fonts.shape_line(services.ctx, text, &style);
                    Some(Found::Line(line.unwrap()))
                }
                _ => None,
            })
            .collect()
    }

    #[derive(Debug)]
    enum Found {
        Image(Result<ImageId, ImageError>),
        Line(Arc<ShapedLine>),
    }

    struct Job {
        sink: Arc<CollectSink>,
        ctx: Context,
        fonts: FontSession,
        images: ImageStore,
        base: Uri,
        hyphenation: Hyphenator,
    }

    impl Job {
        fn new(
            fonts: &Arc<FontSet>,
            files: &Arc<dyn ResourceResolver>,
            cancel: &CancelToken,
        ) -> Self {
            let sink = Arc::new(CollectSink::default());
            let policy = FontPolicy {
                need_embedding: true,
                standard_fonts: StandardFonts::ByName,
            };
            Self {
                ctx: Context::builder()
                    .sink(sink.clone())
                    .cancel_token(cancel.clone())
                    .build()
                    .unwrap(),
                sink,
                fonts: FontSession::new(Arc::clone(fonts), policy),
                images: ImageStore::new(Arc::clone(files), ImageStoreOptions::default()),
                base: Uri::parse("http://example.org/doc/a.fo").unwrap(),
                hyphenation: Hyphenator::default(),
            }
        }

        fn services(&self) -> Services<'_> {
            Services {
                ctx: &self.ctx,
                fonts: &self.fonts,
                images: &self.images,
                base: Some(&self.base),
                hyphenation: &self.hyphenation,
            }
        }

        fn events(&self) -> Vec<(&'static str, Option<String>)> {
            let events = self.sink.take();
            let events = events.iter();
            events
                .map(|event| (event.id.as_str(), event.param("uri").map(str::to_owned)))
                .collect()
        }
    }

    fn files() -> Arc<dyn ResourceResolver> {
        let mut files = MemoryResolver::new();
        for (name, width) in [("doc/logo.bmp", 3), ("images/logo.bmp", 5)] {
            let uri = Uri::parse(&format!("http://example.org/{name}")).unwrap();
            files.insert(&uri, bmp(width));
        }
        Arc::new(files)
    }

    const FIRST: &str = r#"<fo:block>two words</fo:block>
        <fo:block><fo:external-graphic src="url('logo.bmp')"/></fo:block>
        <fo:block><fo:external-graphic src="none.bmp"/></fo:block>
        <fo:block font-size="24pt">a日</fo:block>"#;
    const SECOND: &str = r#"<fo:block>two words</fo:block>
        <fo:block><fo:external-graphic src="logo.bmp"/></fo:block>
        <fo:block><fo:external-graphic src="/doc/none.bmp"/></fo:block>"#;

    #[test]
    fn two_documents_and_many_threads_share_the_services() {
        let job = Job::new(&FontSet::standard_only(), &files(), &CancelToken::default());
        let (first, second) = (
            document("", FIRST),
            document(r#"xml:base="../images/""#, SECOND),
        );
        let start = Barrier::new(8);
        let found: Vec<_> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|number| {
                    let tree = if number % 2 == 0 { &first } else { &second };
                    let (services, start) = (job.services(), &start);
                    scope.spawn(move || {
                        start.wait();
                        work(services, tree)
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });

        let width = |found: &Found| match found {
            Found::Image(Ok(id)) => job.images.info(*id).unwrap().width,
            found => panic!("no image: {found:?}"),
        };
        for (number, found) in found.iter().enumerate() {
            let Found::Line(line) = &found[0] else {
                panic!("no text: {found:?}")
            };
            // 9 characters of 600/1000 of the initial size, 12pt
            assert_eq!(line.width(), Length::from_pt(64.8));
            // The same name, but another directory
            assert_eq!(width(&found[1]), if number % 2 == 0 { 3 } else { 5 });
            let Found::Image(Err(error)) = &found[2] else {
                panic!("an image: {found:?}")
            };
            assert_eq!(*error, ImageError::Resource(ResourceError::NotFound));
        }
        let Found::Line(line) = &found[0][3] else {
            panic!("no text: {found:?}")
        };
        let marked = line.positions().filter(|glyph| glyph.missing);
        assert_eq!(
            marked.map(|glyph| glyph.cluster_text).collect::<Vec<_>>(),
            ["日"]
        );
        assert!(line
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter())
            .any(|glyph| glyph.flags.contains(GlyphFlags::MISSING)));

        // Eight uses and four texts, but each problem once
        let mut events = job.events();
        events.sort();
        assert_eq!(
            events,
            [
                ("fonts.glyph-missing", None),
                (
                    "resources.not-found",
                    Some("http://example.org/doc/none.bmp".to_owned())
                ),
            ]
        );
    }

    #[test]
    fn jobs_share_fonts_and_files_but_not_their_ends() {
        let (fonts, files) = (FontSet::standard_only(), files());
        let cancel = CancelToken::default();
        let stopped = Job::new(&fonts, &files, &cancel);
        let other = Job::new(&fonts, &files, &CancelToken::default());
        cancel.cancel();
        let tree = document("", FIRST);
        let node = tree.root().unwrap().0;
        let load = |job: &Job| job.services().load_image(&tree, node, "logo.bmp");
        let cancelled = StopReason::Cancelled;
        std::thread::scope(|scope| {
            scope.spawn(|| assert_eq!(load(&stopped), Err(cancelled.into())));
            scope.spawn(|| assert!(load(&other).is_ok()));
        });
        // To stop is no problem of the image.
        assert_eq!(stopped.events(), []);

        // Each job reports for itself.
        let third = Job::new(&fonts, &files, &CancelToken::default());
        for job in [&other, &third] {
            assert!(work(job.services(), &tree).len() == 4);
            assert_eq!(job.events().len(), 2);
        }
    }

    #[test]
    fn a_damaged_base_is_reported_with_its_place() {
        let job = Job::new(&FontSet::standard_only(), &files(), &CancelToken::default());
        let tree = document(
            r#"xml:base="http://host:port/""#,
            r#"<fo:block>
<fo:external-graphic src="url(logo.bmp)"/>
<fo:external-graphic src="http://example.org/doc/logo.bmp"/></fo:block>"#,
        );
        let found = work(job.services(), &tree);
        let error = "the host or the port of the URI is not valid".to_owned();
        let error = ImageError::Resource(ResourceError::Invalid(error));
        assert!(matches!(&found[0], Found::Image(Err(e)) if *e == error));
        // An absolute URI does not need the base.
        assert!(matches!(&found[1], Found::Image(Ok(_))));

        let events = job.sink.take();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id.as_str(), "resources.not-found");
        assert_eq!(events[0].param("uri"), Some("logo.bmp"));
        // The document has six lines before those of the flow.
        assert_eq!(events[0].location.map(|at| at.line), Some(7));
        let message =
            "the image logo.bmp cannot be shown: the host or the port of the URI is not valid";
        assert_eq!(events[0].message, message);

        // The message does not tell where the files of the user are.
        let node = tree.root().unwrap().0;
        let result = job
            .services()
            .load_image(&tree, node, "/some/where/logo.bmp");
        assert_eq!(result, Err(error));
        let events = job.sink.take();
        assert_eq!(events[0].message, message);
        assert_eq!(events[0].param("path"), Some("/some/where/logo.bmp"));
    }

    #[test]
    fn without_a_base_a_relative_image_is_an_error() {
        let job = Job::new(&FontSet::standard_only(), &files(), &CancelToken::default());
        let services = Services {
            base: None,
            ..job.services()
        };
        let tree = document("", FIRST);
        let node = tree.root().unwrap().0;
        let error = services.load_image(&tree, node, "logo.bmp").unwrap_err();
        assert_eq!(
            error.to_string(),
            "the URI is relative and there is no base URI; set one, or use an absolute URI"
        );
        assert_eq!(
            job.events(),
            [("resources.not-found", Some("logo.bmp".to_owned()))]
        );
    }
}
