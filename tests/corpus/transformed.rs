//! A document that a stylesheet makes from XML, laid out by the new engine: the tree goes from
//! the transformation to the layout without being written as XML.

use crate::formats::{self, Files, POLICY};
use crate::support::probe::Probe;
use fop_context::Context;
use fop_core::FoTree;
use fop_render::Engine;
use fop_xslt::{Source, Transformation};

/// A heading over both columns, paragraphs in them, and the notes at the end of the page
const STYLESHEET: &str = r##"<xsl:stylesheet version="1.0"
    xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
    xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <xsl:param name="columns"/>
  <xsl:template match="/">
    <fo:root font="10pt Courier" line-height="12pt">
      <fo:layout-master-set>
        <fo:simple-page-master master-name="p" page-width="240pt" page-height="120pt" margin="10pt">
          <fo:region-body column-count="{$columns}" column-gap="20pt"/>
        </fo:simple-page-master>
      </fo:layout-master-set>
      <fo:page-sequence master-reference="p">
        <fo:flow flow-name="xsl-region-body"><xsl:apply-templates select="article/*"/></fo:flow>
      </fo:page-sequence>
    </fo:root>
  </xsl:template>
  <xsl:template match="title">
    <fo:block span="all"><xsl:value-of select="."/>
      <fo:instream-foreign-object>
        <svg xmlns="http://www.w3.org/2000/svg" width="8" height="8">
          <rect width="8" height="8" fill="#336699"/>
        </svg>
      </fo:instream-foreign-object>
    </fo:block>
  </xsl:template>
  <xsl:template match="p"><fo:block><xsl:apply-templates/></fo:block></xsl:template>
  <xsl:template match="note">
    <xsl:variable name="mark"><xsl:number level="any" format="(1)"/></xsl:variable>
    <fo:footnote><fo:inline><xsl:value-of select="$mark"/></fo:inline>
      <fo:footnote-body><fo:block><xsl:value-of select="concat($mark, .)"/></fo:block></fo:footnote-body>
    </fo:footnote>
  </xsl:template>
</xsl:stylesheet>"##;

const DOCUMENT: &str = "<article><title>Title</title><p>p0</p><p>p1<note>one</note></p>\
    <p>p2</p><p>p3</p><p>p4</p><p>p5</p><p>p6</p><p>p7</p><p>p8<note>two</note></p>\
    <p>p9</p></article>";

fn files(tree: &FoTree) -> Files {
    let conversion = Engine::default().conversion(Context::default(), POLICY);
    let [files, _] = Files::of_pages(&conversion, tree).expect("test: files");
    files
}

/// The body is 220 x 100 at (10, 10), and its columns are 100 wide. The heading and the two
/// notes take a line of 12 each, so the columns have 64, which are five lines. In a line,
/// (12 - 7.86) / 2 are above the letters, which reach 6.29 above the baseline: 8.36.
#[test]
fn a_transformed_document_has_columns_and_footnotes() {
    let result = Transformation::new(Source::new("article.xsl", STYLESHEET.as_bytes()))
        .with_parameter("columns", "2")
        .run(
            &Context::default(),
            Source::new("article.xml", DOCUMENT.as_bytes()),
        )
        .expect("test: transformed");
    let tree = result.fo_tree(Default::default()).expect("test: FO");
    let direct = files(&tree);
    formats::compare(&direct).expect("test: letters at the same places");

    let probe = Probe::load(&direct.pdf).expect("test: readable");
    assert_eq!(probe.pages.len(), 1);
    let page = &probe.pages[0];
    let find = |text: &str| {
        let word = page.words.iter().find(|word| word.text == text);
        let word = word.unwrap_or_else(|| panic!("test: {text} in {:?}", page.words));
        (word.x0, word.baseline)
    };
    let near = |text: &str, x: f64, line: f64| {
        let found = find(text);
        let is_near = (found.0 - x).abs() < 0.01 && (found.1 - line - 8.36).abs() < 0.01;
        assert!(is_near, "{text}: {found:?}");
    };
    near("Title", 10.0, 10.0);
    for number in 0..10 {
        let mark = match number {
            1 => "(1)",
            8 => "(2)",
            _ => "",
        };
        let (column, line) = (number / 5, number % 5);
        near(
            &format!("p{number}{mark}"),
            f64::from(10 + 120 * column),
            f64::from(22 + 12 * line),
        );
    }
    near("(1)one", 10.0, 86.0);
    near("(2)two", 10.0, 98.0);

    // Right behind five letters of 6, because the space in the stylesheet does not count, and on
    // the baseline; 8 pixels are 6pt
    let blue = [0x33, 0x66, 0x99].map(|part| f64::from(part) / 255.0);
    let [(color, area)] = &page.fills[..] else {
        panic!("test: one figure: {:?}", page.fills);
    };
    let expected = [40.0, 12.36, 46.0, 18.36];
    let is_near = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
    assert!(
        is_near(color, &blue) && is_near(area, &expected),
        "{area:?}"
    );

    // The document as text gives the same pages.
    let written = crate::runner::parse(&result.to_xml()).expect("test: parsed");
    let written = files(&written);
    assert_eq!(written.svg, direct.svg);
    assert_eq!(written.ps, direct.ps);
    assert_eq!(written.text, direct.text);
}
