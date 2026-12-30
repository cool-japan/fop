//! Tests that run the real `fop` program.

#[path = "cli/apache_syntax.rs"]
mod apache_syntax;
#[path = "cli/basics.rs"]
mod basics;
#[path = "cli/common.rs"]
mod common;
#[path = "cli/config.rs"]
mod config;
#[path = "cli/documentation.rs"]
mod documentation;
#[path = "cli/example_script.rs"]
mod example_script;
#[path = "cli/failures.rs"]
mod failures;
#[path = "cli/hyphenation.rs"]
mod hyphenation;
#[path = "../../../tests/support/installed_font.rs"]
mod installed_font;
#[path = "cli/library.rs"]
mod library;
#[path = "cli/options.rs"]
mod options;
#[path = "cli/pages.rs"]
mod pages;
#[path = "cli/pdf.rs"]
mod pdf;
#[path = "cli/pdf_options.rs"]
mod pdf_options;
#[path = "cli/resources.rs"]
mod resources;
#[cfg(target_os = "linux")]
#[path = "cli/signals.rs"]
mod signals;
#[path = "cli/streams.rs"]
mod streams;
#[path = "cli/support.rs"]
mod support;
#[cfg(feature = "xslt")]
#[path = "cli/xslt.rs"]
mod xslt;
