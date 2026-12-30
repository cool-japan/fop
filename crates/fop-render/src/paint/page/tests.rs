//! What the walker tells a painter, for pages made by hand

use super::*;
use crate::paint::Shape;
use crate::paint::{Dash, Segment};
use crate::sheet::{all, background, clip, late, link, png, turn, turn_left, Nodes, Sheet};
use fop_types::Color;

/// Writes down what it is told.
#[derive(Default)]
struct Log(Vec<String>);

fn rectangle(frame: Frame) -> String {
    format!("{} {} {} {}", frame.x, frame.y, frame.width, frame.height)
}

fn color(color: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

fn points(path: &[Segment]) -> String {
    let points = path.iter().filter_map(|segment| match segment {
        Segment::Move((x, y)) | Segment::Line((x, y)) => Some(format!(" {x},{y}")),
        Segment::Curve(..) => Some(" curve".to_string()),
        Segment::Close => None,
    });
    format!("path{}", points.collect::<String>())
}

impl Painter for Log {
    fn begin_clip(&mut self, frame: Frame) {
        self.0.push(format!("clip {}", rectangle(frame)));
    }

    fn end_clip(&mut self) {
        self.0.push("/clip".to_string());
    }

    fn begin_clip_path(&mut self, path: &[Segment], _is_even_odd: bool) {
        self.0.push(format!("clip {}", points(path)));
    }

    fn begin_transform(&mut self, matrix: Matrix) {
        self.0.push(format!("turn {matrix:?}"));
    }

    fn end_transform(&mut self) {
        self.0.push("/turn".to_string());
    }

    fn begin_opacity(&mut self, opacity: f64) {
        self.0.push(format!("group {opacity}"));
    }

    fn end_opacity(&mut self) {
        self.0.push("/group".to_string());
    }

    fn begin_link(&mut self, link: &LinkArea<'_>) {
        let visible = link.visible.map(rectangle);
        self.0.push(format!("link {:?} {visible:?}", link.target));
    }

    fn end_link(&mut self) {
        self.0.push("/link".to_string());
    }

    fn shape(&mut self, shape: &Shape) {
        self.0.push(match shape {
            Shape::Rectangle { frame, color: c } => {
                format!("{} {}", color(*c), rectangle(*frame))
            }
            Shape::Path { segments, color: c } => {
                format!("{} {}", color(*c), points(segments))
            }
            Shape::Line { color: c, dash, .. } => {
                let dash = match dash {
                    Dash::Dashes { .. } => "dashes",
                    Dash::Dots { .. } => "dots",
                };
                format!("{} {dash}", color(*c))
            }
        });
    }

    fn text(&mut self, run: &TextRun<'_>) {
        let text = fop_layout::area::line_text(run.line);
        self.0.push(format!("{text:?} {} {}", run.x, run.baseline));
    }

    fn image(&mut self, _image: ImageId, frame: Frame) {
        self.0.push(format!("image {}", rectangle(frame)));
    }

    fn tiles(&mut self, _image: ImageId, tiles: &Tiles) {
        let (area, first) = (rectangle(tiles.area), rectangle(tiles.first));
        let counts = (tiles.columns, tiles.rows);
        self.0.push(format!("tiles {area} from {first} {counts:?}"));
    }

    fn late(&mut self, place: u32, around: &Surroundings) {
        self.0.push(format!("late {place} {around:?}"));
    }

    fn begin_part(&mut self, _node: &PageNode) {
        self.0.push("part".to_string());
    }
}

const PAGE: (i32, i32) = (200_000, 100_000);

fn painted_with(sheet: &Sheet, nodes: &[PageNode], late: &LateContent) -> Result<Vec<String>> {
    let mut log = Log::default();
    let mut walker = PageWalker::new(&sheet.fo, &sheet.conversion);
    walker.paint(nodes, late, Surroundings::page(PAGE), &mut log)?;
    log.0.retain(|line| line != "part");
    Ok(log.0)
}

fn painted(sheet: &Sheet, nodes: &Nodes) -> Vec<String> {
    painted_with(sheet, nodes, &LateContent::new()).expect("test: painted")
}

/// The edges of descendants end before those of what is around them, each kind for itself.
#[test]
fn areas_are_nested() {
    let sheet = Sheet::new(&[
        ("a", r##"background-color="#010101" opacity="0.5""##),
        ("t", r#"font="10pt Courier""#),
    ]);
    let content = sheet.block(
        "a",
        [1.0, 2.0, 30.0, 10.0],
        sheet.text("t", "x", (3.0, 9.0)),
    );
    let nodes = all([
        clip([5.0, 5.0, 50.0, 40.0], content),
        sheet.text("t", "y", (0.0, 50.0)),
    ]);
    let expected = [
        "clip 5 5 50 40",
        "group 0.5",
        "#010101 1 2 30 10",
        "\"x\" 3 9",
        "/group",
        "/clip",
        "\"y\" 0 50",
    ];
    assert_eq!(painted(&sheet, &nodes), expected);

    let mut log = Log::default();
    let mut walker = PageWalker::new(&sheet.fo, &sheet.conversion);
    let around = Surroundings::page(PAGE);
    let result = walker.paint(&nodes, &LateContent::new(), around, &mut log);
    result.expect("test: painted");
    // The clip and the text beside it
    let parts = log.0.iter().filter(|line| *line == "part").count();
    assert_eq!((parts, log.0[0].as_str()), (2, "part"));
}

/// 4.2.3: the background fills the padding rectangle, and nothing is outside of the border
/// rectangle.
#[test]
fn borders_are_inside_of_the_border_rectangle() {
    let sheet = Sheet::new(&[(
        "a",
        r##"background-color="#eeeeee" border="4pt solid #0000ff""##,
    )]);
    let nodes = sheet.block("a", [10.0, 20.0, 100.0, 50.0], Vec::new());
    let expected = [
        "#eeeeee 14 24 92 42",
        "#0000ff path 10,20 110,20 110,70 10,70 14,24 106,24 106,66 14,66",
    ];
    let mut found = painted(&sheet, &nodes);
    // The direction of the hole does not matter.
    let sorted = |line: &str| {
        let mut words: Vec<_> = line.split(' ').map(str::to_owned).collect();
        words.sort();
        words
    };
    assert_eq!(found.remove(0), expected[0]);
    assert_eq!(found.len(), 1);
    assert_eq!(sorted(&found[0]), sorted(expected[1]));
}

/// Where two sides meet, the edge goes from the outer corner to the inner one.
#[test]
fn corners_are_mitred() {
    let sheet = Sheet::new(&[(
        "a",
        r##"border-top="10pt solid #ff0000" border-right="4pt solid #00ff00"
            border-bottom="6pt solid #0000ff" border-left="14pt solid #ffff00""##,
    )]);
    let nodes = sheet.block("a", [0.0, 0.0, 100.0, 50.0], Vec::new());
    let corners = |points: &str| {
        let mut points: Vec<_> = points.split(' ').map(str::to_owned).collect();
        points.sort();
        points
    };
    let mut found = painted(&sheet, &nodes);
    found.sort();
    let mut expected = [
        ("#ff0000", "0,0 100,0 96,10 14,10"),
        ("#00ff00", "100,0 100,50 96,44 96,10"),
        ("#0000ff", "0,50 100,50 96,44 14,44"),
        ("#ffff00", "0,0 0,50 14,44 14,10"),
    ];
    expected.sort_unstable();
    assert_eq!(found.len(), 4);
    for (found, (color, points)) in found.iter().zip(expected) {
        let (found_color, found_points) = found.split_once(" path ").expect("test: a path");
        assert_eq!(found_color, color);
        assert_eq!(corners(found_points), corners(points));
    }
}

/// An open side has no border, and what is beside it goes to the edge.
#[test]
fn open_sides_have_no_border() {
    let sheet = Sheet::new(&[(
        "a",
        r##"background-color="#eeeeee" border="4pt solid #0000ff" x-border-radius="3pt""##,
    )]);
    let place = [10.0, 20.0, 100.0, 50.0];
    let whole = sheet.block("a", place, Vec::new());
    let is_round = |lines: &[String]| lines.iter().any(|line| line.contains("curve"));
    assert!(is_round(&painted(&sheet, &whole)));

    let middle = sheet.open_block("a", place, [true, false, true, false], Vec::new());
    let found = painted(&sheet, &middle);
    assert!(!is_round(&found));
    assert_eq!(found[0], "#eeeeee 14 20 92 50");
    let mut sides = found[1..].to_vec();
    sides.sort();
    assert_eq!(sides, ["#0000ff 10 20 4 50", "#0000ff 106 20 4 50"]);
}

/// `visibility` hides what an object paints, but not a visible object inside of it.
#[test]
fn hidden_areas_keep_their_descendants() {
    let sheet = Sheet::new(&[
        ("h", r##"background-color="#eeeeee" visibility="hidden""##),
        ("c", r##"background-color="#eeeeee" visibility="collapse""##),
        ("v", r##"background-color="#010203" color="#ff0000""##),
    ]);
    let place = [0.0, 0.0, 10.0, 10.0];
    let inside = all([
        sheet.text("h", "hidden", (0.0, 8.0)),
        sheet.rule("h", place),
        sheet.block("c", place, Vec::new()),
        sheet.block("v", place, Vec::new()),
        sheet.rule("v", [1.0, 2.0, 30.0, 0.5]),
    ]);
    let nodes = sheet.block("h", place, inside);
    let expected = ["#010203 0 0 10 10", "#ff0000 1 2 30 0.5"];
    assert_eq!(painted(&sheet, &nodes), expected);
}

/// What can be clicked is cut by all clips around it, on the page and not in the content.
#[test]
fn links_are_where_they_are_seen() {
    let uri = |text: &str| LinkTarget::Uri(text.into());
    let sheet = Sheet::new(&[]);
    // (x, y) of the content is (y, 100 - x) on the page.
    let turned = turn_left(
        100.0,
        all([
            link(uri("a"), [10.0, 20.0, 30.0, 5.0], Vec::new()),
            link(uri("b"), [80.0, 150.0, 30.0, 5.0], Vec::new()),
        ]),
    );
    let nodes = clip([0.0, 0.0, 22.0, 100.0], turned);
    let expected = [
        "clip 0 0 22 100",
        "turn [0.0, -1.0, 1.0, 0.0, 0.0, 100.0]",
        r#"link Uri("a") Some("20 60 2 30")"#,
        "/link",
        r#"link Uri("b") None"#,
        "/link",
        "/turn",
        "/clip",
    ];
    assert_eq!(painted(&sheet, &nodes), expected);
}

/// First the inner matrix, then the outer one
#[test]
fn places_for_later_content_know_what_is_around_them() {
    let sheet = Sheet::new(&[("a", r#"opacity="0.5""#), ("t", r#"font="10pt Courier""#)]);
    let moved = turn([2.0, 0.0, 0.0, 2.0, 10.0, 20.0], late(7));
    let nodes = clip([0.0, 0.0, 50.0, 60.0], turn_left(100.0, moved));
    let nodes = sheet.block("a", [0.0; 4], nodes);
    let found = painted(&sheet, &nodes);
    // (1, 0) of the content is (12, 20) in the middle and (20, 88) on the page.
    let around = Surroundings {
        matrix: [0.0, -2.0, 2.0, 0.0, 20.0, 90.0],
        visible: Some(Frame::new(0.0, 0.0, 50.0, 60.0)),
        is_shown: true,
    };
    let expected = format!("late 7 {around:?}");
    assert!(found.contains(&expected), "{found:?}");

    // What is known already is in its place.
    let content = LateContent::from([(7, sheet.text("t", "12", (1.0, 2.0)))]);
    let found = painted_with(&sheet, &nodes, &content).expect("test: painted");
    let expected = [
        "group 0.5",
        "clip 0 0 50 60",
        "turn [0.0, -1.0, 1.0, 0.0, 0.0, 100.0]",
        "turn [2.0, 0.0, 0.0, 2.0, 10.0, 20.0]",
        "\"12\" 1 2",
        "/turn",
        "/turn",
        "/clip",
        "/group",
    ];
    assert_eq!(found, expected);
}

#[test]
fn nodes_have_to_be_a_tree() {
    let sheet = Sheet::new(&[("a", "")]);
    let block = |inside| sheet.block("a", [0.0; 4], inside);
    let mut nodes = all([block(block(Vec::new())), block(Vec::new())]);
    // The second one ends behind the first one, which is around it.
    nodes[1].end = 3;
    let error = painted_with(&sheet, &nodes, &LateContent::new()).expect_err("test: no tree");
    let expected = "Layout error: node 1 of a page ends at 3, that around it at 2";
    assert_eq!(error.to_string(), expected);
    // Its own number would be an endless loop for some readers.
    nodes[1].end = 1;
    assert!(painted_with(&sheet, &nodes, &LateContent::new()).is_err());
}

#[test]
fn backgrounds_are_repeated_and_placed() {
    let image = background(&png(20, &[[255, 0, 0]; 200]));
    let style = |more: &str| format!(r#"{image} border="2pt solid black" {more}"#);
    let styles = [
        style(""),
        style(r#"background-repeat="repeat-x" background-position-vertical="100%""#),
        style(r#"background-repeat="no-repeat" background-position-horizontal="50%""#),
        style(r#"background-repeat="no-repeat" background-position-horizontal="-5pt""#),
    ];
    let ids = ["a", "b", "c", "d"];
    let styles: Vec<_> = ids
        .into_iter()
        .zip(styles.iter().map(String::as_str))
        .collect();
    let sheet = Sheet::new(&styles);
    // The padding rectangle is 50 by 24, the image 20 by 10.
    let found = ids.map(|id| {
        let nodes = sheet.block(id, [0.0, 0.0, 54.0, 28.0], Vec::new());
        let mut found = painted(&sheet, &nodes);
        // The border
        found.pop();
        found
    });
    assert_eq!(found[0], ["tiles 2 2 50 24 from 2 2 20 10 (3, 3)"]);
    assert_eq!(found[1], ["tiles 2 16 50 10 from 2 16 20 10 (3, 1)"]);
    assert_eq!(found[2], ["image 17 2 20 10"]);
    assert_eq!(found[3], ["clip 2 2 15 10", "image -3 2 20 10", "/clip"]);
    assert_eq!(sheet.reported(), []);
}

/// Each object reports once what is not possible, however many areas it has.
#[test]
fn backgrounds_that_are_not_possible_are_reported() {
    let image = background(&png(1, &[[255, 0, 0]]));
    let fixed = format!(r#"{image} background-attachment="fixed""#);
    let gradient = r##"background-image="linear-gradient(red, blue)""##;
    let sheet = Sheet::new(&[
        ("f", &fixed),
        ("g", gradient),
        ("m", r#"background-image="url(file:///missing.png)""#),
    ]);
    let place = [0.0, 0.0, 10.0, 10.0];
    let twice = |id| {
        all([
            sheet.block(id, place, Vec::new()),
            sheet.block(id, place, Vec::new()),
        ])
    };
    assert_eq!(painted(&sheet, &twice("f")).len(), 2);
    let ids = |reported: Vec<(String, String)>| -> Vec<String> {
        reported.into_iter().map(|(id, _)| id).collect()
    };
    assert_eq!(ids(sheet.reported()), ["render.background-left-out"]);
    assert_eq!(painted(&sheet, &twice("m")), [""; 0]);
    assert_eq!(ids(sheet.reported()), ["resources.denied"]);
    assert_eq!(painted(&sheet, &twice("g")), [""; 0]);
    assert_eq!(ids(sheet.reported()), ["render.background-left-out"]);
}

#[test]
fn matrices_go_from_the_inside_to_the_outside() {
    let moved: Matrix = [1.0, 0.0, 0.0, 1.0, 5.0, 7.0];
    let turned: Matrix = [0.0, -1.0, 1.0, 0.0, 0.0, 100.0];
    let both = concat(moved, turned);
    // (1, 2) goes to (6, 9) and then to (9, 94).
    assert_eq!(apply(both, (1.0, 2.0)), (9.0, 94.0));
    let back = inverse(both).expect("test: can be undone");
    assert_eq!(apply(back, (9.0, 94.0)), (1.0, 2.0));
    assert_eq!(inverse([1.0, 2.0, 2.0, 4.0, 0.0, 0.0]), None);
    // The same with y from the bottom: (6, 98) to (9, 6)
    assert_eq!(apply(upwards(both, 100.0), (1.0, 98.0)), (9.0, 6.0));
    let frame = bounds(turned, Frame::new(10.0, 20.0, 30.0, 5.0));
    assert_eq!(frame, Frame::new(20.0, 60.0, 5.0, 30.0));
}

/// A place in the content of another one would never be filled.
#[test]
fn places_in_later_content_are_an_error() {
    let sheet = Sheet::new(&[]);
    let content = LateContent::from([(7, late(8))]);
    let error = painted_with(&sheet, &late(7), &content).expect_err("test: nested");
    let expected = "Layout error: place 8 is in the content of another place for later content";
    assert_eq!(error.to_string(), expected);
}

/// Without a rounded border the background has no round corner either, or there would be gaps
/// between them. Each corner is judged by the two borders that meet there.
#[test]
fn corners_that_cannot_be_round_are_reported() {
    let image = background(&png(1, &[[255, 0, 0]]));
    let round = r##"x-border-radius="5pt" border="2pt solid black" background-color="#eeeeee""##;
    let unequal = format!(r#"{round} border-left="4pt solid red""#);
    let sheet = Sheet::new(&[
        ("round", round),
        ("unequal", &unequal),
        (
            "dashed",
            r#"x-border-radius="5pt" border="2pt dashed black""#,
        ),
        ("image", &format!("{round} {image}")),
    ]);
    let nodes = |id: &str| sheet.block(id, [0.0, 0.0, 50.0, 40.0], Vec::new());
    let check = |id: &str, round_corners: usize, count: usize| {
        let found = painted(&sheet, &all([nodes(id), nodes(id)]));
        // The background, or otherwise the border
        let curves = found[0].matches("curve").count();
        assert_eq!(curves, round_corners, "{id} {found:?}");
        let reported = sheet.reported();
        let ids: Vec<&str> = reported.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["render.corners-left-out"; count], "{id}");
    };
    check("round", 4, 0);
    check("unequal", 2, 1);
    check("dashed", 0, 1);
    check("image", 4, 0);

    // The three black sides are one strip, with two curves outside and two inside.
    let found = painted(&sheet, &nodes("unequal"));
    assert_eq!(found[0], "#eeeeee path 4,2 45,2 curve 48,35 curve 4,38");
    let strip = "#000000 path 0,0 45,0 curve 50,35 curve 0,40 4,38 45,38 curve 48,5 curve 4,2";
    assert_eq!(found[1..], [strip, "#ff0000 path 0,40 0,0 4,2 4,38"]);
}

/// The background, and so its image, is that of the padding rectangle, whose corners are round
/// inside of a rounded border.
#[test]
fn images_of_backgrounds_are_cut_off_by_rounded_corners() {
    let image = background(&png(1, &[[255, 0, 0]]));
    let style = format!(r#"x-border-radius="5pt" border="2pt solid black" {image}"#);
    let sheet = Sheet::new(&[("a", &style)]);
    let nodes = sheet.block("a", [0.0, 0.0, 50.0, 40.0], Vec::new());
    let found = painted(&sheet, &nodes);
    let path = "path 2,5 curve 45,2 curve 48,35 curve 5,38 curve";
    assert_eq!(found[0], format!("clip {path}"));
    assert!(found[1].starts_with("tiles 2 2 46 36 from"), "{found:?}");
    assert_eq!(found[2], "/clip");
    assert!(sheet.reported().is_empty());
}

#[derive(Default)]
struct Kept(Vec<fop_layout::area::PageArea>);

impl fop_layout::area::PageSink for Kept {
    fn page(&mut self, page: fop_layout::area::PageArea) -> Result<()> {
        self.0.push(page);
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> Result<()> {
        panic!("test: no citations")
    }
}

/// 6.13.6: the content of a marker inherits from the place where it is retrieved, so it can be
/// in a hidden block. What is hidden itself stays so.
#[test]
fn retrieved_markers_are_as_visible_as_their_place() {
    let source = |hidden: &str| {
        let data = crate::svg::base64_encode(&png(1, &[[255, 0, 0]]));
        let image = |more: &str| {
            format!(r#"<fo:external-graphic src="url(data:image/png;base64,{data})" {more}/>"#)
        };
        format!(
            r##"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>
            <fo:simple-page-master master-name="p"><fo:region-body margin-top="50pt"/>
            <fo:region-before extent="50pt"/></fo:simple-page-master></fo:layout-master-set>
            <fo:page-sequence master-reference="p">
            <fo:static-content flow-name="xsl-region-before"><fo:block visibility="{hidden}">
            <fo:retrieve-marker retrieve-class-name="m"/></fo:block></fo:static-content>
            <fo:flow flow-name="xsl-region-body"><fo:block visibility="hidden">
            <fo:marker marker-class-name="m"><fo:block background-color="#ffff00">a{}
            <fo:basic-link external-destination="http://example.com/">b</fo:basic-link>
            </fo:block><fo:block visibility="visible">c{}</fo:block>
            <fo:table table-layout="fixed" width="50pt" border-collapse="collapse"
            border="1pt solid #0000ff"><fo:table-body><fo:table-cell><fo:block/></fo:table-cell>
            </fo:table-body></fo:table></fo:marker></fo:block></fo:flow></fo:page-sequence>
            </fo:root>"##,
            image(""),
            image(""),
        )
    };
    let counts = |hidden| {
        let sheet = Sheet::of(&source(hidden));
        let mut pages = Kept::default();
        let layout = fop_layout::flow::DocumentLayout::new(&sheet.fo, sheet.conversion.services());
        layout.run(&mut pages).expect("test: laid out");
        let found = painted(&sheet, &pages.0[0].nodes);
        ["#ffff00", "image", "link", "#0000ff", "\""].map(|start| {
            let lines = found.iter().filter(|line| line.starts_with(start));
            lines.count()
        })
    };
    let [background, images, links, borders, texts] = counts("visible");
    assert_eq!([background, images, links], [1, 2, 1]);
    assert!(borders >= 4 && texts >= 3, "{borders} {texts}");
    // Only the text and the image of the second block, which says so
    assert_eq!(counts("hidden"), [0, 1, 0, 0, 1]);
}
