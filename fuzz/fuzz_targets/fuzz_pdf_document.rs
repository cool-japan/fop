#![no_main]
//! Arbitrary bytes as a PDF file

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| fop_fuzz::read_pdf(data));
