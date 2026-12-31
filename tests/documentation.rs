//! Checks that the documentation and the packages agree with the repository.
//!
//! `FOP_UPDATE_DOCS=1 cargo test --test documentation` writes the table of
//! corpus results in docs/LIMITATIONS.md.

#[allow(dead_code)]
#[path = "support/toml.rs"]
mod toml;

#[path = "../examples/embedding.rs"]
mod embedding;

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use toml::Value;

/// Checks that the corpus makes for every document, see its README.
const IMPLICIT_CHECKS: [&str; 4] = ["output", "recall", "overprint", "on-page"];

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read(path: impl AsRef<Path>) -> String {
    let path = root().join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Entries of a directory, sorted, without hidden ones: macOS puts a file `.DS_Store` into every
/// directory that is looked at in the Finder.
fn entries(directory: impl AsRef<Path>) -> Vec<PathBuf> {
    let directory = root().join(directory);
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&directory)
        .unwrap_or_else(|e| panic!("{}: {e}", directory.display()))
        .map(|entry| entry.expect("test: directory entry"))
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    paths
}

/// The Markdown files of the repository.
fn markdown_files() -> Vec<PathBuf> {
    let mut directories = ["", "docs", "benches", "tests/corpus", "tests/integration"]
        .map(|d| root().join(d))
        .to_vec();
    for package in entries("crates") {
        directories.push(package.join("tests"));
        directories.push(package);
    }
    directories
        .into_iter()
        .filter(|directory| directory.is_dir())
        .flat_map(entries)
        .filter(|path| path.extension().is_some_and(|e| e == "md"))
        .collect()
}

/// The first sentence of a summary, on one line and without the milestone.
fn first_sentence(summary: &str) -> String {
    let line = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = line.find(". ").map_or(line.len(), |at| at + 1);
    let sentence = line[..end].trim_end_matches('.');
    match sentence.split_once(": ") {
        Some((milestone, rest)) if milestone.starts_with("Milestone ") => rest.to_string(),
        _ => sentence.to_string(),
    }
}

/// The results of the corpus. A marked check must fail and every other check
/// must pass, or the corpus test fails, so the marks alone give the results.
fn corpus_table() -> String {
    let mut table = String::from("| Document | Content | Passed | Checks |\n|---|---|--:|--:|\n");
    let (mut all_passed, mut all_checks) = (0, 0);
    for family in entries("tests/corpus") {
        if !family.is_dir() {
            continue;
        }
        for path in entries(&family) {
            let name = path.to_string_lossy();
            let Some(document) = name.strip_suffix(".expect.toml") else {
                continue;
            };
            let sections = toml::parse(&read(&path)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let summary = match sections[0].values.get("summary") {
                Some(Value::Text(summary)) => first_sentence(summary),
                other => panic!("{name}: summary is {other:?}"),
            };
            let explicit = sections.iter().filter(|s| s.name == "check").count();
            for section in &sections[1..] {
                assert!(
                    section.name == "check" || IMPLICIT_CHECKS.contains(&section.name.as_str()),
                    "{name}: unknown section {}",
                    section.name
                );
            }
            let failed = sections
                .iter()
                .filter(|s| s.values.contains_key("known_failure"))
                .count();
            let checks = explicit + IMPLICIT_CHECKS.len();
            let document = Path::new(document)
                .strip_prefix(root().join("tests/corpus"))
                .expect("test: path in the corpus")
                .to_string_lossy()
                .replace('\\', "/");
            writeln!(
                table,
                "| [{document}](../tests/corpus/{document}.fo) | {summary} | {} | {checks} |",
                checks - failed
            )
            .expect("test: write to a string");
            all_passed += checks - failed;
            all_checks += checks;
        }
    }
    writeln!(
        table,
        "| **Total** | | **{all_passed}** | **{all_checks}** |"
    )
    .expect("test: write to a string");
    table
}

#[test]
fn corpus_table_is_current() {
    const BEGIN: &str = "<!-- corpus results: generated, do not edit -->\n";
    const END: &str = "<!-- end of corpus results -->";
    let path = root().join("docs/LIMITATIONS.md");
    let text = read(&path);
    let begin = text.find(BEGIN).expect("begin mark") + BEGIN.len();
    let end = text.find(END).expect("end mark");
    let expected = corpus_table();
    if std::env::var_os("FOP_UPDATE_DOCS").is_some() {
        let updated = format!("{}{expected}{}", &text[..begin], &text[end..]);
        std::fs::write(&path, updated).expect("test: write docs/LIMITATIONS.md");
    } else {
        assert!(
            text[begin..end] == expected,
            "the results of the corpus have changed; update docs/LIMITATIONS.md with\n\
             FOP_UPDATE_DOCS=1 cargo test --test documentation"
        );
    }
}

#[test]
fn summaries_are_shortened_to_one_sentence() {
    assert_eq!(
        first_sentence("Leaders\n(XSL-FO 1.1, 6.6.9). A second sentence."),
        "Leaders (XSL-FO 1.1, 6.6.9)"
    );
    assert_eq!(first_sentence("\nOnly one.\n"), "Only one");
    assert_eq!(
        first_sentence("Milestone M1 of x: a letter: short."),
        "a letter: short"
    );
}

/// Relative links, and links to files of this repository on GitHub, whose
/// default branch is master, lead to files that exist.
#[test]
fn links_lead_to_existing_files() {
    const REPOSITORY: &str = "https://github.com/cool-japan/fop/";
    let mut broken = Vec::new();
    let mut checked = 0;
    for file in markdown_files() {
        let text = read(&file);
        let directory = file.parent().expect("test: parent directory");
        for rest in text.split("](").skip(1) {
            let link = rest.split([')', ' ']).next().unwrap_or_default();
            let target = if let Some(rest) = link.strip_prefix(REPOSITORY) {
                match rest.split_once('/') {
                    Some(("blob" | "tree", path)) => match path.split_once('/') {
                        Some(("master", path)) => root().join(path),
                        _ => root().join("not-on-master"),
                    },
                    _ => continue,
                }
            } else if link.contains(':') || link.starts_with('#') || link.is_empty() {
                continue;
            } else {
                directory.join(link.split('#').next().unwrap_or_default())
            };
            checked += 1;
            if !target.exists() {
                broken.push(format!("{}: {link}", file.display()));
            }
        }
    }
    assert!(broken.is_empty(), "broken links:\n{}", broken.join("\n"));
    assert!(checked > 50, "only {checked} links were found");
}

/// `cargo package` takes files from the directory of the crate only.
#[test]
fn every_crate_has_the_licence_and_the_notice() {
    for package in entries("crates") {
        for name in ["LICENSE", "NOTICE"] {
            assert!(
                read(package.join(name)) == read(name),
                "{}/{name} differs from the file in the root",
                package.display()
            );
        }
    }
}

/// The plans of the crates are for the repository.
#[test]
fn no_package_contains_a_plan() {
    let packages = entries("crates").into_iter();
    for package in packages.filter(|package| package.join("TODO.md").exists()) {
        let manifest = read(package.join("Cargo.toml"));
        let leaves_it_out = manifest.contains("\nexclude = [\"/TODO.md\"]\n");
        assert!(leaves_it_out, "{}", package.display());
    }
}

/// `[workspace.lints]` forbids `unsafe` and warns of `unwrap()`, but only in packages that ask
/// for it.
#[test]
fn every_crate_takes_the_lints_of_the_workspace() {
    let root = read("Cargo.toml");
    assert!(root.contains("\nunsafe_code = \"forbid\"\n"));
    assert!(root.contains("\nunwrap_used = \"warn\"\n"));
    let packages = entries("crates").into_iter();
    for manifest in packages.map(|package| read(package.join("Cargo.toml"))) {
        let takes_them = manifest.contains("\n[lints]\nworkspace = true\n");
        assert!(takes_them, "{:?}", manifest.lines().nth(1));
    }
    assert!(root.contains("\n[lints]\nworkspace = true\n"));
}

/// The script of a step of pypi-publish.yml
#[cfg(unix)]
fn step_of_the_workflow(id: &str) -> String {
    let workflow = read(".github/workflows/pypi-publish.yml");
    let (_, step) = workflow
        .split_once(&format!("\n        id: {id}\n"))
        .expect("test: the step");
    let (_, script) = step.split_once("\n        run: |\n").expect("test: script");
    script
        .lines()
        .map_while(|line| line.strip_prefix("          "))
        .fold(String::new(), |script, line| script + line + "\n")
}

#[cfg(unix)]
fn run_step(id: &str, directory: &Path, variables: &[(&str, &str)]) -> (bool, String) {
    let output = std::process::Command::new("bash")
        .args(["-e", "-c", &step_of_the_workflow(id)])
        .envs(variables.iter().copied())
        .current_dir(directory)
        .output()
        .expect("test: bash");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    (output.status.success(), text)
}

/// Only a tag of a release, or the choice to publish together with that tag, publishes.
#[cfg(unix)]
#[test]
fn the_python_workflow_publishes_only_the_version_of_the_tag() {
    let directory = tempfile::tempdir().expect("test: directory");
    let place = directory.path();
    let result = place.join("output");
    let result_name = result.to_string_lossy().into_owned();
    std::fs::create_dir_all(place.join("crates/fop-python")).expect("test: directory");
    let write = |cargo: &str, python: &str| {
        let [cargo, python] = [
            ("Cargo.toml", cargo),
            ("crates/fop-python/pyproject.toml", python),
        ]
        .map(|(name, version)| {
            let text = read(name).replace(
                &format!("\nversion = \"{}\"\n", env!("CARGO_PKG_VERSION")),
                &format!("\nversion = \"{version}\"\n"),
            );
            std::fs::write(place.join(name), text)
        });
        cargo.and(python).expect("test: file");
    };
    let decide = |event: &str, target: &str, tag: &str| {
        std::fs::write(&result, "").expect("test: file");
        let variables = [
            ("EVENT", event),
            ("TARGET", target),
            ("TAG", tag),
            ("GITHUB_OUTPUT", &result_name),
        ];
        let (is_good, text) = run_step("decide", place, &variables);
        let written = std::fs::read_to_string(&result).expect("test: file");
        assert_eq!(is_good, !written.is_empty(), "{text}");
        if is_good {
            written
        } else {
            text
        }
    };
    let publishes = "version=1.2.3\npublish=true\n";
    let only_tests = "version=1.2.3\npublish=false\n";
    let manual = "workflow_dispatch";
    write("1.2.3", "1.2.3");
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.org"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .current_dir(place)
            .status()
            .expect("test: git");
        assert!(status.success(), "{args:?}");
    };
    git(&["init", "--quiet"]);
    git(&["remote", "add", "origin", "."]);
    git(&["commit", "--quiet", "--allow-empty", "-m", "first"]);
    assert_eq!(decide("push", "", "v1.2.3"), publishes);
    // A run by hand can be on any commit.
    let missing = "::error::there is no tag v1.2.3\n";
    assert_eq!(decide(manual, "pypi", "v1.2.3"), missing);
    git(&["tag", "-a", "v1.2.3", "-m", "release"]);
    assert_eq!(decide(manual, "pypi", "v1.2.3"), publishes);
    git(&["commit", "--quiet", "--allow-empty", "-m", "second"]);
    let elsewhere = "::error::this run is not on the commit with the tag v1.2.3\n";
    assert_eq!(decide(manual, "pypi", "v1.2.3"), elsewhere);
    for tag in ["v1.2.3-rc.1", "v1.2.3rc1", "v1.2.3.dev1", "v2"] {
        assert_eq!(decide("push", "", tag), only_tests, "{tag}");
        let expected = "::error::to publish, give the version tag v1.2.3\n";
        assert_eq!(decide(manual, "pypi", tag), expected, "{tag}");
    }
    assert_eq!(decide(manual, "none", ""), only_tests);
    assert_eq!(decide(manual, "none", "v1.2.3"), only_tests);
    let other = "::error::the tag is v1.2.4, and the version 1.2.3\n";
    assert_eq!(decide("push", "", "v1.2.4"), other);
    assert_eq!(decide(manual, "pypi", "v1.2.4"), other);
    write("1.2.3", "1.2.2");
    assert_eq!(
        decide("push", "", "v1.2.3"),
        "::error::pyproject.toml has version 1.2.2, and Cargo.toml 1.2.3\n"
    );
    write("1.2.3-rc.1", "1.2.3-rc.1");
    assert!(decide("push", "", "v1.2.3-rc.1").ends_with("publish=false\n"));
}

#[cfg(unix)]
#[test]
fn the_python_workflow_publishes_only_the_expected_files() {
    let directory = tempfile::tempdir().expect("test: directory");
    let dist = directory.path().join("dist");
    std::fs::create_dir(&dist).expect("test: directory");
    let write = |name: &str| std::fs::write(dist.join(name), "").expect("test: file");
    let is_good = || run_step("files", directory.path(), &[("VERSION", "1.2.3")]).0;
    for platform in ["a_x86_64", "a_aarch64", "b_x86_64", "b_arm64", "win_amd64"] {
        write(&format!("fop2-1.2.3-cp39-abi3-{platform}.whl"));
    }
    assert!(!is_good(), "the source is missing");
    write("fop2-1.2.3.tar.gz");
    assert!(is_good());
    std::fs::remove_file(dist.join("fop2-1.2.3.tar.gz")).expect("test: file");
    write("fop2-1.2.4.tar.gz");
    assert!(!is_good(), "another version");
}

/// The packages declare Apache-2.0, so the text has to be that licence, word for
/// word. Only the line that the licence tells users to fill in may differ. The
/// hash is that of <https://www.apache.org/licenses/LICENSE-2.0.txt> without its
/// empty first line.
#[test]
fn the_licence_is_the_official_text() {
    let text: String = read("LICENSE")
        .lines()
        .map(|line| {
            if line.starts_with("   Copyright 2024") {
                "   Copyright [yyyy] [name of copyright owner]\n".to_string()
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    assert_eq!((text.len(), hash), (11_357, 0xf52f_7dd8_cdb5_ce00));
}

/// The programs are in the table, and any other file has a link.
#[test]
fn readme_lists_the_examples() {
    let readme = read("README.md");
    let (_, table) = readme.split_once("| Example | Shows |").expect("table");
    let (table, _) = table.split_once("\n\n").expect("end of the table");
    let listed: BTreeSet<String> = table
        .lines()
        .skip(2)
        .filter_map(|row| row.split('|').nth(1))
        .flat_map(|cell| cell.split(','))
        .map(|name| name.trim().trim_matches('`').to_string())
        .collect();
    let (programs, others): (Vec<_>, Vec<_>) = entries("examples")
        .into_iter()
        .partition(|path| path.extension().is_some_and(|extension| extension == "rs"));
    let present: BTreeSet<String> = programs
        .iter()
        .filter_map(|path| path.file_stem())
        .map(|stem| stem.to_string_lossy().into_owned())
        .collect();
    assert_eq!(listed, present);
    for name in others.iter().filter_map(|path| path.file_name()) {
        let link = format!("](examples/{})", name.to_string_lossy());
        assert!(readme.contains(&link), "{link}");
    }
}

/// The program that docs/README.md refers to does what it says.
#[test]
fn the_example_for_embedding_runs() {
    embedding::main().expect("test: the example");
}

mod example_in_the_readme {
    // begin of the example
    use fop::{process, Context, Format, Input, Output};

    pub fn convert(xsl_fo: &str) -> fop::Result<Vec<u8>> {
        let mut pdf = Vec::new();
        let output = Output::to_writer(Format::Pdf, &mut pdf);
        let report = process(Input::text(xsl_fo), output, &Context::new())?;
        for event in &report.events {
            eprintln!("{event}");
        }
        Ok(pdf)
    }
    // end of the example
}

/// The Rust example in the README is the one above, which is compiled, and it converts.
#[test]
fn the_example_in_the_readme_works() {
    let words = |text: &str| {
        let words = text.split_whitespace().filter(|word| *word != "pub");
        words.collect::<Vec<_>>().join(" ")
    };
    let between = |text: &str, begin: &str, end: &str| {
        let (_, rest) = text.split_once(begin).expect("test: begin");
        words(rest.split_once(end).expect("test: end").0)
    };
    let readme = include_str!("../README.md");
    let compiled = between(
        include_str!("documentation.rs"),
        "// begin of the example\n",
        "// end of the example\n",
    );
    assert_eq!(between(readme, "```rust\n", "```"), compiled);

    let document = include_str!("corpus/docbook/article.fo");
    let pdf = example_in_the_readme::convert(document).expect("test: converts");
    assert!(pdf.starts_with(b"%PDF-1."));
}
