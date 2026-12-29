//! What a document says about its PDF file as a whole: bookmarks, destinations, page labels,
//! embedded files, entries of the catalog, and the levels of PDF/A.
//!
//! The clauses are those of ISO 32000-1 if no other standard is named.

#[allow(dead_code)]
#[path = "../../crates/fop-fonts/tests/embedding/build_outlines.rs"]
mod build_outlines;

use super::pdf_fonts::build_font::FontBuilder;
use build_outlines::{charstring, Cff, Private};
use fop_context::{CollectSink, Context};
use fop_core::FoTreeBuilder;
use fop_fonts::{FontPolicy, FontSet, FontSetBuilder, StandardFonts};
use fop_render::{
    Engine, PdfALevel, PdfRenderer, PdfValidator, TransparentImages, ValidationResult,
};
use std::sync::Arc;

/// A grey pixel whose opacity is about one half: `<svg>` with `opacity`
const GLASS: &str = "url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 \
                     width=%2210%22 height=%2210%22%3E%3Crect width=%2210%22 height=%2210%22 \
                     fill=%22black%22 opacity=%220.5%22/%3E%3C/svg%3E')";

/// What is before the page sequences, and these, each with its attributes and its flow
struct Document<'a> {
    before: &'a str,
    sequences: &'a [(&'a str, &'a str)],
}

impl Document<'_> {
    fn text(&self) -> String {
        let sequences: String = (self.sequences.iter())
            .map(|(attributes, flow)| {
                format!(
                    "<fo:page-sequence master-reference='p' {attributes}>\
                     <fo:flow flow-name='xsl-region-body'>{flow}</fo:flow></fo:page-sequence>"
                )
            })
            .collect();
        format!(
            "<fo:root xmlns:fo='http://www.w3.org/1999/XSL/Format' font-family='Own' \
             xmlns:fox='http://xmlgraphics.apache.org/fop/extensions' \
             xmlns:pdf='http://xmlgraphics.apache.org/fop/extensions/pdf' font-size='10pt'>\
             <fo:layout-master-set><fo:simple-page-master master-name='p' page-width='200pt' \
             page-height='100pt'><fo:region-body/></fo:simple-page-master>\
             </fo:layout-master-set>{}{sequences}</fo:root>",
            self.before
        )
    }
}

struct Settings {
    level: Option<PdfALevel>,
    transparent: TransparentImages,
}

const PLAIN: Settings = Settings {
    level: None,
    transparent: TransparentImages::Refuse,
};

fn own_font() -> Vec<u8> {
    let font = FontBuilder::new("Own").chars("abcdefghijklmnopqrstuvwxyz", 600);
    font.char(' ', 300).build()
}

fn try_convert(
    document: &Document,
    settings: &Settings,
    font: Vec<u8>,
) -> fop_types::Result<(Vec<u8>, Vec<String>)> {
    let fonts: Arc<FontSet> = FontSetBuilder::new()
        .add_bytes(font.into())
        .build(&Context::default())
        .expect("test: fonts");
    let engine = Engine::new(fonts);
    let sink = Arc::new(CollectSink::default());
    let ctx = engine.context().sink(Arc::<CollectSink>::clone(&sink));
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::ByName,
    };
    let conversion = engine.conversion(ctx.build().expect("test: context"), policy);
    let fo = FoTreeBuilder::new()
        .parse_str(&document.text())
        .expect("test: parsed");
    assert_eq!(fo.diagnostics.iter().count(), 0, "{:?}", fo.diagnostics);
    let renderer = PdfRenderer::for_conversion(&conversion);
    let mut pdf = renderer.document(&fo);
    pdf.compress = false;
    pdf.transparent_images = settings.transparent;
    if let Some(level) = settings.level {
        pdf.set_compliance(level.into())?;
    }
    let data = renderer.convert_with(pdf, &fo)?;
    let mut validator = PdfValidator::new_strict();
    if let Some(level) = settings.level {
        validator = validator.with_pdfa(level);
    }
    assert_eq!(validator.validate_pdf(&data), ValidationResult::Valid);
    let events = sink.take().into_iter();
    Ok((data, events.map(|event| event.id.to_string()).collect()))
}

/// The file as one line per object without line ends in them, and the events
fn convert(before: &str, sequences: &[(&str, &str)]) -> (String, Vec<String>) {
    let document = Document { before, sequences };
    let (data, events) = try_convert(&document, &PLAIN, own_font()).expect("test: converted");
    let text = String::from_utf8_lossy(&data);
    let objects = text
        .split("endobj\n")
        .map(|object| object.replace('\n', " "));
    (objects.collect::<Vec<_>>().join("\n"), events)
}

/// The object with this text in it
#[track_caller]
fn object<'a>(file: &'a str, part: &str) -> &'a str {
    let mut found = file.lines().filter(|object| object.contains(part));
    let object = found.next();
    object.unwrap_or_else(|| panic!("{part:?} is not in {file}"))
}

#[track_caller]
fn assert_has(object: &str, parts: &[&str]) {
    for part in parts {
        assert!(object.contains(part), "{part:?} is not in {object}");
    }
}

/// XSL 1.1, 7.23.10, and tables 152 and 153: a closed item has a negative count, `/F` is 1
/// for italic and 2 for bold, `/C` is in RGB.
#[test]
fn bookmarks_have_states_and_styles() {
    let tree = "<fo:bookmark-tree>\
        <fo:bookmark internal-destination='a' starting-state='hide'>\
          <fo:bookmark-title color='#ff0000' font-weight='bold' font-style='italic'>One</fo:bookmark-title>\
          <fo:bookmark internal-destination='a'><fo:bookmark-title>Two</fo:bookmark-title></fo:bookmark>\
          <fo:bookmark internal-destination='a'><fo:bookmark-title>Three</fo:bookmark-title></fo:bookmark>\
        </fo:bookmark>\
        <fo:bookmark external-destination='https://example.com/'>\
          <fo:bookmark-title>Web</fo:bookmark-title></fo:bookmark>\
        <fo:bookmark external-destination=\"url('other.pdf#page=2')\">\
          <fo:bookmark-title>File</fo:bookmark-title></fo:bookmark>\
        </fo:bookmark-tree>";
    let (file, events) = convert(tree, &[("", "<fo:block id='a'>a</fo:block>")]);
    assert_eq!(events, [""; 0]);
    let first = object(&file, "/Title (One)");
    assert_has(first, &["/Count -2", "/C [1 0 0]", "/F 3", "/Dest ["]);
    let plain = object(&file, "/Title (Two)");
    assert!(!plain.contains("/C [") && !plain.contains("/F "), "{plain}");
    // One, Web and File can be seen.
    assert_has(object(&file, "/Type /Outlines"), &["/Count 3"]);
    let web = object(&file, "/Title (Web)");
    assert_has(web, &["/S /URI", "/URI (https://example.com/)"]);
    let other = object(&file, "/Title (File)");
    assert_has(
        other,
        &["/S /GoToR", "(other.pdf)", "/D [1 /XYZ null null null]"],
    );
}

/// 12.3.2.3: other documents can refer to the ids that are asked for, and only to them.
#[test]
fn named_destinations() {
    let before = "<fox:destination internal-destination='b'/>\
                  <fo:declarations><fox:destination internal-destination='c d'/></fo:declarations>";
    let flow = "<fo:block id='a'>a</fo:block><fo:block id='b' space-before='20pt'>b</fo:block>\
                <fo:block id='c d' break-before='page'>c</fo:block>";
    let (file, events) = convert(before, &[("", flow)]);
    assert_eq!(events, [""; 0]);
    let catalog = object(&file, "/Type /Catalog");
    // The line of b begins at 100 - 12 - 20 = 68pt from below.
    assert_has(catalog, &["/Names <<", "/Dests <<", "(b)", "(c d)", "68"]);
    assert!(!catalog.contains("(a)"), "{catalog}");

    // An id that no element has is reported, and there is no name for it.
    let before = "<fox:destination internal-destination='none'/>";
    let (file, events) = convert(before, &[("", "<fo:block>a</fo:block>")]);
    assert_eq!(events, ["layout.unresolved-reference"]);
    assert!(!file.contains("/Dests"));
}

/// 12.4.2: the labels are the page numbers in their formats with prefixes.
#[test]
fn page_labels() {
    let pages = "<fo:block>a</fo:block><fo:block break-before='page'>b</fo:block>";
    let prefixed = "initial-page-number='7' force-page-count='no-force'";
    let (file, _) = convert("", &[("format='i'", pages), (prefixed, pages)]);
    let catalog = object(&file, "/Type /Catalog");
    let labels = "/PageLabels << /Nums [0 << /S /r >> 2 << /S /D /St 7 >>] >>";
    assert_has(catalog, &[labels]);
    // 1, 2, 3, … is what readers show anyway.
    let (file, _) = convert("", &[("", pages)]);
    assert!(!file.contains("/PageLabels"));
}

/// XSL 1.1, 7.23.9, and table 200
#[test]
fn links_to_other_files() {
    let link = |uri: &str, show: &str| {
        format!(
            "<fo:block><fo:basic-link external-destination=\"url('{uri}')\" {show}>a</fo:basic-link>\
             </fo:block>"
        )
    };
    let flow = [
        link("a.pdf#page=3", "show-destination='new'"),
        link("b.pdf#dest=intro", ""),
        link("https://example.com/c.pdf", "show-destination='new'"),
    ];
    let (file, events) = convert("", &[("", &flow.concat())]);
    assert_eq!(events, ["render.new-window-ignored"]);
    let first = object(&file, "(a.pdf)");
    assert_has(
        first,
        &["/S /GoToR", "/D [2 /XYZ null null null]", "/NewWindow true"],
    );
    let second = object(&file, "(b.pdf)");
    assert_has(second, &["/S /GoToR", "/D (intro)"]);
    assert!(!second.contains("/NewWindow"));
    let third = object(&file, "(https://example.com/c.pdf)");
    assert!(third.contains("/S /URI") && !third.contains("/NewWindow"));
}

const ATTACHED: &str = "<fo:declarations><pdf:embedded-file filename='data.csv' \
     src=\"url('data:text/csv,a;b')\" description='Numbers' relationship='Source'/>\
     </fo:declarations>";

/// 7.11.4, and ISO 19005-3, 6.8
#[test]
fn embedded_files() {
    let flow = "<fo:block><fo:basic-link external-destination='embedded-file:data.csv'>a\
                </fo:basic-link><fo:basic-link external-destination='embedded-file:none'>b\
                </fo:basic-link></fo:block>";
    let (file, events) = convert(ATTACHED, &[("", flow)]);
    assert_eq!(events, ["render.link-left-out"]);
    let specification = object(&file, "/Type /Filespec");
    assert_has(
        specification,
        &[
            "/F (data.csv)",
            "/UF (data.csv)",
            "/Desc (Numbers)",
            "/AFRelationship /Source",
            "/EF <<",
        ],
    );
    let stream = object(&file, "/Type /EmbeddedFile");
    // The size of the data, and their MD5 (table 46)
    assert_has(
        stream,
        &["/Subtype /text#2Fcsv", "/Size 3", "stream a;b endstream"],
    );
    let catalog = object(&file, "/Type /Catalog");
    assert_has(catalog, &["/EmbeddedFiles <<", "[(data.csv) "]);
    // One link is an annotation for the file; the other leads nowhere.
    assert_eq!(file.matches("/Subtype /FileAttachment").count(), 1);

    for level in PdfALevel::ALL {
        let settings = Settings {
            level: Some(level),
            ..PLAIN
        };
        let sequences = &[("", "<fo:block>a</fo:block>")][..];
        let document = Document {
            before: ATTACHED,
            sequences,
        };
        let result = try_convert(&document, &settings, own_font());
        if level.part() == 3 {
            let (file, _) = result.expect("test: PDF/A-3 allows it");
            assert!(String::from_utf8_lossy(&file).contains("/AF ["));
        } else {
            let error = result.expect_err("test: not allowed").to_string();
            assert!(error.contains("embedded files"), "{error}");
        }
    }
}

/// A document without a file that belongs to it is not what was asked for.
#[test]
fn embedded_files_that_do_not_exist() {
    let before = ATTACHED.replace("data:text/csv,a;b", "there-is-no-such-file.csv");
    let document = Document {
        before: &before,
        sequences: &[("", "<fo:block>a</fo:block>")],
    };
    let error = try_convert(&document, &PLAIN, own_font()).expect_err("test: missing");
    let error = error.to_string();
    assert!(
        error.contains("the file data.csv for pdf:embedded-file"),
        "{error}"
    );
}

/// Tables 28, 150 and 317
#[test]
fn entries_of_the_catalog_and_the_information() {
    let before = "<fo:declarations><pdf:catalog>\
        <pdf:name key='PageLayout'>TwoColumnLeft</pdf:name>\
        <pdf:name key='PageMode'>Sideways</pdf:name>\
        <pdf:dictionary key='ViewerPreferences'><pdf:boolean key='HideToolbar'>true</pdf:boolean>\
        <pdf:name key='Direction'>R2L</pdf:name></pdf:dictionary>\
        <pdf:string key='Lang'>et</pdf:string></pdf:catalog>\
        <pdf:info><pdf:string key='Title'>Letter &amp; more</pdf:string>\
        <pdf:name key='Trapped'>False</pdf:name>\
        <pdf:string key='Department'>Sales</pdf:string>\
        <pdf:string key='ModDate'>2026-02-20T12:00:00Z</pdf:string></pdf:info></fo:declarations>";
    let (file, events) = convert(before, &[("", "<fo:block>a</fo:block>")]);
    assert_eq!(events, ["render.pdf-entry-ignored"], "Sideways is no mode");
    let catalog = object(&file, "/Type /Catalog");
    assert_has(
        catalog,
        &[
            "/PageLayout /TwoColumnLeft",
            "/HideToolbar true",
            "/Direction /R2L",
            "/Lang (et)",
        ],
    );
    let info = object(&file, "/Department (Sales)");
    assert_has(
        info,
        &[
            "/Title (Letter & more)",
            "/Trapped /False",
            "/ModDate (D:20260220120000Z)",
        ],
    );
    // The packet says the same.
    assert_has(
        &file,
        &[
            "Letter &amp; more</rdf:li>",
            "<xmp:ModifyDate>2026-02-20T12:00:00Z<",
        ],
    );
}

/// A word in a compact font whose glyphs have the widths 600 and 400
fn compact_font() -> Vec<u8> {
    // The width comes first as the difference to nominalWidthX, which is 0 here.
    let glyph = |width: i16| charstring(&[(&[width, 50, 0], &[21]), (&[300], &[6]), (&[], &[14])]);
    let mut cff = Cff::new(vec![charstring(&[(&[500], &[14])]), glyph(600), glyph(400)]);
    cff.private = vec![Private::default()];
    cff.cids = Some(vec![(0, 0), (0, 10), (0, 7)]);
    let font = FontBuilder::new("Own").char('a', 600).char('b', 400);
    let font = font.without(b"glyf").without(b"loca");
    let mut file = font.table(b"CFF ", cff.build()).build();
    file[..4].copy_from_slice(b"OTTO");
    file
}

/// ISO 19005-1, 6.3, and ISO 19005-2, 6.2.11: the validator compares `/W`, `/CIDSet` and
/// `/ToUnicode` with the font program.
#[test]
fn compact_fonts_in_all_levels() {
    for level in PdfALevel::ALL {
        let settings = Settings {
            level: Some(level),
            ..PLAIN
        };
        let sequences = &[("", "<fo:block>abba</fo:block>")][..];
        let document = Document {
            before: "",
            sequences,
        };
        let (file, events) =
            try_convert(&document, &settings, compact_font()).expect("test: conforms");
        assert_eq!(events, [""; 0]);
        let file = String::from_utf8_lossy(&file);
        assert_has(&file, &["/Subtype /CIDFontType0", "/FontFile3", "/CIDSet"]);
        let part = format!("<pdfaid:part>{}</pdfaid:part>", level.part());
        let letter = level.conformance();
        let letter = format!("<pdfaid:conformance>{letter}</pdfaid:conformance>");
        assert_has(&file, &[&part, &letter]);
        let header = if level.part() == 1 {
            "%PDF-1.4\n"
        } else {
            "%PDF-1.7\n"
        };
        assert!(file.starts_with(header));
    }
}

/// ISO 19005-1, 6.4, forbids transparency; ISO 19005-2, 6.2.10, wants the space in which
/// colours are mixed.
#[test]
fn pictures_with_transparent_parts() {
    let flow = format!("<fo:block><fo:external-graphic src=\"{GLASS}\"/></fo:block>");
    let sequences = &[("", flow.as_str())][..];
    let document = Document {
        before: "",
        sequences,
    };
    let convert = |level, transparent| {
        let settings = Settings { level, transparent };
        let result = try_convert(&document, &settings, own_font());
        result.map(|(file, events)| (String::from_utf8_lossy(&file).into_owned(), events))
    };
    let (plain, _) = convert(None, TransparentImages::Refuse).expect("test: no rules");
    assert!(!plain.contains("/CS /DeviceRGB"), "only PDF/A needs it");

    let first = Some(PdfALevel::A1b);
    let error = convert(first, TransparentImages::Refuse).expect_err("test: refused");
    assert!(error.to_string().contains("(6.4)"), "{error}");
    let (flat, events) = convert(first, TransparentImages::Flatten).expect("test: flattened");
    assert_eq!(
        events,
        ["render.svg-as-pixels", "render.transparency-flattened"]
    );
    assert_has(&flat, &["/Subtype /Image"]);

    for level in [
        PdfALevel::A2b,
        PdfALevel::A2u,
        PdfALevel::A3b,
        PdfALevel::A3u,
    ] {
        // The choice is for part 1 only.
        for way in [TransparentImages::Refuse, TransparentImages::Flatten] {
            let (file, events) = convert(Some(level), way).expect("test: allowed");
            assert_eq!(events, [""; 0]);
            assert_has(&file, &["/CS /DeviceRGB"]);
        }
    }
}

/// An invoice with its data as XML. Its own properties need an extension schema in the packet
/// (ISO 19005-3, 6.6.2.3).
#[test]
fn an_invoice_with_its_data() {
    let property = |name: &str| {
        format!(
            "<rdf:li rdf:parseType='Resource'><pdfaProperty:name>{name}</pdfaProperty:name>\
             <pdfaProperty:valueType>Text</pdfaProperty:valueType>\
             <pdfaProperty:category>external</pdfaProperty:category>\
             <pdfaProperty:description>{name}</pdfaProperty:description></rdf:li>"
        )
    };
    let schema = format!(
        "<rdf:Description rdf:about='' \
         xmlns:pdfaExtension='http://www.aiim.org/pdfa/ns/extension/' \
         xmlns:pdfaSchema='http://www.aiim.org/pdfa/ns/schema#' \
         xmlns:pdfaProperty='http://www.aiim.org/pdfa/ns/property#'><pdfaExtension:schemas>\
         <rdf:Bag><rdf:li rdf:parseType='Resource'><pdfaSchema:schema>Invoice</pdfaSchema:schema>\
         <pdfaSchema:namespaceURI>urn:example:invoice#</pdfaSchema:namespaceURI>\
         <pdfaSchema:prefix>inv</pdfaSchema:prefix><pdfaSchema:property><rdf:Seq>{}{}</rdf:Seq>\
         </pdfaSchema:property></rdf:li></rdf:Bag></pdfaExtension:schemas></rdf:Description>",
        property("FileName"),
        property("Version")
    );
    let before = |schema: &str| {
        format!(
            "<fo:declarations><pdf:embedded-file filename='invoice.xml' relationship='Alternative' \
             src=\"url('data:application/xml,%3Cinvoice/%3E')\"/>\
             <x:xmpmeta xmlns:x='adobe:ns:meta/'>\
             <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\
             <rdf:Description rdf:about='' xmlns:inv='urn:example:invoice#'>\
             <inv:FileName>invoice.xml</inv:FileName><inv:Version>1.0</inv:Version>\
             </rdf:Description>{schema}</rdf:RDF></x:xmpmeta></fo:declarations>"
        )
    };
    let settings = Settings {
        level: Some(PdfALevel::A3b),
        ..PLAIN
    };
    let sequences = &[("", "<fo:block>an invoice</fo:block>")][..];
    let convert = |before: &str| {
        let document = Document { before, sequences };
        try_convert(&document, &settings, own_font())
    };
    let (file, events) = convert(&before(&schema)).expect("test: conforms");
    assert_eq!(events, [""; 0]);
    let file = String::from_utf8_lossy(&file);
    assert_has(
        &file,
        &[
            "/AFRelationship /Alternative",
            "<invoice/>",
            ">invoice.xml<",
        ],
    );
    let error = convert(&before(""))
        .expect_err("test: no schema")
        .to_string();
    assert_has(&error, &["inv:FileName", "inv:Version"]);
}

/// ISO 19005-1, 6.7.8 and 6.7.9, and ISO 19005-2, 6.6.2.3: a predefined property has a value
/// of its type, and others need an extension schema. Without the validator of `--validate`,
/// a file with the claim to be PDF/A must not be written either.
#[test]
fn properties_of_the_packet_are_checked() {
    let convert = |properties: &str, level| {
        let before = format!(
            "<fo:declarations><x:xmpmeta xmlns:x='adobe:ns:meta/'>\
             <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\
             <rdf:Description rdf:about='' xmlns:dc='http://purl.org/dc/elements/1.1/' \
             xmlns:xmp='http://ns.adobe.com/xap/1.0/' xmlns:p='http://ns.adobe.com/pdf/1.3/' \
             xmlns:mm='http://ns.adobe.com/xap/1.0/mm/' \
             xmlns:r='http://ns.adobe.com/xap/1.0/rights/'>{properties}</rdf:Description>\
             </rdf:RDF></x:xmpmeta></fo:declarations>"
        );
        let document = Document {
            before: &before,
            sequences: &[("", "<fo:block>a</fo:block>")],
        };
        let level = Some(level);
        try_convert(&document, &Settings { level, ..PLAIN }, own_font())
    };
    let both = &[PdfALevel::A1b, PdfALevel::A2b][..];
    let first = &both[..1];
    for (properties, levels, name) in [
        (
            "<xmp:MetadataDate>yesterday</xmp:MetadataDate>",
            both,
            "xmp:MetadataDate",
        ),
        ("<xmp:Identifier>a</xmp:Identifier>", both, "xmp:Identifier"),
        (
            "<dc:subject><rdf:Seq><rdf:li>a</rdf:li></rdf:Seq></dc:subject>",
            both,
            "dc:subject",
        ),
        (
            "<dc:title><rdf:Alt><rdf:li>no language</rdf:li></rdf:Alt></dc:title>",
            both,
            "dc:title",
        ),
        ("<r:Marked>yes</r:Marked>", both, "r:Marked"),
        ("<mm:Nonsense>a</mm:Nonsense>", both, "mm:Nonsense"),
        // It came with the XMP specification of 2005.
        (
            "<mm:InstanceID>uuid:1</mm:InstanceID>",
            first,
            "mm:InstanceID",
        ),
    ] {
        for level in both {
            let result = convert(properties, *level);
            if levels.contains(level) {
                let error = result.expect_err("test: does not conform").to_string();
                assert_has(&error, &["nothing was written", name]);
            } else {
                result.expect("test: conforms");
            }
        }
    }
    let good = "<r:Marked>True</r:Marked><mm:DocumentID>uuid:1</mm:DocumentID>\
                <xmp:MetadataDate>2026-01-02</xmp:MetadataDate>";
    // No predefined schema has it, so it is only in the document information.
    let trapped = "<p:Trapped>False</p:Trapped>";
    for level in both {
        let (file, _) = convert(&format!("{good}{trapped}"), *level).expect("test: conforms");
        let file = String::from_utf8_lossy(&file);
        assert_has(&file, &["/Trapped /False", ">uuid:1<"]);
        assert!(!file.contains("p:Trapped"));
    }
}

/// What a document asks for and does not get is reported.
#[test]
fn what_has_no_effect_is_reported() {
    let page = &[("", "<fo:block>a</fo:block>")][..];
    let catalog = |lang: &str| {
        format!(
            "<fo:declarations><pdf:catalog><pdf:string key='Lang'>{lang}</pdf:string>\
             </pdf:catalog></fo:declarations>"
        )
    };
    let (file, events) = convert(&catalog("en_US"), page);
    assert_eq!(events, ["render.pdf-entry-ignored"]);
    assert!(!file.contains("/Lang"));

    let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/'/>";
    let packets = format!("<fo:declarations>{packet}{packet}</fo:declarations>");
    assert_eq!(convert(&packets, page).1, ["render.pdf-entry-ignored"]);

    // No action of a bookmark opens an embedded file, and the name in a link is a URI.
    let before = format!(
        "{}<fo:bookmark-tree><fo:bookmark external-destination='embedded-file:a b.csv'>\
         <fo:bookmark-title>File</fo:bookmark-title></fo:bookmark></fo:bookmark-tree>",
        ATTACHED.replace("data.csv", "a b.csv")
    );
    let link = "<fo:block><fo:basic-link external-destination='embedded-file:a%20b.csv'>a\
                </fo:basic-link></fo:block>";
    let (file, events) = convert(&before, &[("", link)]);
    assert_eq!(events, ["render.link-left-out"]);
    assert!(!object(&file, "/Title (File)").contains("/A <<"));
    assert_has(
        object(&file, "/Subtype /FileAttachment"),
        &["/Contents (a b.csv)"],
    );
}
