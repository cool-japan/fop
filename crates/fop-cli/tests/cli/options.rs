//! Every option does something, and every option is documented.

use crate::common::*;
use crate::support::{bmp, latin_font, picture_document};
use std::collections::{BTreeMap, BTreeSet};

/// The options that `fop --help` shows
fn options_in_help() -> BTreeSet<String> {
    let help = Dir::new().fop(&["--help"]).expect_code(0);
    // The options that are not supported follow after the examples.
    let list = help.stdout_text().split("EXAMPLES:").next();
    let options: BTreeSet<_> = (list.unwrap_or_default().lines())
        // `  -o, --owner-password <PASSWORD>` or `      --ps <FILE>`
        .filter_map(|line| line.trim_start().strip_prefix('-'))
        .filter_map(|line| line.split_once("--").or(line.split_once('-')))
        .map(|(_, option)| {
            let end = option.find([' ', '.', ',', '[']).unwrap_or(option.len());
            format!("--{}", &option[..end])
        })
        .collect();
    assert!(options.len() > 50, "{options:?}");
    options
}

/// Words that begin with two dashes
fn long_options(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| word.len() > 2 && word.starts_with("--"))
        .filter(|word| !word.starts_with("---"))
        .map(str::to_string)
        .collect()
}

#[test]
fn every_option_is_documented() {
    let documented = long_options(include_str!("../../USAGE.md"));
    // `--help` and `--version` are in the grammar like all others.
    let missing: Vec<_> = options_in_help().difference(&documented).cloned().collect();
    assert!(missing.is_empty(), "not in USAGE.md: {missing:?}");
}

/// An option that does not exist is a usage error that names it as unexpected; one
/// that is not supported is refused with a reason.
#[test]
fn every_documented_option_exists() {
    let dir = Dir::new();
    let mut documented = long_options(include_str!("../../USAGE.md"));
    documented.extend(long_options(include_str!("../../README.md")));
    documented.extend(long_options(include_str!("../../../../README.md")));
    documented.extend(long_options(include_str!(
        "../../../../docs/LIMITATIONS.md"
    )));
    // Options of cargo and of `examples/oxixml-fop-dag.sh`, not of this program
    for foreign in [
        "--all-features",
        "--all-targets",
        "--example",
        "--keep-dir",
        "--path",
        "--no-default-features",
        "--nocapture",
        "--test",
        "--workspace",
    ] {
        documented.remove(foreign);
    }
    let run = dir.fop(&["--no-such-option"]).expect_code(2);
    assert!(run.stderr.contains("unexpected argument"));
    for option in documented {
        let run = dir.fop(&[&option]);
        assert!(!run.stderr.contains("unexpected argument"), "{option}");
    }
}

/// What a run has done, without the times
#[derive(PartialEq, Eq)]
struct Outcome {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
    files: BTreeMap<String, Vec<u8>>,
}

/// The file, or what is the same each time in one that is encrypted: the version, and the
/// algorithm and the permissions in the encryption dictionary (ISO 32000-1, tables 20 and 21)
fn not_random(file: Vec<u8>) -> Vec<u8> {
    let position = |bytes: &[u8], text: &str| {
        let mut windows = bytes.windows(text.len());
        windows.position(|window| window == text.as_bytes())
    };
    let Some(start) = position(&file, "/Filter /Standard") else {
        return file;
    };
    let end = position(&file[start..], "endobj").expect("test: the end of the dictionary");
    let entries = file[start..start + end].split(|byte| *byte == b'\n');
    let fixed = entries.filter(|entry| {
        let names = [&b"/V "[..], b"/R ", b"/P "];
        names.iter().any(|name| entry.starts_with(name))
    });
    let version = file.split(|byte| *byte == b'\n').take(1);
    let fixed: Vec<&[u8]> = version.chain(fixed).collect();
    assert_eq!(fixed.len(), 4, "the version and three entries");
    fixed.join(&b'\n')
}

fn outcome(dir: &Dir, args: &[&str], old: &[String]) -> Outcome {
    let run = dir.fop(args);
    let mut files = BTreeMap::new();
    for name in dir.files() {
        if !old.contains(&name) {
            files.insert(name.clone(), not_random(dir.read(&name)));
            std::fs::remove_file(dir.path(&name)).expect("test: remove");
        }
    }
    // A time is what stands between a digit and "ms" or "s".
    let mut stderr = String::new();
    for word in run.stderr.split_inclusive([' ', '\n', '(', ')']) {
        let text = word.trim_end_matches(['s', ' ', '\n', ')']);
        let number = text.trim_end_matches('m');
        let is_time = word.contains('s') && number.parse::<f64>().is_ok();
        stderr.push_str(if is_time { "TIME " } else { word });
    }
    Outcome {
        code: run.code,
        stdout: run.stdout,
        stderr,
        files,
    }
}

/// The same command with and without each option has a different result.
#[test]
fn every_option_has_an_effect() {
    let dir = Dir::new();
    let titled = |xmp: &str| ONE_PAGE.replace("</fo:layout-master-set>", xmp);
    dir.write("titled.fo", titled("</fo:layout-master-set>"));
    dir.write(
        "link.fo",
        // There is no such object.
        ONE_PAGE.replace(
            "page one",
            "<fo:basic-link internal-destination='lost'>page</fo:basic-link>",
        ),
    );
    dir.write("cyrillic.fo", ONE_PAGE.replace("Hello from", "Привет"));
    dir.write(
        "font.fo",
        ONE_PAGE.replace("<fo:block>", r#"<fo:block font-family="Boxes">"#),
    );
    dir.write("logo.fo", picture_document("logo.bmp"));
    dir.write("logo.bmp", bmp(2, 1, [255, 0, 0]));
    let dutch = r#"<fo:block hyphenate="true" language="nl">"#;
    dir.write("dutch.fo", ONE_PAGE.replace("<fo:block>", dutch));
    dir.write("dutch.tex", "\\patterns{l1l}");
    dir.write(
        "odd.fo",
        ONE_PAGE.replace("<fo:block>", "<fo:block odd='1'>"),
    );
    // One byte more than --strict-limits allows, all of them zero
    std::fs::File::create(dir.path("large.bmp"))
        .and_then(|file| file.set_len(33_554_433))
        .expect("test: large file");
    dir.write("large.fo", picture_document("large.bmp"));
    for name in ["fonts", "pictures"] {
        std::fs::create_dir(dir.path(name)).expect("test: directory");
    }
    dir.write("fonts/boxes.ttf", latin_font("Boxes"));
    dir.write("pictures/logo.bmp", bmp(4, 1, [0, 0, 255]));
    dir.write("data.xml", "<data/>");
    dir.write("other.xml", "<other/>");
    dir.write("name.xsl", stylesheet("<xsl:value-of select='name(*)'/>"));
    dir.write("a.xsl", stylesheet("a<xsl:value-of select='$a'/>"));
    dir.write(
        "mapped.xsl",
        stylesheet("<xsl:value-of select=\"name(document('urn:x:y')/*)\"/>"),
    );
    dir.write(
        "catalog.xml",
        "<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>\
         <uri name='urn:x:y' uri='other.xml'/></catalog>",
    );
    let glass = "<fo:block><fo:external-graphic src=\"url('data:image/svg+xml,\
                 %3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%229%22 height=%229%22%3E\
                 %3Crect width=%229%22 height=%229%22 opacity=%220.5%22/%3E%3C/svg%3E')\"/>";
    dir.write("glass.fo", ONE_PAGE.replace("<fo:block>", glass));
    dir.write(
        "strict.xconf",
        "<fop><strict-validation>true</strict-validation></fop>",
    );
    let old = dir.files();

    const N: &str = "--no-system-fonts";
    const RC4: [&str; 7] = ["input.fo", "o.pdf", N, "-u", "user", "--encryption", "rc4"];
    let restriction = |option: &'static str| {
        let with = RC4.into_iter().chain([option]).collect();
        (option, RC4.to_vec(), with)
    };
    let added = |option: &'static str, without: &[&'static str], value: &[&'static str]| {
        let mut with = without.to_vec();
        with.push(option);
        with.extend(value);
        (option, without.to_vec(), with)
    };
    let pdf = ["input.fo", "o.pdf", N];
    let mut cases = vec![
        // Input
        added("--fo", &["--pdf", "o.pdf", N], &["input.fo"]),
        added(
            "--xml",
            &["--pdf", "o.pdf", N],
            &["data.xml", "--xsl", "name.xsl"],
        ),
        added(
            "--xsl",
            &["--xml", "data.xml", "--pdf", "o.pdf"],
            &["name.xsl"],
        ),
        added(
            "--param",
            &["--xml", "data.xml", "--xsl", "a.xsl", "o.pdf", N],
            &["a", "value"],
        ),
        (
            "--catalog",
            vec!["--xml", "data.xml", "--xsl", "mapped.xsl", "o.pdf", N],
            vec![
                "--xml",
                "data.xml",
                "--xsl",
                "mapped.xsl",
                "o.pdf",
                N,
                "--catalog=catalog.xml",
            ],
        ),
        added(
            "--foout",
            &["--xml", "data.xml", "--xsl", "a.xsl", "o.pdf", N],
            &["o.fo"],
        ),
        // Configuration
        added("--config", &["odd.fo", "o.pdf", N], &["strict.xconf"]),
        added(
            "--relaxed",
            &["odd.fo", "o.pdf", N, "--config", "strict.xconf"],
            &[],
        ),
        // Output
        added("--pdf", &["input.fo", N], &["o.x"]),
        added("--ps", &["input.fo", N], &["o.x"]),
        added("--txt", &["input.fo", N], &["o.x"]),
        added("--svg", &["input.fo", N], &["o.x"]),
        added("--png", &["input.fo"], &["o.x"]),
        added("--jpeg", &["input.fo"], &["o.x"]),
        added("--out", &["input.fo", N], &["text/plain", "o.x"]),
        added("--dpi", &["input.fo", "o.png"], &["50"]),
        added("--jpeg-quality", &["input.fo", "o.jpg"], &["5"]),
        // PDF
        added("--title", &pdf, &["T"]),
        added("--author", &pdf, &["A"]),
        added("--subject", &pdf, &["S"]),
        added("--keywords", &pdf, &["K"]),
        added("--pdf-version", &pdf, &["1.7"]),
        added("--pdfa", &pdf, &[]),
        added("--accessibility", &pdf, &[]),
        added("--pdf-ua", &pdf, &[]),
        // Without it there is no file.
        added(
            "--pdfa-transparency",
            &["glass.fo", "o.pdf", "--pdfa"],
            &["flatten"],
        ),
        added("--no-compress", &pdf, &[]),
        added(
            "--compress",
            &["input.fo", "o.pdf", N, "--no-compress"],
            &[],
        ),
        added("--owner-password", &pdf, &["secret"]),
        added("--user-password", &pdf, &["secret"]),
        (
            "--encryption",
            RC4.to_vec(),
            vec![
                "input.fo",
                "o.pdf",
                N,
                "-u",
                "user",
                "--encryption",
                "aes128",
            ],
        ),
        // Fonts
        added(
            "--font-file",
            &["font.fo", "o.pdf", N],
            &["fonts/boxes.ttf"],
        ),
        added("--font-dir", &["font.fo", "o.pdf", N], &["fonts"]),
        added("--no-system-fonts", &["cyrillic.fo", "o.pdf"], &[]),
        added(
            "--hyphenation",
            &["dutch.fo", "o.pdf", N],
            &["nl=dutch.tex"],
        ),
        // Resources
        added("--base-uri", &["logo.fo", "o.pdf", N], &["elsewhere/"]),
        added("--allow", &["logo.fo", "o.pdf", N], &["pictures"]),
        // Limits
        added("--timeout", &pdf, &["0.000001"]),
        added("--limit", &["two.fo", "o.pdf", N], &["pages=1"]),
        added("--strict-limits", &["large.fo", "o.pdf", N], &[]),
        // Checks
        added("--validate-only", &["input.fo"], &[]),
        added("--validate", &pdf, &[]),
        added("--strict", &["link.fo", "--validate-only"], &[]),
        added("--render-verify", &pdf, &[]),
        // Messages
        added("--abort-on", &["odd.fo", "o.pdf", N], &["warning"]),
        added("--severity", &["odd.fo", "o.pdf", N], &["fo=error"]),
        added("--quiet", &pdf, &[]),
        // Messages that are only information are not shown otherwise.
        added(
            "--verbose",
            &["odd.fo", "o.pdf", N, "--severity", "fo=info"],
            &[],
        ),
        added("--debug", &["input.fo", "o.png", "--verbose"], &[]),
        added("--no-progress", &pdf, &[]),
        added("--stats", &pdf, &[]),
        added("--output-format", &pdf, &["json"]),
        added("--jobs", &["input.fo", "o.pdf", N, "--verbose"], &["2"]),
        added("--version", &[], &[]),
        added("--help", &[], &[]),
    ];
    cases.extend(
        [
            "--noprint",
            "--nocopy",
            "--noedit",
            "--noannotations",
            "--nofillinforms",
            "--noaccesscontent",
            "--noassembledoc",
            "--noprinthq",
        ]
        .map(restriction),
    );

    let tested: BTreeSet<String> = cases.iter().map(|(name, ..)| (*name).into()).collect();
    assert_eq!(tested, options_in_help());

    if cfg!(not(feature = "xslt")) {
        cases.retain(|(.., with)| !with.contains(&"--xml"));
    }
    for (option, without, with) in cases {
        let before = outcome(&dir, &without, &old);
        // Otherwise a difference would say nothing.
        assert!(before == outcome(&dir, &without, &old), "{option} varies");
        let after = outcome(&dir, &with, &old);
        if option == "--no-system-fonts" && before.stderr.contains("[fonts.glyph-missing]") {
            eprintln!("skipped: no installed font has Cyrillic letters");
            continue;
        }
        assert!(before != after, "{option} has no effect");
    }
}
