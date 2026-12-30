//! Form XObjects, groups, soft masks, patterns, and what else FOP writes for pictures.
//! The expected colours are calculated by the formulas of ISO 32000-1, chapter 11.

mod common;

use common::*;
use fop_pdf_renderer::RasterPage;

/// A page of 100 x 100 points with the resources Fm (object 5), Im (6), and what else is
/// given
fn page(resources: &str, content: &str) -> Pdf {
    Pdf::page_with(
        &format!(
            "/MediaBox [0 0 100 100] /Resources << /XObject << /Fm 5 0 R /Im 6 0 R >> \
             {resources} >>"
        ),
        content,
    )
}

fn form(pdf: Pdf, number: u32, dict: &str, content: &str) -> Pdf {
    pdf.stream(
        number,
        &format!("/Type /XObject /Subtype /Form {dict}"),
        content,
    )
}

const GROUP: &str = "/Group << /S /Transparency /CS /DeviceRGB /I true >>";

#[track_caller]
fn assert_pixels(page: &RasterPage, expected: &[((u32, u32), [u8; 3])]) {
    assert_eq!(page.diagnostics, []);
    for &((x, y), color) in expected {
        let actual = pixel(page, x, y);
        let is_close = actual.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(is_close, "at {x}, {y}: {actual:?}, expected {color:?}");
    }
}

/// 8.10.1: the matrix of the form comes before the current one, `/BBox` clips, and what the
/// form changes ends with it. The y coordinates here count from the top.
#[test]
fn forms_have_a_matrix_a_box_and_resources_of_their_own() {
    let pdf = page(
        "/ExtGState << /G << /ca 0 >> >>",
        "0 0 1 rg q 2 0 0 2 10 0 cm /Fm Do Q 80 80 10 10 re f",
    );
    let pdf = form(
        pdf,
        5,
        "/Matrix [1 0 0 1 5 0] /BBox [0 0 10 20] /Resources << /ExtGState << /G << /ca 0.5 >> >> >>",
        "0 0 5 99 re f 1 0 0 rg /G gs 5 0 99 99 re f",
    );
    // From x = 10 + 2 * 5 = 20 to 40, 40 high
    let page = pdf.render();
    let half = [255, 128, 128];
    assert_pixels(
        &page,
        &[
            ((18, 80), WHITE),
            ((22, 80), BLUE),
            ((38, 80), half),
            ((42, 80), WHITE),
            ((25, 58), WHITE),
            ((25, 62), BLUE),
            ((85, 15), BLUE),
        ],
    );
}

/// A form without `/Resources` uses those of the page, as older files expect.
#[test]
fn forms_are_nested_and_must_not_contain_themselves() {
    let pdf = page("", "/Fm Do");
    let nested = form(pdf.clone(), 5, "/BBox [0 0 50 50]", "/Im Do");
    let nested = form(nested, 6, "/BBox [0 0 99 99]", "0 1 0 rg 0 0 99 99 re f");
    assert_eq!(ink(&nested.render()), Some([0, 50, 50, 100]));

    let endless = form(pdf, 5, "/BBox [0 0 50 50]", "0 0 9 9 re f /Fm Do");
    let page = endless.render();
    assert_eq!(ink(&page), Some([0, 91, 9, 100]));
    assert_reports(&page.diagnostics, "form Fm contains itself");
}

/// 11.4: the opacity applies to the finished group. Where the two squares overlap, only the
/// upper one is seen. Without a group each would be half transparent.
#[test]
fn opacity_applies_to_a_group_as_a_whole() {
    let squares = "1 0 0 rg 0 0 60 60 re f 0 0 1 rg 40 40 60 60 re f";
    let states = "/ExtGState << /H << /ca 0.5 >> >>";
    for group in [GROUP, "/Group << /S /Transparency >>"] {
        let pdf = page(states, "/H gs /Fm Do");
        let pdf = form(pdf, 5, &format!("/BBox [0 0 100 100] {group}"), squares);
        let (red, blue) = ([255, 128, 128], [128, 128, 255]);
        assert_pixels(
            &pdf.render(),
            &[((20, 80), red), ((50, 50), blue), ((80, 20), blue)],
        );
    }
    let pdf = page(states, "/H gs /Fm Do");
    let pdf = form(pdf, 5, "/BBox [0 0 100 100]", squares);
    // Blue over (red over white), each half: (0.25 + 0.25, 0.25, 0.5 + 0.25)
    assert_pixels(&pdf.render(), &[((50, 50), [128, 64, 191])]);
}

/// 11.3.5: the colours are multiplied, and so on. In an isolated group nothing is below the
/// first object, so that Multiply changes nothing.
#[test]
fn blend_modes() {
    // Below: (0.8, 0.6, 0.4); on top: (0.5, 0.5, 1)
    for (mode, expected) in [
        ("/Normal", [0.5, 0.5, 1.0]),
        ("/Multiply", [0.4, 0.3, 0.4]),
        ("/Screen", [0.9, 0.8, 1.0]),
        ("/Darken", [0.5, 0.5, 0.4]),
        ("/Lighten", [0.8, 0.6, 1.0]),
        ("/Difference", [0.3, 0.1, 0.6]),
        ("/Exclusion", [0.5, 0.5, 0.6]),
        ("[/Unknown /Multiply]", [0.4, 0.3, 0.4]),
    ] {
        let states = format!("/ExtGState << /B << /BM {mode} >> >>");
        let paint = "0.8 0.6 0.4 rg 0 0 100 100 re f /B gs 0.5 0.5 1 rg";
        let expected = expected.map(|value: f32| (value * 255.0).round() as u8);
        let direct = page(&states, &format!("{paint} 0 0 100 100 re f")).render();
        assert_pixels(&direct, &[((50, 50), expected)]);
        // The same for a group as a whole
        let pdf = page(&states, &format!("{paint} /Fm Do"));
        let dict = format!("/BBox [0 0 100 100] {GROUP}");
        let pdf = form(pdf, 5, &dict, "0.5 0.5 1 rg 0 0 50 100 re f");
        let below = [204, 153, 102];
        assert_pixels(&pdf.render(), &[((25, 50), expected), ((75, 50), below)]);
    }
    let pdf = page(
        "/ExtGState << /B << /BM /Multiply >> >>",
        "1 0 0 rg 0 0 100 100 re f /Fm Do",
    );
    let inside = "/B gs 0 0 1 rg 0 0 100 100 re f";
    let isolated = form(
        pdf.clone(),
        5,
        &format!("/BBox [0 0 100 100] {GROUP}"),
        inside,
    );
    assert_pixels(&isolated.render(), &[((50, 50), BLUE)]);
    // The page is below a group that is not isolated: red times blue is black.
    let open = "/BBox [0 0 100 100] /Group << /S /Transparency >>";
    let open = form(pdf, 5, open, inside);
    assert_pixels(&open.render(), &[((50, 50), BLACK)]);
}

/// 11.5.3: the brightness of the group is the opacity; outside of the group it is that of the
/// backdrop. 0.3 R + 0.59 G + 0.11 B
#[test]
fn soft_masks_by_luminosity_and_opacity() {
    let states = |mask: &str| {
        format!(
            "/ExtGState << /M << /SMask << /S {mask} /G 5 0 R >> >> \
             /N << /SMask /None >> >>"
        )
    };
    let content = "/M gs 0 0 0 rg 0 0 100 100 re f /N gs 90 90 10 10 re f";
    let mask = "0 1 0 rg 0 0 20 40 re f 1 g 20 0 20 40 re f 0 g 40 0 20 40 re f";
    let dict = format!("/BBox [0 0 60 40] {GROUP}");
    let shown = |mask_dict: &str| form(page(&states(mask_dict), content), 5, &dict, mask).render();
    let gray = |opacity: f32| [(255.0 * (1.0 - opacity)).round() as u8; 3];
    let always = ((95, 5), BLACK);
    assert_pixels(
        &shown("/Luminosity"),
        &[
            ((10, 80), gray(0.59)),
            ((30, 80), BLACK),
            ((50, 80), WHITE),
            ((80, 80), WHITE),
            ((30, 30), WHITE),
            always,
        ],
    );
    assert_pixels(
        &shown("/Luminosity /BC [1 0 0]"),
        &[((10, 80), gray(0.59)), ((80, 80), gray(0.3)), always],
    );
    assert_pixels(
        &shown("/Alpha"),
        &[
            ((10, 80), BLACK),
            ((50, 80), BLACK),
            ((80, 80), WHITE),
            always,
        ],
    );
}

/// 11.6.5.3: the group of a mask uses the matrix that is current when the mask is set, not
/// when it is used.
#[test]
fn soft_masks_stay_where_they_were_set() {
    let states = "/ExtGState << /M << /SMask << /S /Luminosity /G 5 0 R >> >> >>";
    let content = "q 1 0 0 1 50 0 cm /M gs 1 0 0 1 -50 0 cm 0 0 80 10 re f /Im Do Q";
    let pdf = form(
        page(states, content),
        5,
        &format!("/BBox [0 0 99 99] {GROUP}"),
        "1 g 0 0 20 99 re f",
    );
    // Also for a group, whose layer begins elsewhere
    let pdf = form(
        pdf,
        6,
        &format!("/BBox [30 40 65 60] {GROUP}"),
        "1 0 0 rg 0 0 99 99 re f",
    );
    let page = pdf.render();
    assert_pixels(&page, &[((60, 95), BLACK), ((68, 95), BLACK)]);
    assert_pixels(
        &page,
        &[((60, 50), RED), ((67, 50), WHITE), ((45, 50), WHITE)],
    );
    assert_eq!(ink(&page), Some([50, 40, 70, 100]));
}

/// 8.7.4.5.3: the colour depends on the place along the axis only. 7.10.4: a stitching
/// function has a place where the colour jumps.
#[test]
fn axial_shadings() {
    let patterns = "/Pattern << /P << /PatternType 2 /Matrix [1 0 0 1 10 0] /Shading 7 0 R >> >> \
         /Shading << /S 7 0 R >>";
    let shading = "<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 80 0] \
         /Extend [true true] /Function << /FunctionType 3 /Domain [0 1] /Bounds [0.5] \
         /Encode [0 1 0 1] /Functions [\
         << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> \
         << /FunctionType 2 /Domain [0 1] /C0 [0 1 0] /C1 [0 1 0] /N 1 >>] >> >>";
    let color = |x: f32| {
        // Centre of the pixel; the gradient begins at 10 and jumps at 50.
        let share = ((x + 0.5 - 10.0) / 40.0).clamp(0.0, 1.0);
        [255.0 * (1.0 - share), 0.0, 255.0 * share].map(|v| v.round() as u8)
    };
    let expected = [
        ((3, 50), RED),
        ((20, 50), color(20.0)),
        ((40, 50), color(40.0)),
        ((55, 50), GREEN),
        ((95, 50), GREEN),
    ];
    // The matrix of the page does not move a pattern, but it does move `sh`.
    let fill = "q 1 0 0 1 7 7 cm /Pattern cs /P scn -7 -7 100 100 re f Q";
    let stroke = "/Pattern CS /P SCN 100 w 0 50 m 100 50 l S";
    let direct = "1 0 0 1 10 0 cm /S sh";
    for content in [fill, stroke, direct] {
        let page = page(patterns, content).object(7, shading).render();
        assert_pixels(&page, &expected);
    }
}

/// 8.7.4.5.4, and an exponent other than 1: the brightness is the square of the distance.
#[test]
fn radial_shadings() {
    let shading = "/Shading << /S << /ShadingType 3 /ColorSpace /DeviceGray \
         /Coords [50 50 0 50 50 40] /Extend [true true] \
         /Function << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 2 >> >> >>";
    let page = page(shading, "/S sh").render();
    assert_eq!(page.diagnostics, []);
    for x in [55u32, 70, 85, 95] {
        let distance = ((x as f32 - 49.5).hypot(0.5) / 40.0).min(1.0);
        let expected = (distance.powi(2) * 255.0).round() as i32;
        let actual = i32::from(pixel(&page, x, 50)[0]);
        assert!((actual - expected).abs() <= 2, "{x}: {actual}, {expected}");
    }
}

#[test]
fn shadings_that_are_not_painted_faithfully_are_reported() {
    let function = "/Function << /FunctionType 2 /N 1 >>";
    for (entries, expected) in [
        ("/ShadingType 7".to_string(), "axial and radial"),
        (
            format!("/ShadingType 2 /Coords [0 0 9 0] {function}"),
            "beyond its ends",
        ),
        (
            "/ShadingType 2 /Coords [0 0 9 0] /Extend [true true] \
             /Function << /FunctionType 4 >>"
                .to_string(),
            "function that is not",
        ),
        (
            format!("/ShadingType 2 /Coords [0 0] /Extend [true true] {function}"),
            "/Coords",
        ),
        (
            format!("/ShadingType 2 /Coords [0 0 9 0] /BBox [0 0 1 1] {function}"),
            "/BBox",
        ),
    ] {
        let shading = format!("/Shading << /S << /ColorSpace /DeviceGray {entries} >> >>");
        assert_reports(&page(&shading, "/S sh").render().diagnostics, expected);
    }
}

/// 8.7.3: the cell is repeated from the origin of the page in steps of 20 and 10.
#[test]
fn tiling_patterns() {
    let patterns = "/Pattern << /P 7 0 R >> /ExtGState << /H << /ca 0.5 >> >>";
    let dict = "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 20 10] /XStep 20 /YStep 10 \
         /Matrix [1 0 0 1 5 0] /Resources << >>";
    let cell = "1 0 0 rg 0 0 10 5 re f 0 0 1 rg 10 5 10 5 re f";
    let content = "1 0 0 1 3 3 cm /Pattern cs /P scn -3 -3 60 100 re f /H gs 57 -3 40 100 re f";
    let page = page(patterns, content).stream(7, dict, cell).render();
    assert_pixels(
        &page,
        &[
            // Red from 5 to 15 in the lower half of each cell, blue beside it above
            ((10, 97), RED),
            ((20, 97), WHITE),
            ((10, 92), WHITE),
            ((20, 92), BLUE),
            ((30, 77), RED),
            ((40, 72), BLUE),
            // Half transparent
            ((70, 97), [255, 128, 128]),
            ((80, 92), [128, 128, 255]),
        ],
    );
    let overlapping = dict.replace("/XStep 20", "/XStep 10");
    let pdf = Pdf::page_with(
        "/MediaBox [0 0 100 100] /Resources << /Pattern << /P 7 0 R >> >>",
        "/Pattern cs /P scn 0 0 60 100 re f",
    );
    let page = pdf.stream(7, &overlapping, cell).render();
    assert_reports(&page.diagnostics, "overlap");
}

const IMAGE: &str = "/Type /XObject /Subtype /Image /BitsPerComponent 8";
const DRAW: &str = "100 0 0 100 0 0 cm /Im Do";

/// 11.6.5.3: the mask has the same place, whatever its size.
#[test]
fn soft_masks_of_images() {
    let image = format!("{IMAGE} /Width 1 /Height 2 /ColorSpace /DeviceRGB /SMask 7 0 R");
    let mask = format!("{IMAGE} /Width 2 /Height 1 /ColorSpace /DeviceGray");
    let page = page("", DRAW)
        .stream(6, &image, [255, 0, 0, 0, 0, 255])
        .stream(7, &mask, [255, 102])
        .render();
    // 102 / 255 = 0.4
    let light = |[r, g, b]: [u8; 3]| [r, g, b].map(|v| 153 + (f32::from(v) * 0.4) as u8);
    assert_pixels(
        &page,
        &[
            ((25, 25), RED),
            ((75, 25), light(RED)),
            ((25, 75), BLUE),
            ((75, 75), light(BLUE)),
        ],
    );
}

/// 8.6.6.3 and 8.9.5.2
#[test]
fn indexed_images_and_decode_arrays() {
    let size = "/Type /XObject /Subtype /Image /Width 4 /Height 1";
    let row = [12, 37, 62, 87];
    let render = |dict: &str, data: &[u8]| {
        let page = page("", DRAW)
            .stream(6, &format!("{size} {dict}"), data)
            .stream(7, "", [255, 0, 0, 0, 255, 0, 0, 0, 255])
            .render();
        assert_eq!(page.diagnostics, [], "{dict}");
        row.map(|x| pixel(&page, x, 50))
    };
    // Three colours; 3 is beyond them
    for palette in ["7 0 R", "<FF000000FF000000FF>"] {
        let space = format!("/BitsPerComponent 2 /ColorSpace [/Indexed /DeviceRGB 2 {palette}]");
        assert_eq!(render(&space, &[0b0001_1011]), [RED, GREEN, BLUE, BLACK]);
        let reversed = format!("{space} /Decode [3 0]");
        assert_eq!(render(&reversed, &[0b1110_0100]), [RED, GREEN, BLUE, BLACK]);
    }
    let gray = "/BitsPerComponent 8 /ColorSpace /DeviceGray";
    let values = |dict: &str| render(&format!("{gray} {dict}"), &[0, 51, 102, 255]).map(|c| c[0]);
    assert_eq!(values(""), [0, 51, 102, 255]);
    assert_eq!(values("/Decode [1 0]"), [255, 204, 153, 0]);
    assert_eq!(values("/Decode [0.2 0.6]"), [51, 71, 92, 153]);
}

/// 9.7.4.2: in a CID-keyed CFF program the charset leads from the CID to the glyph; in any
/// other the CID is the number of the glyph.
#[test]
fn cff_fonts() {
    let glyphs = [
        vec![14],
        rectangle_charstring(0, 0, 200, 500),
        rectangle_charstring(100, 0, 400, 700),
    ];
    let content = "BT /F1 100 Tf 10 100 Td <00020001> Tj ET";
    // Glyph 2 at 10 + 10, then glyph 1 at 10 + 50; or the other way round
    let first = |page: &RasterPage| {
        assert_eq!(page.diagnostics, []);
        [15, 25, 45, 65, 75, 95].map(|x| pixel(page, x, 170) == BLACK)
    };
    let plain = page_with_cff_font(&cff_font(None, &glyphs, &[]), content).render();
    assert_eq!(first(&plain), [false, true, true, true, true, false]);
    assert_eq!(ink(&plain), Some([20, 130, 80, 200]));
    let keyed = cff_font(Some(&[2, 1]), &glyphs, &[]);
    let keyed = page_with_cff_font(&keyed, content).render();
    assert_eq!(first(&keyed), [true, true, false, false, true, true]);
    assert_eq!(ink(&keyed), Some([10, 130, 100, 200]));
}

/// 12.5.5: the box of the appearance is moved and scaled into the rectangle.
#[test]
fn appearances_of_annotations() {
    let annotated = |annotation: &str| {
        let attributes = format!("/MediaBox [0 0 100 100] /Annots [<< {annotation} >>]");
        form(
            Pdf::page_with(&attributes, "1 0 0 rg 0 0 5 5 re f 9 0 0 9 0 0 cm q"),
            5,
            "/BBox [0 0 10 10] /Matrix [0 1 -1 0 0 0]",
            "0 0 1 rg 0 0 5 10 re f",
        )
        .render()
    };
    let place = "/Subtype /Widget /Rect [60 80 20 40]";
    // The matrix turns the left half into the lower half.
    let page = annotated(&format!("{place} /AP << /N 5 0 R >>"));
    assert_eq!(
        [(40, 45), (40, 25), (22, 45)].map(|(x, y)| pixel(&page, x, y)),
        [BLUE, WHITE, BLUE]
    );
    let state = annotated(&format!("{place} /AS /On /AP << /N << /On 5 0 R >> >>"));
    assert_eq!(pixel(&state, 40, 45), BLUE);
    for unseen in [
        "/F 2 /AP << /N 5 0 R >>",
        "/F 32 /AP << /N 5 0 R >>",
        "/AS /Off /AP << /N << /On 5 0 R >> >>",
    ] {
        let page = annotated(&format!("{place} {unseen}"));
        assert_eq!(pixel(&page, 40, 45), WHITE, "{unseen}");
    }
}

#[test]
fn text_of_forms_is_extracted() {
    let font = format!("/Font << /F1 {HELVETICA} >>");
    let content = "BT /F1 9 Tf (before) Tj ET /Fm Do BT 0 -10 Td (after) Tj ET";
    let own = format!("/BBox [0 0 9 9] /Resources << {font} /XObject << /Fm 5 0 R >> >>");
    let pdf = form(
        page(&font, content),
        5,
        &own,
        "BT /F1 5 Tf 0 -20 Td (inside) Tj ET /Fm Do",
    );
    let (text, diagnostics) = pdf
        .renderer()
        .extract_text_with_diagnostics(0)
        .expect("test: text");
    assert_eq!(text, "before\ninside\nafter");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_reports(&diagnostics, "contains itself");
}

/// ISO 32000-1, annex D.5 and D.6: Symbol and ZapfDingbats have encodings of their own.
#[test]
fn symbolic_standard_fonts() {
    let text = |font: &str, codes: &str| {
        let font = format!("/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /{font} >> >>");
        let pdf = page(
            &font,
            &format!("1 0 0 1 10 10 cm BT /F1 50 Tf <{codes}> Tj ET"),
        );
        let extracted = pdf.renderer().extract_text_with_diagnostics(0);
        (extracted.expect("test: text"), pdf.render())
    };
    let ((letters, diagnostics), picture) = text("Symbol", "6162A5B4");
    assert_eq!((letters.as_str(), diagnostics), ("αβ∞×", vec![]));
    let ((marks, diagnostics), _) = text("ZapfDingbats", "3348");
    assert_eq!((marks.as_str(), diagnostics), ("✓★", vec![]));
    // Which fonts are installed depends on the machine. A glyph is painted or missed.
    assert!(ink(&picture).is_some() || !picture.diagnostics.is_empty());
    // A part of a large bracket is no character.
    let ((_, diagnostics), _) = text("Symbol", "E6");
    assert_reports(&diagnostics, "no Unicode value");
}

/// 11.6.6: a group begins with an opacity of 1 for strokes as well, whether or not it needs a
/// layer. The opacity of strokes has no effect on the group as a whole.
#[test]
fn groups_begin_without_the_opacity_of_strokes() {
    let states = "/ExtGState << /H << /CA 0.5 >> >>";
    let stroke = "0 0 1 RG 100 w 0 50 m 100 50 l S";
    let half = [128, 128, 255];
    for (group, expected) in [
        (GROUP, BLUE),
        ("/Group << /S /Transparency >>", BLUE),
        ("", half),
    ] {
        let pdf = page(states, "/H gs /Fm Do");
        let pdf = form(pdf, 5, &format!("/BBox [0 0 100 100] {group}"), stroke);
        assert_pixels(&pdf.render(), &[((50, 50), expected)]);
    }
}

/// In a group that is not isolated, only what is painted with a blend mode depends on what is
/// below the group.
#[test]
fn blend_modes_without_paint_are_not_reported() {
    let states = format!(
        "/ExtGState << /B << /BM /Multiply >> /H << /ca 0.5 >> >> /Font << /F1 {HELVETICA} >>"
    );
    let shown = |content: &str| {
        let pdf = page(&states, "/H gs /Fm Do");
        let dict = "/BBox [0 0 100 100] /Group << /S /Transparency >>";
        form(pdf, 5, dict, &format!("/B gs {content}")).render()
    };
    let clip = "0 0 50 50 re W n";
    let invisible = "BT /F1 9 Tf 3 Tr (a) Tj ET";
    for content in [clip, invisible, "f"] {
        assert_eq!(shown(content).diagnostics, [], "{content}");
    }
    let painted = shown("0 0 50 50 re f").diagnostics;
    assert_reports(&painted, "a group that is not isolated");
}

/// 8.7.2: the pattern after `cs` is one that paints nothing.
#[test]
fn the_initial_pattern_paints_nothing() {
    let content = "/Pattern cs /Pattern CS 0 0 50 50 re B 0 g 90 90 10 10 re f";
    let page = page("", content).render();
    assert_eq!(page.diagnostics, []);
    assert_eq!(ink(&page), Some([90, 0, 100, 10]));
}

/// 8.6.5.6: the default colour spaces are those of the content that uses them.
#[test]
fn default_colour_spaces_of_forms_are_reported() {
    let space = "/ColorSpace << /DefaultRGB [/CalRGB << /WhitePoint [1 1 1] >>] >>";
    let pdf = form(
        page("", "/Fm Do"),
        5,
        &format!("/BBox [0 0 9 9] /Resources << {space} >>"),
        "1 0 0 rg 0 0 9 9 re f",
    );
    assert_reports(&pdf.render().diagnostics, "DefaultRGB is ignored");
}
