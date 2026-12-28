//! The command lines in README.md, USAGE.md and `--help` must work.

#![cfg(unix)]

use crate::common::*;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

/// Put a program named `xsltproc` first in the search path. It writes its
/// arguments to `xsltproc.log` and answers with `input.fo`.
pub fn install_fake_xsltproc(dir: &Dir) -> OsString {
    std::fs::create_dir(dir.path("bin")).expect("test: mkdir");
    dir.write(
        "bin/xsltproc",
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > xsltproc.log\ncat input.fo\n",
    );
    std::fs::set_permissions(
        dir.path("bin/xsltproc"),
        std::fs::Permissions::from_mode(0o755),
    )
    .expect("test: chmod");
    let mut path = dir.path("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    path
}

/// Run the lines that start with `fop ` in a shell and return their number.
fn run_commands(source: &str, text: &str) -> usize {
    let dir = Dir::new();
    let path = install_fake_xsltproc(&dir);
    dir.write("drawing.fo", drawing());
    dir.write("data.xml", "<data/>");
    dir.write("style.xsl", "<xsl/>");
    for name in ["fonts", "pictures"] {
        std::fs::create_dir(dir.path(name)).expect("test: mkdir");
    }
    std::os::unix::fs::symlink(assert_cmd::cargo::cargo_bin!("fop"), dir.path("bin/fop"))
        .expect("test: symlink");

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
