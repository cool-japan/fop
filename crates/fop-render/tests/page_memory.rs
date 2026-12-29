//! The memory for a PDF file that is written page by page does not grow with the content of
//! its pages. The test is alone in its program, so that no other one allocates beside it.

use fop_context::Context;
use fop_core::FoTreeBuilder;
use fop_fonts::{FontPolicy, FontRequest, StandardFonts, TextStyle};
use fop_layout::area::{open, PageArea, PageNode, PageNodeKind, PageSink, TextRun};
use fop_render::{Engine, PdfRenderer, PdfValidator};
use fop_types::Length;
use std::io::{self, Write};
use std::sync::Arc;

const STYLES: &str = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="p">
    <fo:flow flow-name="xsl-region-body"><fo:block id="text"/></fo:flow>
  </fo:page-sequence>
</fo:root>"#;

const PAGES: u32 = 2000;
/// By then every buffer has its size.
const WARM: u32 = 200;
const LINES: i32 = 40;

/// Counts what is written and keeps the beginning.
#[derive(Default)]
struct Counter {
    size: usize,
    start: Vec<u8>,
}

impl Write for Counter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.size += data.len();
        if self.start.is_empty() {
            self.start.extend_from_slice(data);
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The memory of this program in bytes; `None` where the system does not tell
fn resident() -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    let kilobytes: usize = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kilobytes * 1024)
}

/// Writes pages with lines and a place whose content comes a page later, and
/// returns the output with the memory after some pages and after all.
fn write<W: Write>(pages: u32, output: W) -> (W, [Option<usize>; 2]) {
    let fo = FoTreeBuilder::new().parse_str(STYLES).expect("test: valid");
    let policy = FontPolicy {
        need_embedding: false,
        standard_fonts: StandardFonts::ByName,
    };
    let conversion = Engine::default().conversion(Context::default(), policy);
    let services = conversion.services();
    let id = fo.id_registry().lookup_id("text").expect("test: the block");
    let style = Arc::clone(&fo.get(id).expect("test: the block").style);
    let font = TextStyle::new(FontRequest::new("Helvetica"), Length::from_pt(6.0));
    let lines: Vec<_> = (0..LINES)
        .map(|line| {
            let text = format!(
                "line {line} with some words and numbers such as {}",
                line * 37
            );
            let line = services.fonts.shape_line(services.ctx, &text, &font);
            line.expect("test: shaped")
        })
        .collect();
    let text = |line: usize, baseline: i32| {
        let line = Arc::clone(&lines[line]);
        let rect = [20_000, baseline, line.width().millipoints(), 0];
        let run = TextRun {
            line,
            baseline,
            style: Arc::clone(&style),
            origin: Default::default(),
        };
        PageNode::new(None, rect, PageNodeKind::Text(run))
    };

    let renderer = PdfRenderer::for_conversion(&conversion);
    let mut settings = renderer.document(&fo);
    // Only to save time
    settings.compress = false;
    let mut sink = renderer.stream(settings, &fo, output);
    let sink_ref = sink.as_mut().expect("test: begun");
    let mut warm = None;
    for index in 0..pages {
        let mut nodes = Vec::new();
        for line in 0..LINES {
            let baseline = 10_000 + 7_000 * line + index as i32;
            open(&mut nodes, text(line as usize, baseline));
        }
        let place = PageNodeKind::Late(index);
        open(&mut nodes, PageNode::new(None, [0; 4], place));
        let page = PageArea {
            index,
            size: (300_000, 720_000),
            late: vec![index],
            nodes,
            ..PageArea::default()
        };
        sink_ref.page(page).expect("test: page");
        if index > 0 {
            let late = vec![text(0, 715_000)];
            let result = sink_ref.late(index - 1, index - 1, late);
            result.expect("test: late content");
        }
        if index + 1 == WARM {
            warm = resident();
        }
    }
    let last = sink_ref.late(pages - 1, pages - 1, Vec::new());
    last.expect("test: late content");
    let memory = [warm, resident()];
    let output = sink.expect("test: begun").finish();
    (output.expect("test: complete"), memory)
}

#[test]
fn memory_does_not_grow_with_the_content_of_pages() {
    let (output, memory) = write(PAGES, Counter::default());
    assert!(output.start.starts_with(b"%PDF-1."));
    println!("{} bytes, memory {memory:?}", output.size);
    // Much more than what may stay in memory
    assert!(output.size > 6_000_000, "{}", output.size);
    if let [Some(warm), Some(all)] = memory {
        // One object number for each part and one entry for each page stay.
        let growth = all.saturating_sub(warm);
        assert!(growth < 1_500_000, "{growth}");
    } else {
        println!("SKIPPED: the system does not tell the size of a program");
    }
    check_file();
}

/// The same pages are a file without errors.
fn check_file() {
    let (file, _) = write(3, Vec::new());
    let result = PdfValidator::new_strict().validate_pdf(&file);
    assert_eq!(result.issues(), [""; 0]);
    let count = file
        .windows(11)
        .filter(|part| part == b"/Type /Page")
        .count();
    // With the page tree
    assert_eq!(count, 4);
}
