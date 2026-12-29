//! Images that want to take all of the time, the memory or the files

#[cfg(feature = "raster")]
use super::raster;
use super::{pdf, ps, svg, svg_page};
use crate::cpu_time::CpuTime;
use crate::sheet::Sheet;
use crate::svg::base64_encode;

/// Much more seconds of work than any of the images takes, also without optimisation
const LONG: u64 = 60;

/// Paints an image in all formats and returns the ids and the messages of the events.
fn painted(image: Vec<u8>) -> Vec<(String, String)> {
    let sheet = Sheet::new(&[]);
    let nodes = sheet.image(image, [0.0, 0.0, 200.0, 100.0]);
    let start = CpuTime::start();
    #[cfg(feature = "raster")]
    let _ = raster(&sheet, nodes.clone(), 72);
    let _ = pdf(&sheet, nodes.clone());
    let _ = ps(&sheet, nodes.clone());
    let _ = svg_page(&sheet, nodes);
    start.assert_below(LONG);
    sheet.reported()
}

fn is_refused(content: &str, reason: &str) {
    let events = painted(svg(r#"viewBox="0 0 200 100""#, content));
    let is_there = |(_, message): &(String, String)| message.contains(reason);
    let is_there = events.iter().any(is_there);
    assert!(is_there, "{reason}: {events:?}");
}

/// Each element shows the one before it ten times.
fn bomb(first: &str, element: impl Fn(usize) -> String) -> String {
    (1..9).fold(first.to_string(), |all, level| all + &element(level))
}

#[test]
fn bombs_are_refused() {
    let uses = bomb(r#"<rect id="i0" width="5" height="5"/>"#, |level| {
        let one = format!(r##"<use href="#i{}"/>"##, level - 1);
        format!(r#"<g id="i{level}">{}</g>"#, one.repeat(10))
    });
    is_refused(&uses, "elements when its references are followed");
    let patterns = bomb("<defs/>", |level| {
        let fill = format!(
            r##"<rect width="5" height="5" fill="url(#i{})"/>"##,
            level - 1
        );
        format!(
            r#"<pattern id="i{level}" width="1" height="1">{}</pattern>"#,
            fill.repeat(10)
        )
    }) + r##"<rect width="50" height="50" fill="url(#i8)"/>"##;
    is_refused(&patterns, "elements when its references are followed");
    let line = format!(
        r##"<marker id="i">{}</marker><path marker-mid="url(#i)" d="M0 0{}"/>"##,
        "<rect/>".repeat(1000),
        "L1 1".repeat(1000)
    );
    is_refused(&line, "elements when its references are followed");
    is_refused(r#"<circle r="1e38"/>"#, "its shapes are divided");
    is_refused(
        r#"<path d="M0 0a1e99 1e99 0 0 1 9 9"/>"#,
        "its shapes are divided",
    );
    let deep = "<g>".repeat(3000) + &"</g>".repeat(3000);
    let events = painted(svg(r#"width="10" height="10""#, &deep));
    assert!(!events.is_empty());
}

/// Threads of Rust have 2 MB, and the reader and the painter call themselves for each level.
#[test]
fn the_deepest_image_fits_on_a_small_stack() {
    let thread = std::thread::Builder::new().stack_size(2 << 20);
    let work = || {
        let shape = r#"<rect width="50" height="50"/>"#;
        let open = r##"<g opacity="0.99" transform="translate(0.1)">"##;
        let groups = open.repeat(190) + shape + &"</g>".repeat(190);
        // Each has the one before it, which is read first.
        let chain = |length: usize, one: &dyn Fn(usize) -> String, last: &str| {
            let all: String = (1..length).map(one).collect();
            format!("{}{all}{last}", one(0))
        };
        let size = r#"width="60" height="60" patternUnits="userSpaceOnUse""#;
        let rect = |what: &str| format!(r#"<rect width="50" height="50" {what}/>"#);
        let patterns = chain(
            95,
            &|n| {
                let fill = format!(r#"fill="url(#i{})""#, n.wrapping_sub(1));
                format!(r#"<pattern id="i{n}" {size}>{}</pattern>"#, rect(&fill))
            },
            &rect(r#"fill="url(#i94)""#),
        );
        let effects = ["mask", "clip-path"].map(|name| {
            let element = if name == "mask" { "mask" } else { "clipPath" };
            chain(
                190,
                &|n| {
                    let before = n.wrapping_sub(1);
                    format!(r#"<{element} id="i{n}" {name}="url(#i{before})">{shape}</{element}>"#)
                },
                &rect(&format!(r#"{name}="url(#i189)""#)),
            )
        });
        let around = |image: Vec<u8>| {
            let data = base64_encode(&image);
            let image =
                format!(r#"<image width="9" height="9" href="data:image/svg+xml;base64,{data}"/>"#);
            svg(
                r#"width="9" height="9""#,
                &("<g>".repeat(20) + &image + &"</g>".repeat(20)),
            )
        };
        let images = (0..7).fold(svg(r#"width="9" height="9""#, shape), |all, _| around(all));
        let mut events = Vec::new();
        for content in [groups, patterns].into_iter().chain(effects) {
            events.extend(painted(svg(r#"viewBox="0 0 200 100""#, &content)));
        }
        events.extend(painted(images.clone()));
        let more = (0..7).fold(images, |all, _| around(all));
        let is_refused = |(_, message): &(String, String)| message.contains("too deeply");
        assert!(painted(more).iter().any(is_refused));
        events
    };
    let thread = thread.spawn(work).expect("test: a thread");
    let events = thread.join().expect("test: no overflow");
    let is_left_out = |(id, _): &(String, String)| id.starts_with("images.");
    assert!(!events.iter().any(is_left_out), "{events:?}");
}

#[test]
fn large_numbers_end_soon() {
    for content in [
        // Cells and dashes without end
        r##"<pattern id="p" width="0.0001" height="0.0001" patternUnits="userSpaceOnUse">
            <rect width="0.00005" height="1"/></pattern>
            <rect width="200" height="100" fill="url(#p)"/>"##,
        r##"<path d="M0 0H200" stroke="red" stroke-width="5" stroke-dasharray="0.00001"/>"##,
        r##"<path d="M-1e30 0H1e30" stroke="red" stroke-width="5" stroke-dasharray="1 2"/>"##,
        r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x2="1e-9" spreadMethod="repeat">
            <stop stop-color="red"/><stop offset="1"/></linearGradient>
            <rect width="200" height="100" fill="url(#g)"/>"##,
        r##"<radialGradient id="g" gradientUnits="userSpaceOnUse" r="1" fx="-1" fr="0.9"
            spreadMethod="reflect"><stop stop-color="red"/><stop offset="1"/></radialGradient>
            <rect width="200" height="100" fill="url(#g)"/>"##,
        r##"<g transform="scale(1e-30)"><text font-size="1e30" stroke="red">x</text></g>"##,
        r##"<g transform="matrix(1e18 1e18 1e18 1e18 0 0)"><rect width="1e18" height="1"/></g>"##,
        r##"<circle r="1e25"/><text x="1e38" font-size="1e38">x</text>"##,
    ] {
        let _ = painted(svg(r#"viewBox="0 0 200 100""#, content));
    }
}

/// In pixels of the page only, because the code of the filters is slow in tests
#[cfg(feature = "raster")]
#[test]
fn filters_without_measure_end_soon() {
    let content = r##"<filter id="f" filterUnits="userSpaceOnUse" x="-1e9" y="-1e9" width="2e9"
        height="2e9"><feGaussianBlur stdDeviation="1e8"/><feMorphology radius="1e9"/>
        <feTurbulence numOctaves="1000000" baseFrequency="9"/></filter>
        <rect width="200" height="100" filter="url(#f)"/>"##;
    let sheet = Sheet::new(&[]);
    let image = svg(r#"viewBox="0 0 200 100""#, content);
    let nodes = sheet.image(image, [0.0, 0.0, 200.0, 100.0]);
    let start = CpuTime::start();
    let _ = raster(&sheet, nodes, 72);
    start.assert_below(LONG);
}

/// Each pixel would need a million multiplications, which is too much even for a sixteenth of
/// the 20,000 pixels that the raster format has here, so that nothing of it is done. How much
/// is done otherwise is tested with the numbers alone, in `pixels.rs`.
#[cfg(feature = "raster")]
#[test]
fn the_work_of_filters_has_a_limit() {
    let kernel = "1 ".repeat(100 * 100);
    let part = format!(r#"<feConvolveMatrix order="100" kernelMatrix="{kernel}"/>"#);
    let content = format!(
        r##"<filter id="f" filterUnits="userSpaceOnUse" width="200" height="100">{}</filter>
        <rect width="150" height="100" filter="url(#f)"/>"##,
        part.repeat(100)
    );
    let events = painted(svg(r#"viewBox="0 0 200 100""#, &content));
    let is_there = |reason: &str| events.iter().any(|(_, message)| message.contains(reason));
    let refused = "too much work; what they apply to is painted without them";
    assert!(is_there(refused), "{events:?}");
    // The rectangle stays a shape: a picture for each such element would be work as well.
    assert!(!is_there("made of pixels"), "{events:?}");
}

/// The policy of the job denies files and the network, for an image in an image, too.
#[test]
fn files_are_out_of_reach() {
    let inner = svg(
        r#"width="10" height="10""#,
        r#"<image width="5" height="5" href="file:///etc/hostname"/>"#,
    );
    let inner = base64_encode(&inner);
    let content = format!(
        r##"<image width="5" height="5" href="file:///etc/passwd"/>
        <image width="5" height="5" href="http://localhost/a.png"/>
        <image width="5" height="5" href="data:image/svg+xml;base64,{inner}"/>
        <rect width="5" height="5" fill="url(file:///etc/passwd#a)"/>"##
    );
    let events = painted(svg(r#"viewBox="0 0 200 100""#, &content));
    for part in ["passwd", "http://localhost/a.png", "inside of another one"] {
        let is_there = |(_, message): &(String, String)| message.contains(part);
        assert!(events.iter().any(is_there), "{part}: {events:?}");
    }
}

#[test]
fn entities_do_not_grow_without_end() {
    let mut entities = r#"<!ENTITY a0 "aaaaaaaaaa">"#.to_string();
    for level in 1..12 {
        let before = format!("&a{};", level - 1).repeat(10);
        entities += &format!(r#"<!ENTITY a{level} "{before}">"#);
    }
    let image = format!(
        r#"<!DOCTYPE svg [{entities}]><svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><text>&a11;</text></svg>"#
    );
    let events = painted(image.into_bytes());
    assert!(
        events.iter().any(|(id, _)| id == "images.damaged"),
        "{events:?}"
    );
}

/// Images with errors everywhere give no panic. The numbers are always the same.
#[test]
fn damaged_images_do_no_harm() {
    let content = r##"<defs><linearGradient id="a" x2="0.5" spreadMethod="reflect"><stop
        stop-color="red"/><stop offset="0.7" stop-opacity="0.2"/></linearGradient>
        <pattern id="b" width="0.2" height="0.3"><path d="M0 0Q4 4 9 1z" stroke="url(#a)"/>
        </pattern><clipPath id="c"><circle r="19" cx="9"/><rect width="8" height="7"/></clipPath>
        <mask id="d"><rect width="60" height="40" fill="url(#a)"/></mask><filter id="e">
        <feGaussianBlur stdDeviation="2 1"/><feOffset dx="2"/></filter></defs>
        <g transform="rotate(9) scale(2 1)" clip-path="url(#c)"><rect width="30" height="20"
        fill="url(#b)" stroke="url(#a)" stroke-width="3" stroke-dasharray="4 1 2"/></g>
        <use href="#f" x="5"/><g id="f" mask="url(#d)" opacity="0.6" filter="url(#e)">
        <text x="4" y="20" font-size="12" rotate="5 7">Text<tspan dy="2">&#x5d0;</tspan></text>
        <ellipse rx="30" ry="12" cx="50" cy="40" style="mix-blend-mode:screen"/></g>"##;
    let whole = svg(r#"viewBox="0 0 100 60""#, content);
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = |limit: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as usize % limit
    };
    let letters = b"0123456789.-e#\"<>/ aMz";
    for _ in 0..400 {
        let mut image = whole.clone();
        for _ in 0..=next(4) {
            let at = next(image.len());
            image[at] = letters[next(letters.len())];
        }
        let sheet = Sheet::new(&[]);
        let services = sheet.conversion.services();
        if services
            .images
            .insert(services.ctx, image.clone().into())
            .is_ok()
        {
            let nodes = sheet.image(image, [10.0, 10.0, 50.0, 30.0]);
            #[cfg(feature = "raster")]
            let _ = raster(&sheet, nodes.clone(), 36);
            let _ = pdf(&sheet, nodes.clone());
            let _ = ps(&sheet, nodes);
        }
    }
}
