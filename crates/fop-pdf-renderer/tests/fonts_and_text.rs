//! Glyph positions, encodings and text extraction

mod common;

use common::*;

/// Page with `F1` = `font`
fn page_with_font(font: &str, content: &str) -> Pdf {
    Pdf::page_with(
        &format!("/MediaBox [0 0 400 300] /Resources << /Font << /F1 {font} >> >>"),
        content,
    )
}

// ---------------------------------------------------------------------------
// Advance widths (pdfrenderer-02). Every glyph used to be one em wide.
// ---------------------------------------------------------------------------

#[test]
fn standard_font_uses_its_metrics() {
    // Adobe metrics of Helvetica: H 722, e 556, l 222, o 556
    let pdf = Pdf::page("BT /F1 10 Tf 20 200 Td (Hello) Tj ET");
    assert_close(&pdf.glyph_xs(), &[20.0, 27.22, 32.78, 35.0, 37.22]);
}

/// Annex D.2 and Table 114: without /Encoding, a Latin standard font uses
/// StandardEncoding, where 47 (octal) is quoteright and 256 is fi.
#[test]
fn standard_and_mac_encoding() {
    let pdf = Pdf::page("BT /F1 10 Tf ('\\256\\341i) Tj ET");
    assert_eq!(pdf.text(), "\u{2019}\u{FB01}Æi");
    // Adobe metrics of Helvetica: quoteright 222, fi 500, AE 1000
    assert_close(&pdf.glyph_xs(), &[0.0, 2.22, 7.22, 17.22]);
    let font = |encoding: &str| {
        format!("<< /Type /Font /Subtype /Type1 /BaseFont /Times-Bold /Encoding /{encoding} >>")
    };
    // eacute 444, quotesingle 278
    let pdf = page_with_font(&font("MacRomanEncoding"), "BT /F1 10 Tf (\\216'i) Tj ET");
    assert_eq!(pdf.text(), "é'i");
    assert_close(&pdf.glyph_xs(), &[0.0, 4.44, 7.22]);
    let pdf = page_with_font(&font("WinAnsiEncoding"), "BT /F1 10 Tf (\\351'i) Tj ET");
    assert_eq!(pdf.text(), "é'i");
    assert_close(&pdf.glyph_xs(), &[0.0, 4.44, 7.22]);
}

#[test]
fn characters_without_metrics_are_reported() {
    let pdf = Pdf::page("BT /F1 10 Tf (a\\001b) Tj ET");
    assert_close(&pdf.glyph_xs(), &[0.0, 5.56, 5.56]);
    assert_reports(&pdf.render().diagnostics, "width of a character");
}

#[test]
fn widths_entry_overrides_metrics() {
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 65 \
        /LastChar 66 /Widths [300 6 0 R] /FontDescriptor << /MissingWidth 100 >> >>";
    let pdf = page_with_font(font, "BT /F1 10 Tf 0 0 Td (ABCA) Tj ET").object(6, "400");
    // A 300, B 400 (indirect), C is outside of the range: MissingWidth
    assert_close(&pdf.glyph_xs(), &[0.0, 3.0, 7.0, 8.0]);
    // Table 122: MissingWidth is 0 by default, also for a standard font.
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 65 \
        /LastChar 65 /Widths [300] >>";
    let pdf = page_with_font(font, "BT /F1 10 Tf 0 0 Td (ABA) Tj ET");
    assert_close(&pdf.glyph_xs(), &[0.0, 3.0, 3.0]);
}

#[test]
fn composite_font_uses_w_array() {
    let font = "<< /Type /Font /Subtype /Type0 /BaseFont /X /Encoding /Identity-H \
        /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /X /DW 900 \
        /W [1 [250 6 0 R] 5 6 700] >>] >>";
    let pdf = page_with_font(font, "BT /F1 10 Tf <0001000200050006> Tj <00070001> Tj ET")
        .object(6, "350");
    assert_close(&pdf.glyph_xs(), &[0.0, 2.5, 6.0, 13.0, 20.0, 29.0]);
}

// ---------------------------------------------------------------------------
// Text state (pdfrenderer-04, -06)
// ---------------------------------------------------------------------------

/// ISO 32000-1 §9.3.1: text state parameters persist across text objects.
#[test]
fn text_state_persists_across_text_objects() {
    // i 222, space 278
    let pdf = Pdf::page("BT /F1 10 Tf 3 Tc 10 Tw 0 100 Td (i) Tj ET BT 0 50 Td (i i) Tj ET");
    assert_close(&pdf.glyph_xs(), &[0.0, 0.0, 5.22, 5.22 + 2.78 + 13.0]);
}

/// §8.4.1, Table 52: the text state belongs to the graphics state; §9.4.1: the
/// text matrices do not.
#[test]
fn text_state_is_restored_but_text_matrix_is_not() {
    let pdf = Pdf::page("BT /F1 10 Tf (i) Tj q /F1 20 Tf 5 Tc (i) Tj Q (ii) Tj ET");
    let glyphs = pdf.glyphs();
    assert_close(&pdf.glyph_xs(), &[0.0, 2.22, 11.66, 13.88]);
    let sizes: Vec<f32> = glyphs.iter().map(|glyph| glyph.font_size).collect();
    assert_close(&sizes, &[10.0, 20.0, 10.0, 10.0]);
}

/// §9.4.3: `aw ac string "` sets the word and the character spacing.
#[test]
fn double_quote_operator_sets_spacing() {
    let pdf = Pdf::page("BT /F1 10 Tf 12 TL 7 1 (i i) \" (i) Tj ET");
    let end = 2.22 + 1.0 + 2.78 + 1.0 + 7.0;
    assert_close(&pdf.glyph_xs(), &[0.0, 3.22, end, end + 3.22]);
    assert_eq!(pdf.glyphs()[0].y, 312.0);
}

/// §9.4.4: tx = ((w0 - Tj / 1000) * Tfs + Tc + Tw) * Th
#[test]
fn horizontal_scaling_applies_to_spacing_and_adjustments() {
    let pdf = Pdf::page("BT /F1 10 Tf 50 Tz 4 Tc [(i) -1000 (i)] TJ ET");
    assert_close(&pdf.glyph_xs(), &[0.0, (2.22 + 4.0 + 10.0) / 2.0]);
}

#[test]
fn tj_adjustments_move_glyphs() {
    let pdf = Pdf::page("BT /F1 10 Tf [(i) -3000 (i) 500 (i)] TJ ET");
    assert_close(&pdf.glyph_xs(), &[0.0, 32.22, 29.44]);
}

/// §9.3.3: word spacing applies to the single-byte code 32 only.
#[test]
fn word_spacing_does_not_apply_to_two_byte_codes() {
    let font = "<< /Type /Font /Subtype /Type0 /BaseFont /X /Encoding /Identity-H \
        /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /X /DW 500 >>] >>";
    let pdf = page_with_font(font, "BT /F1 10 Tf 50 Tw <00200020> Tj ET");
    assert_close(&pdf.glyph_xs(), &[0.0, 5.0]);
}

/// Text used to be drawn at the size `Tfs * |a|`, unrotated.
#[test]
fn text_matrix_scales_and_rotates_glyphs() {
    let glyphs = [
        rectangle_glyph(0, 0, 0, 0),
        rectangle_glyph(0, 0, 500, 1000),
    ];
    // Rotated by 90 degrees counterclockwise, 40 points per em
    let content = "BT /F1 1 Tf 0 40 -40 0 200 100 Tm <0001> Tj ET";
    let page = page_with_embedded_font("/DW 500", &glyphs, content).render();
    // x from 200 - 40 to 200; y from 100 to 100 + 20, seen from the top
    assert_eq!(ink(&page), Some([160, 180, 200, 200]));
}

#[test]
fn invisible_text_is_not_drawn_but_extracted() {
    let pdf = Pdf::page("BT /F1 40 Tf 3 Tr 20 100 Td (hidden) Tj ET");
    let page = pdf.render();
    assert_eq!(ink(&page), None);
    assert_eq!(page.diagnostics, []);
    assert_eq!(pdf.text(), "\nhidden");
}

// ---------------------------------------------------------------------------
// Glyph selection (pdfrenderer-v04)
// ---------------------------------------------------------------------------

/// Glyph 0 is drawn small and glyph 1 large.
fn cid_to_gid_page(map: &[u8]) -> Pdf {
    let glyphs = [
        rectangle_glyph(0, 0, 100, 100),
        rectangle_glyph(0, 0, 500, 500),
    ];
    let content = "BT /F1 100 Tf 0 0 Td <0001> Tj ET";
    page_with_embedded_font("/DW 500 /CIDToGIDMap 9 0 R", &glyphs, content).stream(9, "", map)
}

/// §9.7.4.2: a CID without glyph shows .notdef. It used to show the glyph with
/// the number of the CID, which hid defects in the map.
#[test]
fn cid_without_glyph_shows_notdef() {
    let page = cid_to_gid_page(&[0, 0, 0, 1]).render();
    assert_eq!(ink(&page), Some([0, 250, 50, 300]));
    assert_eq!(page.diagnostics, []);
    for map in [&[0u8, 0, 0, 0][..], &[0, 0]] {
        let page = cid_to_gid_page(map).render();
        assert_eq!(ink(&page), Some([0, 290, 10, 300]));
        assert_reports(&page.diagnostics, "no glyph for a character");
    }
}

/// A glyph that is cut off used to be left out without a word.
#[test]
fn damaged_glyphs_are_reported() {
    let good = rectangle_glyph(0, 0, 500, 500);
    for length in [6, 13, good.len() - 5] {
        let glyphs = [good.clone(), good[..length].to_vec()];
        let content = "BT /F1 100 Tf 0 0 Td <0001> Tj ET";
        let page = page_with_embedded_font("/DW 500", &glyphs, content).render();
        assert_eq!(ink(&page), None);
        assert_reports(&page.diagnostics, "font Test has a damaged glyph");
    }
}

#[test]
fn unknown_glyph_names_are_reported() {
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica \
        /Encoding << /Differences [65 /B 66 /Omega] >> >>";
    let pdf = page_with_font(font, "BT /F1 10 Tf (AB) Tj ET");
    let glyphs = pdf.glyphs();
    assert_eq!(glyphs[0].character, Some('B'));
    assert_eq!(glyphs[1].character, None);
    assert_reports(&pdf.render().diagnostics, "glyph name Omega");
}

// ---------------------------------------------------------------------------
// Text extraction (pdfrenderer-06, -18)
// ---------------------------------------------------------------------------

#[test]
fn wide_gaps_in_tj_become_spaces() {
    let pdf = Pdf::page("BT /F1 10 Tf [(AB) -3000 (CD) 40 (E) -20 (F ) -500 (G)] TJ ET");
    assert_eq!(pdf.text(), "ABCDEF G".replace("AB", "AB "));
}

/// Ligatures, several entries on a line and arrays. pdftotext gives the same.
#[test]
fn to_unicode_maps_codes_to_strings() {
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>";
    let cmap = "3 beginbfchar\n<66> <00660069>\n<67> <0041> <68> <0042>\nendbfchar\n\
        1 beginbfrange\n<69> <6A> [<0058> <0059>]\nendbfrange\n";
    let pdf = page_with_font(font, "BT /F1 10 Tf (fghij) Tj ET").stream(6, "", cmap);
    assert_eq!(pdf.text(), "fiABXY");
}

/// Two pages may use the same resource name for different fonts.
#[test]
fn fonts_are_looked_up_per_page() {
    let page = |font: &str| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Contents 4 0 R \
             /Resources << /Font << /F1 {font} >> >> >>"
        )
    };
    let mapped = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>";
    let pdf = Pdf::page("BT /F1 10 Tf (a) Tj ET")
        .object(2, "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>")
        .object(3, page(HELVETICA))
        .object(5, page(mapped))
        .stream(6, "", "1 beginbfchar <61> <007A> endbfchar");
    assert_eq!(
        pdf.renderer().extract_all_text().ok().as_deref(),
        Some("a\n\nz")
    );
}
