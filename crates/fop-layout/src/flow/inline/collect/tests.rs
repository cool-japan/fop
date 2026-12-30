//! Pieces, frames and characters of paragraphs

use super::*;
use crate::flow::page::inserts::Inserts;
use crate::flow::tree::test_support::{body, flow, node, sequence};
use crate::flow::LayoutContext;
use crate::hyphenation::Hyphenator;
use fop_context::{CollectSink, Context};
use fop_fonts::{FontPolicy, FontSession, FontSet, StandardFonts};
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions, PolicyResolver};

/// Services with the standard fonts
pub(in crate::flow::inline) struct Job {
    ctx: Context,
    sink: Arc<CollectSink>,
    pub(in crate::flow::inline) fonts: FontSession,
    images: ImageStore,
}

impl Job {
    pub(in crate::flow::inline) fn new() -> Self {
        let sink = Arc::new(CollectSink::default());
        let policy = FontPolicy {
            need_embedding: true,
            standard_fonts: StandardFonts::ByName,
        };
        Self {
            ctx: Context::builder()
                .sink(sink.clone())
                .build()
                .expect("test: a context"),
            sink,
            fonts: FontSession::new(FontSet::standard_only(), policy),
            images: ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
        }
    }

    pub(in crate::flow::inline) fn services(&self) -> Services<'_> {
        Services {
            ctx: &self.ctx,
            fonts: &self.fonts,
            images: &self.images,
            base: None,
            hyphenation: Hyphenator::built_in(),
        }
    }

    /// The paragraphs of a block that is 400pt wide, and the frames around the
    /// blocks between them
    fn block(
        &self,
        tree: &FoTree,
        block: NodeId,
        markers: &HashMap<NodeId, NodeId>,
    ) -> (Vec<Collected>, Vec<NodeId>) {
        let style = Arc::clone(&tree.get(block).expect("test: a block").style);
        let mut ids = FrameIds::default();
        let base = Length::from_pt(400.0);
        let block_id = (block, style);
        let mut collector = Collector::new(block_id, None, base);
        let mut sources = Sources {
            services: self.services(),
            ids: &mut ids,
            markers,
            numbers: Numbers::default(),
        };
        let mut walk = Walk::inside(tree, block);
        let (mut paragraphs, mut around) = (Vec::new(), Vec::new());
        loop {
            let found = collector.paragraph(&mut walk, &mut sources);
            paragraphs.extend(found.expect("test: a paragraph"));
            if walk.next().is_none() {
                return (paragraphs, around);
            }
            around.extend(collector.frame().map(|frame| frame.node));
            walk.skip_content();
            walk.next();
        }
    }

    /// The paragraphs of all blocks of a document
    pub(in crate::flow::inline) fn blocks(&self, tree: &FoTree) -> Vec<Collected> {
        let blocks = tree
            .iter()
            .filter(|(_, node)| node.data == FoNodeData::Block);
        let markers = HashMap::new();
        blocks
            .flat_map(|(id, _)| self.block(tree, id, &markers).0)
            .collect()
    }
}

/// The paragraphs of the block `b` in a flow
pub(in crate::flow::inline) fn collect(job: &Job, content: &str) -> (Vec<Collected>, FoTree) {
    let tree = flow(content);
    let found = job.block(&tree, node(&tree, "b"), &HashMap::new()).0;
    (found, tree)
}

fn text(collected: &Collected) -> &str {
    collected.text.shaped.text()
}

fn pieces(collected: &Collected) -> Vec<(&str, InlineKind)> {
    let pieces = collected.text.pieces.iter();
    pieces
        .map(|p| {
            let range = p.range.start as usize..p.range.end as usize;
            (&text(collected)[range], p.kind)
        })
        .collect()
}

/// The text of the paragraph in a block with these attributes
fn collected_text(attributes: &str, content: &str) -> String {
    let block = format!(r#"<fo:block id="b" {attributes}>{content}</fo:block>"#);
    let (found, _) = collect(&Job::new(), &block);
    found
        .first()
        .map_or_else(String::new, |c| text(c).to_owned())
}

/// Every character of the document is in the text, or one of the rules has
/// removed it.
#[test]
fn no_character_is_lost() {
    let words = [
        "a", " ", "\n", "\t ", "  b", "\u{A0}", "日本", "\u{AD}", "\u{200B}", "é\n\n",
    ];
    let settings = [
        "",
        "linefeed-treatment='preserve'",
        "linefeed-treatment='ignore'",
        "linefeed-treatment='treat-as-zero-width-space'",
        "white-space-collapse='false'",
        "white-space-collapse='false' linefeed-treatment='preserve' white-space-treatment='ignore'",
        "white-space-treatment='ignore'",
        "white-space-treatment='preserve' linefeed-treatment='preserve' white-space-collapse='false'",
        "white-space-treatment='ignore-if-before-linefeed' white-space-collapse='false'",
    ];
    // Numbers of a linear congruential generator
    let mut state = 1_u32;
    let mut next = |below: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as usize % below
    };
    let job = Job::new();
    for round in 0..200 {
        let (mut content, mut source, mut depth) = (String::new(), String::new(), 0);
        for _ in 0..next(20) + 1 {
            match next(4) {
                0 => {
                    let element = ["inline", "wrapper", "basic-link"][next(3)];
                    let inner = words[next(words.len())];
                    source.push_str(inner);
                    let setting = settings[next(settings.len())];
                    content.push_str(&format!("<fo:{element} {setting}>{inner}</fo:{element}>"));
                }
                1 => {
                    depth += 1;
                    content.push_str("<fo:inline>");
                }
                2 if depth > 0 => {
                    depth -= 1;
                    content.push_str("</fo:inline>");
                }
                _ => {
                    let word = words[next(words.len())];
                    source.push_str(word);
                    content.push_str(word);
                }
            }
        }
        content.push_str(&"</fo:inline>".repeat(depth));
        let setting = settings[round % settings.len()];
        let block = format!(r#"<fo:block id="b" {setting}>{content}</fo:block>"#);
        let (found, _) = collect(&job, &block);
        let Some(found) = found.first() else {
            assert!(source.chars().all(|c| c.is_ascii_whitespace()), "{block:?}");
            continue;
        };
        let removed: u32 = found.text.removed.iter().sum();
        assert_eq!(
            text(found).chars().count() + removed as usize,
            source.chars().count(),
            "{block:?}"
        );
        // What is not white space stays in its order.
        let visible = |text: &str| -> String {
            let white = |c: &char| c.is_ascii_whitespace() || *c == '\u{200B}';
            text.chars().filter(|c| !white(c)).collect()
        };
        assert_eq!(visible(text(found)), visible(&source));
        // The pieces cover the text.
        let mut end = 0;
        for piece in &found.text.pieces {
            assert_eq!(piece.range.start, end);
            end = piece.range.end;
        }
        assert_eq!(end as usize, text(found).len());
    }
}

#[test]
fn every_piece_hangs_on_an_inline_frame() {
    let job = Job::new();
    let (found, tree) = collect(
        &job,
        r#"<fo:block id="b">a <fo:wrapper color="red">b<fo:basic-link id="l" internal-destination="b">c</fo:basic-link></fo:wrapper></fo:block>"#,
    );
    let (block, link) = (node(&tree, "b"), node(&tree, "l"));
    let frames: Vec<_> = found[0].text.pieces.iter().map(|p| &p.frame).collect();
    assert!(frames.iter().all(|f| f.kind == FrameKind::Inline));
    assert_eq!(
        frames.iter().map(|f| f.depth).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!((frames[0].node, frames[2].node), (block, link));
    assert_eq!(frames[0].id, found[0].frame.id);
    // The colour of the wrapper reaches the link.
    let red = &frames[1].style.text.color;
    assert_ne!(red, &frames[0].style.text.color);
    assert_eq!(red, &frames[2].style.text.color);
    assert_eq!(frames[2].anchors, [Anchor::Id(link), Anchor::IdEnd(link)]);
}

#[test]
fn ids_of_empty_objects_are_kept() {
    let job = Job::new();
    let (found, _) = collect(
        &job,
        r#"<fo:block id="b">a <fo:wrapper id="w"/><fo:inline id="i"> </fo:inline><fo:inline/>b<fo:bidi-override id="j" unicode-bidi="embed"/></fo:block>"#,
    );
    let (word, nothing) = (InlineKind::Text, InlineKind::Nothing);
    assert_eq!(
        pieces(&found[0]),
        [
            ("a ", word),
            ("", nothing),
            ("", nothing),
            ("b", word),
            ("", nothing)
        ]
    );
    let (found, _) = collect(
        &job,
        r#"<fo:block id="b"> <fo:inline> </fo:inline></fo:block>"#,
    );
    assert!(found.is_empty());
}

/// 6.6.7 and 4.8: the inline goes on after the block, with one start and one end.
#[test]
fn a_block_inside_of_an_inline() {
    let job = Job::new();
    let tree = flow(
        r#"<fo:block id="b">a <fo:inline id="i" padding-start="1pt" padding-end="2pt">b<fo:block id="c">c</fo:block><fo:inline>d</fo:inline><fo:block>e</fo:block>f</fo:inline>g</fo:block>"#,
    );
    let (found, around) = job.block(&tree, node(&tree, "b"), &HashMap::new());
    let texts: Vec<&str> = found.iter().map(text).collect();
    assert_eq!(texts, ["a b", "d", "fg"]);
    let inline = node(&tree, "i");
    assert_eq!(around, [inline, inline]);

    let part = |paragraph: usize| {
        let pieces = found[paragraph].text.pieces.iter();
        let mut frames = pieces
            .flat_map(|piece| std::iter::successors(Some(&piece.frame), |frame| frame.around()));
        frames.find(|f| f.node == inline).expect("test: the inline")
    };
    let edges = |paragraph| part(paragraph).edge.map(|edge| edge.len());
    assert_eq!(
        [edges(0), edges(1), edges(2)],
        [[1_000, 0], [0, 0], [0, 2_000]]
    );
    assert_eq!(part(0).anchors, [Anchor::Id(inline)]);
    assert_eq!(part(1).anchors, []);
    assert_eq!(part(2).anchors, [Anchor::IdEnd(inline)]);
    assert!(part(0).id == part(1).id && part(1).id == part(2).id);
    // It is inside of the frame of its own paragraph.
    assert_eq!(
        part(1).parent.as_ref().map(|p| p.id),
        Some(found[1].frame.id)
    );
}

#[test]
fn keeps_are_counted_once() {
    let job = Job::new();
    let (found, _) = collect(
        &job,
        r#"<fo:block id="b">a<fo:inline keep-together.within-line="always"><fo:wrapper>b<fo:block/>c</fo:wrapper></fo:inline></fo:block>"#,
    );
    for paragraph in &found {
        let last = paragraph.text.pieces.last().expect("test: a piece");
        assert_eq!(last.frame.keep_together[0].always, 1);
    }
    assert_eq!(found.len(), 2);
}

/// 7.17.6
#[test]
fn text_transform() {
    for (attributes, content, expected) in [
        ("text-transform='uppercase'", "straße", "STRASSE"),
        ("text-transform='lowercase'", "ΟΔΟΣ A", "οδος a"),
        ("text-transform='uppercase' language='tr'", "ıi", "Iİ"),
        ("text-transform='lowercase' language='tr'", "Iİ", "ıi"),
        (
            "text-transform='capitalize'",
            "one t<fo:inline>w</fo:inline>o <fo:inline>it's</fo:inline>-x",
            "One Two It's-X",
        ),
        // Not the quotation mark is the first letter.
        (
            "text-transform='capitalize'",
            "'one' o’<fo:inline>two e\u{301}t</fo:inline>",
            "'One' O’two E\u{301}t",
        ),
        (
            "text-transform='capitalize' linefeed-treatment='ignore'",
            "on\ne two",
            "One Two",
        ),
    ] {
        assert_eq!(collected_text(attributes, content), expected);
    }
}

/// The standard fonts have no small capitals, so small letters are capitals of
/// 80%.
#[test]
fn small_capitals() {
    let job = Job::new();
    let (found, _) = collect(
        &job,
        r#"<fo:block id="b" font-family="Courier" font-size="10pt" font-variant="small-caps">Ab 1c</fo:block>"#,
    );
    let texts: Vec<&str> = pieces(&found[0]).iter().map(|piece| piece.0).collect();
    assert_eq!(texts, ["A", "B", " 1", "C"]);
    let sizes: Vec<f64> = found[0]
        .text
        .shaped
        .runs()
        .iter()
        .map(|r| r.size.to_pt())
        .collect();
    assert_eq!(sizes, [10.0, 8.0, 10.0, 8.0]);
    // 6 + 4.8 + 12 + 4.8
    assert_eq!(found[0].text.shaped.position(5), 27_600);
}

/// An accent is on its letter, so it has the same size and stays in its run.
#[test]
fn small_capitals_with_accents() {
    let job = Job::new();
    let (found, _) = collect(
        &job,
        "<fo:block id='b' font-variant='small-caps' language='tr'>Xe\u{301}i a\u{327}</fo:block>",
    );
    let small: Vec<_> = pieces(&found[0]).iter().map(|piece| piece.0).collect();
    assert_eq!(small, ["X", "E\u{301}İ", " ", "A\u{327}"]);
}

/// 7.29.6. A preserved line feed ends all embeddings of UAX #9, so they begin
/// again.
#[test]
fn embeddings_and_overrides() {
    let rtl = "direction='rtl' unicode-bidi";
    for (attributes, content, expected) in [
        (
            "",
            format!("a <fo:bidi-override {rtl}='bidi-override'>b</fo:bidi-override>"),
            "a \u{202E}b\u{202C}",
        ),
        (
            "",
            format!("<fo:bidi-override {rtl}='embed'>b </fo:bidi-override> c"),
            "\u{202B}b \u{202C}c",
        ),
        (
            "",
            format!("a<fo:bidi-override {rtl}='embed'> </fo:bidi-override>"),
            "a\u{202B}\u{202C}",
        ),
        (
            "",
            "a<fo:bidi-override unicode-bidi='embed'/>b".to_owned(),
            "ab",
        ),
        (
            "",
            format!("<fo:bidi-override {rtl}='normal'>b</fo:bidi-override>"),
            "b",
        ),
        (
            "linefeed-treatment='preserve'",
            format!("<fo:bidi-override {rtl}='embed'>a\nb</fo:bidi-override>"),
            "\u{202B}a\n\u{202B}b\u{202C}",
        ),
        // They do not make a line of their own after the last line feed.
        (
            "linefeed-treatment='preserve'",
            format!("a\n<fo:bidi-override {rtl}='embed'> </fo:bidi-override>"),
            "a\n",
        ),
        (
            "",
            format!("<fo:bidi-override {rtl}='embed'>a<fo:block/>b</fo:bidi-override>"),
            "\u{202B}a",
        ),
    ] {
        assert_eq!(collected_text(attributes, &content), expected, "{content}");
    }
    let job = Job::new();
    let (found, _) = collect(
        &job,
        r#"<fo:block id="b">a<fo:bidi-override direction="rtl" unicode-bidi="bidi-override">bc</fo:bidi-override></fo:block>"#,
    );
    let levels = found[0]
        .text
        .shaped
        .runs()
        .iter()
        .map(|run| (run.range.clone(), run.level));
    let odd = levels.filter(|(range, level)| range.end > 4 && level % 2 == 1);
    assert_eq!(odd.count(), 1);
}

/// The digits of the page sequence that the number belongs to
#[test]
fn reserved_numbers() {
    for (format, expected) in [
        ("1", "000"),
        ("01", "000"),
        ("0001", "0000"),
        ("i", "xxxviii"),
        ("I", "XXXVIII"),
        ("a", "mm"),
        ("A", "WW"),
        ("\u{FF11}", "\u{FF10}\u{FF10}\u{FF10}"),
        ("一", "一一一"),
        ("(i)", "(xxxviii)"),
        ("- 1 -", "- 000 -"),
    ] {
        let tree = crate::flow::tree::test_support::document(&format!(
            r#"<fo:page-sequence master-reference="m" format="{format}"/>"#
        ));
        let is_sequence = |data: &FoNodeData| matches!(data, FoNodeData::PageSequence { .. });
        let sequence = tree.iter().find(|(_, node)| is_sequence(&node.data));
        let sequence = sequence.map(|(id, _)| id);
        assert!(sequence.is_some());
        assert_eq!(reserved(&tree, sequence), expected, "{format}");
    }
    let citation = body(
        r#"<fo:block id="b">p.<fo:page-number/>/<fo:page-number-citation ref-id="z"/>/<fo:page-number-citation-last ref-id="none"/></fo:block>"#,
    );
    let cited = body(r#"<fo:block id="z">x</fo:block>"#);
    let tree = crate::flow::tree::test_support::document(&format!(
        r#"<fo:page-sequence master-reference="m">{citation}</fo:page-sequence><fo:page-sequence master-reference="m" format="i"><fo:folio-prefix>A -
 </fo:folio-prefix><fo:folio-suffix>.</fo:folio-suffix>{cited}</fo:page-sequence>"#
    ));
    let job = Job::new();
    let (found, _) = job.block(&tree, node(&tree, "b"), &HashMap::new());
    assert_eq!(text(&found[0]), "p.000/A - xxxviii./000");
    let slots: Vec<_> = found[0]
        .text
        .pieces
        .iter()
        .filter_map(|piece| match piece.kind {
            InlineKind::Slot(slot) => Some(slot),
            _ => None,
        })
        .collect();
    let is = |id: NodeId, last: bool| match tree.get(id).map(|node| &node.data) {
        Some(FoNodeData::PageNumberCitation { ref_id }) => !last && ref_id == "z",
        Some(FoNodeData::PageNumberCitationLast { ref_id }) => last && ref_id == "none",
        _ => false,
    };
    assert!(matches!(
        slots[..],
        [Slot::PageNumber, Slot::Citation(a), Slot::CitationLast(b)] if is(a, false) && is(b, true)
    ));
}

/// 6.13.5: the marker is formatted as if it stood in the place of the retriever.
#[test]
fn retrieved_markers() {
    let content = format!(
        r#"<fo:static-content flow-name="xsl-region-before"><fo:block id="b" text-transform="uppercase">x <fo:retrieve-marker retrieve-class-name="m"/> y</fo:block></fo:static-content>{}"#,
        body(
            r#"<fo:block><fo:marker marker-class-name="m">one <fo:page-number/></fo:marker>text</fo:block>"#
        )
    );
    let tree = sequence(&content);
    let find = |is: fn(&FoNodeData) -> bool| {
        let found = tree.iter().find(|(_, node)| is(&node.data));
        found.map(|(id, _)| id).expect("test: a node")
    };
    let marker = find(|data| matches!(data, FoNodeData::Marker { .. }));
    let retriever = find(|data| matches!(data, FoNodeData::RetrieveMarker { .. }));
    let job = Job::new();
    let block = node(&tree, "b");
    let (found, _) = job.block(&tree, block, &HashMap::from([(retriever, marker)]));
    assert_eq!(text(&found[0]), "X ONE 000 Y");
    let (found, _) = job.block(&tree, block, &HashMap::new());
    assert_eq!(text(&found[0]), "X Y");
}

#[test]
fn objects_that_are_left_out_are_reported_with_their_place() {
    let job = Job::new();
    let (found, _) = collect(
        &job,
        "<fo:block id=\"b\">a<fo:footnote><fo:inline>1</fo:inline><fo:footnote-body><fo:block>n</fo:block></fo:footnote-body></fo:footnote>\n<fo:external-graphic src=\"x.png\" id=\"g\"/></fo:block>",
    );
    let (word, nothing) = (InlineKind::Text, InlineKind::Nothing);
    // The body is a block of its own between two paragraphs.
    assert_eq!(pieces(&found[0]), [("a", word), ("1", word)]);
    assert_eq!(pieces(&found[1]), [("", nothing)]);
    let events = job.sink.take();
    let events: Vec<_> = events
        .iter()
        .map(|event| {
            (
                event.id.as_str(),
                event.param("element"),
                event.location.map(|at| at.line),
            )
        })
        .collect();
    // A paragraph by itself has no page for the footnote (6.12.3).
    assert_eq!(
        events,
        [
            ("layout.misplaced-note", Some("footnote"), Some(1)),
            // The store of the images reports what it cannot get.
            ("resources.not-found", None, Some(2))
        ]
    );
}

/// 7.17.7: `treat-as-word-space` decides whether word-spacing applies.
#[test]
fn characters_as_word_spaces() {
    for (c, treat, expected) in [
        (' ', "auto", 9),
        (' ', "false", 6),
        ('-', "true", 9),
        ('-', "auto", 6),
    ] {
        let job = Job::new();
        let block = format!(
            r#"<fo:block id="b" font-family="Courier" font-size="10pt" word-spacing="3pt">a<fo:character character="{c}" treat-as-word-space="{treat}"/>b</fo:block>"#
        );
        let (found, _) = collect(&job, &block);
        assert_eq!(found[0].text.shaped.position(3), 12_000 + expected * 1_000);
    }
}

/// An id leads to the block that its object begins with, neither to what follows it nor to
/// the line before it, which can be on another page.
#[test]
fn an_id_is_before_the_block_that_its_object_begins_with() {
    let job = Job::new();
    let tree = flow(
        r#"<fo:block id="b">a<fo:inline padding-start="1pt" padding-end="2pt"><fo:wrapper id="w"><fo:wrapper id="v"><fo:block/>c</fo:wrapper><fo:block/></fo:wrapper></fo:inline></fo:block>"#,
    );
    let (found, _) = job.block(&tree, node(&tree, "b"), &HashMap::new());
    let (w, v) = (node(&tree, "w"), node(&tree, "v"));
    let marks: Vec<Vec<(&str, Vec<Anchor>)>> = found
        .iter()
        .map(|paragraph| {
            let pieces = pieces(paragraph).into_iter().zip(&paragraph.text.pieces);
            let around = |piece: &Piece| {
                let frames = std::iter::successors(Some(&piece.frame), |frame| frame.around());
                frames.flat_map(|frame| frame.anchors.clone()).collect()
            };
            pieces.map(|((text, _), p)| (text, around(p))).collect()
        })
        .collect();
    assert_eq!(
        marks,
        [
            vec![("a", vec![])],
            vec![("c", vec![Anchor::IdEnd(v)])],
            vec![("", vec![Anchor::IdEnd(w)])],
        ]
    );
    let begun = |paragraph: usize| &found[paragraph].text.begun;
    assert_eq!(begun(0), &[Anchor::Id(w), Anchor::Id(v)]);
    assert!(begun(1).is_empty() && begun(2).is_empty());
    // The edges are where the content is.
    let edges = |paragraph: usize| {
        let pieces = &found[paragraph].text.pieces;
        let mut frames = std::iter::successors(Some(&pieces[pieces.len() - 1].frame), |frame| {
            frame.around()
        });
        let inline = |frame: &&Arc<Frame>| {
            tree.get(frame.node).map(|n| &n.data) == Some(&FoNodeData::Inline)
        };
        frames.find(inline).map(|frame| frame.edge.map(Edge::len))
    };
    assert_eq!(
        [edges(0), edges(1), edges(2)],
        [None, Some([1_000, 0]), Some([0, 2_000])]
    );

    let (found, _) = collect(
        &job,
        r#"<fo:block id="b"><fo:wrapper id="w"><fo:block/></fo:wrapper></fo:block>"#,
    );
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|paragraph| paragraph.text.is_empty()));
}

/// The way of a generator of blocks: one walk, and a collector for each block that
/// is open. Only that walk knows the styles of blocks in a marker.
#[test]
fn nested_blocks_share_the_walk() {
    let content = format!(
        r#"<fo:static-content flow-name="xsl-region-before"><fo:block id="b" text-transform="uppercase">a <fo:inline>b<fo:retrieve-marker retrieve-class-name="m"/></fo:inline> c</fo:block></fo:static-content>{}"#,
        body(
            r#"<fo:block><fo:marker marker-class-name="m"><fo:block>d<fo:block>e</fo:block> f</fo:block>g</fo:marker>text</fo:block>"#
        )
    );
    let tree = sequence(&content);
    let find = |is: fn(&FoNodeData) -> bool| {
        let found = tree.iter().find(|(_, node)| is(&node.data));
        found.map(|(id, _)| id).expect("test: a node")
    };
    let marker = find(|data| matches!(data, FoNodeData::Marker { .. }));
    let retriever = find(|data| matches!(data, FoNodeData::RetrieveMarker { .. }));
    let markers = HashMap::from([(retriever, marker)]);
    let job = Job::new();
    let mut cx = LayoutContext {
        tree: &tree,
        services: job.services(),
        inserts: &mut Inserts::default(),
        ids: &mut FrameIds::default(),
        markers: &markers,
        numbers: Numbers::default(),
    };
    let block = node(&tree, "b");
    let mut walk = Walk::inside(&tree, block);
    let base = Length::from_pt(400.0);
    let collector = |id, style: &Arc<ComputedStyle>, frame: Option<&Arc<Frame>>| {
        Collector::new((id, Arc::clone(style)), frame, base)
    };
    let style = &tree.get(block).expect("test: a block").style;
    let mut open = vec![collector(block, style, None)];
    let mut found = Vec::new();
    while let Some(depth) = open.len().checked_sub(1) {
        let paragraph = open[depth].paragraph(&mut walk, &mut cx.sources());
        let paragraph = paragraph.expect("test: a paragraph");
        found.extend(paragraph.map(|p| (depth, text(&p).to_owned())));
        match walk.next() {
            Some(Visit::Enter(id, node)) => {
                let style = Arc::clone(walk.style(id, node));
                let around = open[depth].frame();
                let frame = Frame::new(
                    cx.ids.assign(),
                    id,
                    Arc::clone(&style),
                    FrameKind::Block,
                    around,
                );
                let frame = frame.seal(Keep::default());
                open.push(collector(id, &style, Some(&frame)));
            }
            _ => {
                open.pop();
            }
        }
    }
    let expected = [(0, "A B"), (1, "D"), (2, "E"), (1, "F"), (0, "G C")];
    assert_eq!(
        found,
        expected.map(|(depth, text)| (depth, text.to_owned()))
    );
}

/// White space for the eye does not change what an inline has before its first block.
#[test]
fn an_inline_that_begins_with_a_block() {
    let job = Job::new();
    for space in ["", "\n  "] {
        let content = format!(
            r#"<fo:block id="b">a{space}<fo:inline id="i" padding-start="1pt" padding-end="2pt">{space}<fo:block/>{space}c{space}<fo:block/>{space}</fo:inline>{space}</fo:block>"#
        );
        let (found, tree) = collect(&job, &content);
        let i = node(&tree, "i");
        let parts: Vec<_> = found
            .iter()
            .map(|paragraph| {
                let last = paragraph.text.pieces.last().expect("test: a piece");
                let (edge, anchors) = (last.frame.edge.map(Edge::len), &last.frame.anchors);
                (text(paragraph), edge, anchors.clone())
            })
            .collect();
        let expected = [
            ("a", [0, 0], vec![]),
            ("c", [1_000, 0], vec![]),
            ("", [0, 2_000], vec![Anchor::IdEnd(i)]),
        ];
        assert_eq!(parts, expected, "{space:?}");
        assert_eq!(found[0].text.begun, [Anchor::Id(i)], "{space:?}");
    }
}

/// `source-resolution` of the configuration: the image of one pixel has no resolution
/// of its own.
#[test]
fn the_size_of_an_image_without_resolution_depends_on_the_setting() {
    let data = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNoAAAAggCBd81ytgAAAABJRU5ErkJggg==";
    let content = format!("<fo:block id=\"b\"><fo:external-graphic src=\"{data}\"/></fo:block>");
    for (dpi, points) in [(None, 1.0), (Some(144.0), 0.5), (Some(36.0), 2.0)] {
        let mut job = Job::new();
        let options = ImageStoreOptions::default();
        let options = dpi.map_or(options, |dpi| options.with_default_dpi(dpi));
        job.images = ImageStore::new(Arc::new(PolicyResolver::default()), options);
        let (found, _) = collect(&job, &content);
        let sizes: Vec<_> = (found[0].text.pieces.iter())
            .filter_map(|piece| match piece.object.as_deref() {
                Some(Object::Graphic(graphic)) => Some((graphic.width, graphic.inner)),
                _ => None,
            })
            .collect();
        let size = Length::from_pt(points).to_mpt();
        assert_eq!(sizes, [(size, size)], "{dpi:?}");
    }
}
