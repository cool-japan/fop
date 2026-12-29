//! The configuration file, by its effect on the output.

use crate::common::*;
use crate::support::{bmp, collection, latin_font, picture_document};

const N: &str = "--no-system-fonts";

fn renderer(mime: &str, content: &str) -> String {
    format!("<fop><renderers><renderer mime='{mime}'>{content}</renderer></renderers></fop>")
}

#[test]
fn base_and_page_size() {
    let dir = Dir::new();
    std::fs::create_dir_all(dir.path("conf/pictures")).expect("test: directory");
    dir.write("conf/pictures/logo.bmp", bmp(2, 1, [255, 0, 0]));
    dir.write("logo.fo", picture_document("logo.bmp"));
    // Relative to the file, not to the working directory
    dir.write("conf/fop.xconf", "<fop><base>pictures</base></fop>");
    dir.fop(&["logo.fo", "o.pdf", N])
        .expect_code(0)
        .expect_stderr("[resources.not-found]");
    let run = dir
        .fop(&["logo.fo", "o.pdf", N, "-c", "conf/fop.xconf"])
        .expect_code(0);
    assert!(!run.stderr.contains("not-found"), "{}", run.stderr);
    // The option wins.
    dir.fop(&[
        "logo.fo",
        "o.pdf",
        N,
        "-c",
        "conf/fop.xconf",
        "--base-uri",
        ".",
    ])
    .expect_code(0)
    .expect_stderr("[resources.not-found]");

    dir.write(
        "size.xconf",
        "<fop><default-page-settings width='5in' height='200pt'/></fop>",
    );
    let auto = ONE_PAGE.replace(r#" page-width="300pt" page-height="400pt""#, "");
    dir.write("auto.fo", auto);
    let size = |input: &str| {
        dir.fop(&[input, "o.svg", N, "-c", "size.xconf"])
            .expect_code(0);
        let svg = String::from_utf8(dir.read("o.svg")).expect("test: UTF-8");
        let view_box = svg.split_once("viewBox=\"").expect("viewBox").1;
        let numbers = view_box.split('"').next().unwrap_or_default();
        numbers
            .split_whitespace()
            .map(|n| n.parse::<f64>().expect("number"))
            .collect::<Vec<_>>()
    };
    // 5 * 72 = 360
    assert_eq!(size("auto.fo"), [0.0, 0.0, 360.0, 200.0]);
    assert_eq!(size("input.fo"), [0.0, 0.0, 300.0, 400.0]);
}

#[test]
fn target_resolution() {
    let dir = Dir::new();
    dir.write(
        "fop.xconf",
        "<fop><target-resolution>144</target-resolution></fop>",
    );
    let width = |args: &[&str]| {
        dir.fop(&[&["input.fo", "o.png", "-c", "fop.xconf"], args].concat())
            .expect_code(0);
        // PNG, 11.2.2: the width is the first number of the first chunk.
        let png = dir.read("o.png");
        u32::from_be_bytes(png[16..20].try_into().expect("four bytes"))
    };
    // The page is 300 pt wide.
    assert_eq!(width(&[]), 600);
    assert_eq!(width(&["--dpi", "72"]), 300);
}

#[test]
fn fonts() {
    let dir = Dir::new();
    std::fs::create_dir_all(dir.path("fonts/more")).expect("test: directory");
    dir.write("fonts/boxes.ttf", latin_font("Boxes"));
    dir.write("fonts/more/deep.ttf", latin_font("Deep"));
    let fonts = |content: &str| {
        renderer("application/pdf", &format!("<fonts>{content}</fonts>")).replace(
            "<renderers>",
            "<font-base>fonts</font-base><fonts><substitutions><substitution>\
             <from font-family='Old'/><to font-family='Boxes'/>\
             </substitution></substitutions></fonts><renderers>",
        )
    };
    let embeds = |family: &str, config: &str, name: &str| {
        let block = format!("<fo:block font-family=\"{family}\">");
        dir.write("font.fo", ONE_PAGE.replace("<fo:block>", &block));
        dir.write("fop.xconf", config);
        dir.fop(&["font.fo", "o.pdf", N, "-c", "fop.xconf", "--no-compress"])
            .expect_code(0);
        contains(&dir.read("o.pdf"), &format!("+{name}"))
    };
    let named = fonts(
        "<font embed-url='boxes.ttf' kerning='yes'>\
         <font-triplet name='Corporate' style='normal' weight='normal'/></font>",
    );
    assert!(embeds("Corporate", &named, "Boxes"));
    assert!(!embeds("Corporate", "<fop/>", "Boxes"));
    let own_name = fonts("<font embed-url='boxes.ttf'/>");
    assert!(embeds("Boxes", &own_name, "Boxes"));
    assert!(embeds("Old", &own_name, "Boxes"), "substitution");
    let directory = |attribute: &str| fonts(&format!("<directory{attribute}>.</directory>"));
    assert!(embeds("Boxes", &directory(""), "Boxes"));
    assert!(!embeds("Deep", &directory(""), "Deep"));
    assert!(embeds("Deep", &directory(" recursive='true'"), "Deep"));
    // The section of another format says nothing about this one.
    let other = named.replace("application/pdf", "image/png");
    assert!(!embeds("Corporate", &other, "Boxes"));
}

#[test]
fn a_font_of_a_collection() {
    let dir = Dir::new();
    dir.write(
        "two.ttc",
        collection(&[latin_font("First"), latin_font("Second")]),
    );
    dir.write(
        "font.fo",
        ONE_PAGE.replace("<fo:block>", "<fo:block font-family=\"X\">"),
    );
    let config = |name: &str, strict: &str| {
        let fonts = format!(
            "<fonts><font embed-url='two.ttc' sub-font='{name}'><font-triplet name='X'/></font></fonts>"
        );
        let content = renderer("application/pdf", &fonts);
        dir.write(
            "fop.xconf",
            content.replacen("<fop>", &format!("<fop>{strict}"), 1),
        );
        dir.fop(&["font.fo", "o.pdf", N, "-c", "fop.xconf", "--no-compress"])
    };
    let run = config("Second", "").expect_code(0);
    assert!(contains(&dir.read("o.pdf"), "+Second"));
    assert!(!run.stderr.contains("[config."), "{}", run.stderr);
    config("Third", "")
        .expect_code(0)
        .expect_stderr("there is no font 'Third' in the file; the first one is used")
        .expect_stderr("[config.no-effect]");
    assert!(contains(&dir.read("o.pdf"), "+First"));
    config("Third", "<strict-configuration>true</strict-configuration>")
        .expect_code(2)
        .expect_stderr("there is no font 'Third' in the file");
}

#[test]
fn pdf_settings() {
    let dir = Dir::new();
    dir.write(
        "fop.xconf",
        renderer(
            "application/pdf",
            "<version>1.6</version><filterList><value>null</value></filterList>\
             <encryption-params><encryption-length>128</encryption-length>\
             <owner-password>o</owner-password><noprint/><nocopy/></encryption-params>",
        ),
    );
    dir.fop(&["input.fo", "o.pdf", N, "-c", "fop.xconf"])
        .expect_code(0);
    let pdf = dir.read("o.pdf");
    assert!(pdf.starts_with(b"%PDF-1.6"));
    assert!(contains(&pdf, "/AESV2"));
    // ISO 32000-1 table 22: bit 3 is printing, bit 5 is copying
    assert!(contains(&pdf, "/P -24"));
    assert!(!contains(&pdf, "/FlateDecode"));
}

#[test]
fn strict_validation() {
    let dir = Dir::new();
    dir.write(
        "odd.fo",
        ONE_PAGE.replace("<fo:block>", "<fo:block odd='1'>"),
    );
    dir.write(
        "fop.xconf",
        "<fop><strict-validation>true</strict-validation></fop>",
    );
    let args = ["odd.fo", "o.pdf", N, "-c", "fop.xconf"];
    dir.fop(&args)
        .expect_code(1)
        .expect_stderr("[fo.unknown-property]");
    assert!(!dir.exists("o.pdf"));
    dir.fop(&[&args[..], &["-r"]].concat()).expect_code(0);
    dir.fop(&["odd.fo", "o.pdf", N]).expect_code(0);
}

#[test]
fn what_has_no_effect_is_reported() {
    let dir = Dir::new();
    dir.write(
        "odd.xconf",
        "<fop>\n <colour/><use-cache>true</use-cache></fop>",
    );
    dir.write(
        "strict.xconf",
        "<fop><strict-configuration>true</strict-configuration>\n <colour/></fop>",
    );
    dir.write("garbage.xconf", "font.dir = fonts");
    dir.write("other.xconf", "<settings/>");
    dir.write(
        "value.xconf",
        "<fop><target-resolution>x</target-resolution></fop>",
    );
    let with = |config: &str, more: &[&str]| {
        dir.fop(&[&["input.fo", "o.txt", "-c", config], more].concat())
    };
    let run = with("odd.xconf", &["--output-format", "json"]).expect_code(0);
    let report = run.json();
    let events = report["events"].as_array().expect("events");
    let found: Vec<_> = events
        .iter()
        .map(|event| {
            (
                event["id"].as_str(),
                event["line"].as_u64(),
                event["column"].as_u64(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (Some("config.unknown"), Some(2), Some(2)),
            (Some("config.no-effect"), Some(2), Some(11))
        ]
    );
    run.expect_stderr("<colour> is unknown (odd.xconf) [config.unknown]");
    dir.write("o.txt", "old");
    with("odd.xconf", &["--abort-on", "warning"]).expect_code(1);
    assert_eq!(dir.read("o.txt"), b"old");
    for (config, code, message) in [
        (
            "strict.xconf",
            2,
            "line 2, column 2: configuration: <colour> is unknown",
        ),
        ("garbage.xconf", 2, "garbage.xconf is not XML"),
        (
            "other.xconf",
            2,
            "the root element is <settings>, not <fop>",
        ),
        (
            "value.xconf",
            2,
            "value.xconf:1:6: 'x' in <target-resolution> is not a resolution",
        ),
        (
            "missing.xconf",
            4,
            "Failed to read the configuration file missing.xconf",
        ),
    ] {
        with(config, &[]).expect_code(code).expect_stderr(message);
        assert_eq!(dir.read("o.txt"), b"old", "{config}: nothing is changed");
    }
}

/// The message names the file, not an option that nobody gave.
#[test]
fn a_version_that_the_encryption_does_not_allow() {
    let dir = Dir::new();
    let version = "<version>1.4</version>";
    dir.write("fop.xconf", renderer("application/pdf", version));
    let common = ["input.fo", "o.pdf", N, "-c", "fop.xconf", "-u", "u"];
    let run = dir.fop(&common).expect_code(0);
    let expected = "The encryption needs PDF 1.7, so <version>1.4</version> in the configuration \
                    file is ignored";
    let run = run.expect_stderr(expected);
    assert!(!run.stderr.contains("--pdf-version"), "{}", run.stderr);
    dir.fop(&[&common[..], &["--pdf-version", "1.5"]].concat())
        .expect_code(0)
        .expect_stderr("The encryption needs PDF 1.7, so --pdf-version 1.5 is ignored");
}
