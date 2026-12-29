//! A file by hand that conforms, and damages to it for every rule

use std::collections::BTreeSet;

use super::*;
use crate::build_font::FontBuilder;
use crate::build_outlines::{charstring, Cff};
use crate::pdf::compliance::srgb_icc_profile;
use crate::pdf::validator::{Issues, PdfValidator, ValidationResult};

const CATALOG: usize = 1;
const PAGE: usize = 3;
const FONT: usize = 4;
const CONTENT: usize = 5;
const METADATA: usize = 6;
const INTENT: usize = 7;
const CID_FONT: usize = 9;
const DESCRIPTOR: usize = 10;
const PROGRAM: usize = 11;
const IMAGE: usize = 12;
const FORM: usize = 13;
const STATE: usize = 14;
const LINK: usize = 15;
const TO_UNICODE: usize = 16;
const CID_SET: usize = 17;
const INTENT_PROFILE: usize = 18;
const PROFILE: usize = 19;

const LEVELS: [PdfALevel; 5] = [
    PdfALevel::A1b,
    PdfALevel::A2b,
    PdfALevel::A2u,
    PdfALevel::A3b,
    PdfALevel::A3u,
];

/// One object: its value, and the data if it is a stream
#[derive(Clone, Default)]
struct Body {
    value: String,
    data: Option<Vec<u8>>,
}

/// A file before it is assembled
#[derive(Clone)]
struct Draft {
    level: PdfALevel,
    head: Vec<u8>,
    objects: Vec<Body>,
    trailer: String,
    tail: Vec<u8>,
    /// Replacements in the assembled file that do not change its length
    late: Vec<(&'static str, &'static str)>,
}

fn packet(level: PdfALevel) -> String {
    format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
         xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\">\
         <pdfaid:part>{}</pdfaid:part><pdfaid:conformance>{}</pdfaid:conformance>\
         <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Letter</rdf:li></rdf:Alt></dc:title>\
         <xmp:CreateDate>2026-05-01T12:00:00+09:00</xmp:CreateDate>\
         </rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>",
        level.part(),
        level.conformance()
    )
}

impl Draft {
    /// A page with a text, colours, an image, a form and a link
    fn new(level: PdfALevel) -> Self {
        let group = if level.part() == 1 {
            ""
        } else {
            "/Group << /S /Transparency /CS /DeviceRGB >>"
        };
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 5 0 R {group} \
             /Annots [15 0 R] /Resources << /Font << /F1 4 0 R >> /XObject << /Im 12 0 R \
             /Fm 13 0 R >> /ExtGState << /G 14 0 R >> /ColorSpace << /C [/ICCBased 19 0 R] >> \
             >> >>"
        );
        let values = [
            "<< /Type /Catalog /Pages 2 0 R /Metadata 6 0 R /OutputIntents [7 0 R] \
             /Outlines 8 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            &page,
            "<< /Type /Font /Subtype /Type0 /BaseFont /ABCDEF+Own /Encoding /Identity-H \
             /DescendantFonts [9 0 R] /ToUnicode 16 0 R >>",
            "<< >>",
            "<< /Type /Metadata /Subtype /XML >>",
            "<< /Type /OutputIntent /S /GTS_PDFA1 /OutputConditionIdentifier (sRGB) \
             /DestOutputProfile 18 0 R >>",
            "<< /Type /Outlines /Count 0 >>",
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+Own /CIDSystemInfo \
             << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /DW 500 /W [1 [600]] \
             /CIDToGIDMap /Identity /FontDescriptor 10 0 R >>",
            "<< /Type /FontDescriptor /FontName /ABCDEF+Own /Flags 4 /FontBBox [0 0 1000 1000] \
             /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 \
             /FontFile2 11 0 R /CIDSet 17 0 R >>",
            "<< >>",
            "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB \
             /BitsPerComponent 8 >>",
            "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources << >> >>",
            "<< /Type /ExtGState /LW 1 >>",
            "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /F 4 /AP << /N 13 0 R >> \
             /A << /S /URI /URI (https://example.com/) >> >>",
            "<< >>",
            "<< >>",
            "<< /N 3 >>",
            "<< /N 3 >>",
        ];
        let mut objects: Vec<Body> = (values.iter())
            .map(|value| Body {
                value: (*value).to_string(),
                data: None,
            })
            .collect();
        let program = FontBuilder::new("Own").char('A', 600).build();
        let content = "BT /F1 12 Tf 10 50 Td <0001> Tj ET /G gs 1 0 0 rg 0 0 5 5 re f \
                       /C cs 0 1 0 sc 5 0 5 5 re f /Im Do /Fm Do";
        for (number, data) in [
            (CONTENT, content.into()),
            (METADATA, packet(level).into()),
            (PROGRAM, program),
            (IMAGE, b"abc".to_vec()),
            (FORM, b"0 0 1 1 re f".to_vec()),
            (
                TO_UNICODE,
                b"1 begincodespacerange <0000> <FFFF> endcodespacerange 1 beginbfchar \
                  <0001> <0041> endbfchar"
                    .to_vec(),
            ),
            // The glyphs 0 and 1
            (CID_SET, vec![0b1100_0000]),
            (INTENT_PROFILE, srgb_icc_profile().to_vec()),
            (PROFILE, srgb_icc_profile().to_vec()),
        ] {
            objects[number - 1].data = Some(data);
        }
        Self {
            level,
            head: b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec(),
            objects,
            trailer: "/Root 1 0 R /ID [<01> <02>]".to_string(),
            tail: Vec::new(),
            late: Vec::new(),
        }
    }

    /// Replaces a part of an object, which has to be there.
    #[track_caller]
    fn change(&mut self, number: usize, old: &str, new: &str) -> &mut Self {
        let value = &mut self.objects[number - 1].value;
        assert_eq!(value.matches(old).count(), 1, "{old:?} in {value}");
        *value = value.replace(old, new);
        self
    }

    /// Adds entries to a dictionary.
    fn add(&mut self, number: usize, entries: &str) -> &mut Self {
        let value = &mut self.objects[number - 1].value;
        assert!(value.ends_with(" >>"));
        value.truncate(value.len() - 2);
        value.push_str(entries);
        value.push_str(" >>");
        self
    }

    fn data(&mut self, number: usize) -> &mut Vec<u8> {
        let data = self.objects[number - 1].data.as_mut();
        data.expect("test: a stream")
    }

    #[track_caller]
    fn change_data(&mut self, number: usize, old: &str, new: &str) -> &mut Self {
        let data = self.data(number);
        let text = String::from_utf8(data.clone()).expect("test: text");
        assert!(text.contains(old), "{old:?} in {text}");
        *data = text.replacen(old, new, 1).into_bytes();
        self
    }

    fn paint(&mut self, content: &str) -> &mut Self {
        let data = self.data(CONTENT);
        data.push(b' ');
        data.extend_from_slice(content.as_bytes());
        self
    }

    fn object(&mut self, value: &str, data: Option<&[u8]>) -> &mut Self {
        self.objects.push(Body {
            value: value.to_string(),
            data: data.map(<[u8]>::to_vec),
        });
        self
    }

    /// An embedded file as part 3 wants it: objects 20 and 21
    fn attach(&mut self, data: &[u8]) -> &mut Self {
        self.add(
            CATALOG,
            "/AF [20 0 R] /Names << /EmbeddedFiles << /Names [(a.csv) 20 0 R] >> >>",
        );
        self.object(
            "<< /Type /Filespec /F (a.csv) /UF (a.csv) /AFRelationship /Data \
             /EF << /F 21 0 R >> >>",
            None,
        );
        self.object("<< /Type /EmbeddedFile /Subtype /text#2Fcsv >>", Some(data))
    }

    fn build(&self) -> Vec<u8> {
        let mut out = self.head.clone();
        let count = self.objects.len() + 1;
        let mut table = format!("xref\n0 {count}\n0000000000 65535 f \n");
        for (index, body) in self.objects.iter().enumerate() {
            table.push_str(&format!("{:010} 00000 n \n", out.len()));
            out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
            match &body.data {
                None => out.extend_from_slice(body.value.as_bytes()),
                Some(data) => {
                    let dict = &body.value[..body.value.len() - 2];
                    let length = data.len();
                    out.extend_from_slice(
                        format!("{dict}/Length {length} >>\nstream\n").as_bytes(),
                    );
                    out.extend_from_slice(data);
                    out.extend_from_slice(b"\nendstream");
                }
            }
            out.extend_from_slice(b"\nendobj\n");
        }
        let start = out.len();
        out.extend_from_slice(table.as_bytes());
        let trailer = &self.trailer;
        out.extend_from_slice(
            format!("trailer\n<< /Size {count} {trailer} >>\nstartxref\n{start}\n%%EOF\n")
                .as_bytes(),
        );
        for (old, new) in &self.late {
            assert_eq!(old.len(), new.len());
            let found = out
                .windows(old.len())
                .position(|part| part == old.as_bytes());
            let at = found.expect("test: it is there");
            out[at..at + new.len()].copy_from_slice(new.as_bytes());
        }
        out.extend_from_slice(&self.tail);
        out
    }

    fn violations(&self) -> Vec<(Rule, String)> {
        let data = self.build();
        let mut issues = Issues::default();
        match PdfFile::load(&data, None, &mut issues) {
            Some(file) => check(&file, &data, self.level).found,
            None => panic!("test: {:?}", issues.errors),
        }
    }
}

#[test]
fn a_file_by_hand_conforms_to_all_levels() {
    for level in LEVELS {
        let data = Draft::new(level).build();
        let result = PdfValidator::new_strict()
            .with_pdfa(level)
            .validate_pdf(&data);
        assert_eq!(result, ValidationResult::Valid, "{level:?}");
        // And to no other level but the same with fewer rules
        for other in LEVELS.into_iter().filter(|other| *other != level) {
            let result = PdfValidator::new().with_pdfa(other).validate_pdf(&data);
            assert!(result.has_errors(), "{level:?} is not {other:?}");
        }
    }
}

/// What parts 2 and 3 allow, but part 1 does not
#[test]
fn later_parts_allow_more() {
    for level in LEVELS {
        let mut draft = Draft::new(level);
        draft
            .change(
                STATE,
                "/LW 1",
                "/ca 0.5 /BM /Multiply /SMask /None /TR2 /Default",
            )
            .change(
                IMAGE,
                "/BitsPerComponent 8",
                "/BitsPerComponent 16 /SMask 12 0 R",
            )
            .add(FORM, "/Group << /S /Transparency >>")
            .add(CATALOG, "/OCProperties << /OCGs [] /D << >> >>");
        *draft.data(IMAGE) = b"abcdef".to_vec();
        let found: BTreeSet<Rule> = draft
            .violations()
            .into_iter()
            .map(|(rule, _)| rule)
            .collect();
        let expected = if level.part() == 1 {
            BTreeSet::from([
                Rule::Opacity,
                Rule::BlendMode,
                Rule::ImageBits,
                Rule::SoftMask,
                Rule::Group,
                Rule::OptionalContent,
            ])
        } else {
            BTreeSet::new()
        };
        assert_eq!(found, expected, "{level:?}");
    }
}

/// Part 2 allows files that conform to part 1 or 2, part 3 allows any.
#[test]
fn embedded_files_by_part() {
    let old = Draft::new(PdfALevel::A1b).build();
    for (level, data, expected) in [
        (PdfALevel::A1b, &old[..], &[Rule::EmbeddedFile; 2][..]),
        (PdfALevel::A2b, &old, &[]),
        (PdfALevel::A2b, b"a;b", &[Rule::EmbeddedFile]),
        (PdfALevel::A3b, b"a;b", &[]),
    ] {
        let mut draft = Draft::new(level);
        let found = draft.attach(data).violations();
        let rules: Vec<Rule> = found.iter().map(|(rule, _)| *rule).collect();
        assert_eq!(rules, expected, "{level:?}: {found:?}");
    }
}

/// CIDs of a CFF program that has names of its own for glyphs (ISO 32000-1, 9.7.4.2): here
/// the glyph 1 has the CID 10.
#[test]
fn compact_fonts() {
    let mut cff = Cff::new(vec![
        charstring(&[(&[], &[14])]),
        charstring(&[(&[], &[14])]),
    ]);
    // Without a width in the outline, the font's default holds, which is 0 there.
    cff.cids = Some(vec![(0, 0), (0, 10)]);
    for level in LEVELS {
        let mut draft = Draft::new(level);
        draft
            .change(CID_FONT, "CIDFontType2", "CIDFontType0")
            .change(CID_FONT, "/W [1 [600]]", "/W [10 10 0]")
            .change(DESCRIPTOR, "/FontFile2", "/FontFile3")
            .add(PROGRAM, "/Subtype /CIDFontType0C")
            .change_data(CONTENT, "<0001>", "<000A>")
            .change_data(TO_UNICODE, "<0001>", "<000A>");
        *draft.data(PROGRAM) = cff.build();
        // The bits 0 and 10
        *draft.data(CID_SET) = vec![0b1000_0000, 0b0010_0000];
        assert_eq!(draft.violations(), [], "{level:?}");
        for (number, old, new, rule) in [
            (CID_FONT, "10 10 0", "10 10 5", Rule::Widths),
            (DESCRIPTOR, "/FontFile3", "/FontFile2", Rule::FontEmbedded),
        ] {
            let mut damaged = draft.clone();
            let found = damaged.change(number, old, new).violations();
            assert!(
                matches!(found[..], [(found, _)] if found == rule),
                "{found:?}"
            );
        }
        *draft.data(CID_SET) = vec![0b1100_0000];
        let found = draft.violations();
        assert!(matches!(found[..], [(Rule::CidSet, _)]), "{found:?}");
    }
}

/// Files that lead in circles or are cut anywhere do not stop the validator.
#[test]
fn damage_never_stops_it() {
    let mut circle = Draft::new(PdfALevel::A2u);
    circle
        .change(PAGE, "/C [/ICCBased 19 0 R]", "/C 20 0 R")
        .object("[/Indexed 20 0 R 0 <00>]", None)
        .change(
            FORM,
            "/Resources << >>",
            "/Resources << /XObject << /Fm 13 0 R >> >>",
        );
    circle.data(FORM).extend_from_slice(b" /Fm Do");
    assert_eq!(circle.violations(), []);

    let mut draft = Draft::new(PdfALevel::A3u);
    draft.attach(b"a;b");
    let data = draft.build();
    let validator = PdfValidator::new().with_pdfa(PdfALevel::A3u);
    // Any digit or bracket that becomes another one
    for (at, byte) in data.iter().enumerate() {
        if !byte.is_ascii_digit() && !b"<>[]()/".contains(byte) {
            continue;
        }
        let mut damaged = data.clone();
        damaged[at] = if byte.is_ascii_digit() { b'9' } else { b' ' };
        let _ = validator.validate_pdf(&damaged);
    }
    for end in (0..data.len()).step_by(97) {
        let mut cut = data[..end].to_vec();
        cut.extend_from_slice(b"\n%%EOF\n");
        assert!(validator.validate_pdf(&cut).has_errors());
    }
}

type Damage = (Rule, &'static [u8], fn(&mut Draft));

const ALL: &[u8] = &[1, 2, 3];
const LATER: &[u8] = &[2, 3];

fn annotation(draft: &mut Draft, kind: &str) {
    draft.change(LINK, "/Link", kind);
}

/// Changes of a file, each of which is against one rule in the parts that are named
const DAMAGES: &[Damage] = &[
    (Rule::Header, ALL, |d| d.head = b"%PDF-1.4\n".to_vec()),
    (Rule::Header, ALL, |d| {
        d.head = b"%PDF-1.4\n%abcd\n".to_vec()
    }),
    (Rule::Header, ALL, |d| d.head[5..8].copy_from_slice(b"2.0")),
    (Rule::FileId, ALL, |d| d.trailer = "/Root 1 0 R".to_string()),
    (Rule::Encryption, ALL, |d| {
        d.trailer.push_str(" /Encrypt << /Filter /Standard >>");
    }),
    (Rule::End, ALL, |d| d.tail = b"\n".to_vec()),
    (Rule::ObjectStream, &[1], |d| {
        d.object("<< /Type /ObjStm /N 0 /First 0 >>", Some(b""));
    }),
    (Rule::Table, ALL, |d| {
        d.late = vec![("xref\n0 20\n", "xref 0 20\n")]
    }),
    (Rule::HexString, ALL, |d| {
        d.add(CATALOG, "/X <012>");
    }),
    (Rule::HexString, ALL, |d| {
        d.paint("/A << /X <012> >> BDC EMC");
    }),
    (Rule::StreamLayout, ALL, |d| {
        d.late = vec![("Do\nendstream", "Do endstream")];
    }),
    (Rule::StreamFile, ALL, |d| {
        d.add(CONTENT, "/F (a)");
    }),
    (Rule::StreamFile, ALL, |d| {
        d.add(CONTENT, "/FFilter /FlateDecode");
    }),
    (Rule::StreamFile, ALL, |d| {
        d.add(CONTENT, "/FDecodeParms << >>");
    }),
    (Rule::ObjectLayout, ALL, |d| {
        d.late = vec![("8 0 obj\n", "8 0 obj ")];
    }),
    (Rule::ObjectLayout, ALL, |d| {
        d.late = vec![("0 >>\nendobj", "0 >> endobj")];
    }),
    (Rule::Filter, ALL, |d| {
        d.add(IMAGE, "/Filter /LZWDecode");
    }),
    (Rule::Filter, ALL, |d| {
        d.add(IMAGE, "/Filter [/ASCIIHexDecode /Crypt]");
    }),
    (Rule::Filter, &[1], |d| {
        d.add(IMAGE, "/Filter /JPXDecode");
    }),
    (Rule::InlineFilter, ALL, |d| {
        d.paint("BI /W 1 /H 1 /BPC 8 /CS /G /F /LZW ID x EI");
    }),
    (Rule::LongString, ALL, |d| {
        let length = if d.level.part() == 1 { 65_536 } else { 32_768 };
        d.add(CATALOG, &format!("/X ({})", "a".repeat(length)));
    }),
    (Rule::LongName, ALL, |d| {
        d.add(CATALOG, &format!("/X /{}", "a".repeat(128)));
    }),
    (Rule::LongArray, &[1], |d| {
        d.add(CATALOG, &format!("/X [{}]", "0 ".repeat(8192)));
    }),
    (Rule::LargeDictionary, &[1], |d| {
        let entries: String = (0..4096).map(|n| format!("/K{n} 0 ")).collect();
        d.add(CATALOG, &format!("/X << {entries} >>"));
    }),
    (Rule::LargeNumber, &[1], |d| {
        d.add(CATALOG, "/X 40000.5");
    }),
    (Rule::LargeNumber, ALL, |d| {
        d.add(CATALOG, "/X 2147483648");
    }),
    (Rule::LargeNumber, ALL, |d| {
        d.paint(&format!("4{}.5 0 m", "0".repeat(38)));
    }),
    (Rule::NestedStates, ALL, |d| {
        d.paint(&format!("{}{}", "q ".repeat(29), "Q ".repeat(29)));
    }),
    (Rule::PageSize, LATER, |d| {
        d.change(PAGE, "200 100", "2.9 100");
    }),
    (Rule::PageSize, LATER, |d| {
        d.change(PAGE, "200 100", "200 14401");
    }),
    (Rule::EmbeddedFile, &[1, 2], |d| {
        d.attach(b"a;b");
    }),
    (Rule::FileName, &[3], |d| {
        d.attach(b"a;b").change(20, "/UF (a.csv)", "");
    }),
    (Rule::FileName, &[3], |d| {
        d.attach(b"a;b").change(20, "/F (a.csv)", "");
    }),
    (Rule::FileName, &[2], |d| {
        d.attach(&Draft::new(PdfALevel::A2b).build())
            .change(20, "/UF (a.csv)", "");
    }),
    (Rule::FileRelationship, &[3], |d| {
        d.attach(b"a;b").change(20, "/AFRelationship /Data", "");
    }),
    (Rule::AssociatedFile, &[3], |d| {
        d.attach(b"a;b").change(CATALOG, "/AF [20 0 R]", "");
    }),
    (Rule::FileType, &[3], |d| {
        d.attach(b"a;b").change(21, "/Subtype /text#2Fcsv", "");
    }),
    (Rule::OptionalContent, &[1], |d| {
        d.add(CATALOG, "/OCProperties << /OCGs [] /D << >> >>");
    }),
    (Rule::OutputIntent, ALL, |d| {
        d.change(INTENT, "/OutputConditionIdentifier (sRGB)", "");
    }),
    (Rule::OutputIntent, ALL, |d| {
        let other = "<< /S /GTS_PDFA1 /OutputConditionIdentifier (sRGB) \
                     /DestOutputProfile 19 0 R >>";
        d.object(other, None)
            .change(CATALOG, "[7 0 R]", "[7 0 R 20 0 R]");
    }),
    (Rule::Profile, ALL, |d| {
        d.change(PROFILE, "/N 3", "/N 4");
    }),
    (Rule::Profile, ALL, |d| d.data(PROFILE)[36] = b'x'),
    (Rule::Profile, ALL, |d| d.data(PROFILE)[8] = 5),
    (Rule::Profile, &[1], |d| d.data(PROFILE)[8] = 4),
    (Rule::DeviceColor, ALL, |d| {
        d.paint("0 0 0 1 k");
    }),
    (Rule::DeviceColor, ALL, |d| {
        d.paint("/DeviceCMYK cs");
    }),
    (Rule::DeviceColor, ALL, |d| {
        d.change(IMAGE, "/DeviceRGB", "/DeviceCMYK");
    }),
    (Rule::DeviceColor, ALL, |d| {
        d.data(FORM).extend_from_slice(b" 0 0 0 1 K");
    }),
    (Rule::DeviceColor, ALL, |d| {
        d.change(
            PAGE,
            "[/ICCBased 19 0 R]",
            "[/Indexed /DeviceCMYK 0 <00000000>]",
        );
    }),
    (Rule::DeviceColor, ALL, |d| {
        d.change(CATALOG, "/OutputIntents [7 0 R]", "");
    }),
    (Rule::DeviceColor, ALL, |d| {
        d.paint("BI /W 1 /H 1 /BPC 8 /CS /CMYK ID abcd EI");
    }),
    (Rule::ImageKeys, ALL, |d| {
        d.add(IMAGE, "/Alternates []");
    }),
    (Rule::ImageKeys, ALL, |d| {
        d.add(IMAGE, "/OPI << >>");
    }),
    (Rule::ImageKeys, ALL, |d| {
        d.add(IMAGE, "/Interpolate true");
    }),
    (Rule::ImageKeys, ALL, |d| {
        d.paint("BI /W 1 /H 1 /BPC 8 /CS /G /I true ID x EI");
    }),
    (Rule::ImageBits, &[1], |d| {
        d.change(IMAGE, "/BitsPerComponent 8", "/BitsPerComponent 16");
        *d.data(IMAGE) = b"abcdef".to_vec();
    }),
    (Rule::FormKeys, ALL, |d| {
        d.add(FORM, "/OPI << >>");
    }),
    (Rule::ReferenceForm, ALL, |d| {
        d.add(FORM, "/Ref << >>");
    }),
    (Rule::PostScript, ALL, |d| {
        d.add(FORM, "/Subtype2 /PS");
    }),
    (Rule::PostScript, ALL, |d| {
        d.add(FORM, "/PS 13 0 R");
    }),
    (Rule::PostScript, ALL, |d| {
        d.object("<< /Type /XObject /Subtype /PS >>", Some(b"showpage"));
    }),
    (Rule::TransferFunction, ALL, |d| {
        d.add(STATE, "/TR /Identity");
    }),
    (Rule::TransferFunction, ALL, |d| {
        d.add(STATE, "/TR2 /Identity");
    }),
    (Rule::RenderingIntent, ALL, |d| {
        d.paint("/Nice ri");
    }),
    (Rule::RenderingIntent, ALL, |d| {
        d.add(IMAGE, "/Intent /Nice");
    }),
    (Rule::RenderingIntent, ALL, |d| {
        d.add(STATE, "/RI /Nice");
    }),
    (Rule::Operator, ALL, |d| {
        d.paint("BX 1 foo EX");
    }),
    (Rule::FontDictionary, ALL, |d| {
        d.change(FONT, "/BaseFont /ABCDEF+Own", "");
    }),
    (Rule::FontDictionary, ALL, |d| {
        d.change(FONT, "/Type0", "/Type9");
    }),
    (Rule::CidSystem, ALL, |d| {
        d.change(CID_FONT, "/Supplement 0", "");
    }),
    (Rule::CidSystem, ALL, |d| {
        d.change(FONT, "/Identity-H", "/UniJIS-UTF16-H");
    }),
    (Rule::CidToGid, ALL, |d| {
        d.change(CID_FONT, "/CIDToGIDMap /Identity", "");
    }),
    (Rule::CMap, ALL, |d| {
        d.change(FONT, "/Identity-H", "/Own");
    }),
    (Rule::FontEmbedded, ALL, |d| {
        d.change(DESCRIPTOR, "/FontFile2 11 0 R", "");
    }),
    (Rule::FontEmbedded, ALL, |d| {
        d.change(CID_FONT, "CIDFontType2", "CIDFontType0");
    }),
    (Rule::FontEmbedded, ALL, |d| d.data(PROGRAM).truncate(40)),
    (Rule::FontEmbedded, ALL, |d| {
        d.object(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
            None,
        )
        .change(PAGE, "/F1 4 0 R", "/F1 4 0 R /F2 20 0 R")
        .paint("BT /F2 9 Tf (a) Tj ET");
    }),
    (Rule::Glyph, ALL, |d| {
        d.change_data(CONTENT, "<0001>", "<00010005>").change_data(
            TO_UNICODE,
            "<0001>",
            "<0005> <0042> <0001>",
        );
    }),
    (Rule::CidSet, ALL, |d| d.data(CID_SET)[0] = 0b1000_0000),
    (Rule::CidSet, &[1], |d| {
        d.change(DESCRIPTOR, "/CIDSet 17 0 R", "");
    }),
    (Rule::Widths, ALL, |d| {
        d.change(CID_FONT, "[600]", "[602]");
    }),
    (Rule::Widths, ALL, |d| {
        d.change(CID_FONT, "/W [1 [600]]", "");
    }),
    (Rule::Unicode, LATER, |d| {
        d.change(FONT, "/ToUnicode 16 0 R", "");
    }),
    (Rule::Unicode, LATER, |d| {
        d.change_data(TO_UNICODE, "<0001>", "<0002>");
    }),
    (Rule::Unicode, LATER, |d| {
        d.change_data(TO_UNICODE, "<0041>", "<FEFF>");
    }),
    (Rule::Notdef, LATER, |d| {
        d.change_data(CONTENT, "<0001>", "<0000>")
            .change_data(TO_UNICODE, "<0001>", "<0000>");
    }),
    (Rule::SoftMask, &[1], |d| {
        d.add(IMAGE, "/SMask 12 0 R");
    }),
    (Rule::SoftMask, &[1], |d| {
        d.add(STATE, "/SMask << /S /Alpha /G 13 0 R >>");
    }),
    (Rule::Group, &[1], |d| {
        d.add(FORM, "/Group << /S /Transparency >>");
    }),
    (Rule::Group, &[1], |d| {
        d.add(PAGE, "/Group << /S /Transparency >>");
    }),
    (Rule::BlendMode, &[1], |d| {
        d.add(STATE, "/BM /Multiply");
    }),
    (Rule::BlendMode, ALL, |d| {
        d.add(STATE, "/BM [/Normal /Nice]");
    }),
    (Rule::Opacity, &[1], |d| {
        d.add(STATE, "/CA 0.5");
    }),
    (Rule::Opacity, &[1], |d| {
        d.add(STATE, "/ca 0.5");
    }),
    (Rule::BlendingSpace, LATER, |d| {
        d.add(STATE, "/ca 0.5")
            .change(CATALOG, "/OutputIntents [7 0 R]", "")
            .change(PAGE, "/CS /DeviceRGB", "")
            // Nothing has a device colour then.
            .change(IMAGE, "/DeviceRGB", "[/ICCBased 19 0 R]")
            .change_data(CONTENT, "1 0 0 rg", "");
    }),
    (Rule::AnnotationType, ALL, |d| annotation(d, "/Movie")),
    (Rule::AnnotationType, ALL, |d| annotation(d, "/3D")),
    (Rule::AnnotationType, &[1], |d| {
        annotation(d, "/FileAttachment")
    }),
    (Rule::AnnotationFlags, ALL, |d| {
        d.change(LINK, "/F 4", "");
    }),
    (Rule::AnnotationFlags, ALL, |d| {
        d.change(LINK, "/F 4", "/F 6");
    }),
    (Rule::AnnotationFlags, ALL, |d| {
        d.change(LINK, "/F 4", "/F 36");
    }),
    (Rule::AnnotationFlags, LATER, |d| {
        d.change(LINK, "/F 4", "/F 260");
    }),
    (Rule::AnnotationOpacity, &[1], |d| {
        d.add(LINK, "/CA 0.5");
    }),
    (Rule::Appearance, ALL, |d| {
        d.change(LINK, "/N 13 0 R", "/N 13 0 R /D 13 0 R");
    }),
    (Rule::Appearance, ALL, |d| {
        d.change(LINK, "/N 13 0 R", "/N << /On 13 0 R >>");
    }),
    (Rule::Appearance, LATER, |d| {
        annotation(d, "/Text");
        d.change(LINK, "/AP << /N 13 0 R >>", "");
    }),
    (Rule::Action, ALL, |d| {
        d.change(LINK, "/S /URI", "/S /Launch");
    }),
    (Rule::Action, ALL, |d| {
        d.change(LINK, "/S /URI", "/S /JavaScript");
    }),
    (Rule::Action, ALL, |d| {
        d.change(LINK, "/S /URI", "/S /Named /N /Print");
    }),
    (Rule::Action, ALL, |d| {
        d.change(LINK, "/S /URI", "/S /URI /Next [<< /S /Sound >>]");
    }),
    (Rule::Action, ALL, |d| {
        d.add(CATALOG, "/OpenAction << /S /Hide >>");
    }),
    (Rule::Action, ALL, |d| {
        let item = "<< /Title (a) /Parent 8 0 R /A << /S /ResetForm >> >>";
        d.object(item, None).add(8, "/First 20 0 R /Last 20 0 R");
    }),
    (Rule::Trigger, ALL, |d| {
        d.add(CATALOG, "/AA << >>");
    }),
    (Rule::Trigger, ALL, |d| {
        d.add(PAGE, "/AA << >>");
    }),
    (Rule::Trigger, ALL, |d| {
        d.add(LINK, "/AA << >>");
    }),
    (Rule::Metadata, ALL, |d| {
        d.change(CATALOG, "/Metadata 6 0 R", "");
    }),
    (Rule::Metadata, ALL, |d| {
        d.change_data(METADATA, "</rdf:RDF>", "");
    }),
    (Rule::Metadata, &[1], |d| {
        let hex: String = (packet(d.level).bytes())
            .map(|byte| format!("{byte:02X}"))
            .collect();
        *d.data(METADATA) = format!("{hex}>").into_bytes();
        d.add(METADATA, "/Filter /ASCIIHexDecode");
    }),
    (Rule::InfoAgreement, &[1], |d| {
        d.trailer.push_str(" /Info 20 0 R");
        d.object("<< /Title (Another letter) >>", None);
    }),
    (Rule::InfoAgreement, &[1], |d| {
        d.trailer.push_str(" /Info 20 0 R");
        d.object("<< /Author (A) >>", None);
    }),
    (Rule::InfoAgreement, &[1], |d| {
        d.trailer.push_str(" /Info 20 0 R");
        d.object("<< /CreationDate (D:20260501120000Z) >>", None);
    }),
    (Rule::PacketHeader, ALL, |d| {
        d.change_data(METADATA, "9d\"?>", "9d\" encoding=\"UTF-8\"?>");
    }),
    (Rule::PacketHeader, ALL, |d| {
        d.change_data(METADATA, "9d\"?>", "9d\" bytes=\"900\"?>");
    }),
    (Rule::ExtensionSchema, ALL, |d| {
        let own = "<own:a xmlns:own=\"urn:own\">1</own:a>";
        d.change_data(METADATA, "<dc:title>", &format!("{own}<dc:title>"));
    }),
    (Rule::ExtensionSchema, ALL, |d| {
        d.change_data(METADATA, "<dc:title>", "<dc:name>N</dc:name><dc:title>");
    }),
    (Rule::PropertyType, ALL, |d| {
        d.change_data(
            METADATA,
            "<dc:title>",
            "<dc:creator>A</dc:creator><dc:title>",
        );
    }),
    (Rule::PropertyType, ALL, |d| {
        d.change_data(METADATA, " xml:lang=\"x-default\"", "");
    }),
    (Rule::PropertyType, ALL, |d| {
        d.change_data(METADATA, "2026-05-01T12:00:00+09:00", "yesterday");
    }),
    (Rule::Identification, ALL, |d| {
        d.change_data(METADATA, "<pdfaid:part>", "<pdfaid:part>1");
    }),
    (Rule::Identification, ALL, |d| {
        d.change_data(METADATA, "<pdfaid:conformance>", "<pdfaid:conformance>A");
    }),
    (Rule::Presentation, LATER, |d| {
        d.add(PAGE, "/PresSteps << >>");
    }),
    (Rule::Presentation, LATER, |d| {
        d.add(
            CATALOG,
            "/Names << /AlternatePresentations << /Names [] >> >>",
        );
    }),
    (Rule::Requirements, LATER, |d| {
        d.add(CATALOG, "/Requirements []");
    }),
];

/// Each damage breaks its rule and no other one.
#[test]
fn every_rule_refuses_a_damaged_file() {
    let mut covered = BTreeSet::new();
    let mut problems = Vec::new();
    for (number, (rule, parts, damage)) in DAMAGES.iter().enumerate() {
        for level in LEVELS {
            if !parts.contains(&level.part()) || rule.clause(level).is_none() {
                continue;
            }
            let mut draft = Draft::new(level);
            damage(&mut draft);
            eprintln!("{number}. {rule:?} in {level:?}");
            let found = draft.violations();
            if found.is_empty() || found.iter().any(|(found, _)| found != rule) {
                problems.push(format!("{number}. {rule:?} in {level:?}: {found:?}"));
            }
            let result = PdfValidator::new()
                .with_pdfa(level)
                .validate_pdf(&draft.build());
            let clause = rule.clause(level).unwrap_or_default();
            let clause = format!("({}, {clause})", level.standard());
            if !result.issues().iter().any(|issue| issue.ends_with(&clause)) {
                problems.push(format!("{number}. {rule:?} in {level:?}: {result:?}"));
            }
            covered.insert((*rule, level.part()));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    for rule in Rule::ALL {
        for level in [PdfALevel::A1b, PdfALevel::A2u, PdfALevel::A3u] {
            let is_covered = covered.contains(&(*rule, level.part()));
            assert_eq!(
                is_covered,
                rule.clause(level).is_some(),
                "{rule:?} in {level:?}"
            );
        }
    }
}
