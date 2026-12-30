//! Acceptance corpus: whole FO documents with hand-derived expectations.
//!
//! See `tests/corpus/README.md` for the file format and the rules for adding
//! documents, and `harness_tests` for the proof that the harness itself works.

mod containers;
mod engine;
mod expect;
mod formats;
mod geometry;
mod harness_tests;
mod images;
mod poppler;
mod runner;
mod source;
mod structure;
// The integration target uses the parts of the support module unused here.
#[allow(dead_code)]
#[path = "../support/mod.rs"]
mod support;
mod together;
mod transformed;
mod widths;
mod written;

use std::collections::{BTreeMap, BTreeSet};

macro_rules! corpus {
    ($($family:ident { $($test:ident => $file:literal),* $(,)? })*) => {
        $(mod $family {
            $(#[test]
            fn $test() {
                crate::runner::check_document(concat!(stringify!($family), "/", $file));
            })*
        })*

        const LISTED: &[&str] = &[$($(concat!(stringify!($family), "/", $file)),*),*];
    };
}

corpus! {
    bilingual {
        annual_report => "annual-report",
    }
    block {
        baseline => "baseline",
        borders_at_breaks => "borders-at-breaks",
        empty => "empty",
        keeps => "keeps",
        margins => "margins",
        nested_spaces => "nested-spaces",
        padding_and_border => "padding-and-border",
        space_after => "space-after",
        space_conditionality => "space-conditionality",
        svg_figures => "svg-figures",
        widows_orphans => "widows-orphans",
    }
    catalogue {
        garden => "garden",
    }
    certificate {
        sailing_course => "sailing-course",
    }
    column {
        breaks_and_tables => "breaks-and-tables",
        notes_and_floats => "notes-and-floats",
        sections => "sections",
    }
    container {
        in_rows => "in-rows",
        side_floats => "side-floats",
        turned => "turned",
        window_letter => "window-letter",
    }
    contract {
        service_agreement => "service-agreement",
    }
    dita {
        task => "task",
        topic => "topic",
    }
    docbook {
        article => "article",
        book => "book",
        procedure => "procedure",
        reference => "reference",
    }
    inherit {
        every_level => "every-level",
        root_properties => "root-properties",
    }
    inline {
        alignment => "alignment",
        baseline_shift => "baseline-shift",
        first_line => "first-line",
        japanese_latin => "japanese-latin",
        leaders => "leaders",
        line_breaking => "line-breaking",
        link_across_lines => "link-across-lines",
        long_words => "long-words",
        mixed_sizes => "mixed-sizes",
        mixed_styles => "mixed-styles",
    }
    invoice {
        carried_forward => "carried-forward",
        sixty_rows => "sixty-rows",
    }
    labels {
        three_by_eight => "three-by-eight",
    }
    letter {
        business_letter => "business-letter",
    }
    link {
        bookmarks => "bookmarks",
        link_targets => "link-targets",
    }
    list {
        alternating_pages => "alternating-pages",
        labels_and_bodies => "labels-and-bodies",
        page_breaks => "page-breaks",
    }
    manual {
        pump => "pump",
    }
    notes {
        before_floats => "before-floats",
        footnotes => "footnotes",
    }
    page {
        body_sizes => "body-sizes",
        citation_last => "citation-last",
        inside_outside => "inside-outside",
        markers => "markers",
        master_references => "master-references",
        number_formats => "number-formats",
        page_x_of_y => "page-x-of-y",
        precedence => "precedence",
        region_geometry => "region-geometry",
        title => "title",
    }
    report {
        statistics => "statistics",
    }
    robust {
        deep_nesting => "deep-nesting",
        huge_length => "huge-length",
        invalid_values => "invalid-values",
        non_ascii_colour => "non-ascii-colour",
    }
    statement {
        bank_account => "bank-account",
    }
    style {
        colour_notations => "colour-notations",
        japanese_without_font => "japanese-without-font",
        letter_spacing => "letter-spacing",
        standard_fonts => "standard-fonts",
    }
    table {
        cell_padding => "cell-padding",
        collapsed_borders => "collapsed-borders",
        column_widths => "column-widths",
        nested_on_alternating_pages => "nested-on-alternating-pages",
        page_breaks => "page-breaks",
        row_height => "row-height",
        spans => "spans",
    }
    text {
        cdata_and_comments => "cdata-and-comments",
        character_references => "character-references",
        hyphenation => "hyphenation",
        hyphenation_limits => "hyphenation-limits",
        spaces_at_inline_boundaries => "spaces-at-inline-boundaries",
    }
}

/// Every document on disk has a test, and the other way round.
#[test]
fn every_document_is_tested() {
    let on_disk: BTreeSet<String> = runner::documents().into_iter().collect();
    let listed: BTreeSet<String> = LISTED.iter().map(ToString::to_string).collect();
    assert_eq!(listed.len(), LISTED.len(), "a document is listed twice");
    assert_eq!(on_disk, listed);
}

/// Every family states where its documents come from (sc-09).
#[test]
fn every_document_has_an_origin() {
    for id in runner::documents() {
        let (family, name) = id.split_once('/').expect("test: family/name");
        let path = runner::corpus_dir().join(family).join("ORIGIN");
        let origin =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{family}/ORIGIN: {e}"));
        let entry = origin
            .split("\n\n")
            .find(|entry| entry.lines().next() == Some(&format!("{name}.fo")))
            .unwrap_or_else(|| panic!("{family}/ORIGIN does not mention {name}.fo"));
        for field in ["source:", "licence:", "kind:"] {
            assert!(entry.contains(field), "{id}: ORIGIN lacks {field:?}");
        }
        let kind = entry
            .lines()
            .find_map(|l| l.trim().strip_prefix("kind:"))
            .map(str::trim);
        assert!(
            matches!(
                kind,
                Some("real" | "generated" | "reconstructed" | "written")
            ),
            "{id}: unknown kind {kind:?}"
        );
    }
}

/// Prints which findings and units of work keep which checks from passing, and makes sure
/// that no document consists of known failures only by accident of its layout: at least one
/// check beyond the implicit ones must exist.
#[test]
fn known_failures_by_finding() {
    let mut by_finding: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in runner::documents() {
        let case = runner::Case::load(&id).unwrap_or_else(|e| panic!("{e}"));
        assert!(
            case.checks.iter().any(|c| !runner::is_implicit(c)),
            "{id} has no explicit check"
        );
        for check in &case.checks {
            for finding in &check.known {
                let checks = by_finding.entry(finding.clone()).or_default();
                checks.push(format!("{id} {}", check.name));
            }
        }
    }
    for (finding, checks) in &by_finding {
        println!("{finding}: {}", checks.join(", "));
    }
}
