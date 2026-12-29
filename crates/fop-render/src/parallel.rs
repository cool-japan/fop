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

    /// Notes the numbers of the pages, and fails at one of them.
    struct Numbers(Vec<u32>, Option<u32>);

    impl PageSink for Numbers {
        fn page(&mut self, page: PageArea) -> Result<()> {
            if self.1 == Some(page.index) {
                return Err(FopError::Generic("the disk is full".to_string()));
            }
            self.0.push(page.index);
            Ok(())
        }

        fn late(&mut self, page: u32, place: u32, _: Vec<PageNode>) -> Result<()> {
            self.0.extend([page, place]);
            Ok(())
        }
    }

    fn numbered(index: u32) -> PageArea {
        PageArea {
            index,
            ..PageArea::default()
        }
    }

    #[test]
    fn everything_is_written_in_order_in_the_other_thread() {
        let mut sink = Numbers(Vec::new(), None);
        let made = with_writer(&mut sink, |queue| {
            (0..20).try_for_each(|index| queue.page(numbered(index)))?;
            queue.late(100, 101, Vec::new())
        });
        made.expect("test: no errors");
        let expected: Vec<u32> = (0..20).chain([100, 101]).collect();
        assert_eq!(sink.0, expected);
    }

    /// The reason counts, and not that the queue is closed. Layout does not go on for long.
    #[test]
    fn an_error_of_the_output_ends_the_layout() {
        let mut sink = Numbers(Vec::new(), Some(3));
        let mut made = 0;
        let result = with_writer(&mut sink, |queue| {
            (0..1000).try_for_each(|index| {
                queue.page(numbered(index))?;
                made += 1;
                Ok(())
            })
        });
        let error = result.expect_err("test: must fail").to_string();
        assert!(error.contains("the disk is full"), "{error}");
        assert_eq!(sink.0, [0, 1, 2]);
        assert!(made <= 4 + QUEUE, "{made}");
    }

    #[test]
    fn an_error_of_the_layout_is_reported() {
        let mut sink = Numbers(Vec::new(), None);
        let result = with_writer(&mut sink, |queue| {
            queue.page(numbered(0))?;
            Err(FopError::Layout("no room".to_string()))
        });
        let error = result.expect_err("test: must fail").to_string();
        assert!(error.contains("no room"), "{error}");
        assert_eq!(sink.0, [0]);
    }
}
