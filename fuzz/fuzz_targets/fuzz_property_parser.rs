#![no_main]
//! Property values. The input has lines of the form `name=value`.

use fop_core::FoTreeBuilder;
use fop_types::{Color, Expression};
use libfuzzer_sys::fuzz_target;
use std::fmt::Write;
use std::io::Cursor;

fuzz_target!(|data: &str| {
    let mut attributes = String::new();
    let mut names = Vec::new();
    for line in data.lines() {
        let (name, value) = line.split_once('=').unwrap_or(("width", line));
        let _ = Color::parse(value);
        let _ = Color::from_hex(value);
        let _ = Expression::parse(value);
        // An attribute may occur only once. The dot separates the components of
        // compound properties.
        let is_name = name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || matches!(c, '-' | '.'));
        if !is_name || names.contains(&name) {
            continue;
        }
        names.push(name);
        let value: String = value.chars().filter(|c| !c.is_control()).collect();
        let value = value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;");
        let _ = write!(attributes, " {name}=\"{value}\"");
    }
    // Styles are computed while the tree is built.
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body"><fo:block{attributes}><fo:inline>x</fo:inline></fo:block></fo:flow></fo:page-sequence></fo:root>"#
    );
    let _ = FoTreeBuilder::new().parse(Cursor::new(document));
});
