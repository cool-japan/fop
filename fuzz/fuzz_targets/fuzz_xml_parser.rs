#![no_main]
//! Arbitrary bytes through the XML parser and the FO tree builder

use fop_core::FoTreeBuilder;
use libfuzzer_sys::fuzz_target;
use std::io::Cursor;

fuzz_target!(|data: &[u8]| {
    let _ = FoTreeBuilder::new().parse(Cursor::new(data));
});
