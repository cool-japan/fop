//! Native tests of `FopProcessor`

mod support;

use fop_context::CollectSink;
use fop_wasm::processor::event_value;
use fop_wasm::FopProcessor;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;
use support::{bmp, contains, document, font, picture};

const NOT_SHOWN: &str = "fo.unsupported-element";

/// The output, and the events as JavaScript gets them
fn convert(processor: &mut FopProcessor, fo: &str, format: &str) -> (Vec<u8>, Vec<Value>) {
    let (result, events) = try_convert(processor, fo, format);
    (result.expect("test: convert"), events)
}

fn try_convert(
    processor: &mut FopProcessor,
    fo: &str,
    format: &str,
) -> (Result<Vec<u8>, String>, Vec<Value>) {
    let sink = Arc::new(CollectSink::default());
    let result = processor.convert_with(fo, format, Arc::clone(&sink) as _);
    (result, sink.take().iter().map(event_value).collect())
}

fn ids(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| event["id"].as_str())
        .collect()
}

fn set_limits(processor: &mut FopProcessor, limits: Value) -> Result<(), String> {
    processor.set_limit_values(serde_json::from_value(limits).expect("test: object"))
}

#[test]
fn font_bytes_are_in_the_pdf() {
    let text = document(r#"<fo:block font-family="Boxes">Hello</fo:block>"#);
    let mut processor = FopProcessor::new();
    let (pdf, events) = convert(&mut processor, &text, "pdf");
    assert!(!contains(&pdf, "/FontFile"));
    assert_eq!(ids(&events), ["fonts.family-not-found"]);
    assert_eq!(
        events[0]["params"],
        json!({"families": "Boxes", "used": "Helvetica"})
    );
    assert_eq!(events[0]["line"], Value::Null);

    assert_eq!(
        processor.add_font_bytes(&font()),
        Ok(vec!["Boxes".to_owned()])
    );
    let (pdf, events) = convert(&mut processor, &text, "pdf");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(contains(&pdf, "+Boxes") && contains(&pdf, "/FontFile"));
    assert_eq!(events, [] as [Value; 0]);
    let (svg, _) = convert(&mut processor, &text, "svg");
    assert!(contains(&svg, "Boxes"));
}

#[test]
fn a_bad_font_changes_nothing() {
    let mut processor = FopProcessor::new();
    assert!(processor.add_font_bytes(b"no font").is_err());
    convert(&mut processor, &document("<fo:block>A</fo:block>"), "pdf");
}

#[test]
fn a_resource_is_found_by_its_reference() {
    let mut processor = FopProcessor::new();
    let (_, events) = convert(&mut processor, &picture("logo.bmp"), "pdf");
    assert_eq!(ids(&events), ["resources.not-found"]);
    assert_eq!([&events[0]["line"], &events[0]["column"]], [7, 11]);

    processor
        .add_resource_bytes("logo.bmp", &bmp(2, 2))
        .expect("test: add");
    // It is loaded, and the only problem is that the layout does not show it.
    let not_shown = json!([{
        "id": NOT_SHOWN,
        "severity": "warning",
        "message": "fo:external-graphic: pictures are not shown yet",
        "params": {"element": "external-graphic"},
        "line": 7,
        "column": 11,
    }]);
    for base in [None, Some("https://example.org/a/b.fo")] {
        processor.set_base(base).expect("test: base");
        let (_, events) = convert(&mut processor, &picture("logo.bmp"), "pdf");
        assert_eq!(Value::from(events), not_shown);
    }
    let absolute = picture("https://example.org/a/logo.bmp");
    let (_, events) = convert(&mut processor, &absolute, "pdf");
    assert_eq!(Value::from(events), not_shown);
    processor.set_base(None).expect("test: base");
    let (_, events) = convert(&mut processor, &absolute, "pdf");
    assert_eq!(ids(&events), ["resources.not-found"]);
}

#[test]
#[ignore = "the layout engine in use places no pictures; work unit S4-X replaces it"]
fn a_picture_is_in_the_pdf() {
    let mut processor = FopProcessor::new();
    processor
        .add_resource_bytes("logo.bmp", &bmp(2, 3))
        .expect("test: add");
    let (pdf, _) = convert(&mut processor, &picture("logo.bmp"), "pdf");
    for part in ["/Subtype /Image", "/Width 2", "/Height 3"] {
        assert!(contains(&pdf, part), "{part}");
    }
}

#[test]
fn every_limit_works() {
    let mut processor = FopProcessor::new();
    processor
        .add_resource_bytes("logo.bmp", &bmp(20, 20))
        .expect("test: add");
    let fo = picture("logo.bmp");
    // The value, and the event if it is only the picture that is refused
    let small = [
        ("maxInputBytes", 10, None),
        ("maxNodes", 2, None),
        ("maxDepth", 2, None),
        ("maxPages", 0, None),
        ("maxAreas", 1, None),
        ("maxImagePixels", 399, Some("images.too-large")),
        ("maxResourceBytes", 100, Some("resources.too-large")),
        ("maxOutputBytes", 100, None),
    ];
    let names: Vec<_> = small.iter().map(|(name, ..)| *name).collect();
    assert_eq!(names, documented("The limits are ", "."));
    for (name, value, event) in small {
        set_limits(&mut processor, json!({name: value})).expect("test: limit");
        let (result, events) = try_convert(&mut processor, &fo, "pdf");
        if let Some(event) = event {
            assert!(result.is_ok());
            assert_eq!(ids(&events), [event]);
        } else {
            let message = result.expect_err("test: limit");
            assert!(message.contains(&format!("(maximum {value})")), "{message}");
        }
    }
    for limits in [
        json!({}),
        json!({"strict": true}),
        json!({"maxImagePixels": 400, "maxPages": null}),
    ] {
        set_limits(&mut processor, limits).expect("test: limits");
        assert_eq!(ids(&convert(&mut processor, &fo, "pdf").1), [NOT_SHOWN]);
    }
    for (wrong, message) in [
        (json!({"maxPage": 1}), "there is no limit maxPage"),
        (
            json!({"maxPages": 1.5}),
            "maxPages: 1.5 is not a whole number from 0 up",
        ),
        (
            json!({"maxPages": -1}),
            "maxPages: -1 is not a whole number from 0 up",
        ),
        (json!({"maxDepth": 201}), "maxDepth can be 200 at most"),
        (json!({"maxDepth": null}), "maxDepth can be 200 at most"),
        (json!({"strict": 1}), "strict: 1 is neither true nor false"),
    ] {
        assert_eq!(set_limits(&mut processor, wrong), Err(message.to_owned()));
    }
}

#[test]
fn a_timeout_stops_the_conversion() {
    let mut processor = FopProcessor::new();
    let long = document(&"<fo:block>Some words that fill a line</fo:block>".repeat(20_000));
    processor
        .set_timeout_milliseconds(Some(50.0))
        .expect("test: timeout");
    let message = try_convert(&mut processor, &long, "pdf")
        .0
        .expect_err("test: time");
    assert!(
        message.contains("the time limit of the job is exceeded"),
        "{message}"
    );
    for wrong in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(processor.set_timeout_milliseconds(Some(wrong)).is_err());
    }
}

#[test]
fn wrong_values_are_refused() {
    let mut processor = FopProcessor::new();
    assert!(processor.set_base(Some("relative/")).is_err());
    let (result, _) = try_convert(&mut processor, &picture("a.bmp"), "png");
    assert_eq!(
        result,
        Err(r#"there is no format "png", only "pdf", "svg" and "text""#.to_owned())
    );
    assert!(try_convert(&mut processor, "<broken", "pdf").0.is_err());
}

#[test]
fn text_needs_no_fonts() {
    let fo = document("<fo:block>日本</fo:block>");
    let (text, events) = convert(&mut FopProcessor::new(), &fo, "text");
    assert!(contains(&text, "日本"));
    assert_eq!(events, [] as [Value; 0]);
}

/// Names between backticks in the part of the README from `start` to `end`
fn documented(start: &str, end: &str) -> Vec<&'static str> {
    let readme = include_str!("../README.md");
    let part = readme.split_once(start).expect("test: start").1;
    let part = part.split_once(end).expect("test: end").0;
    part.split('`').skip(1).step_by(2).collect()
}

/// The names that JavaScript sees, and those of the README
#[test]
fn every_method_is_documented_and_exists() {
    let source = include_str!("../src/processor.rs");
    let mut methods: BTreeSet<&str> = source
        .split("js_name = ")
        .skip(1)
        .filter_map(|rest| rest.split_once(')').map(|(name, _)| name))
        .collect();
    methods.insert("convert");
    let documented: BTreeSet<&str> = include_str!("../README.md")
        .split_once("| Method of `FopProcessor` |")
        .expect("test: table")
        .1
        .lines()
        .skip(2)
        .map_while(|line| {
            line.strip_prefix("| `")?
                .split_once('(')
                .map(|(name, _)| name)
        })
        .collect();
    assert_eq!(documented, methods);
    // The type declarations have the same limits.
    for name in self::documented("The limits are ", ".") {
        assert!(source.contains(&format!("    {name}?: number")), "{name}");
    }
}
