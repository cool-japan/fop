use super::reader::length;
use super::*;
use crate::{ErrorKind, Format, Result};
use fop_context::Location;
use fop_fonts::Slant;
use fop_render::{EncryptionAlgorithm, PdfPermissions};
use std::error::Error as _;
use std::path::Path;

/// Read `content` as the file `fop.xconf` in a directory with the font `a.ttf`.
fn read_for(content: &str, format: Option<Format>) -> (Result<Configuration>, String) {
    let directory = tempfile::tempdir().expect("test: directory");
    let path = directory.path().join("fop.xconf");
    std::fs::write(&path, content).expect("test: file");
    std::fs::write(directory.path().join("a.ttf"), "").expect("test: font");
    std::fs::create_dir_all(directory.path().join("sub/fonts")).expect("test: directory");
    let base = Uri::from_file_path(&directory.path().join("")).expect("test: URI");
    (Configuration::read(&path, format), base.to_string())
}

fn accepted(content: &str) -> (Configuration, String) {
    let (config, base) = read_for(content, Some(Format::Pdf));
    (config.unwrap_or_else(|e| panic!("{}", e.to_string())), base)
}

/// The messages, without `configuration: `
fn findings(config: &Configuration) -> Vec<String> {
    config
        .findings
        .iter()
        .map(|event| event.to_string().replace("configuration: ", ""))
        .collect()
}

#[test]
fn global_settings() {
    let (config, base) = accepted(
        "<fop version='1.0'>
           <strict-configuration>true</strict-configuration>
           <strict-validation>true</strict-validation>
           <base>sub</base>
           <source-resolution>96</source-resolution>
           <target-resolution>300.0</target-resolution>
           <default-page-settings width='8.26in' height='29.7cm'/>
           <accessibility>false</accessibility>
           <use-cache>false</use-cache>
         </fop>",
    );
    assert_eq!(findings(&config), [""; 0]);
    let uri = |uri: &Option<Uri>| uri.as_ref().map(ToString::to_string);
    // It is a directory, so names in it are appended.
    assert_eq!(uri(&config.base), Some(format!("{base}sub/")));
    assert_eq!(config.source_resolution, Some(96.0));
    assert_eq!(config.target_resolution, Some(300));
    let (width, height) = config.page_size;
    // 8.26 * 72 = 594.72 and 29.7 / 2.54 * 72 = 841.89 points
    assert_eq!(width, Some(Length::from_millipoints(594_720)));
    assert_eq!(height.map(|h| h.to_pt().round()), Some(842.0));
    assert!(config.strict_validation);
    assert_eq!(config.fonts, None);
}

#[test]
fn nothing_is_passed_over() {
    let (config, _) = accepted(
        "<fop color='red'>
 <cache-file>fonts</cache-file>
 <accessibility keep-empty-tags='true'>true</accessibility>
 <colour/>
 <base href='x'>.<b/></base>
 <base>sub</base>
 <renderers>
  <renderer mime='application/pdf' name='x'>
   <pdf-ua-mode>PDF/UA-2</pdf-ua-mode>
   <pages/>
   <pdf-a-mode>PDF/A-1u</pdf-a-mode>
   <filterList><value>ascii-85</value></filterList>
   <fonts>
    <font kerning='no' metrics-url='a.xml' speed='1' embed-url='a.ttf'/>
    <font embed-url='none.ttf'/>
    <directory>nowhere</directory>
   </fonts>
  </renderer>
  <renderer mime='image/png'><colour/></renderer>
  <renderer mime='image/tiff'/>
  <renderer mime='x/y'/>
  <renderer mime='application/pdf'/>
 </renderers>
</fop>",
    );
    let start = |text: &str, start: &str| assert!(text.starts_with(start), "{text}\n{start}");
    let found = findings(&config);
    let expected = [
        "line 1, column 1: the attribute color of <fop> is unknown",
        "line 2, column 2: <cache-file> has no effect: ",
        "line 3, column 2: the attribute keep-empty-tags of <accessibility> has no effect: ",
        "line 4, column 2: <colour> is unknown",
        "line 5, column 18: <b> is unknown",
        "line 5, column 2: the attribute href of <base> is unknown",
        "line 6, column 2: <base> has no effect: the element is there already",
        "line 8, column 3: the attribute name of <renderer> is unknown",
        "line 9, column 4: <pdf-ua-mode> has no effect: ",
        "line 10, column 4: <pages> is unknown",
        "line 11, column 4: <pdf-a-mode> has no effect: ",
        "line 12, column 16: <value> has no effect: ",
        "line 14, column 5: the attribute kerning of <font> has no effect: ",
        "line 14, column 5: the attribute metrics-url of <font> has no effect: ",
        "line 14, column 5: the attribute speed of <font> is unknown",
        "line 15, column 5: <font> has no effect: the attribute embed-url of <font> names no file",
        "line 16, column 5: <directory> has no effect: there is no such directory",
        "line 19, column 3: the settings for image/png are not used in this run",
        "line 20, column 3: there are settings for image/tiff, which cannot be written",
        "line 21, column 3: the attribute mime of <renderer> is unknown",
        "line 22, column 3: <renderer> has no effect: there is one for this format already",
    ];
    assert_eq!(found.len(), expected.len(), "{found:#?}");
    let is_attribute = |event: &Event| {
        event
            .param("entry")
            .is_some_and(|e| e.contains("attribute"))
    };
    assert!(config.findings.iter().any(is_attribute));
    let mut found = found;
    let mut expected = expected;
    found.sort();
    expected.sort_unstable();
    for (found, expected) in found.iter().zip(expected) {
        start(found, expected);
    }
    // Each is reported: the context recognises repeats by the first parameter.
    let mut entries: Vec<_> = config.findings.iter().map(|e| e.param("entry")).collect();
    entries.sort();
    entries.dedup();
    assert_eq!(entries.len(), found.len());
}

/// Known elements with a value that has an effect, or that says what is done anyway
#[test]
fn additions_to_known_elements_are_reported() {
    let (config, _) = accepted(
        "<fop><use-cache a='1'>false<b/></use-cache>
 <default-page-settings width='1in'>x<c/></default-page-settings>
 <image-loading><penalty value='1'/></image-loading>
 <renderers><renderer mime='application/pdf'>
  <version d='1'>1.4<e/></version>
  <version>1.7</version>
  <pdf-a-mode f='1'>PDF/A-1b</pdf-a-mode>
  <merge-fonts g='1'>false</merge-fonts>
  <filterList><value>flate<h/></value></filterList>
  <filterList type='image'><value>flate</value></filterList>
  <encryption-params><noprint i='1'/><user-password>u<j/></user-password>
   <user-password>v</user-password></encryption-params>
  <fonts><auto-detect k='1'>x</auto-detect><directory>sub<l/></directory>
   <font embed-url='a.ttf'><font-triplet name='x'>y<m/></font-triplet></font></fonts>
 </renderer></renderers></fop>",
    );
    assert_eq!(config.pdf.version, Some(PdfVersion::V1_4));
    assert_eq!(config.pdf.encryption.user_password.as_deref(), Some("u"));
    let found: Vec<_> = findings(&config)
        .iter()
        .map(|text| {
            let (_, text) = text.split_once(": ").expect("test: a place");
            let end = text.find(':').unwrap_or(text.len());
            text[..end].to_string()
        })
        .collect();
    let unknown_attribute =
        |name: &str, element: &str| format!("the attribute {name} of <{element}> is unknown");
    let mut expected = vec![
        unknown_attribute("a", "use-cache"),
        "the text in <default-page-settings> has no effect".into(),
        "<image-loading> has no effect".into(),
        unknown_attribute("d", "version"),
        "<version> has no effect".into(),
        unknown_attribute("f", "pdf-a-mode"),
        unknown_attribute("g", "merge-fonts"),
        unknown_attribute("i", "noprint"),
        "<user-password> has no effect".into(),
        unknown_attribute("k", "auto-detect"),
        "the text in <auto-detect> has no effect".into(),
        "the text in <font-triplet> has no effect".into(),
    ];
    expected.extend(["b", "c", "e", "h", "j", "l", "m"].map(|name| format!("<{name}> is unknown")));
    let sorted = |mut texts: Vec<String>| {
        texts.sort();
        texts
    };
    assert_eq!(sorted(found), sorted(expected));
}

/// Settings of Apache FOP that have no counterpart are known by name, and one that says what
/// the program does anyway is no finding.
#[test]
fn settings_of_apache_fop_are_known() {
    let file = |[kerning, regions, svg, uri, downsample]: [&str; 5]| {
        format!(
            "<fop><base14-kerning>{kerning}</base14-kerning>
<accessibility static-region-per-page='{regions}'>true</accessibility><renderers>
<renderer mime='application/pdf'><force-uri-basic-link>{uri}</force-uri-basic-link>
<fonts><font embed-url='a.ttf' svg='{svg}'/></fonts></renderer>
<renderer mime='application/postscript'><acrobat-downsample>{downsample}</acrobat-downsample></renderer>
</renderers></fop>"
        )
    };
    let about = |file: &str, format| {
        let config = read_for(file, Some(format)).0;
        let config = config.unwrap_or_else(|e| panic!("{e}"));
        let findings = config.findings.iter();
        let findings = findings.filter(|event| event.id.as_str() != "config.other-format");
        findings.map(|e| e.id.to_string()).collect::<Vec<_>>()
    };
    let other = file(["true", "true", "false", "true", "true"]);
    let usual = file(["false", "false", "true", "false", "false"]);
    assert_eq!(about(&other, Format::Pdf), ["config.no-effect"; 4]);
    assert_eq!(about(&other, Format::PostScript), ["config.no-effect"; 3]);
    for format in [Format::Pdf, Format::PostScript] {
        assert_eq!(about(&usual, format), [""; 0]);
    }
    let signed = "<fop><renderers><renderer mime='application/pdf'><sign-params><keystore>k</keystore></sign-params></renderer></renderers></fop>";
    assert_eq!(about(signed, Format::Pdf), ["config.no-effect"]);
}

/// What the parser cannot read is not passed over either.
#[test]
fn text_that_is_lost_is_reported() {
    let (config, _) =
        accepted("<!DOCTYPE fop [<!ENTITY e SYSTEM 'e.txt'>]>\n<fop><base>sub&e;</base></fop>");
    let [event] = config.findings.as_slice() else {
        panic!("one: {:?}", config.findings);
    };
    assert_eq!(event.id.as_str(), "config.not-read");
    assert_eq!(event.location, Some(Location::new(2, 15)));
}

/// As in Apache FOP, also if there is no such directory. Otherwise names in it would be
/// looked for in the directory above.
#[test]
fn the_base_is_a_directory() {
    for (given, expected) in [
        ("nowhere", "nowhere/"),
        ("nowhere/", "nowhere/"),
        ("a.ttf", "a.ttf"),
    ] {
        let (config, base) = accepted(&format!("<fop><base>{given}</base></fop>"));
        let found = config.base.map(|uri| uri.to_string());
        assert_eq!(found, Some(format!("{base}{expected}")));
    }
    let (config, _) = accepted("<fop><base>http://example.org/x</base></fop>");
    let found = config.base.map(|uri| uri.to_string());
    assert_eq!(found.as_deref(), Some("http://example.org/x/"));
}

#[test]
fn a_strict_configuration_allows_only_what_has_an_effect() {
    let strict = |content: &str| {
        let content =
            format!("<fop>{content}<strict-configuration>true</strict-configuration></fop>");
        read_for(&content, Some(Format::Pdf)).0
    };
    let error = strict("<colour/><use-cache>true</use-cache>").expect_err("must be refused");
    assert_eq!(error.kind(), ErrorKind::Options);
    let message = error.to_string();
    assert!(message.contains("fop.xconf has <strict-configuration>"));
    assert!(message.contains("line 1, column 6: configuration: <colour> is unknown"));
    assert!(message.contains("<use-cache> has no effect: there is no font cache"));
    // Settings for other formats are for other runs.
    let other = strict("<renderers><renderer mime='image/tiff'><x/></renderer></renderers>");
    assert_eq!(other.map(|config| config.findings.len()).ok(), Some(1));
}

#[test]
fn values_that_cannot_be_read_are_errors() {
    for (content, message) in [
        ("<base/>", "fop.xconf:1:6: '' in <base> is not a URI or a path"),
        ("<source-resolution>0</source-resolution>", "'0' in <source-resolution> is not a resolution"),
        ("<source-resolution>inf</source-resolution>", "is not a resolution"),
        ("<target-resolution>20000</target-resolution>", "is not a resolution from 1 to 10000"),
        ("<strict-validation>yes</strict-validation>", "is not true or false"),
        ("<default-page-settings width='8em'/>", "'8em' in the attribute width of <default-page-settings> is not a length"),
        ("<default-page-settings height='-1in'/>", "is not a length"),
        (
            "<renderers><renderer mime='application/pdf'><fonts><font embed-url='a.ttf'><font-triplet name='x' weight='heavy'/></font></fonts></renderer></renderers>",
            "'heavy' in the attribute weight of <font-triplet> is not normal, bold or a number",
        ),
        (
            "<renderers><renderer mime='application/pdf'><fonts><font embed-url='a.ttf'><font-triplet/></font></fonts></renderer></renderers>",
            "is not the name of a font family",
        ),
        (
            "<renderers><renderer mime='application/pdf'><encryption-params><encryption-length>129</encryption-length></encryption-params></renderer></renderers>",
            "'129' in <encryption-length> is not 40, 128 or 256",
        ),
        (
            "<renderers><renderer mime='application/pdf'><version>2.0</version></renderer></renderers>",
            "fop.xconf:1:50: '2.0' in <version> is not 1.4, 1.5, 1.6 or 1.7",
        ),
        (
            "<renderers><renderer mime='application/pdf'><encryption-params><noprint>false</noprint></encryption-params></renderer></renderers>",
            "'false' in <noprint> is not empty",
        ),
    ] {
        let (result, _) = read_for(&format!("<fop>{content}</fop>"), Some(Format::Pdf));
        let error = result.expect_err(content);
        assert_eq!(error.kind(), ErrorKind::Options, "{content}");
        assert!(error.to_string().contains(message), "{}", error.to_string());
    }
}

#[test]
fn other_files_are_refused() {
    let error = read_for("<configuration/>", None).0.expect_err("root");
    assert_eq!(error.kind(), ErrorKind::Options);
    assert!(error
        .to_string()
        .contains("the root element is <configuration>, not <fop>"));
    let error = read_for("font.dir = x", None).0.expect_err("no XML");
    assert_eq!(error.kind(), ErrorKind::Options);
    assert!(error.to_string().contains("is not XML"));
    let cause = error.source().expect("the reason");
    assert!(cause.source().is_none());
    let error = Configuration::read(Path::new("no/such/fop.xconf"), None).expect_err("no file");
    assert_eq!(error.kind(), ErrorKind::Io);
}

#[test]
fn fonts_of_the_renderer() {
    let content = "<fop><base>sub/</base><font-base>.</font-base>
      <fonts><substitutions>
        <substitution><from font-family='Arial'/><to font-family='Lato' font-weight='700'/></substitution>
        <substitution><from font-family='X'/></substitution>
      </substitutions></fonts>
      <renderers><renderer mime='application/PDF'><fonts>
        <font kerning='yes' embed-url='a.ttf' embedding-mode='subset' sub-font='A B'>
          <font-triplet name='A' style='normal' weight='normal'/>
          <font-triplet name='A' style='italic' weight='bold'/>
          <font-triplet name='B' weight='900'/>
        </font>
        <directory recursive='true'>sub</directory>
        <directory>sub/fonts</directory>
        <auto-detect/>
      </fonts></renderer>
      <renderer mime='image/svg+xml'><fonts/></renderer></renderers></fop>";
    let (config, base) = accepted(content);
    let fonts = config.fonts.as_ref().expect("fonts");
    let path = |name: &str| {
        let uri = Uri::parse(&format!("{base}{name}")).expect("test: URI");
        uri.to_file_path().expect("test: path")
    };
    let triplet = |family: &str, weight, slant| FontTriplet {
        family: family.into(),
        weight,
        slant,
    };
    let [font] = fonts.files.as_slice() else {
        panic!("one font: {fonts:?}");
    };
    // The base of fonts counts, not that of the document.
    assert_eq!(font.source, FontSource::File(path("a.ttf")));
    assert_eq!(font.sub_font.as_deref(), Some("A B"));
    assert_eq!(
        font.triplets,
        [
            triplet("A", 400, Slant::Normal),
            triplet("A", 700, Slant::Italic),
            triplet("B", 900, Slant::Normal)
        ]
    );
    assert_eq!(
        fonts.directories,
        [(path("sub"), true), (path("sub/fonts"), false)]
    );
    assert!(fonts.auto_detect);
    assert_eq!(
        config.substitutions,
        [("Arial".to_string(), "Lato".to_string())]
    );
    let found = findings(&config);
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found[0].contains("the attribute font-weight of <to> has no effect"));
    assert!(found[1].contains("<substitution> has no effect: it needs <from> and <to>"));
    assert!(found[2].contains("image/svg+xml"));

    let (svg, _) = read_for(content, Some(Format::Svg));
    let svg = svg.map_err(|e| e.to_string()).expect("SVG");
    assert_eq!(svg.fonts, Some(FontsConfiguration::default()));
    let (png, _) = read_for(content, Some(Format::Png));
    assert_eq!(png.map_err(|e| e.to_string()).expect("PNG").fonts, None);
}

#[test]
fn settings_for_pdf() {
    let pdf = |content: &str| {
        let content = format!(
            "<fop><renderers><renderer mime='application/pdf'>{content}</renderer></renderers></fop>"
        );
        let config = accepted(&content).0;
        let count = config.findings.len();
        (config.pdf, count)
    };
    let filters = |values: &str| {
        let (pdf, count) = pdf(&format!("<filterList>{values}</filterList>"));
        (pdf.compress, count)
    };
    assert_eq!(filters("<value>flate</value>"), (Some(true), 0));
    assert_eq!(filters("<value>null</value>"), (Some(false), 0));
    assert_eq!(
        filters("<value>ascii-85</value><value>flate</value>"),
        (Some(true), 1)
    );
    assert_eq!(filters(""), (None, 0));

    let (config, count) = pdf("<version>1.7</version><pdf-a-mode>PDF/A-1b</pdf-a-mode>\
        <encryption-params><encryption-length>256</encryption-length>\
        <user-password>u</user-password><owner-password>o</owner-password><noprint/><nocopy/>\
        </encryption-params>");
    assert_eq!(count, 0);
    assert_eq!(
        config,
        PdfConfiguration {
            compress: None,
            version: Some(PdfVersion::V1_7),
            pdfa: Some(PdfALevel::A1b),
            is_ua: false,
            encryption: EncryptionOptions {
                owner_password: Some("o".into()),
                user_password: Some("u".into()),
                algorithm: Some(EncryptionAlgorithm::Aes256),
                permissions: PdfPermissions {
                    allow_print: false,
                    allow_copy: false,
                    ..PdfPermissions::default()
                },
            },
        }
    );
    let length = |bits: &str| {
        let content = format!(
            "<encryption-params><encryption-length>{bits}</encryption-length></encryption-params>"
        );
        let (pdf, count) = pdf(&content);
        (pdf.encryption.algorithm, count)
    };
    assert_eq!(length("128"), (Some(EncryptionAlgorithm::Aes128), 0));
    assert_eq!(length("40"), (Some(EncryptionAlgorithm::Rc4128), 1));
}

#[test]
fn lengths() {
    let pt = |value| length(value).map(|length| length.to_pt());
    assert_eq!(pt("72pt"), Some(72.0));
    assert_eq!(pt(" 1in "), Some(72.0));
    assert_eq!(pt("2pc"), Some(24.0));
    assert_eq!(pt("100"), Some(100.0));
    assert_eq!(pt("25.4mm").map(f64::round), Some(72.0));
    for wrong in ["", "in", "1e3", "-1pt", "0pt", "10%", "1 px", "99999in"] {
        assert_eq!(pt(wrong), None, "{wrong}");
    }
}
