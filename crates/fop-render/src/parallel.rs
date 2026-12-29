//! Parallel rendering support for multi-page documents
//!
//! Pages do not depend on each other once they are laid out, so a fixed number
//! of threads can write their contents. Rendering takes only a few percent of
//! the time of a conversion, most of which is layout, so the gain is small.

use crate::{Conversion, PdfDocument, PdfRenderer, Result};
use fop_layout::area::page::{PageArea, PageNode, PageSink};
use fop_layout::AreaTree;
use fop_types::FopError;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};

/// More threads than this are never started.
const MAX_THREADS: usize = 256;

/// Apply `work` to all items with at most `threads` threads, one of which is
/// the calling one. The results are in the order of the items; an error is that
/// of the first item that failed. A panic becomes an error, whichever thread it
/// happens in.
fn in_parallel<T: Sync, R: Send>(
    threads: usize,
    items: &[T],
    work: impl Fn(&T) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    let next = AtomicUsize::new(0);
    let take_items = || {
        let mut done = Vec::new();
        while let Some((index, item)) = {
            let index = next.fetch_add(1, Ordering::Relaxed);
            items.get(index).map(|item| (index, item))
        } {
            // Nothing that `work` may have left half done is used afterwards.
            let result = catch_unwind(AssertUnwindSafe(|| work(item))).unwrap_or_else(|_| {
                Err(FopError::Generic("a rendering thread panicked".to_string()))
            });
            let failed = result.is_err();
            done.push((index, result));
            if failed {
                // The others stop after their present item.
                next.store(items.len(), Ordering::Relaxed);
            }
        }
        done
    };
    let mut results = std::thread::scope(|scope| {
        let helpers = threads.min(items.len()).min(MAX_THREADS).saturating_sub(1);
        let mut handles = Vec::with_capacity(helpers);
        for _ in 0..helpers {
            match std::thread::Builder::new().spawn_scoped(scope, take_items) {
                Ok(handle) => handles.push(handle),
                Err(e) => {
                    log::warn!("Rendering with {} threads only: {e}", handles.len() + 1);
                    break;
                }
            }
        }
        let mut results = take_items();
        let mut panicked = false;
        for handle in handles {
            match handle.join() {
                Ok(more) => results.extend(more),
                Err(_) => panicked = true,
            }
        }
        if panicked {
            return Err(FopError::Generic("a rendering thread panicked".to_string()));
        }
        Ok(results)
    })?;
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

/// Pages that wait for the thread that writes them. More would only take memory.
const QUEUE: usize = 4;

/// What the layout engine hands over
enum Finished {
    Page(PageArea),
    Late(u32, u32, Vec<PageNode>),
}

/// Runs `make` in this thread, and `sink` with what it hands over in another one.
pub(crate) fn with_writer(
    sink: &mut (dyn PageSink + Send),
    make: impl FnOnce(&mut dyn PageSink) -> Result<()>,
) -> Result<()> {
    std::thread::scope(|scope| {
        let (sender, receiver) = sync_channel(QUEUE);
        let write = move || {
            // The end of this closes the queue, and with it the layout.
            receiver
                .into_iter()
                .try_for_each(|finished| match finished {
                    Finished::Page(page) => sink.page(page),
                    Finished::Late(page, place, nodes) => sink.late(page, place, nodes),
                })
        };
        let writer = std::thread::Builder::new()
            .name("writer".into())
            .spawn_scoped(scope, write)?;
        let mut queue = Queue(sender);
        let made = make(&mut queue);
        drop(queue);
        match writer.join() {
            // The reason why the other one could not go on
            Ok(Err(error)) => Err(error),
            Ok(Ok(())) => made,
            Err(panic) => resume_unwind(panic),
        }
    })
}

struct Queue(SyncSender<Finished>);

impl Queue {
    fn send(&self, finished: Finished) -> Result<()> {
        let sent = self.0.send(finished);
        sent.map_err(|_| FopError::Generic("the pages cannot be written".to_string()))
    }
}

impl PageSink for Queue {
    fn page(&mut self, page: PageArea) -> Result<()> {
        self.send(Finished::Page(page))
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> Result<()> {
        self.send(Finished::Late(page, place, nodes))
    }
}

/// Parallel PDF renderer
///
/// The result is the same as that of [`PdfRenderer`], whatever the number of
/// threads.
pub struct ParallelRenderer {
    /// Largest number of threads to use (0 = auto-detect)
    num_threads: usize,

    /// The one of the layout, for the internal [`PdfRenderer`]
    conversion: Option<Conversion>,
}

impl ParallelRenderer {
    /// Create a new parallel renderer for text in the standard 14 fonts, like
    /// [`PdfRenderer::new`].
    ///
    /// # Arguments
    /// * `num_threads` - Largest number of threads to use (0 = one per processor)
    pub fn new(num_threads: usize) -> Self {
        Self {
            num_threads,
            conversion: None,
        }
    }

    /// Render the document of this conversion, like [`PdfRenderer::for_conversion`].
    pub fn with_conversion(mut self, conversion: &Conversion) -> Self {
        self.conversion = Some(conversion.clone());
        self
    }

    /// Render an area tree to PDF using parallel processing
    ///
    /// Pages are rendered in parallel and then combined into a single document.
    ///
    /// Implementation strategy:
    /// 1. Pre-collect shared resources (images, opacity states, fonts) sequentially
    /// 2. Render individual page content streams in parallel
    /// 3. Combine results into final document in correct order
    pub fn render(&self, area_tree: &AreaTree) -> Result<PdfDocument> {
        use fop_layout::AreaType;
        use std::collections::HashMap;

        // Phase 1: Create document and collect shared resources (must be sequential).
        let mut doc = PdfDocument::new();

        let renderer = match &self.conversion {
            Some(conversion) => PdfRenderer::for_conversion(conversion),
            None => PdfRenderer::new(),
        };

        let mut image_map = HashMap::new();
        renderer.collect_images_public(area_tree, &mut doc, &mut image_map)?;

        let mut opacity_map = HashMap::new();
        renderer.collect_opacity_states_public(area_tree, &mut doc, &mut opacity_map);

        // Glyphs are added to `doc`, so this cannot run per thread.
        let font_cache = renderer.build_font_cache_public(area_tree, &mut doc)?;

        // Phase 2: Collect page IDs in document order
        let page_ids: Vec<_> = area_tree
            .iter()
            .filter_map(|(id, node)| {
                if matches!(node.area.area_type, AreaType::Page) {
                    Some(id)
                } else {
                    None
                }
            })
            .collect();

        if page_ids.is_empty() {
            return Ok(doc);
        }

        // Phase 3: Render pages in parallel
        let pages = in_parallel(self.effective_threads(), &page_ids, |page_id| {
            renderer.render_page_public(area_tree, *page_id, &image_map, &opacity_map, &font_cache)
        })?;

        // Phase 4: Add pages to document in order
        for page in pages {
            doc.add_page(page);
        }

        Ok(doc)
    }

    /// Get the effective number of threads
    pub fn effective_threads(&self) -> usize {
        if self.num_threads == 0 {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
        } else {
            self.num_threads
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_more_threads_than_wanted_and_results_in_order() {
        use std::collections::HashSet;
        use std::sync::Mutex;
        use std::thread::ThreadId;
        for threads in [1, 3] {
            let seen: Mutex<HashSet<ThreadId>> = Mutex::default();
            let items: Vec<usize> = (0..200).collect();
            let results = in_parallel(threads, &items, |item| {
                let mut seen = seen.lock().expect("test: lock");
                seen.insert(std::thread::current().id());
                drop(seen);
                std::thread::sleep(std::time::Duration::from_micros(200));
                Ok(item * 2)
            })
            .expect("test: no errors");
            assert_eq!(results, (0..400).step_by(2).collect::<Vec<_>>());
            let used = seen.into_inner().expect("test: lock").len();
            assert!((1..=threads).contains(&used), "{used} of {threads}");
        }
    }

    #[test]
    fn the_error_of_a_page_is_reported() {
        let items: Vec<usize> = (0..50).collect();
        let error = in_parallel(4, &items, |item| match item {
            7 => Err(FopError::Generic("page 7".to_string())),
            _ => Ok(()),
        })
        .expect_err("test: must fail");
        assert!(error.to_string().contains("page 7"), "{error}");
    }

    #[test]
    fn a_panic_becomes_an_error() {
        // With one thread it happens in the calling one.
        for threads in [1, 2] {
            let result = in_parallel(threads, &[1, 2, 3], |item| {
                assert!(*item != 2, "test: intended");
                Ok(())
            });
            let error = result.expect_err("test: must fail").to_string();
            assert!(error.contains("panicked"), "{error}");
        }
    }

    #[test]
    fn test_parallel_renderer_creation() {
        let renderer = ParallelRenderer::new(4);
        assert_eq!(renderer.num_threads, 4);
    }

    #[test]
    fn test_effective_threads_auto() {
        let renderer = ParallelRenderer::new(0);
        let threads = renderer.effective_threads();
        assert!(threads >= 1);
    }

    #[test]
    fn test_effective_threads_explicit() {
        let renderer = ParallelRenderer::new(8);
        assert_eq!(renderer.effective_threads(), 8);
    }

    #[test]
    fn test_with_conversion_keeps_the_number_of_threads() {
        let renderer = ParallelRenderer::new(2).with_conversion(&Conversion::standard());
        assert_eq!(renderer.num_threads, 2);
    }
}

#[cfg(test)]
mod tests_extended {
    use super::*;
    use fop_core::FoTreeBuilder;
    use fop_layout::LayoutEngine;
    use std::io::Cursor;

    fn single_page_area_tree() -> fop_layout::AreaTree {
        let fo_xml = r##"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Parallel test page</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;
        let builder = FoTreeBuilder::new();
        let fo_tree = builder
            .parse(Cursor::new(fo_xml))
            .expect("test: should succeed");
        LayoutEngine::new()
            .layout(&fo_tree)
            .expect("test: should succeed")
    }

    #[test]
    fn test_parallel_render_produces_pdf() {
        let renderer = ParallelRenderer::new(2);
        let area_tree = single_page_area_tree();
        let doc = renderer.render(&area_tree).expect("test: should succeed");
        assert_eq!(doc.pages.len(), 1);
    }

    #[test]
    fn test_parallel_render_empty_tree() {
        let renderer = ParallelRenderer::new(2);
        let area_tree = fop_layout::AreaTree::new();
        let doc = renderer.render(&area_tree).expect("test: should succeed");
        assert_eq!(doc.pages.len(), 0);
    }

    #[test]
    fn test_parallel_render_single_thread() {
        let renderer = ParallelRenderer::new(1);
        let area_tree = single_page_area_tree();
        let doc = renderer.render(&area_tree).expect("test: should succeed");
        assert_eq!(doc.pages.len(), 1);
    }

    #[test]
    fn test_parallel_render_auto_thread_count() {
        let renderer = ParallelRenderer::new(0);
        let area_tree = single_page_area_tree();
        let doc = renderer.render(&area_tree).expect("test: should succeed");
        assert_eq!(doc.pages.len(), 1);
    }

    #[test]
    fn test_parallel_render_page_count_matches_sequential() {
        let area_tree = single_page_area_tree();

        let sequential = ParallelRenderer::new(1);
        let parallel = ParallelRenderer::new(4);

        let seq_doc = sequential.render(&area_tree).expect("test: should succeed");
        let par_doc = parallel.render(&area_tree).expect("test: should succeed");

        assert_eq!(seq_doc.pages.len(), par_doc.pages.len());
    }

    #[test]
    fn test_effective_threads_returns_at_least_one() {
        for n in [0, 1, 2, 4, 8] {
            let r = ParallelRenderer::new(n);
            assert!(
                r.effective_threads() >= 1,
                "effective_threads should be >= 1 for num_threads={}",
                n
            );
        }
    }

    #[test]
    fn test_parallel_renderer_new_various_counts() {
        for n in [0, 1, 4, 16] {
            let r = ParallelRenderer::new(n);
            assert_eq!(r.num_threads, n);
        }
    }
}

#[cfg(test)]
mod tests_parallel_font_embedding {
    use super::*;
    use crate::pdf::PdfRenderer;
    use fop_layout::area::TraitSet;
    use fop_layout::{Area, AreaTree, AreaType};
    use fop_types::{Length, Point, Rect, Size};

    /// Build a one-page area tree containing a single text area whose
    /// `font_family` trait is set to `family`.  Constructed directly (no FO
    /// parser) so the test is self-contained and fast.
    fn area_tree_with_font_family(family: &str) -> AreaTree {
        let page_rect = Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_mm(210.0), Length::from_mm(297.0)),
        );
        let mut tree = AreaTree::new();
        let page_id = tree.add_area(Area::new(AreaType::Page, page_rect));

        let text_rect = Rect::from_point_size(
            Point::new(Length::from_mm(20.0), Length::from_mm(20.0)),
            Size::new(Length::from_mm(170.0), Length::from_pt(14.0)),
        );
        let traits = TraitSet {
            font_family: Some(family.to_string()),
            font_size: Some(Length::from_pt(12.0)),
            ..TraitSet::default()
        };
        let text_area = Area::text(text_rect, format!("Custom font rendering test: {family}"))
            .with_traits(traits);
        let text_id = tree.add_area(text_area);
        tree.append_child(page_id, text_id)
            .expect("test: append_child should succeed");

        tree
    }

    /// Asserts that `ParallelRenderer` with a conversion embeds the same
    /// fonts as `PdfRenderer` with the same one – and that at least one
    /// font is embedded (i.e. not silently falling back to built-in Helvetica).
    ///
    /// Uses DejaVu Sans, which is available on any standard Debian / Ubuntu /
    /// CI Linux installation (`fonts-dejavu-core` package).
    #[test]
    fn test_parallel_renderer_embeds_fonts_matching_sequential() {
        let font_path = std::path::PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
        assert!(
            font_path.exists(),
            "DejaVu Sans not found at {:?}; install fonts-dejavu-core",
            font_path,
        );

        let family = "DejaVu Sans";
        let context = fop_context::Context::default();
        let fonts = fop_fonts::FontSetBuilder::new().add_file(&font_path);
        let engine = crate::Engine::new(fonts.build(&context).expect("test: fonts"));
        let policy = fop_fonts::FontPolicy {
            need_embedding: true,
            standard_fonts: fop_fonts::StandardFonts::ByName,
        };
        let conversion = engine.conversion(context, policy);

        let area_tree = area_tree_with_font_family(family);

        // Sequential reference path
        let seq_renderer = PdfRenderer::for_conversion(&conversion);
        let seq_doc = seq_renderer
            .render(&area_tree)
            .expect("test: sequential render should succeed");

        // Parallel path under test (2 threads; single page falls back to sequential
        // code path inside render(), but font cache must still be built correctly)
        let par_renderer = ParallelRenderer::new(2).with_conversion(&conversion);
        let par_doc = par_renderer
            .render(&area_tree)
            .expect("test: parallel render should succeed");

        let seq_count = seq_doc.font_manager.font_count();
        let par_count = par_doc.font_manager.font_count();

        assert_eq!(
            seq_count, par_count,
            "parallel renderer must embed the same number of fonts as sequential \
             (seq={seq_count}, par={par_count})",
        );

        assert!(
            seq_count > 0,
            "expected at least one font to be embedded; got zero – \
             the conversion was not forwarded to the parallel renderer",
        );

        // Verify the embedded font names agree between both paths.
        let seq_names: Vec<String> = (0..seq_count)
            .filter_map(|i| seq_doc.font_manager.get_font(i))
            .map(|f| f.font_name.clone())
            .collect();
        let par_names: Vec<String> = (0..par_count)
            .filter_map(|i| par_doc.font_manager.get_font(i))
            .map(|f| f.font_name.clone())
            .collect();

        assert_eq!(
            seq_names, par_names,
            "embedded font names must be identical between sequential and parallel rendering",
        );

        // Guard against the Helvetica fallback: none of the embedded fonts
        // should be the built-in Type1 placeholder.
        for name in &par_names {
            assert_ne!(
                name.to_lowercase(),
                "helvetica",
                "parallel renderer fell back to built-in Helvetica; \
                 custom font '{family}' was not embedded",
            );
        }
    }
}
