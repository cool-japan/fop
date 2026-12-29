//! Finished pages for the tests of whole documents
#![allow(dead_code)]

use fop_context::{CancelToken, CollectSink, Context};
use fop_core::{ComputedStyle, FoNode, FoTree, NodeId};
use fop_fonts::{FontPolicy, FontSession, FontSetBuilder, ShapedLine, StandardFonts};
use fop_layout::area::line_text;
use fop_layout::area::{PageArea, PageNode, PageNodeKind, PageSink};
use fop_layout::hyphenation::Hyphenator;
use fop_layout::{DocumentLayout, Services};
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use fop_types::{Length, Result};
use std::collections::HashMap;
use std::sync::Arc;

/// What a job has, with the fonts that a test adds
pub struct Job {
    ctx: Context,
    pub sink: Arc<CollectSink>,
    fonts: FontSession,
    images: ImageStore,
}

impl Job {
    pub fn new(fonts: &[Vec<u8>], cancel: &CancelToken) -> Self {
        let sink = Arc::new(CollectSink::default());
        let ctx = Context::builder()
            .sink(sink.clone())
            .cancel_token(cancel.clone())
            .build()
            .expect("test: no deadline is set");
        let mut set = FontSetBuilder::new();
        for font in fonts {
            set = set.add_bytes(font.as_slice().into());
        }
        let set = set.build(&Context::default()).expect("test: fonts");
        let policy = FontPolicy {
            need_embedding: true,
            standard_fonts: StandardFonts::ByName,
        };
        Self {
            ctx,
            sink,
            fonts: FontSession::new(set, policy),
            images: ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
        }
    }

    /// One with the standard fonts and nothing else
    pub fn standard() -> Self {
        Self::new(&[], &CancelToken::default())
    }

    pub fn try_layout(&self, tree: &FoTree) -> Result<Pages> {
        let services = Services {
            ctx: &self.ctx,
            fonts: &self.fonts,
            images: &self.images,
            base: None,
            hyphenation: Hyphenator::built_in(),
        };
        let mut pages = Pages::default();
        DocumentLayout::new(tree, services).run(&mut pages)?;
        for page in &pages.pages {
            for place in &page.late {
                assert!(pages.late.contains_key(&(page.index, *place)), "{place}");
            }
        }
        Ok(pages)
    }

    pub fn layout(&self, tree: &FoTree) -> Pages {
        self.try_layout(tree).expect("test: layout")
    }
}

/// All pages of a document
#[derive(Default)]
pub struct Pages {
    pub pages: Vec<PageArea>,
    late: HashMap<(u32, u32), Vec<PageNode>>,
}

impl PageSink for Pages {
    fn page(&mut self, page: PageArea) -> Result<()> {
        self.pages.push(page);
        Ok(())
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> Result<()> {
        assert!(self.late.insert((page, place), nodes).is_none());
        Ok(())
    }
}

/// A text of one style on a page, with lengths in millipoints
pub struct Text {
    pub text: String,
    pub node: Option<NodeId>,
    pub page: u32,
    pub x: i32,
    pub baseline: i32,
    /// The upper edge and the height of the line around it
    pub line: [i32; 2],
    pub glyphs: Arc<ShapedLine>,
    pub style: Arc<ComputedStyle>,
}

impl Text {
    pub fn width(&self) -> i32 {
        self.glyphs.width().millipoints()
    }

    /// The left edges of the glyphs from that of the text
    pub fn places(&self) -> Vec<i32> {
        let glyphs = self.glyphs.positions();
        glyphs.map(|glyph| glyph.x.millipoints()).collect()
    }

    pub fn top(&self) -> f64 {
        Length::from_millipoints(self.line[0]).to_pt()
    }
}

impl Pages {
    /// The areas of a page, with those that came later
    pub fn nodes<'a>(&'a self, page: &'a PageArea) -> Vec<&'a PageNode> {
        let nodes = page.nodes.iter().flat_map(|node| match node.kind {
            PageNodeKind::Late(place) => self.late[&(page.index, place)].iter().collect(),
            _ => vec![node],
        });
        nodes.collect()
    }

    pub fn texts(&self) -> Vec<Text> {
        let mut texts = Vec::new();
        for page in &self.pages {
            let mut line = [0; 2];
            for node in self.nodes(page) {
                let [x, y, _, height] = node.rect;
                match &node.kind {
                    PageNodeKind::Line { .. } => line = [y, height],
                    PageNodeKind::Text(run) => texts.push(Text {
                        text: line_text(&run.line),
                        node: node.node,
                        page: page.index,
                        x,
                        baseline: run.baseline,
                        line,
                        glyphs: Arc::clone(&run.line),
                        style: Arc::clone(&run.style),
                    }),
                    _ => {}
                }
            }
        }
        texts
    }

    /// The only text with these letters
    pub fn text(&self, text: &str) -> Text {
        let mut found = self.texts().into_iter().filter(|found| found.text == text);
        let first = found.next();
        assert!(found.next().is_none(), "{text} is there twice");
        first.unwrap_or_else(|| panic!("test: no text \"{text}\""))
    }

    /// The left and right edges of the first area of the object around a text, in points
    pub fn edges(&self, tree: &FoTree, text: &str) -> (f64, f64) {
        let areas = || self.pages.iter().flat_map(|page| &page.nodes);
        let block = |node: NodeId| {
            areas()
                .find(|area| matches!(area.kind, PageNodeKind::Block(_)) && area.node == Some(node))
        };
        let mut node = self.text(text).node;
        while let Some(at) = node {
            if let Some(area) = block(at) {
                let [x, _, width, _] = area.rect;
                let [left, right] = [x, x + width].map(|at| f64::from(at) / 1000.0);
                return (left, right);
            }
            node = tree.get(at).and_then(FoNode::parent);
        }
        panic!("test: no block around \"{text}\"")
    }
}
