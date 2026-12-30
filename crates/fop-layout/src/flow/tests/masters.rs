//! Page masters: the places of the regions, their directions, and pages as high as their
//! content

use super::document::document;
use super::support::Rng;
use super::text::{lines, Job};
use crate::area::{PageArea, PageNode, PageNodeKind};
use crate::flow::page::master::{PageFacts, PageGeometry, PageMasters};
use fop_context::Severity;
use fop_core::{ComputedStyle, FoNodeData, FoTree};

const TEXT: &str = r#"font-family="Courier" font-size="10pt" line-height="12pt""#;

fn flow(attributes: &str, content: &str) -> String {
    format!(
        r#"<fo:page-sequence master-reference="m" {attributes}><fo:flow flow-name="xsl-region-body" {TEXT}>{content}</fo:flow></fo:page-sequence>"#
    )
}

fn master(attributes: &str, regions: &str) -> String {
    format!(
        r#"<fo:simple-page-master master-name="m" page-width="300pt" page-height="200pt" {attributes}>{regions}</fo:simple-page-master>"#
    )
}

/// The first page of the first page sequence, with content of a height
fn geometry(tree: &FoTree, content: i64) -> PageGeometry {
    let sequence = tree.iter().find_map(|(_, node)| match &node.data {
        FoNodeData::PageSequence { master_reference } => Some((&node.style, master_reference)),
        _ => None,
    });
    let (style, reference) = sequence.expect("test: a page sequence");
    let masters = PageMasters::compile(tree);
    let choices = masters.select(style, reference, Some("xsl-region-body"));
    let page = PageFacts {
        index: 0,
        number: 1,
        first: true,
        last: false,
        blank: false,
    };
    choices.master(page).0.geometry(content).into_owned()
}

/// The rectangles of the body and of the regions before, after, start and end, in points
fn rects(geometry: &PageGeometry) -> Vec<[i64; 4]> {
    let regions = [&geometry.body].into_iter().chain(&geometry.sides);
    regions.map(|r| r.rect.map(|at| at / 1_000)).collect()
}

/// 6.4.13 to 6.4.18 and 7.27.16
#[test]
fn regions_are_where_extents_and_precedence_put_them() {
    // The page-reference-area is 260 x 140 at (10, 20).
    let regions = |before: bool, after: bool| {
        format!(
            r#"<fo:region-body margin-top="5pt" margin-left="7pt"/><fo:region-before extent="25pt" precedence="{before}"/><fo:region-after extent="15pt" precedence="{after}"/><fo:region-start extent="50pt"/><fo:region-end extent="10%"/>"#
        )
    };
    let margins = r#"margin="20pt 30pt 40pt 10pt""#;
    let find = |attributes: &str, sequence: &str, (before, after)| {
        let master = master(&format!("{margins} {attributes}"), &regions(before, after));
        rects(&geometry(&document(&master, &flow(sequence, "")), 0))
    };
    let body = [17, 25, 253, 135];
    for (precedence, sides) in [
        (
            (false, false),
            // Between the side regions, which have the whole height
            [
                [60, 20, 180, 25],
                [60, 145, 180, 15],
                [10, 20, 50, 140],
                [240, 20, 30, 140],
            ],
        ),
        (
            (true, true),
            [
                [10, 20, 260, 25],
                [10, 145, 260, 15],
                [10, 45, 50, 100],
                [240, 45, 30, 100],
            ],
        ),
        (
            (false, true),
            [
                [60, 20, 180, 25],
                [10, 145, 260, 15],
                [10, 20, 50, 125],
                [240, 20, 30, 125],
            ],
        ),
    ] {
        let found = find("", "", precedence);
        assert_eq!(found[0], body);
        assert_eq!(found[1..], sides, "{precedence:?}");
    }
    // The start-edge is on the right. The margins of the body keep their sides.
    let mirrored = [
        body,
        [40, 20, 180, 25],
        [40, 145, 180, 15],
        [220, 20, 50, 140],
        [10, 20, 30, 140],
    ];
    let mode = r#"writing-mode="rl-tb""#;
    assert_eq!(find(mode, "", (false, false)), mirrored);
    // 6.4.5: the page sequence decides.
    assert_eq!(find("", mode, (false, false)), mirrored);
    // Turned counter-clockwise the area is 140 wide and 260 high; its top is on the left
    // and its left side at the bottom.
    let turned = [
        [15, 20, 255, 133],
        [10, 50, 25, 60],
        [255, 50, 15, 60],
        [10, 110, 260, 50],
        [10, 20, 260, 30],
    ];
    let orientation = r#"reference-orientation="90""#;
    assert_eq!(find(orientation, "", (false, false)), turned);
}

/// Percentages of margins refer to the width of the page (7.11.1), those of extents to its
/// width or height (7.27.4), and an em is the font size of the master.
#[test]
fn margins_and_extents_can_be_relative() {
    let master = r#"<fo:simple-page-master master-name="m" page-width="200pt" page-height="500pt" font-size="8pt" margin-left="10%" margin-top="1em"><fo:region-body column-count="2" column-gap="1.5em"/><fo:region-before extent="10%"/><fo:region-start extent="10%"/></fo:simple-page-master>"#;
    let word = "aaaaaaaaaaaaaa ".repeat(60);
    let tree = document(master, &flow("", &format!("<fo:block>{word}</fo:block>")));
    let found = rects(&geometry(&tree, 0));
    assert_eq!(found[0], [20, 8, 180, 492]);
    assert_eq!(found[1], [40, 8, 160, 50]);
    assert_eq!(found[2], [20, 8, 20, 492]);
    // Two columns of (180 - 12) / 2 = 84 points, which are 14 letters
    let page = Job::new().pages(&tree).remove(0);
    let mut starts: Vec<i32> = Vec::new();
    for node in &page.nodes {
        if let PageNodeKind::Line { .. } = node.kind {
            assert_eq!(node.rect[2], 84_000);
            starts.push(node.rect[0]);
        }
    }
    starts.dedup();
    assert_eq!(starts, [20_000, 116_000]);
}

/// 6.4.14: borders and padding of a region are 0, and what says something else is reported.
#[test]
fn borders_of_the_body_do_not_move_it() {
    let master = master(
        "",
        r#"<fo:region-body border="2pt solid black" padding="5pt" margin="20pt"/>"#,
    );
    let tree = document(&master, &flow("", "<fo:block/>"));
    assert_eq!(rects(&geometry(&tree, 0))[0], [20, 20, 260, 160]);
    let messages: Vec<_> = tree.diagnostics.iter().map(|d| &d.message).collect();
    assert_eq!(messages.len(), 2, "{messages:?}");
    for (message, name) in messages.iter().zip(["for border:", "for padding:"]) {
        assert!(message.contains(name), "{message}");
        assert!(message.contains("it has to be 0 on a region"), "{message}");
    }
}

/// Extents that take more than there is leave regions without a size, not negative ones.
#[test]
fn regions_are_never_smaller_than_nothing() {
    let master = master(
        "",
        r#"<fo:region-body/><fo:region-before extent="-5pt"/><fo:region-start extent="200pt"/><fo:region-end extent="150pt"/>"#,
    );
    let found = rects(&geometry(&document(&master, &flow("", "")), 0));
    assert_eq!(found[1], [200, 0, 0, 0]);
}

/// The rectangle of an area inside of a turned viewport, on the page
fn on_page(viewport: &PageNode, rect: [i32; 4]) -> [i32; 4] {
    let PageNodeKind::Viewport {
        transform: Some([a, b, c, d, e, f]),
        ..
    } = viewport.kind
    else {
        panic!("test: a turned viewport");
    };
    let [x, y, width, height] = rect.map(|at| at as f32);
    let corner = |x: f32, y: f32| [a * x + c * y + e, b * x + d * y + f];
    let (one, two) = (corner(x, y), corner(x + width, y + height));
    let [left, top] = [0, 1].map(|axis| one[axis].min(two[axis]));
    let [right, bottom] = [0, 1].map(|axis| one[axis].max(two[axis]));
    [left, top, right - left, bottom - top].map(|at| at as i32)
}

/// 7.21.3: the content of a body of 280 x 180 at (10, 10) begins in the corner that is the
/// upper left one after the turn, and its lines are as long as the side there.
#[test]
fn a_turned_region_turns_its_content() {
    let text = r#"<fo:block text-align-last="justify">a b</fo:block>"#;
    for (region, sequence, rect) in [
        (90, 0, [10_000, 10_000, 12_000, 180_000]),
        (180, 0, [10_000, 178_000, 280_000, 12_000]),
        (270, 0, [278_000, 10_000, 12_000, 180_000]),
        (-90, 0, [278_000, 10_000, 12_000, 180_000]),
        // 6.4.5: that of the page sequence is the one of the region.
        (0, 90, [10_000, 10_000, 12_000, 180_000]),
        (90, 90, [10_000, 10_000, 12_000, 180_000]),
    ] {
        let master = master(
            r#"margin="10pt""#,
            &format!(r#"<fo:region-body reference-orientation="{region}"/>"#),
        );
        let sequence = flow(&format!(r#"reference-orientation="{sequence}""#), text);
        let job = Job::new();
        let pages = job.pages(&document(&master, &sequence));
        let nodes = &pages[0].nodes;
        assert_eq!(nodes[0].rect, [10_000, 10_000, 280_000, 180_000]);
        assert_eq!(nodes[0].end as usize, nodes.len());
        let is_line = |node: &&PageNode| matches!(node.kind, PageNodeKind::Line { .. });
        let line = nodes.iter().find(is_line).expect("test: a line");
        assert_eq!(on_page(&nodes[0], line.rect), rect, "{region}");
        assert!(job.events.take().is_empty());
    }
}

/// A page and a region that are turned add up.
#[test]
fn turns_of_the_page_and_the_region_add_up() {
    let master = master(
        r#"reference-orientation="90" margin="10pt""#,
        r#"<fo:region-body margin-left="5pt" reference-orientation="-90"/>"#,
    );
    let tree = document(&master, &flow("", "<fo:block>a</fo:block>"));
    let pages = Job::new().pages(&tree);
    // Upright again; the left margin of the page is at the bottom.
    let body = geometry(&tree, 0).body;
    assert_eq!(body.rect, [10_000, 10_000, 280_000, 175_000]);
    let found = lines(&pages[0]);
    assert_eq!((found[0].left, found[0].top), (0, 0));
    assert!(matches!(pages[0].nodes[0].kind, PageNodeKind::Block(_)));
}

/// 7.14.4, on a body of 180pt with lines of 12pt
#[test]
fn display_align_moves_the_content_of_every_page() {
    let content = r#"<fo:block>a</fo:block><fo:block>b</fo:block><fo:block break-before="page" space-before="8pt" space-before.conditionality="retain">c</fo:block>"#;
    let tops = |attributes: &str, content: &str| -> Vec<Vec<i32>> {
        let master = master(
            r#"margin="10pt""#,
            &format!("<fo:region-body {attributes}/>"),
        );
        let job = Job::new();
        let pages = job.pages(&document(&master, &flow("", content)));
        let tops = |page| lines(page).iter().map(|line| line.top / 1_000).collect();
        pages.iter().map(tops).collect()
    };
    for (value, first, second) in [
        ("auto", 0, 0),
        ("before", 0, 0),
        ("center", 78, 80),
        ("after", 156, 160),
    ] {
        let attribute = format!(r#"display-align="{value}""#);
        let expected = [vec![first, first + 12], vec![second + 8]];
        assert_eq!(tops(&attribute, content), expected, "{value}");
    }
    // A box that is too high stays at the top.
    let high = r#"<fo:block line-height="300pt">a</fo:block>"#;
    assert_eq!(tops(r#"display-align="after""#, high), [[0]]);
}

/// 7.27.13: the page is as high as its content, whatever the breaks before were.
#[test]
fn an_indefinite_page_has_the_height_of_its_content() {
    let master = r#"<fo:simple-page-master master-name="m" page-width="300pt" page-height="indefinite" margin="10pt"><fo:region-body margin-bottom="20pt" display-align="after"/><fo:region-after extent="15pt" background-color="red"/></fo:simple-page-master>"#;
    let line = "<fo:block>a</fo:block>";
    let content = format!(
        r#"{}<fo:block break-before="page">b</fo:block>"#,
        line.repeat(100)
    );
    let job = Job::new();
    let pages = job.pages(&document(master, &flow("", &content)));
    let sizes: Vec<_> = pages.iter().map(|page| page.size).collect();
    assert_eq!(sizes, [(300_000, 1_240_000), (300_000, 52_000)]);
    assert_eq!(lines(&pages[0]).len(), 100);
    assert_eq!(lines(&pages[1])[0].top, 0);
    // The footer is at the end of the page.
    let footers = pages.iter().map(|page| page.nodes[0].rect);
    let footer = |y| [10_000, y, 280_000, 15_000];
    assert_eq!(
        footers.collect::<Vec<_>>(),
        [footer(1_215_000), footer(27_000)]
    );
    assert!(job.events.take().is_empty());
}

/// 7.27.13: of two indefinite dimensions only that in the block-progression-direction
/// stays. The other one alone cannot be made yet.
#[test]
fn an_indefinite_width_is_that_of_the_paper() {
    let content = flow("", "<fo:block>a</fo:block>");
    let page = |width: &str, height: &str| {
        let master = format!(
            r#"<fo:simple-page-master master-name="m" page-width="{width}" page-height="{height}"><fo:region-body/></fo:simple-page-master>"#
        );
        let job = Job::new();
        let size = job.pages(&document(&master, &content))[0].size;
        let events = job.events.take();
        let properties = events
            .iter()
            .map(|e| e.param("property").map(str::to_owned));
        (size, properties.collect::<Vec<_>>())
    };
    assert_eq!(
        page("indefinite", "indefinite"),
        ((595_276, 12_000), vec![])
    );
    let event = |property: &str| vec![Some(property.to_owned())];
    assert_eq!(
        page("indefinite", "50pt"),
        ((595_276, 50_000), event("page-width"))
    );
    // The orientation of the page counts, not that of the region: the height stays.
    let master = r#"<fo:simple-page-master master-name="m" page-width="indefinite" page-height="indefinite"><fo:region-body reference-orientation="90"/></fo:simple-page-master>"#;
    let job = Job::new();
    let size = job.pages(&document(master, &content))[0].size;
    assert_eq!(size, (595_276, 841_890));
    let events = job.events.take();
    let properties = events
        .iter()
        .map(|e| e.param("property").map(str::to_owned));
    assert_eq!(properties.collect::<Vec<_>>(), event("page-height"));
}

/// 7.27.8: names are unique among all page masters and page sequence masters.
#[test]
fn a_name_of_two_masters_is_reported() {
    let page = |name: &str, width: u32| {
        format!(
            r#"<fo:simple-page-master master-name="{name}" page-width="{width}pt" page-height="50pt"><fo:region-body/></fo:simple-page-master>"#
        )
    };
    let sequence = r#"<fo:page-sequence-master master-name="m"><fo:single-page-master-reference master-reference="n"/></fo:page-sequence-master>"#;
    for (set, width) in [
        (page("m", 100) + &page("m", 200), 100),
        (page("n", 300) + sequence + &page("m", 100), 300),
        (page("n", 300) + &page("m", 100) + sequence, 100),
    ] {
        let job = Job::new();
        let content = flow("", "<fo:block>a</fo:block>");
        let pages = job.pages(&document(&set, &content));
        assert_eq!(pages[0].size.0, width * 1_000);
        let events = job.events.take();
        let found = events.iter().map(|e| (e.id.as_str(), e.param("master")));
        let expected = ("layout.repeated-page-master", Some("m"));
        assert_eq!(found.collect::<Vec<_>>(), [expected]);
    }
}

/// 6.4.5 and 5.10.4: what is left in the flow is left on the page. Both ways to say it
/// give the same page; from right to left the region is mirrored, not its left margin. But
/// `text-align="left"` is `start` in every writing mode (7.16.9), here the right side.
#[test]
fn the_flow_has_the_writing_mode_of_its_region() {
    let block = r#"<fo:block margin-left="20pt">a</fo:block><fo:block start-indent="20pt">a</fo:block><fo:block text-align="left">a</fo:block>"#;
    let find = |region: &str, sequence: &str| {
        let master = master(r#"margin="10pt""#, &format!("<fo:region-body {region}/>"));
        let job = Job::new();
        let pages = job.pages(&document(&master, &flow(sequence, block)));
        assert!(job.events.take().is_empty());
        let lines = lines(&pages[0]);
        lines.iter().map(|line| line.left).collect::<Vec<_>>()
    };
    // The body is 280 wide, a letter 6.
    let expected = [274_000, 254_000, 274_000];
    let mode = r#"writing-mode="rl-tb""#;
    let function = r#"writing-mode="from-page-master-region()""#;
    assert_eq!(find("", mode), expected);
    assert_eq!(find(mode, function), expected);
    assert_eq!(find("", function), [20_000, 20_000, 0]);
}

/// 6.4.8: each reference takes the pages after those of the one before it. The last one is
/// used for all others.
#[test]
fn every_page_has_the_reference_that_counts_for_it() {
    let page = |name: &str| {
        format!(
            r#"<fo:simple-page-master master-name="{name}" page-width="300pt" page-height="200pt"><fo:region-body/></fo:simple-page-master>"#
        )
    };
    let names = ["a", "b", "c"];
    let mut rng = Rng(3);
    for _ in 0..50 {
        let mut references = String::new();
        let mut expected = Vec::new();
        for _ in 0..rng.below(40) {
            let name = names[rng.below(3) as usize];
            let count = rng.below(4) as usize;
            references += &format!(
                r#"<fo:repeatable-page-master-reference master-reference="{name}" maximum-repeats="{count}"/>"#
            );
            expected.extend(vec![name; count]);
        }
        references += r#"<fo:single-page-master-reference master-reference="a"/>"#;
        expected.push("a");
        let set = format!(
            r#"{}<fo:page-sequence-master master-name="m">{references}</fo:page-sequence-master>"#,
            names.map(page).concat()
        );
        let tree = document(&set, &flow("", ""));
        let masters = PageMasters::compile(&tree);
        let choices = masters.select(&ComputedStyle::default(), "m", None);
        for index in 0..expected.len() + 3 {
            let page = PageFacts {
                index: index as u32,
                number: 1,
                first: false,
                last: false,
                blank: false,
            };
            let (master, is_meant) = choices.master(page);
            let wanted = expected.get(index);
            assert_eq!(master.name(), *wanted.unwrap_or(&"a"));
            assert_eq!(is_meant, wanted.is_some());
        }
    }
}

#[test]
fn a_body_without_room_is_an_error() {
    for (margins, size) in [
        (
            r#"margin-top="120pt" margin-bottom="80pt""#,
            "300pt wide and 0pt high",
        ),
        (r#"margin-left="310pt""#, "-10pt wide and 200pt high"),
    ] {
        let master = master("", &format!("\n<fo:region-body {margins}/>"));
        let tree = document(&master, &flow("", "<fo:block>a</fo:block>"));
        let error = Job::new().run(&tree).err().map(|error| error.to_string());
        let error = error.expect("test: an error");
        let begin = "Layout error: the region body of page master \"m\" at line 2, column 1 ";
        assert_eq!(error, format!("{begin}has no room: it is {size}"));
    }
}

/// The page is 300pt wide and 200pt high.
#[test]
fn a_body_beside_the_paper_is_reported() {
    for (margins, beyond) in [
        (r#"margin="0pt""#, None),
        (r#"margin-left="-5pt" margin-top="-7pt""#, Some("7pt")),
        (r#"margin-right="-300pt""#, Some("300pt")),
        (r#"margin-bottom="-1.5pt""#, Some("1.5pt")),
    ] {
        let master = master("", &format!("<fo:region-body {margins}/>"));
        let job = Job::new();
        job.pages(&document(&master, &flow("", "<fo:block>a</fo:block>")));
        let message = beyond.map(|beyond| {
            format!("the region body of page master \"m\" reaches {beyond} beyond the paper")
        });
        let events = job.events.take().into_iter();
        let found: Vec<_> = events.map(|event| event.message).collect();
        assert_eq!(found, Vec::from_iter(message), "{margins}");
    }
}

/// 7.21.2
#[test]
fn overflow_clips_the_body() {
    let content = flow("", r#"<fo:block line-height="250pt">a</fo:block>"#);
    for (value, clips, severity) in [
        ("auto", false, Severity::Warning),
        ("visible", false, Severity::Warning),
        ("scroll", false, Severity::Warning),
        ("hidden", true, Severity::Warning),
        ("error-if-overflow", true, Severity::Error),
    ] {
        let master = master("", &format!(r#"<fo:region-body overflow="{value}"/>"#));
        let job = Job::new();
        let pages = job.pages(&document(&master, &content));
        let first = &pages[0].nodes[0];
        let is_clip = matches!(
            first.kind,
            PageNodeKind::Viewport {
                transform: None,
                clip: true
            }
        );
        assert_eq!(is_clip, clips, "{value}");
        if clips {
            assert_eq!(first.rect, [0, 0, 300_000, 200_000]);
            assert_eq!(first.end as usize, pages[0].nodes.len());
        }
        let events = job.events.take();
        let events: Vec<_> = events.iter().map(|e| (e.id.as_str(), e.severity)).collect();
        assert_eq!(events, [("layout.content-overflow", severity)], "{value}");
    }
}

/// 6.4.14: the background of the body is on that of the other regions, also on a blank
/// page.
#[test]
fn regions_have_backgrounds() {
    let master = master(
        r#"margin="10pt""#,
        r##"<fo:region-body background-color="#ffffff"/><fo:region-after extent="20pt"/><fo:region-start extent="30pt" background-color="#ff0000"/>"##,
    );
    let content = r#"<fo:block>a</fo:block><fo:block break-before="odd-page">b</fo:block>"#;
    let pages = Job::new().pages(&document(&master, &flow("", content)));
    assert_eq!(pages.len(), 3);
    for page in &pages {
        let rects: Vec<_> = page.nodes.iter().map(|node| node.rect).collect();
        let expected = [
            [10_000, 10_000, 30_000, 180_000],
            [10_000, 10_000, 280_000, 180_000],
        ];
        assert_eq!(rects[..2], expected);
        assert_eq!(page.nodes.len() == 2, page.blank);
    }
}

/// The flow goes into the region body with its name, or else into the first one.
#[test]
fn a_flow_finds_its_region_body() {
    let bodies =
        r#"<fo:region-body region-name="one"/><fo:region-body region-name="two" margin="10pt"/>"#;
    let double = ("fo.unsupported-element", "element", "region-body");
    let unknown = ("layout.unknown-flow-name", "flow", "three");
    for (name, left, expected) in [
        ("one", 0, vec![double]),
        ("two", 10_000, vec![double]),
        ("three", 0, vec![double, unknown]),
    ] {
        let sequence = flow("", "<fo:block>a</fo:block>").replace("xsl-region-body", name);
        let job = Job::new();
        let pages = job.pages(&document(&master("", bodies), &sequence));
        assert_eq!(pages[0].nodes[0].rect[0], left, "{name}");
        let events = job.events.take();
        let found = events.iter().map(|event| {
            let (_, param, _) = expected.iter().find(|e| e.0 == event.id.as_str())?;
            Some((event.id.as_str(), *param, event.param(param)?))
        });
        let found: Vec<_> = found.collect();
        assert_eq!(
            found,
            expected.iter().copied().map(Some).collect::<Vec<_>>()
        );
    }
}

/// Region bodies of blank pages have names of their own in many stylesheets.
#[test]
fn only_masters_with_text_need_a_body_for_the_flow() {
    let page = |name: &str| {
        format!(
            r#"<fo:simple-page-master master-name="{name}" page-width="200pt" page-height="100pt"><fo:region-body region-name="{name}-body"/></fo:simple-page-master>"#
        )
    };
    let set = format!(
        r#"{}{}{}<fo:page-sequence-master master-name="m"><fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="blank" blank-or-not-blank="blank"/><fo:conditional-page-master-reference master-reference="one" page-position="first"/><fo:conditional-page-master-reference master-reference="two" odd-or-even="odd"/><fo:conditional-page-master-reference master-reference="two"/></fo:repeatable-page-master-alternatives></fo:page-sequence-master>"#,
        page("blank"),
        page("one"),
        page("two"),
    );
    let sequence = flow("", "<fo:block>a</fo:block>").replace("xsl-region-body", "one-body");
    let job = Job::new();
    job.pages(&document(&set, &sequence));
    let events = job.events.take();
    let found: Vec<_> = events.iter().map(|event| event.message.as_str()).collect();
    let expected = r#"page master "two" has no fo:region-body with the name "one-body"; the flow is laid out in "two-body""#;
    assert_eq!(found, [expected]);
}

/// A region body can have static content like the other regions (6.4.1.4 and 6.4.1.5), as
/// that of the blank pages of the DocBook stylesheets. The body with the text has none.
#[test]
fn a_blank_page_has_the_static_content_of_its_body() {
    let set = r#"<fo:simple-page-master master-name="text" page-width="200pt" page-height="100pt"><fo:region-body/></fo:simple-page-master><fo:simple-page-master master-name="blank" page-width="200pt" page-height="100pt"><fo:region-body region-name="blank-body" margin-left="50pt" margin-top="30pt"/></fo:simple-page-master><fo:page-sequence-master master-name="m"><fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="blank" blank-or-not-blank="blank"/><fo:conditional-page-master-reference master-reference="text"/></fo:repeatable-page-master-alternatives></fo:page-sequence-master>"#;
    let content = |name: &str, text: &str| {
        format!(
            r#"<fo:static-content flow-name="{name}"><fo:block font="10pt Courier" line-height="12pt">{text}</fo:block></fo:static-content>"#
        )
    };
    let statics = content("blank-body", "left blank <fo:page-number/>")
        + &content("xsl-region-body", "never")
        + &content("nowhere", "never");
    let text = r#"<fo:block>a</fo:block><fo:block break-before="odd-page">b</fo:block><fo:block break-before="odd-page">c</fo:block>"#;
    let sequence = flow("", text).replacen("<fo:flow", &format!("{statics}<fo:flow"), 1);
    let job = Job::new();
    let pages = job.pages(&document(set, &sequence));
    let found = pages.iter().map(|page| {
        let line = &lines(page)[0];
        (line.text.clone(), line.left, line.top)
    });
    // The body of a blank page begins at 50 and 30, and `lines` counts from 10 and 10.
    let expected = [
        ("a", -10_000, -10_000),
        ("left blank 2", 40_000, 20_000),
        ("b", -10_000, -10_000),
        ("left blank 4", 40_000, 20_000),
        ("c", -10_000, -10_000),
    ]
    .map(|(text, left, top)| (text.to_owned(), left, top));
    assert_eq!(found.collect::<Vec<_>>(), expected);
    let events = job.events.take();
    let found: Vec<_> = events.iter().map(|event| event.message.as_str()).collect();
    let expected = [
        "the region \"xsl-region-body\" has the flow; the static content for it is left out",
        "no page master has a region with the name \"nowhere\"; the static content for it is \
         left out",
    ];
    assert_eq!(found, expected);
}

/// A page sequence without a flow has one page, and as many more as are asked for.
#[test]
fn a_sequence_without_a_flow_is_counted() {
    let sequence = |force: &str| {
        format!(r#"<fo:page-sequence master-reference="m" format="i" force-page-count="{force}"/>"#)
    };
    let sequences = sequence("even") + &sequence("no-force");
    let pages = Job::new().pages(&document(&master("", "<fo:region-body/>"), &sequences));
    let labels: Vec<_> = pages.iter().map(|page| &*page.label).collect();
    assert_eq!(labels, ["i", "ii", "iii"]);
}

/// Texts of any length on pages of any size, turned or not and aligned in any way: every
/// line is inside of its body, and nothing is lost.
#[test]
fn random_bodies_hold_their_lines() {
    let mut rng = Rng(5);
    for seed in 0..300 {
        let turns = rng.below(4) * 90;
        let orientation = rng.below(4) * 90;
        let align = ["before", "center", "after"][rng.below(3) as usize];
        let mode = ["lr-tb", "rl-tb"][rng.below(2) as usize];
        let [width, height, left, top] = [80, 80, 0, 0].map(|least| least + rng.below(60));
        let master = format!(
            r#"<fo:simple-page-master master-name="m" writing-mode="{mode}" page-width="{}pt" page-height="{}pt" margin="{top}pt 3pt 4pt {left}pt" reference-orientation="{orientation}"><fo:region-body margin="2pt" reference-orientation="{turns}" display-align="{align}"/></fo:simple-page-master>"#,
            width + left + 7,
            height + top + 8,
        );
        let count = 1 + rng.below(60) as usize;
        let content = format!("<fo:block>{}</fo:block>", vec!["abc"; count].join(" "));
        let tree = document(&master, &flow("", &content));
        let pages: Vec<PageArea> = Job::new().pages(&tree);
        let body = geometry(&tree, 0).body;
        let [x, y, w, h] = body.rect.map(|at| at as i32);
        let mut words = 0;
        for page in &pages {
            let first = &page.nodes[0];
            let is_turned = matches!(first.kind, PageNodeKind::Viewport { .. });
            assert_eq!(is_turned, !(turns + orientation).is_multiple_of(360));
            for node in &page.nodes {
                let rect = match &node.kind {
                    PageNodeKind::Line { .. } => node.rect,
                    PageNodeKind::Text(run) => {
                        let glyphs = run.line.positions().filter(|g| g.cluster_text == "a");
                        words += glyphs.count();
                        continue;
                    }
                    _ => continue,
                };
                let [left, top, across, down] = if is_turned {
                    on_page(first, rect)
                } else {
                    rect
                };
                let is_inside =
                    left >= x && top >= y && left + across <= x + w && top + down <= y + h;
                assert!(is_inside, "seed {seed}: {rect:?} in {:?}", body.rect);
            }
        }
        assert_eq!(words, count, "seed {seed}");
    }
}
