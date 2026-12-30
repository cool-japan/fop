//! The command lines in README.md, USAGE.md and `--help` must work.

#![cfg(all(unix, feature = "xslt"))]

use crate::common::*;
use std::ffi::OsString;
use std::process::Command;

/// A directory with the files that the examples name, and the search path with `fop`
fn example_directory() -> (Dir, OsString) {
    let dir = Dir::new();
    std::fs::create_dir(dir.path("bin")).expect("test: mkdir");
    let mut path = dir.path("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    // PDF/UA needs the language of the text.
    let english = ONE_PAGE.replace("<fo:root ", r#"<fo:root xml:lang="en" "#);
    dir.write("input.fo", english);
    dir.write("drawing.fo", drawing());
    dir.write("data.xml", "<data/>");
    dir.write("style.xsl", stylesheet("<xsl:value-of select='name(*)'/>"));
    dir.write(
        "catalog.xml",
        "<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'/>",
    );
    dir.write("fop.xconf", "<fop><base>pictures</base></fop>");
    dir.write("hyph-nl.tex", "\\patterns{n1b}");
    dir.write(
        "swiss.xml",
        "<hyphenation-info><patterns>n1b</patterns></hyphenation-info>",
    );
    for name in ["fonts", "pictures", "chapters"] {
        std::fs::create_dir(dir.path(name)).expect("test: mkdir");
    }
    dir.write("chapters/one.xml", "<chapter/>");
    let book = "<!DOCTYPE book [<!ENTITY one SYSTEM 'chapters/one.xml'>]><book>&one;</book>";
    dir.write("book.xml", book);
    std::os::unix::fs::symlink(assert_cmd::cargo::cargo_bin!("fop"), dir.path("bin/fop"))
        .expect("test: symlink");
    (dir, path)
}

/// Run the lines that start with `fop ` in a shell and return their number.
fn run_commands(source: &str, text: &str) -> usize {
    let (dir, path) = example_directory();
    let commands: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("fop "))
        .collect();
    for command in &commands {
        let output = Command::new("sh")
            .args(["-c", command])
            .current_dir(dir.path(""))
            .env("PATH", &path)
            .output()
            .expect("test: run sh");
        assert!(
            output.status.success(),
            "{source}: `{command}` failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        // The file at the end of the line must be what its name says
        let last = command.rsplit([' ', '>']).next().unwrap_or_default();
        for (format, magic) in FORMATS {
            if last == format!("output.{format}") {
                assert!(dir.read(last).starts_with(magic), "{source}: `{command}`");
            }
        }
    }
    commands.len()
}

/// Contents of the ```bash blocks of a Markdown file.
fn bash_blocks(markdown: &str) -> String {
    let mut text = String::new();
    for block in markdown.split("```bash\n").skip(1) {
        text.push_str(block.split("```").next().unwrap_or_default());
    }
    text
}

#[test]
fn commands_in_the_readme() {
    let text = bash_blocks(include_str!("../../README.md"));
    assert!(run_commands("README.md", &text) >= 10);
}

#[test]
fn commands_in_the_usage_guide() {
    let text = bash_blocks(include_str!("../../USAGE.md"));
    assert!(run_commands("USAGE.md", &text) >= 30);
}

#[test]
fn commands_in_the_help_text() {
    let help = Dir::new().fop(&["--help"]).expect_code(0);
    assert!(run_commands("--help", help.stdout_text()) >= 9);
}

/// The guide for people from Apache FOP and for services. Each block is a script.
#[test]
fn scripts_in_the_general_documentation() {
    // Only Linux can limit the memory of a process in this way, and the text says so.
    const LIMIT: &str = "ulimit -v 2000000; ";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/README.md");
    // It is not a part of the package of this crate.
    let Ok(markdown) = std::fs::read_to_string(path) else {
        return;
    };
    let mut count = 0;
    for block in markdown.replace("\n  ", "\n").split("```bash\n").skip(1) {
        let mut script = block.split("```").next().unwrap_or_default().to_owned();
        if !cfg!(target_os = "linux") {
            script = script.replace(LIMIT, "");
        }
        let (dir, path) = example_directory();
        let output = Command::new("sh")
            .args(["-ec", &script])
            .current_dir(dir.path(""))
            .env("PATH", &path)
            .output()
            .expect("test: run sh");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "`{script}` failed: {errors}");
        count += 1;
    }
    assert!(count >= 6, "{count}");
    assert!(markdown.contains(LIMIT));
}
