//! Shared by the integration tests of this crate
//!
//! Use it with `#[allow(dead_code)] mod support;`, since no test needs all of it.

pub mod build_font;

use fop_context::{CollectSink, Context, Event};
use fop_fonts::{FontPolicy, FontSet, FontSetView, StandardFonts};
use std::sync::Arc;

/// A context, and the receiver of its events
pub fn context() -> (Context, Arc<CollectSink>) {
    let sink = Arc::new(CollectSink::default());
    let ctx = Context::builder().sink(sink.clone()).build();
    (ctx.expect("test: no deadline is set"), sink)
}

/// The names of the events with one of their parameters
pub fn events(sink: &CollectSink, param: &str) -> Vec<(&'static str, String)> {
    let show = |event: Event| {
        let value = event.param(param).unwrap_or("-").to_owned();
        (event.id.as_str(), value)
    };
    sink.take().into_iter().map(show).collect()
}

/// The fonts for a PDF file that is not PDF/A
pub fn pdf(set: Arc<FontSet>) -> FontSetView {
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::ByName,
    };
    FontSetView::new(set, policy)
}
