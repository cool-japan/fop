//! Optional cross-check of the harness against poppler's `pdftotext -bbox`.
//!
//! It guards the harness, not FOP: both read the same PDF and must agree on the
//! position of every word. Set `FOP_REQUIRE_POPPLER=1` to turn a missing tool
//! into a failure.

use crate::harness_tests::fixtures;
use crate::runner::Case;
use crate::support::probe::{Page, Probe, Word};
use std::process::Command;

#[derive(Debug)]
struct Seen {
    text: String,
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
}

fn poppler_is_missing(test: &str) -> bool {
    let present = Command::new("pdftotext")
        .arg("-v")
        .output()
        .is_ok_and(|o| o.status.success());
    if !present {
        let required = std::env::var_os("FOP_REQUIRE_POPPLER").is_some_and(|v| v == "1");
        assert!(!required, "FOP_REQUIRE_POPPLER=1 but pdftotext is missing");
        eprintln!("SKIPPED {test}: pdftotext (poppler-utils) is not installed");
    }
    !present
}

/// The words poppler finds on each page.
fn read_with_poppler(pdf: &[u8]) -> Vec<Vec<Seen>> {
    let directory = tempfile::tempdir().expect("test: temporary directory");
    let input = directory.path().join("in.pdf");
    std::fs::write(&input, pdf).expect("test: write PDF");
    let output = Command::new("pdftotext")
        .args(["-bbox", "-enc", "UTF-8"])
        .arg(&input)
        .arg("-")
        .output()
        .expect("test: run pdftotext");
    assert!(output.status.success(), "pdftotext failed: {output:?}");
    let text = String::from_utf8(output.stdout).expect("test: UTF-8 output");
    let mut pages = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with("<page ") {
            pages.push(Vec::new());
        } else if let Some(word) = line.strip_prefix("<word ") {
            pages
                .last_mut()
                .expect("test: word outside a page")
                .push(parse_word(word));
        }
    }
    pages
}

fn parse_word(line: &str) -> Seen {
    let number = |name: &str| -> f64 {
        line.split_once(&format!("{name}=\""))
            .and_then(|(_, rest)| rest.split_once('"'))
            .and_then(|(value, _)| value.parse().ok())
            .expect("test: coordinate")
    };
    let text = line
        .split_once('>')
        .and_then(|(_, rest)| rest.strip_suffix("</word>"))
        .expect("test: word text");
    Seen {
        text: text
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
            // The harness reads the shape. In WinAnsiEncoding both codes have the same.
            .replace('\u{AD}', "-"),
        x0: number("xMin"),
        x1: number("xMax"),
        y0: number("yMin"),
        y1: number("yMax"),
    }
}

/// How many words were compared, and those that poppler does not report at the
/// same place. Poppler drops overprinted duplicates and joins or splits words
/// at overlaps, so only words that share no area with another one are compared.
fn disagreements(page: &Page, seen: &[Seen]) -> (usize, Vec<String>) {
    let touches = |a: &Word, b: &Word| {
        a.x0 < b.x1 + 0.2 * a.size
            && b.x0 < a.x1 + 0.2 * a.size
            && (a.baseline - b.baseline).abs() < 0.8 * a.size.max(b.size)
    };
    let comparable: Vec<&Word> = page
        .words
        .iter()
        .enumerate()
        .filter(|(i, w)| {
            let isolated = page
                .words
                .iter()
                .enumerate()
                .all(|(j, other)| *i == j || !touches(w, other));
            let on_page = w.ink[0] >= 0.0
                && w.ink[2] <= page.width
                && w.ink[1] >= 0.0
                && w.ink[3] <= page.height;
            w.visible && isolated && on_page
        })
        .map(|(_, w)| w)
        .collect();
    let wrong = comparable
        .iter()
        .filter(|w| {
            // The baseline of a word that runs up or down has no width. Its ink is as high as
            // the word is long.
            let is_level = w.x1 > w.x0;
            let (along, across) = if is_level {
                ([w.x0, w.x1], w.baseline)
            } else {
                ([w.ink[1], w.ink[3]], w.x0)
            };
            !seen.iter().any(|s| {
                let (seen_along, seen_across) = if is_level {
                    ([s.x0, s.x1], [s.y0, s.y1])
                } else {
                    ([s.y0, s.y1], [s.x0, s.x1])
                };
                // Another character for the hyphen has the text of a hyphen, too.
                (s.text == w.text || w.text.ends_with('=') && s.text == w.text.replace('=', "-"))
                    && (seen_along[0] - along[0]).abs() < 0.5
                    && (seen_along[1] - along[1]).abs() < 0.5
                    && seen_across[0] <= across
                    && across <= seen_across[1]
            })
        })
        .map(|w| {
            let same: Vec<&Seen> = seen.iter().filter(|s| s.text == w.text).collect();
            format!(
                "{:?} at {:.2}..{:.2}, baseline {:.2}; poppler: {same:.2?}",
                w.text, w.x0, w.x1, w.baseline
            )
        })
        .collect();
    (comparable.len(), wrong)
}

fn assert_agreement(name: &str, pdf: &[u8]) -> usize {
    let probe = Probe::load(pdf).unwrap_or_else(|e| panic!("{name}: {e}"));
    let seen = read_with_poppler(pdf);
    assert_eq!(probe.pages.len(), seen.len(), "{name}: page count");
    let mut compared = 0;
    for (index, (page, seen)) in probe.pages.iter().zip(&seen).enumerate() {
        let (count, wrong) = disagreements(page, seen);
        assert!(
            wrong.is_empty(),
            "{name}, page {}: the harness and poppler disagree:\n{}",
            index + 1,
            wrong.join("\n")
        );
        compared += count;
    }
    compared
}

#[test]
fn harness_agrees_with_poppler_on_hand_written_files() {
    if poppler_is_missing("harness_agrees_with_poppler_on_hand_written_files") {
        return;
    }
    let words = assert_agreement("operators", &fixtures::text_operators());
    // Every word is compared, and poppler sees no others.
    assert_eq!(words, fixtures::TEXT_OPERATOR_WORDS.len());
    let seen = read_with_poppler(&fixtures::text_operators());
    assert_eq!(seen[0].len(), fixtures::TEXT_OPERATOR_WORDS.len());
}

#[test]
fn harness_agrees_with_poppler_on_corpus_output() {
    if poppler_is_missing("harness_agrees_with_poppler_on_corpus_output") {
        return;
    }
    let mut words = 0;
    let mut converted = 0;
    let documents = crate::runner::documents();
    for id in &documents {
        let case = Case::load(id).unwrap_or_else(|e| panic!("{e}"));
        // A document that FOP cannot convert is reported by its own test.
        if let Ok(pdf) = crate::runner::convert_file(&case.path) {
            words += assert_agreement(id, &pdf);
            converted += 1;
        }
    }
    println!(
        "compared {words} words in {converted} of {} documents",
        documents.len()
    );
    assert!(words > 0, "no document could be compared");
}
