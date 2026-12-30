//! Text flow tests - widow/orphan control, line breaking, pagination
//!
//! These tests verify that text flows correctly across pages with proper
//! widow and orphan control, respecting XSL-FO pagination constraints.

use super::probe;
use super::support::probe::Probe;
use fop_core::FoTreeBuilder;
use std::io::Cursor;

/// For each paragraph, with its first two words, how many lines of it are on each page that
/// has any
fn lines_of(pdf: &Probe, starts: &[&str]) -> Vec<Vec<usize>> {
    let mut found: Vec<Vec<usize>> = Vec::new();
    let mut starts = starts.iter().peekable();
    for page in &pdf.pages {
        let mut is_new_page = true;
        for line in page.words.chunk_by(|a, b| a.baseline == b.baseline) {
            let words: Vec<&str> = line.iter().map(|word| word.text.as_str()).collect();
            if starts
                .next_if(|start| words.join(" ").starts_with(**start))
                .is_some()
            {
                found.push(Vec::new());
                is_new_page = true;
            }
            let lines = found.last_mut().expect("test: the first paragraph");
            if std::mem::take(&mut is_new_page) {
                lines.push(0);
            }
            *lines.last_mut().expect("test: a page") += 1;
        }
    }
    assert!(starts.next().is_none(), "a paragraph is missing: {found:?}");
    found
}

/// XSL-FO 1.1, 7.20.6 and 7.20.7: `orphans` lines at least before a break inside of the
/// paragraph, and `widows` after it
fn assert_limits(lines: &[usize], orphans: usize, widows: usize) {
    if let [first, .., last] = lines {
        assert!(*first >= orphans && *last >= widows, "{lines:?}");
    }
}

/// Test basic widow control - prevent too few lines at top of page
#[test]
fn test_widow_control_prevents_single_line() {
    // Document with widows=2 (minimum 2 lines at top of next page)
    // Create a paragraph long enough to span pages, but ensure at least 2 lines on second page
    let fo_doc = r###"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-height="100pt" page-width="200pt">
      <fo:region-body margin="10pt"/>
    </fo:simple-page-master>
  </fo:layout-master-set>

  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <!-- Block with widows=2 (default) -->
      <fo:block widows="2" orphans="2" font-size="12pt" line-height="14pt">
        Line one of the paragraph that will span across pages.
        Line two of the paragraph content.
        Line three of the paragraph content.
        Line four of the paragraph content.
        Line five of the paragraph content.
        Line six of the paragraph content.
        Line seven of the paragraph content.
        Line eight of the paragraph content.
        Line nine of the paragraph content.
        This is the final line.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"###;

    let builder = FoTreeBuilder::new();
    let fo_tree = builder
        .parse(Cursor::new(fo_doc))
        .expect("Failed to parse FO document");

    let pdf = probe(&fo_tree);

    // 80pt have five lines of 14pt, so all pages but the last two are full.
    let lines = lines_of(&pdf, &["Line one"]);
    let [lines] = lines.as_slice() else {
        panic!("{lines:?}");
    };
    assert!(lines.len() >= 3, "{lines:?}");
    assert_limits(lines, 2, 2);
    assert!(
        lines[..lines.len() - 2].iter().all(|count| *count == 5),
        "{lines:?}"
    );
}

/// Test basic orphan control - prevent too few lines at bottom of page
#[test]
fn test_orphan_control_prevents_single_line() {
    // Document with orphans=2 (minimum 2 lines at bottom before page break)
    let fo_doc = r###"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-height="100pt" page-width="200pt">
      <fo:region-body margin="10pt"/>
    </fo:simple-page-master>
  </fo:layout-master-set>

  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <!-- First block fills most of the page -->
      <fo:block font-size="12pt" line-height="14pt">
        Filler line 1.
        Filler line 2.
        Filler line 3.
        Filler line 4.
      </fo:block>

      <!-- Second block with orphans=2 should not leave single line at bottom -->
      <fo:block orphans="2" widows="2" font-size="12pt" line-height="14pt">
        First line of paragraph that tests orphan control.
        Second line of paragraph.
        Third line of paragraph.
        Fourth line of paragraph.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"###;

    let builder = FoTreeBuilder::new();
    let fo_tree = builder
        .parse(Cursor::new(fo_doc))
        .expect("Failed to parse FO document");

    let pdf = probe(&fo_tree);

    let lines = lines_of(&pdf, &["Filler line", "First line"]);
    assert_limits(&lines[1], 2, 2);
    // All of it is there: it takes more than the rest of the first page.
    assert!(pdf.pages.len() >= 2, "{lines:?}");
}

/// Test custom widow value (widows=3)
#[test]
fn test_custom_widow_value() {
    let fo_doc = r###"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-height="120pt" page-width="200pt">
      <fo:region-body margin="10pt"/>
    </fo:simple-page-master>
  </fo:layout-master-set>

  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <!-- Block with widows=3 (custom value) -->
      <fo:block widows="3" orphans="2" font-size="12pt" line-height="14pt">
        Line 1. Line 2. Line 3. Line 4. Line 5. Line 6. Line 7. Line 8. Line 9. Line 10.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"###;

    let builder = FoTreeBuilder::new();
    let fo_tree = builder
        .parse(Cursor::new(fo_doc))
        .expect("Failed to parse FO document");

    let pdf = probe(&fo_tree);

    let lines = lines_of(&pdf, &["Line 1."]);
    assert_limits(&lines[0], 2, 3);
}

/// Test custom orphan value (orphans=4)
#[test]
fn test_custom_orphan_value() {
    let fo_doc = r###"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-height="100pt" page-width="200pt">
      <fo:region-body margin="10pt"/>
    </fo:simple-page-master>
  </fo:layout-master-set>

  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="12pt">Filler block.</fo:block>

      <!-- Block with orphans=4 (custom value) -->
      <fo:block orphans="4" widows="2" font-size="12pt" line-height="14pt">
        Line 1. Line 2. Line 3. Line 4. Line 5. Line 6. Line 7. Line 8.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"###;

    let builder = FoTreeBuilder::new();
    let fo_tree = builder
        .parse(Cursor::new(fo_doc))
        .expect("Failed to parse FO document");

    let pdf = probe(&fo_tree);

    let lines = lines_of(&pdf, &["Filler block.", "Line 1."]);
    assert_eq!(lines[0], [1]);
    assert_limits(&lines[1], 4, 2);
}

/// Test widows=1 and orphans=1 (minimal/relaxed constraints)
#[test]
fn test_minimal_widow_orphan_constraints() {
    let fo_doc = r###"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-height="100pt" page-width="200pt">
      <fo:region-body margin="10pt"/>
    </fo:simple-page-master>
  </fo:layout-master-set>

  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <!-- Minimal widow/orphan constraints (allows most flexible breaking) -->
      <fo:block widows="1" orphans="1" font-size="12pt" line-height="14pt">
        Line 1. Line 2. Line 3. Line 4. Line 5. Line 6. Line 7. Line 8. Line 9.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"###;

    let builder = FoTreeBuilder::new();
    let fo_tree = builder
        .parse(Cursor::new(fo_doc))
        .expect("Failed to parse FO document");

    let pdf = probe(&fo_tree);

    let lines = lines_of(&pdf, &["Line 1."]);
    // Each page takes what it has room for.
    let (last, full) = lines[0].split_last().expect("test: lines");
    assert!(
        *last <= 5 && full.iter().all(|count| *count == 5),
        "{lines:?}"
    );
}

/// Test multiple paragraphs with different widow/orphan settings
#[test]
fn test_multiple_blocks_different_constraints() {
    let fo_doc = r###"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-height="150pt" page-width="200pt">
      <fo:region-body margin="10pt"/>
    </fo:simple-page-master>
  </fo:layout-master-set>

  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <!-- First block: strict constraints -->
      <fo:block widows="3" orphans="3" font-size="12pt" line-height="14pt">
        Paragraph 1: Line 1. Line 2. Line 3. Line 4. Line 5.
      </fo:block>

      <!-- Second block: relaxed constraints -->
      <fo:block widows="1" orphans="1" font-size="12pt" line-height="14pt">
        Paragraph 2: Line 1. Line 2. Line 3. Line 4.
      </fo:block>

      <!-- Third block: default constraints (2/2) -->
      <fo:block font-size="12pt" line-height="14pt">
        Paragraph 3: Line 1. Line 2. Line 3.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"###;

    let builder = FoTreeBuilder::new();
    let fo_tree = builder
        .parse(Cursor::new(fo_doc))
        .expect("Failed to parse FO document");

    let pdf = probe(&fo_tree);

    let lines = lines_of(&pdf, &["Paragraph 1:", "Paragraph 2:", "Paragraph 3:"]);
    for (lines, limit) in lines.iter().zip([3, 1, 2]) {
        assert_limits(lines, limit, limit);
    }
}

/// Test widow/orphan control with keep-together
#[test]
fn test_widow_orphan_with_keep_together() {
    let fo_doc = r###"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-height="120pt" page-width="200pt">
      <fo:region-body margin="10pt"/>
    </fo:simple-page-master>
  </fo:layout-master-set>

  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="12pt">Filler to push content down.</fo:block>

      <!-- Block with both keep-together and widow/orphan -->
      <fo:block keep-together.within-page="always" widows="2" orphans="2"
                font-size="12pt" line-height="14pt">
        Line 1. Line 2. Line 3. Line 4.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"###;

    let builder = FoTreeBuilder::new();
    let fo_tree = builder
        .parse(Cursor::new(fo_doc))
        .expect("Failed to parse FO document");

    let pdf = probe(&fo_tree);

    let lines = lines_of(&pdf, &["Filler to", "Line 1."]);
    assert_eq!(lines[1].len(), 1, "on one page: {lines:?}");
}

/// Test realistic multi-page document with widow/orphan control
#[test]
fn test_realistic_multipage_with_widows_orphans() {
    let fo_doc = r###"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-height="200pt" page-width="150pt">
      <fo:region-body margin="15pt"/>
    </fo:simple-page-master>
  </fo:layout-master-set>

  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="16pt" font-weight="bold" space-after="10pt">
        Document Title
      </fo:block>

      <fo:block widows="2" orphans="2" font-size="11pt" line-height="13pt"
                text-align="justify" space-after="6pt">
        First paragraph with default widow/orphan control. This paragraph contains
        enough text to potentially span multiple lines and demonstrate proper
        text flow control across page boundaries.
      </fo:block>

      <fo:block widows="2" orphans="2" font-size="11pt" line-height="13pt"
                text-align="justify" space-after="6pt">
        Second paragraph also with widow/orphan constraints. The layout engine
        should ensure that neither widows nor orphans appear when this content
        flows across page boundaries.
      </fo:block>

      <fo:block widows="3" orphans="3" font-size="11pt" line-height="13pt"
                text-align="justify" space-after="6pt">
        Third paragraph with stricter constraints (3/3). This ensures even better
        readability by preventing very short fragments at page edges.
      </fo:block>

      <fo:block widows="2" orphans="2" font-size="11pt" line-height="13pt"
                text-align="justify">
        Final paragraph concludes the document with proper text flow control
        throughout all pages.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"###;

    let builder = FoTreeBuilder::new();
    let fo_tree = builder
        .parse(Cursor::new(fo_doc))
        .expect("Failed to parse FO document");

    let pdf = probe(&fo_tree);

    let starts = [
        "Document Title",
        "First paragraph",
        "Second paragraph",
        "Third paragraph",
        "Final paragraph",
    ];
    let lines = lines_of(&pdf, &starts);
    assert!(pdf.pages.len() > 1, "{lines:?}");
    for (lines, limit) in lines.iter().zip([1, 2, 2, 3, 2]) {
        assert_limits(lines, limit, limit);
    }
}
