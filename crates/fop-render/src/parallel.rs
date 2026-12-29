//! Layout in one thread and the writing of its pages in another one

use fop_layout::area::{PageArea, PageNode, PageSink};
use fop_types::{FopError, Result};
use std::panic::resume_unwind;
use std::sync::mpsc::{sync_channel, SyncSender};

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

#[cfg(test)]
mod tests {
    use super::*;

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
