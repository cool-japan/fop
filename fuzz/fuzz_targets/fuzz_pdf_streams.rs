#![no_main]
//! Arbitrary bytes as one stream of an otherwise valid PDF file, so that the
//! fuzzer does not have to maintain the offsets of the cross-reference table.
//! The first byte selects the use of the stream.

use fop_fuzz::{build_pdf, read_pdf, stream};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&kind, data)) = data.split_first() else {
        return;
    };
    let content = b"q 80 0 0 80 0 0 cm /Im Do Q BT /F1 20 Tf 5 5 Td <000100020003> Tj \
        /F2 20 Tf (AB\x80) Tj ET";
    let mut page_content = stream("", content);
    let mut to_unicode = stream("", b"1 beginbfchar <0001> <0041> endbfchar");
    let mut font_file = stream("", b"");
    let mut cid_to_gid = stream("", &[0, 0, 0, 1, 0, 2]);
    let image = "/Subtype /Image /Width 3 /Height 3 /BitsPerComponent 4 /ColorSpace /DeviceRGB";
    let mut image_data = stream(image, &[0x5A; 15]);
    match kind % 12 {
        0 => page_content = stream("", data),
        1 => page_content = stream("/Filter /FlateDecode", data),
        2 => page_content = stream("/Filter /ASCII85Decode", data),
        3 => page_content = stream("/Filter [/ASCIIHexDecode /RunLengthDecode]", data),
        4 => to_unicode = stream("", data),
        5 => font_file = stream("", data),
        6 => cid_to_gid = stream("", data),
        7 => image_data = stream(image, data),
        8 => image_data = stream(&format!("{image} /Filter /DCTDecode"), data),
        9 => {
            let filter =
                "/Filter /FlateDecode /DecodeParms << /Predictor 15 /Columns 3 /Colors 3 >>";
            image_data = stream(&format!("{image} {filter}"), data);
        }
        // Dictionaries without streams
        10 => image_data = data.to_vec(),
        _ => to_unicode = data.to_vec(),
    }
    read_pdf(&build_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /XObject << /Im 10 0 R >> \
          /Font << /F1 5 0 R /F2 11 0 R >> >> >>"
            .to_vec(),
        page_content,
        b"<< /Type /Font /Subtype /Type0 /BaseFont /T /Encoding /Identity-H /ToUnicode 9 0 R \
          /DescendantFonts [6 0 R] >>"
            .to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /T /FontDescriptor 7 0 R /DW 500 \
          /CIDToGIDMap 12 0 R >>"
            .to_vec(),
        b"<< /Type /FontDescriptor /FontName /T /Flags 4 /FontFile2 8 0 R >>".to_vec(),
        font_file,
        to_unicode,
        image_data,
        b"<< /Type /Font /Subtype /TrueType /BaseFont /T /ToUnicode 9 0 R /FirstChar 65 \
          /Widths [500 600] /FontDescriptor 7 0 R >>"
            .to_vec(),
        cid_to_gid,
    ]));
});
