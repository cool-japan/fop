//! Tests of a finished package in Bun or Node.js; see `package/check.mjs`

// The other tests use the rest.
#[allow(dead_code)]
mod support;

use fop::{Context, Input, Output, PdfALevel, PdfOptions};
use fop_resources::{MemoryResolver, Uri};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};
use support::{bmp, contains, document, font};

/// Built with `wasm-pack build --target nodejs`: the directory in `FOP_WASM_PACKAGE`, or
/// `pkg-node` beside `Cargo.toml`, if it exists
fn package() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("FOP_WASM_PACKAGE") {
        let path = PathBuf::from(path);
        assert!(path.join("fop_wasm.js").is_file(), "{path:?} is no package");
        return path.canonicalize().ok();
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("pkg-node");
    path.join("fop_wasm.js").is_file().then_some(path)
}

fn runtime() -> Option<&'static str> {
    let works = |name: &&str| {
        let output = Command::new(name).arg("--version").output();
        output.is_ok_and(|output| output.status.success())
    };
    ["bun", "node"].into_iter().find(works)
}

/// 2026-01-02T03:04:05Z
const DATE: u64 = 1_767_323_045;

/// Text, a table, a picture, and a drawing with curves and rotations
fn rich() -> String {
    let rows: String = (0..60)
        .map(|row| {
            format!(
                "<fo:table-row><fo:table-cell border=\"0.7pt solid #336699\" padding=\"1.3pt\">\
                 <fo:block>Row {row}</fo:block></fo:table-cell><fo:table-cell><fo:block \
                 text-align=\"justify\">Some words that need more than one line in a column \
                 of this width, number {row}</fo:block></fo:table-cell></fo:table-row>"
            )
        })
        .collect();
    document(&format!(
        "<fo:block font-family=\"Boxes\" font-size=\"9.7pt\" xml:lang=\"en\">\
         <fo:block font-size=\"17pt\" color=\"rgb(10%, 20%, 77%)\">Title</fo:block>\
         <fo:block><fo:external-graphic src=\"picture.bmp\" content-width=\"33.3pt\" \
         fox:alt-text=\"red\" xmlns:fox=\"http://xmlgraphics.apache.org/fop/extensions\"/>\
         <fo:instream-foreign-object xmlns:fox=\"http://xmlgraphics.apache.org/fop/extensions\" \
         fox:alt-text=\"arc\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"90\" \
         height=\"70\"><g transform=\"rotate(33.3 40 30) skewX(7)\"><path fill=\"#c40\" \
         d=\"M10 20 A 25 15 37 1 1 60 40 Q 20 60 10 20 z\"/><circle cx=\"50\" cy=\"30\" \
         r=\"11.1\" stroke=\"green\" fill=\"none\"/></g></svg></fo:instream-foreign-object>\
         </fo:block><fo:table table-layout=\"fixed\" width=\"100%\"><fo:table-column \
         column-width=\"proportional-column-width(1)\"/><fo:table-column \
         column-width=\"proportional-column-width(3)\"/><fo:table-body>{rows}</fo:table-body>\
         </fo:table></fo:block>"
    ))
}

/// The options for JavaScript and the same for the library
fn options() -> Vec<(Value, PdfOptions)> {
    let date = DATE * 1000;
    let base = PdfOptions {
        produced_at: Some(UNIX_EPOCH + Duration::from_secs(DATE)),
        ..PdfOptions::default()
    };
    let mut titled = base.clone();
    titled.information.title = Some("Title".to_owned());
    vec![
        (json!({ "creationDate": date }), base.clone()),
        (
            json!({ "creationDate": date, "pdfa": "2b", "compress": false }),
            PdfOptions {
                pdfa: Some(PdfALevel::A2b),
                compress: Some(false),
                ..base
            },
        ),
        (
            json!({ "creationDate": date, "title": "Title", "tagged": true }),
            PdfOptions {
                is_tagged: true,
                ..titled
            },
        ),
    ]
}

/// The programs in docs/README.md, if it is there: it is not a part of the package
fn examples() -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/README.md");
    let Ok(guide) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let blocks = guide.split("```javascript\n").skip(1);
    let examples: Vec<_> = blocks
        .filter_map(|block| block.split("```").next().map(str::to_owned))
        .collect();
    assert_eq!(examples.len(), 1);
    examples
}

#[test]
fn the_package_works_and_makes_the_files_of_the_library() {
    let Some(package) = package() else {
        eprintln!(
            "skipped: there is no package; build one with `wasm-pack build crates/fop-wasm \
             --release --target nodejs --out-dir pkg-node`"
        );
        return;
    };
    let Some(runtime) = runtime() else {
        eprintln!("skipped: neither bun nor node is installed");
        return;
    };

    let process = std::process::id();
    let directory = std::env::temp_dir().join(format!("fop-wasm-package-{process}"));
    std::fs::create_dir_all(&directory).expect("test: directory");
    let small = document("<fo:block font-family=\"Boxes\">Hello</fo:block>");
    let documents = [("small", small), ("rich", rich())];
    let input = json!({
        "documents": documents.iter().cloned().collect::<std::collections::BTreeMap<_, _>>(),
        "examples": examples(),
        "options": options().into_iter().map(|(value, _)| value).collect::<Vec<_>>(),
    });
    for (name, content) in [
        ("font.ttf", font()),
        ("picture.bmp", bmp(5, 3)),
        ("input.json", input.to_string().into_bytes()),
    ] {
        std::fs::write(directory.join(name), content).expect("test: file");
    }

    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/package/run.mjs");
    let output = Command::new(runtime)
        .arg(script)
        .args([&package, &directory])
        .output()
        .expect("test: run");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{runtime}: {errors}");

    let base = Uri::parse("resource:/").expect("test: URI");
    let mut resolver = MemoryResolver::new();
    let picture = base.join("picture.bmp").expect("test: URI");
    resolver.insert(&picture, bmp(5, 3));
    let context = Context::new()
        .with_font_bytes(font())
        .with_resolver(Arc::new(resolver));
    for (name, text) in &documents {
        for (index, (_, options)) in options().into_iter().enumerate() {
            let mut expected = Vec::new();
            let input = Input::text(text).with_base(base.clone());
            let result = fop::process(input, Output::to_writer(options, &mut expected), &context);
            result.expect("test: library");
            // Both have the picture, and are not equal because it is missing in both.
            assert_eq!(contains(&expected, "/Subtype /Image"), *name == "rich");
            let file = directory.join(format!("{name}-{index}.pdf"));
            let actual = std::fs::read(&file).expect("test: output");
            assert!(
                actual == expected,
                "{file:?} is not the file of the library"
            );
        }
    }
    std::fs::remove_dir_all(&directory).expect("test: remove");
}
