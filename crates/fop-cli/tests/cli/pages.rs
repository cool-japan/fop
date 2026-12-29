//! What is on the pages that the program writes, read back from the PDF files
//!
//! All positions are worked out from the documents, in points from the top left corner. The
//! baseline of a line lies `(line-height + (ascender - descender) * size) / 2` below its
//! top, with 0.511 for Helvetica and 0.472 for Courier from the AFM files.

use crate::common::{contains, Dir, ONE_PAGE};
use crate::pdf::probe::{Page, Probe, Target, Word};
use crate::support::bmp;
use crate::support::build_font::FontBuilder;

/// A document on pages of 300 by 200 points with margins of 20 points
fn document(static_content: &str, flow: &str) -> String {
    format!(
        r##"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="Helvetica" font-size="10pt" line-height="12pt">
<fo:layout-master-set><fo:simple-page-master master-name="m" page-width="300pt" page-height="200pt">
<fo:region-body margin="20pt"/><fo:region-before extent="20pt"/><fo:region-after extent="20pt"/>
</fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="m">{static_content}<fo:flow flow-name="xsl-region-body">{flow}</fo:flow></fo:page-sequence></fo:root>"##
    )
}

/// The pages of a document. No warning may be there.
fn pages(dir: &Dir, document: &str, options: &[&str]) -> Vec<Page> {
    dir.write("pages.fo", document);
    let mut arguments = vec!["pages.fo", "pages.pdf"];
    arguments.extend(options);
    let run = dir.fop(&arguments).expect_code(0);
    assert!(!run.stderr.contains("arning"), "{}", run.stderr);
    let probe = Probe::load(&dir.read("pages.pdf"));
    probe.expect("test: a readable PDF").pages
}

#[track_caller]
fn word<'p>(page: &'p Page, text: &str) -> &'p Word {
    let mut found = page.words.iter().filter(|word| word.text == text);
    let word = found.next();
    assert!(found.next().is_none(), "\"{text}\" is there twice");
    word.unwrap_or_else(|| panic!("\"{text}\" is not in {:?}", texts(page)))
}

fn texts(page: &Page) -> Vec<&str> {
    page.words.iter().map(|word| word.text.as_str()).collect()
}

#[track_caller]
fn near(value: f64, expected: f64) {
    assert!((value - expected).abs() < 0.02, "{value} {expected}");
}

const RED: [f64; 3] = [1.0, 0.0, 0.0];
const BLUE: [f64; 3] = [0.0, 0.0, 1.0];

/// What the flow says holds in blocks, tables, lists and inlines in it, unless they say
/// something else. The sizes of 150% and 0.5em count from that of the parent.
#[test]
fn properties_are_inherited() {
    let content = r#"<fo:block-container font-family="Courier" font-size="20pt" color="red" font-weight="bold" line-height="30pt" text-align="end">
<fo:block><fo:block>nested</fo:block></fo:block>
<fo:table table-layout="fixed" width="260pt"><fo:table-body><fo:table-row><fo:table-cell><fo:block>cell</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>
<fo:list-block><fo:list-item><fo:list-item-label end-indent="200pt"><fo:block/></fo:list-item-label><fo:list-item-body start-indent="70pt"><fo:block>item</fo:block></fo:list-item-body></fo:list-item></fo:list-block>
<fo:block font-size="50%" color="blue" font-weight="normal"><fo:inline font-size="1.5em">own</fo:inline></fo:block>
</fo:block-container>"#;
    let dir = Dir::new();
    let pages = pages(&dir, &document("", content), &[]);
    assert_eq!(pages.len(), 1);
    // Every line is 30pt high.
    let baseline = |line: f64, size: f64| 20.0 + 30.0 * line + (30.0 + 0.472 * size) / 2.0;
    for (line, text) in ["nested", "cell", "item"].into_iter().enumerate() {
        let word = word(&pages[0], text);
        assert_eq!(
            (word.font.as_str(), word.fill),
            ("Courier-Bold", RED),
            "{text}"
        );
        near(word.size, 20.0);
        near(word.x1, 280.0);
        near(word.x0, 280.0 - 12.0 * text.len() as f64);
        near(word.baseline, baseline(line as f64, 20.0));
    }
    let own = word(&pages[0], "own");
    assert_eq!((own.font.as_str(), own.fill), ("Courier", BLUE));
    near(own.size, 15.0);
    near(own.x1, 280.0);
}

#[test]
fn colours_weights_families_and_japanese() {
    let dir = Dir::new();
    std::fs::create_dir(dir.path("fonts")).expect("test: directory");
    let japanese = FontBuilder::new("Maru").chars("日本語の文章。", 1000);
    dir.write("fonts/maru.ttf", japanese.build());
    let content = r##"<fo:block><fo:inline color="#ff0000">red</fo:inline> <fo:inline font-weight="bold">bold</fo:inline> <fo:inline font-family="serif">serif</fo:inline> <fo:inline font-family="monospace" font-style="italic">mono</fo:inline> <fo:inline font-family="Nowhere, Times" font-weight="700" font-style="italic" color="blue">times</fo:inline></fo:block>
<fo:block font-family="Helvetica, Maru" color="blue">日本語の文章。</fo:block>"##;
    let options = ["--font-dir", "fonts"];
    let pages = pages(&dir, &document("", content), &options);
    let page = &pages[0];
    for (text, font, colour) in [
        ("red", "Helvetica", RED),
        ("bold", "Helvetica-Bold", [0.0; 3]),
        ("serif", "Times-Roman", [0.0; 3]),
        ("mono", "Courier-Oblique", [0.0; 3]),
        ("times", "Times-BoldItalic", BLUE),
    ] {
        let word = word(page, text);
        assert_eq!((word.font.as_str(), word.fill), (font, colour), "{text}");
        near(word.size, 10.0);
    }
    // Courier has 600 units per letter.
    let mono = word(page, "mono");
    near(mono.x1 - mono.x0, 24.0);
    // Seven characters, each as wide as the font is high
    let japanese = word(page, "日本語の文章。");
    assert_eq!(japanese.font, "Maru");
    assert!(contains(&dir.read("pages.pdf"), "+Maru"), "not embedded");
    assert_eq!(japanese.fill, BLUE);
    near(japanese.x0, 20.0);
    near(japanese.x1, 90.0);
}

/// A header of 20pt and three rows of 40pt fit into the 160pt of a page. The background of
/// a cell covers its padding.
#[test]
fn tables_with_heights_padding_and_page_breaks() {
    let rows = (1..=7).map(|row| {
        format!(
            r##"<fo:table-row height="40pt"><fo:table-cell padding="5pt" background-color="#ff0000"><fo:block>row{row}</fo:block></fo:table-cell><fo:table-cell padding="5pt" display-align="after"><fo:block>end{row}</fo:block></fo:table-cell></fo:table-row>"##
        )
    });
    let rows: String = rows.collect();
    let table = format!(
        r#"<fo:table table-layout="fixed" width="260pt" border-collapse="separate"><fo:table-column column-width="100pt"/><fo:table-column column-width="160pt"/><fo:table-header><fo:table-row height="20pt"><fo:table-cell number-columns-spanned="2"><fo:block>title</fo:block></fo:table-cell></fo:table-row></fo:table-header><fo:table-body>{rows}</fo:table-body></fo:table>"#
    );
    let dir = Dir::new();
    let pages = pages(&dir, &document("", &table), &[]);
    let on_pages: Vec<_> = pages.iter().map(texts).collect();
    let expected = [
        vec!["title", "row1", "end1", "row2", "end2", "row3", "end3"],
        vec!["title", "row4", "end4", "row5", "end5", "row6", "end6"],
        vec!["title", "row7", "end7"],
    ];
    assert_eq!(on_pages, expected);
    let baseline = (12.0 + 5.11) / 2.0;
    for (number, page) in pages.iter().enumerate() {
        near(word(page, "title").baseline, 20.0 + baseline);
        let rows = if number == 2 { 1 } else { 3 };
        for row in 0..rows {
            let top = 40.0 + 40.0 * row as f64;
            let name = 3 * number + row + 1;
            let first = word(page, &format!("row{name}"));
            near(first.x0, 25.0);
            near(first.baseline, top + 5.0 + baseline);
            let second = word(page, &format!("end{name}"));
            near(second.x0, 125.0);
            near(second.baseline, top + 40.0 - 5.0 - 12.0 + baseline);
        }
        let red = page.fills.iter().filter(|(colour, _)| *colour == RED);
        let areas: Vec<_> = red.map(|(_, area)| *area).collect();
        assert_eq!(areas.len(), rows);
        for (row, area) in areas.iter().enumerate() {
            let top = 40.0 + 40.0 * row as f64;
            for (value, expected) in area.iter().zip([20.0, top, 120.0, top + 40.0]) {
                near(*value, expected);
            }
        }
    }
}

/// The larger one of two spaces that meet is used, and none is left at the end of a page
/// (XSL-FO 1.1, 4.3.1).
#[test]
fn space_after_separates_blocks() {
    let content = r#"<fo:block space-after="20pt">one</fo:block><fo:block space-before="8pt" space-after="5pt">two</fo:block><fo:block>three</fo:block>
<fo:block space-after="80pt">four</fo:block><fo:block space-after="50pt">five</fo:block><fo:block>six</fo:block>"#;
    let dir = Dir::new();
    let pages = pages(&dir, &document("", content), &[]);
    let baseline = 20.0 + (12.0 + 5.11) / 2.0;
    // 12 + 20 + 12 + 5 + 12 + 12 + 80 = 153pt: there is no room for a line in the last 7pt.
    let tops = [("one", 0.0), ("two", 32.0), ("three", 49.0), ("four", 61.0)];
    for (text, top) in tops {
        near(word(&pages[0], text).baseline, baseline + top);
    }
    assert_eq!(pages.len(), 2);
    near(word(&pages[1], "five").baseline, baseline);
    near(word(&pages[1], "six").baseline, baseline + 62.0);
}

/// Contents on page 1, then 40 chapters of two pages each
#[test]
fn headers_footers_links_and_page_numbers_of_a_long_document() {
    const CHAPTERS: usize = 40;
    let entries = (1..=CHAPTERS).map(|n| {
        format!(
            r#"<fo:block font-size="3pt" line-height="4pt" text-align-last="justify"><fo:basic-link internal-destination="c{n}">entry{n}</fo:basic-link><fo:leader leader-pattern="space"/><fo:page-number-citation ref-id="c{n}"/></fo:block>"#
        )
    });
    let chapters = (1..=CHAPTERS).map(|n| {
        format!(
            r#"<fo:block break-before="page" id="c{n}"><fo:marker marker-class-name="chapter">about{n}</fo:marker>start{n}</fo:block><fo:block break-before="page"><fo:basic-link external-destination="url(https://example.org/{n})">more{n}</fo:basic-link></fo:block>"#
        )
    });
    let flow: String = entries.chain(chapters).collect();
    let static_content = r#"<fo:static-content flow-name="xsl-region-before"><fo:block text-align="end"><fo:retrieve-marker retrieve-class-name="chapter"/></fo:block></fo:static-content>
<fo:static-content flow-name="xsl-region-after"><fo:block>Page <fo:page-number/> of <fo:page-number-citation-last ref-id="end"/></fo:block></fo:static-content>"#;
    let text = document(
        static_content,
        &format!(r#"{flow}<fo:block id="end">end</fo:block>"#),
    );
    let dir = Dir::new();
    for options in [&[][..], &["--jobs", "4"]] {
        let pages = pages(&dir, &text, options);
        assert_eq!(pages.len(), 1 + 2 * CHAPTERS);
        for (number, page) in pages.iter().enumerate() {
            let footer: Vec<_> = page
                .words
                .iter()
                .filter(|word| word.baseline > 180.0)
                .collect();
            let words: Vec<_> = footer.iter().map(|word| word.text.as_str()).collect();
            assert_eq!(words, ["Page", &(number + 1).to_string(), "of", "81"]);
            near(footer[0].baseline, 180.0 + (12.0 + 5.11) / 2.0);
            let Some(chapter) = number.checked_sub(1).map(|page| page / 2 + 1) else {
                continue;
            };
            let header = word(page, &format!("about{chapter}"));
            near(header.x1, 300.0);
            near(header.baseline, (12.0 + 5.11) / 2.0);
            if number % 2 == 0 {
                let target = Target::Uri(format!("https://example.org/{chapter}"));
                assert_eq!(page.links.len(), 1);
                assert_eq!(page.links[0].target, target);
                near(page.links[0].area[0], 20.0);
            }
        }
        let contents = &pages[0];
        assert_eq!(contents.links.len(), CHAPTERS);
        for (index, link) in contents.links.iter().enumerate() {
            let page = 1 + 2 * index;
            assert!(
                matches!(link.target, Target::Page(to, _) if to == page),
                "{link:?}"
            );
            let entry = word(contents, &format!("entry{}", index + 1));
            let mut line = contents.words.iter().filter(|word| {
                (word.baseline - entry.baseline).abs() < 0.1 && word.text != entry.text
            });
            let cited = line.next().expect("test: a page number");
            assert_eq!(cited.text, (page + 1).to_string());
            near(cited.x1, 280.0);
            near(entry.x0, link.area[0]);
        }
    }
}

/// A picture without a resolution of its own has 72 pixels per inch, unless the
/// configuration says something else.
#[test]
fn source_resolution() {
    let dir = Dir::new();
    dir.write("picture.bmp", bmp(96, 48, [255, 0, 0]));
    let resolution = |dpi: u32| format!("<fop><source-resolution>{dpi}</source-resolution></fop>");
    dir.write("192.xconf", resolution(192));
    let input = document(
        "",
        r#"<fo:block font-size="0pt" line-height="0pt"><fo:external-graphic src="picture.bmp"/></fo:block>"#,
    );
    for (options, width) in [(&[][..], 96.0), (&["-c", "192.xconf"], 36.0)] {
        let pages = pages(&dir, &input, options);
        let [picture] = pages[0].images[..] else {
            panic!("test: one picture in {:?}", pages[0].images);
        };
        let expected = [20.0, 20.0, 20.0 + width, 20.0 + width / 2.0];
        for (value, expected) in picture.iter().zip(expected) {
            near(*value, expected);
        }
    }
}

/// Every format is written to standard output as to a file. SVG has a file for each page.
#[test]
fn standard_output_gets_the_same_as_a_file() {
    let dir = Dir::new();
    let many = ONE_PAGE.replace(
        "</fo:flow>",
        &format!(
            "{}</fo:flow>",
            r#"<fo:block break-before="page">More</fo:block>"#.repeat(99)
        ),
    );
    dir.write("many.fo", many);
    for (input, format) in [
        ("many.fo", "pdf"),
        ("many.fo", "ps"),
        ("many.fo", "txt"),
        ("input.fo", "svg"),
    ] {
        let file = format!("out.{format}");
        dir.fop(&[input, &file]).expect_code(0);
        let option = format!("-{format}");
        let run = dir.fop(&[input, &option, "-"]).expect_code(0);
        assert!(run.stdout == dir.read(&file), "{format}");
    }
}

/// Properties without an effect are reported once, and only if they would have one.
#[test]
fn properties_without_effect_are_reported() {
    let dir = Dir::new();
    let blocks = [
        (r#"hyphenate="true" language="en""#, Some("hyphenate")),
        (
            r#"score-spaces="false" text-decoration="underline""#,
            Some("score-spaces"),
        ),
        (r#"font-size-adjust="0.5""#, Some("font-size-adjust")),
        (
            r#"relative-position="relative" top="3pt""#,
            Some("relative-position"),
        ),
        (r#"relative-position="relative""#, None),
        (r#"hyphenate="false""#, None),
        (
            r#"text-decoration="blink""#,
            Some(r#"text-decoration="blink""#),
        ),
        (
            r#"glyph-orientation-horizontal="90""#,
            Some("glyph-orientation-horizontal"),
        ),
        (r#"role="H1""#, Some("role")),
        (r#"role="none""#, None),
        (r#"source-document="url(a.xml)""#, Some("source-document")),
        (r#"source-document="none""#, None),
    ];
    for (properties, name) in blocks {
        let block = format!("<fo:block {properties}>some text</fo:block>");
        dir.write("in.fo", document("", &block.repeat(3)));
        let run = dir.fop(&["in.fo", "out.pdf"]).expect_code(0);
        let events = run.stderr.lines().filter(|line| line.contains("WARN"));
        let events: Vec<_> = events.collect();
        assert_eq!(events.len(), usize::from(name.is_some()), "{events:?}");
        if let Some(name) = name {
            let expected = format!("{name} has no effect yet [fo.unsupported-property-value]");
            assert!(events[0].ends_with(&expected), "{events:?}");
        }
    }
}

#[test]
fn a_medium_without_pages_is_reported() {
    let dir = Dir::new();
    let file = document("", "<fo:block>some text</fo:block>");
    for (usage, warnings) in [("auto", 0), ("paginate", 0), ("unbounded", 1)] {
        let root = format!(r#"<fo:root media-usage="{usage}" "#);
        dir.write("in.fo", file.replacen("<fo:root ", &root, 1));
        let run = dir.fop(&["in.fo", "out.pdf"]).expect_code(0);
        let events = run.stderr.lines().filter(|line| line.contains("WARN"));
        let found = events.filter(|line| line.contains("media-usage has no effect yet"));
        assert_eq!(found.count(), warnings, "{usage}");
    }
}

#[test]
fn properties_of_links_pictures_and_bookmarks_without_effect_are_reported() {
    let dir = Dir::new();
    dir.write("p.bmp", bmp(8, 8, [255, 0, 0]));
    let link = |properties: &str| {
        format!(r#"<fo:basic-link internal-destination="a" {properties}>link</fo:basic-link>"#)
    };
    let picture = |properties: &str| format!(r#"<fo:external-graphic src="p.bmp" {properties}/>"#);
    let bookmark = |bookmark: &str, title: &str| {
        format!(
            r#"<fo:bookmark-tree><fo:bookmark internal-destination="a" {bookmark}><fo:bookmark-title {title}>t</fo:bookmark-title></fo:bookmark></fo:bookmark-tree>"#
        )
    };
    let no_effect = |name: &str| format!("{name} has no effect yet");
    let link = |property: &str, value: &str| {
        let content = link(&format!(r#"{property}="{value}""#)).repeat(2);
        (content, String::new(), vec![no_effect(property)])
    };
    let cases = [
        link("show-destination", "new"),
        link("indicate-destination", "true"),
        link("destination-placement-offset", "3pt"),
        link("target-stylesheet", "a.xsl"),
        link("target-processing-context", "a.xml"),
        link("target-presentation-context", "a.xml"),
        (
            picture(r#"scaling-method="resample-any-method""#),
            String::new(),
            vec![no_effect("scaling-method")],
        ),
        (
            picture(r#"content-width="scale-to-fit" allowed-width-scale="50%""#),
            String::new(),
            vec![no_effect("allowed-width-scale")],
        ),
        // It has no meaning for this size.
        (
            picture(r#"content-width="8pt" allowed-width-scale="50%""#),
            String::new(),
            vec![],
        ),
        (
            String::new(),
            bookmark(
                r#"starting-state="hide""#,
                r#"color="red" font-weight="bold""#,
            ),
            vec![
                r#"fo:bookmark: starting-state="hide" has no effect yet; the bookmarks are open"#
                    .to_string(),
                no_effect("color of fo:bookmark-title"),
            ],
        ),
        (
            String::new(),
            bookmark(r#"starting-state="show""#, ""),
            vec![],
        ),
    ];
    for (content, bookmarks, expected) in cases {
        let flow = format!(r#"<fo:block id="a">text {content}</fo:block>"#);
        let input = document("", &flow).replace(
            "</fo:layout-master-set>",
            &format!("</fo:layout-master-set>{bookmarks}"),
        );
        dir.write(
            "in.fo",
            input.replace("<fo:root ", r#"<fo:root color="blue" "#),
        );
        let run = dir.fop(&["in.fo", "out.pdf"]).expect_code(0);
        let events: Vec<_> = run.stderr.lines().filter(|l| l.contains("WARN")).collect();
        assert_eq!(events.len(), expected.len(), "{events:?}");
        for (event, expected) in events.iter().zip(&expected) {
            let end = format!("{expected} [fo.unsupported-property-value]");
            assert!(event.ends_with(&end), "{event}, expected {expected}");
        }
    }
}

/// The parser and the layout do not report the same object twice, and nothing is reported
/// about page numbers with a prefix, which work.
#[test]
fn an_object_without_effect_is_reported_once() {
    let dir = Dir::new();
    let input = document(
        "",
        r#"<fo:block>a<fo:scaling-value-citation ref-id="x"/>b <fo:page-number/></fo:block>"#,
    );
    let sequence = r#"<fo:page-sequence master-reference="m">"#;
    let prefix = format!("{sequence}<fo:folio-prefix>A-</fo:folio-prefix>");
    dir.write("in.fo", input.replace(sequence, &prefix));
    let run = dir.fop(&["in.fo", "out.pdf"]).expect_code(0);
    let events: Vec<_> = run.stderr.lines().filter(|l| l.contains("WARN")).collect();
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(
        events[0].contains("fo:scaling-value-citation"),
        "{events:?}"
    );
    let probe = Probe::load(&dir.read("out.pdf")).expect("test: a readable PDF");
    let page = &probe.pages[0];
    assert_eq!(texts(page), ["ab", "A-1"]);
    assert_eq!(word(page, "ab").baseline, word(page, "A-1").baseline);
}
