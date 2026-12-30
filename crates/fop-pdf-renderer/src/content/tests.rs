use super::*;

// -----------------------------------------------------------------------
// Tokenizer helpers: test via Tokenizer directly (accessible from tests mod)
// -----------------------------------------------------------------------

fn tokenize_all(input: &[u8]) -> Vec<Token> {
    let mut t = Tokenizer::new(input);
    let mut tokens = Vec::new();
    while let Some(tok) = t.next_token() {
        tokens.push(tok);
    }
    tokens
}

// -----------------------------------------------------------------------
// Number parsing
// -----------------------------------------------------------------------

#[test]
fn test_tokenizer_integer_positive() {
    let tokens = tokenize_all(b"42");
    assert_eq!(tokens.len(), 1);
    if let Token::Number(n) = &tokens[0] {
        assert!((*n - 42.0).abs() < 1e-9);
    } else {
        panic!("Expected Number token");
    }
}

#[test]
fn test_tokenizer_integer_negative() {
    let tokens = tokenize_all(b"-17");
    assert_eq!(tokens.len(), 1);
    if let Token::Number(n) = &tokens[0] {
        assert!((*n - (-17.0)).abs() < 1e-9);
    } else {
        panic!("Expected Number token");
    }
}

#[test]
#[allow(clippy::approx_constant)]
fn test_tokenizer_float_positive() {
    let tokens = tokenize_all(b"3.14");
    assert_eq!(tokens.len(), 1);
    if let Token::Number(n) = &tokens[0] {
        assert!((*n - 3.14).abs() < 1e-6);
    } else {
        panic!("Expected Number token");
    }
}

#[test]
fn test_tokenizer_float_negative() {
    let tokens = tokenize_all(b"-0.5");
    assert_eq!(tokens.len(), 1);
    if let Token::Number(n) = &tokens[0] {
        assert!((*n - (-0.5)).abs() < 1e-9);
    } else {
        panic!("Expected Number token");
    }
}

#[test]
fn test_tokenizer_multiple_numbers() {
    let tokens = tokenize_all(b"1 2 3");
    assert_eq!(tokens.len(), 3);
    for (i, tok) in tokens.iter().enumerate() {
        if let Token::Number(n) = tok {
            assert!((*n - (i as f64 + 1.0)).abs() < 1e-9);
        } else {
            panic!("Expected Number at index {}", i);
        }
    }
}

#[test]
fn test_tokenizer_zero() {
    let tokens = tokenize_all(b"0");
    assert_eq!(tokens.len(), 1);
    if let Token::Number(n) = &tokens[0] {
        assert!((*n).abs() < 1e-9);
    } else {
        panic!("Expected Number");
    }
}

// -----------------------------------------------------------------------
// Name parsing
// -----------------------------------------------------------------------

#[test]
fn test_tokenizer_name_simple() {
    let tokens = tokenize_all(b"/Font");
    assert_eq!(tokens.len(), 1);
    if let Token::Name(s) = &tokens[0] {
        assert_eq!(s, "Font");
    } else {
        panic!("Expected Name token");
    }
}

#[test]
fn test_tokenizer_name_with_digits() {
    let tokens = tokenize_all(b"/F1");
    assert_eq!(tokens.len(), 1);
    if let Token::Name(s) = &tokens[0] {
        assert_eq!(s, "F1");
    } else {
        panic!("Expected Name token");
    }
}

#[test]
fn test_tokenizer_name_subtype() {
    let tokens = tokenize_all(b"/DeviceRGB");
    assert_eq!(tokens.len(), 1);
    if let Token::Name(s) = &tokens[0] {
        assert_eq!(s, "DeviceRGB");
    } else {
        panic!("Expected Name");
    }
}

// -----------------------------------------------------------------------
// String parsing (literal)
// -----------------------------------------------------------------------

#[test]
fn test_tokenizer_literal_string_simple() {
    let tokens = tokenize_all(b"(Hello)");
    assert_eq!(tokens.len(), 1);
    if let Token::StringBytes(b) = &tokens[0] {
        assert_eq!(b, b"Hello");
    } else {
        panic!("Expected StringBytes");
    }
}

#[test]
fn test_tokenizer_literal_string_empty() {
    let tokens = tokenize_all(b"()");
    assert_eq!(tokens.len(), 1);
    if let Token::StringBytes(b) = &tokens[0] {
        assert!(b.is_empty());
    } else {
        panic!("Expected StringBytes");
    }
}

#[test]
fn test_tokenizer_literal_string_escape_newline() {
    let tokens = tokenize_all(b"(A\\nB)");
    assert_eq!(tokens.len(), 1);
    if let Token::StringBytes(b) = &tokens[0] {
        assert_eq!(b, b"A\nB");
    } else {
        panic!("Expected StringBytes");
    }
}

#[test]
fn test_tokenizer_literal_string_escape_parens() {
    let tokens = tokenize_all(b"(a\\(b\\)c)");
    assert_eq!(tokens.len(), 1);
    if let Token::StringBytes(b) = &tokens[0] {
        assert_eq!(b, b"a(b)c");
    } else {
        panic!("Expected StringBytes");
    }
}

#[test]
fn test_tokenizer_literal_string_nested_parens() {
    let tokens = tokenize_all(b"(a(b)c)");
    assert_eq!(tokens.len(), 1);
    if let Token::StringBytes(b) = &tokens[0] {
        assert_eq!(b, b"a(b)c");
    } else {
        panic!("Expected StringBytes");
    }
}

// -----------------------------------------------------------------------
// String parsing (hex)
// -----------------------------------------------------------------------

#[test]
fn test_tokenizer_hex_string_simple() {
    let tokens = tokenize_all(b"<48656C6C6F>"); // "Hello" in hex
    assert_eq!(tokens.len(), 1);
    if let Token::StringBytes(b) = &tokens[0] {
        assert_eq!(b, b"Hello");
    } else {
        panic!("Expected StringBytes from hex");
    }
}

#[test]
fn test_tokenizer_hex_string_empty() {
    let tokens = tokenize_all(b"<>");
    assert_eq!(tokens.len(), 1);
    if let Token::StringBytes(b) = &tokens[0] {
        assert!(b.is_empty());
    } else {
        panic!("Expected StringBytes");
    }
}

#[test]
fn test_tokenizer_hex_string_lowercase() {
    let tokens = tokenize_all(b"<ff00>"); // bytes [255, 0]
    assert_eq!(tokens.len(), 1);
    if let Token::StringBytes(b) = &tokens[0] {
        assert_eq!(b, &[0xFF, 0x00]);
    } else {
        panic!("Expected StringBytes");
    }
}

#[test]
fn test_tokenizer_hex_string_with_whitespace() {
    let tokens = tokenize_all(b"<41 42>"); // "AB"
    assert_eq!(tokens.len(), 1);
    if let Token::StringBytes(b) = &tokens[0] {
        assert_eq!(b, b"AB");
    } else {
        panic!("Expected StringBytes");
    }
}

// -----------------------------------------------------------------------
// Array parsing
// -----------------------------------------------------------------------

#[test]
fn test_tokenizer_array_open_close() {
    let tokens = tokenize_all(b"[]");
    assert_eq!(tokens.len(), 2);
    assert!(matches!(tokens[0], Token::ArrayOpen));
    assert!(matches!(tokens[1], Token::ArrayClose));
}

#[test]
fn test_tokenizer_array_with_numbers() {
    let tokens = tokenize_all(b"[1 2 3]");
    assert_eq!(tokens.len(), 5); // ArrayOpen, 1, 2, 3, ArrayClose
    assert!(matches!(tokens[0], Token::ArrayOpen));
    assert!(matches!(tokens[1], Token::Number(_)));
    assert!(matches!(tokens[4], Token::ArrayClose));
}

// -----------------------------------------------------------------------
// Comment handling
// -----------------------------------------------------------------------

#[test]
fn test_tokenizer_comment_skipped() {
    let tokens = tokenize_all(b"% This is a comment\n42");
    assert_eq!(tokens.len(), 1);
    if let Token::Number(n) = &tokens[0] {
        assert!((*n - 42.0).abs() < 1e-9);
    } else {
        panic!("Expected Number after comment");
    }
}

#[test]
fn test_tokenizer_comment_at_end_of_line() {
    let tokens = tokenize_all(b"10 % comment\n20");
    assert_eq!(tokens.len(), 2);
}

#[test]
fn test_tokenizer_comment_in_middle_of_stream() {
    let tokens = tokenize_all(b"BT % begin text\nET");
    // BT, ET (comment is skipped)
    assert_eq!(tokens.len(), 2);
    if let Token::Operator(op) = &tokens[0] {
        assert_eq!(op, "BT");
    } else {
        panic!("Expected Operator BT");
    }
}

// -----------------------------------------------------------------------
// Operator parsing
// -----------------------------------------------------------------------

#[test]
fn test_tokenizer_operator_bt_et() {
    let tokens = tokenize_all(b"BT ET");
    assert_eq!(tokens.len(), 2);
    if let Token::Operator(op) = &tokens[0] {
        assert_eq!(op, "BT");
    } else {
        panic!("Expected BT operator");
    }
    if let Token::Operator(op) = &tokens[1] {
        assert_eq!(op, "ET");
    } else {
        panic!("Expected ET operator");
    }
}

#[test]
fn test_tokenizer_operator_q_and_q() {
    let tokens = tokenize_all(b"q Q");
    assert_eq!(tokens.len(), 2);
}

#[test]
fn test_tokenizer_operator_re() {
    let tokens = tokenize_all(b"72 72 72 72 re");
    assert_eq!(tokens.len(), 5);
    if let Token::Operator(op) = &tokens[4] {
        assert_eq!(op, "re");
    } else {
        panic!("Expected 're' operator");
    }
}

#[test]
fn test_tokenizer_operator_w() {
    let tokens = tokenize_all(b"2 w");
    assert_eq!(tokens.len(), 2);
    if let Token::Operator(op) = &tokens[1] {
        assert_eq!(op, "w");
    } else {
        panic!("Expected 'w' operator");
    }
}

#[test]
fn test_tokenizer_operator_cm() {
    let tokens = tokenize_all(b"1 0 0 1 100 200 cm");
    assert_eq!(tokens.len(), 7);
    if let Token::Operator(op) = &tokens[6] {
        assert_eq!(op, "cm");
    } else {
        panic!("Expected 'cm' operator");
    }
}

// -----------------------------------------------------------------------
// ContentInterpreter integration tests
// (tests via the public interpret() API through a minimal PDF)
// -----------------------------------------------------------------------

fn build_minimal_pdf_with_content(content: &[u8]) -> Vec<u8> {
    let content_len = content.len();
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n");
    let o1 = out.len();
    out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    let o2 = out.len();
    out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");
    let o3 = out.len();
    out.extend_from_slice(
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n",
    );
    let o4 = out.len();
    out.extend_from_slice(format!("4 0 obj\n<< /Length {} >>\nstream\n", content_len).as_bytes());
    out.extend_from_slice(content);
    out.extend_from_slice(b"endstream\nendobj\n");
    let xref = out.len();
    out.extend_from_slice(b"xref\n0 5\n");
    out.extend_from_slice(b"0000000000 65535 f \n");
    out.extend_from_slice(format!("{:010} 00000 n \n", o1).as_bytes());
    out.extend_from_slice(format!("{:010} 00000 n \n", o2).as_bytes());
    out.extend_from_slice(format!("{:010} 00000 n \n", o3).as_bytes());
    out.extend_from_slice(format!("{:010} 00000 n \n", o4).as_bytes());
    out.extend_from_slice(b"trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n");
    out.extend_from_slice(format!("{}\n", xref).as_bytes());
    out.extend_from_slice(b"%%EOF\n");
    out
}

fn interpret_content(content: &[u8]) -> Vec<DrawCommand> {
    use crate::parser::PdfDocument;
    let pdf = build_minimal_pdf_with_content(content);
    let doc = PdfDocument::from_bytes(&pdf).expect("parse");
    let page = doc.get_page(0).expect("page 0");
    let diagnostics = Diagnostics::default();
    let mut interp = ContentInterpreter::new(&doc, &page.resources, 792.0, &diagnostics);
    interp.interpret(&page.content).expect("interpret")
}

#[test]
fn test_interpret_empty_stream_yields_no_commands() {
    let cmds = interpret_content(b"");
    assert!(
        cmds.is_empty(),
        "Empty stream should produce no draw commands"
    );
}

#[test]
fn test_interpret_comment_only_yields_no_commands() {
    let cmds = interpret_content(b"% just a comment\n");
    assert!(cmds.is_empty());
}

#[test]
fn test_interpret_fill_rect_yields_fill_path_command() {
    // black rect: 0 0 0 rg  72 72 144 144 re f
    let content = b"0 0 0 rg 72 72 144 144 re f\n";
    let cmds = interpret_content(content);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, DrawCommand::FillPath { .. })),
        "Expected FillPath from 're f' operators"
    );
}

#[test]
fn test_interpret_stroke_path_command() {
    // stroke a rectangle
    let content = b"0 0 0 RG 1 w 72 72 144 144 re S\n";
    let cmds = interpret_content(content);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, DrawCommand::StrokePath { .. })),
        "Expected StrokePath from 'S' operator"
    );
}

#[test]
fn test_interpret_fill_and_stroke_b_operator() {
    let content = b"0 0 0 rg 0 0 0 RG 1 w 10 10 50 50 re B\n";
    let cmds = interpret_content(content);
    // B produces both FillPath and StrokePath
    let has_fill = cmds
        .iter()
        .any(|c| matches!(c, DrawCommand::FillPath { .. }));
    let has_stroke = cmds
        .iter()
        .any(|c| matches!(c, DrawCommand::StrokePath { .. }));
    assert!(has_fill, "Expected FillPath from 'B' operator");
    assert!(has_stroke, "Expected StrokePath from 'B' operator");
}

#[test]
fn test_interpret_n_clears_path_no_paint() {
    // n: end path without painting
    let content = b"10 10 100 100 re n\n";
    let cmds = interpret_content(content);
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, DrawCommand::FillPath { .. })),
        "'n' should not produce FillPath"
    );
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, DrawCommand::StrokePath { .. })),
        "'n' should not produce StrokePath"
    );
}

#[test]
fn test_interpret_q_and_q_push_pop_graphics_state() {
    // Verify that q/Q operators don't cause panics or errors
    let content = b"q 0.5 0.5 0.5 rg 10 10 50 50 re f Q 0 0 0 rg\n";
    let cmds = interpret_content(content);
    assert!(cmds
        .iter()
        .any(|c| matches!(c, DrawCommand::FillPath { .. })));
}

#[test]
fn test_interpret_cm_transform() {
    // cm sets transformation matrix
    let content = b"1 0 0 1 50 100 cm 0 0 50 50 re f\n";
    let cmds = interpret_content(content);
    assert!(cmds
        .iter()
        .any(|c| matches!(c, DrawCommand::FillPath { .. })));
}

#[test]
fn test_interpret_rg_sets_fill_color() {
    // 1 0 0 rg = red fill
    let content = b"1 0 0 rg 10 10 50 50 re f\n";
    let cmds = interpret_content(content);
    let fill_cmds: Vec<_> = cmds
        .iter()
        .filter_map(|c| {
            if let DrawCommand::FillPath { color, .. } = c {
                Some(color)
            } else {
                None
            }
        })
        .collect();
    assert!(!fill_cmds.is_empty());
    // Color should be red: r≈1.0, g≈0.0, b≈0.0
    let col = fill_cmds[0];
    assert!(col.r > 0.9, "Red channel should be near 1.0, got {}", col.r);
    assert!(
        col.g < 0.1,
        "Green channel should be near 0.0, got {}",
        col.g
    );
}

#[test]
fn test_interpret_gray_fill_g_operator() {
    // 0.5 g = 50% gray fill
    let content = b"0.5 g 20 20 60 60 re f\n";
    let cmds = interpret_content(content);
    let fill_cmds: Vec<_> = cmds
        .iter()
        .filter_map(|c| {
            if let DrawCommand::FillPath { color, .. } = c {
                Some(color)
            } else {
                None
            }
        })
        .collect();
    assert!(!fill_cmds.is_empty());
    let col = fill_cmds[0];
    // Gray: r == g == b
    assert!((col.r - col.g).abs() < 1e-3);
    assert!((col.g - col.b).abs() < 1e-3);
}

#[test]
fn test_interpret_evenodd_fill_rule_f_star() {
    let content = b"0 0 0 rg 10 10 100 100 re f*\n";
    let cmds = interpret_content(content);
    let fill_cmds: Vec<_> = cmds
        .iter()
        .filter_map(|c| {
            if let DrawCommand::FillPath { fill_rule, .. } = c {
                Some(fill_rule)
            } else {
                None
            }
        })
        .collect();
    assert!(!fill_cmds.is_empty());
    assert!(
        matches!(fill_cmds[0], FillRule::EvenOdd),
        "f* should use EvenOdd fill rule"
    );
}

#[test]
fn test_interpret_nonzero_fill_rule_f_operator() {
    let content = b"0 0 0 rg 10 10 100 100 re f\n";
    let cmds = interpret_content(content);
    let fill_cmds: Vec<_> = cmds
        .iter()
        .filter_map(|c| {
            if let DrawCommand::FillPath { fill_rule, .. } = c {
                Some(fill_rule)
            } else {
                None
            }
        })
        .collect();
    assert!(!fill_cmds.is_empty());
    assert!(
        matches!(fill_cmds[0], FillRule::NonZero),
        "f should use NonZero fill rule"
    );
}

#[test]
fn test_interpret_bt_et_noop_without_font() {
    // BT/ET without font set: no glyph commands
    let content = b"BT ET\n";
    let cmds = interpret_content(content);
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, DrawCommand::DrawGlyph { .. })),
        "No glyphs without font"
    );
}

#[test]
fn test_interpret_line_width_w_operator() {
    // w sets line width; stroke should have the specified width
    let content = b"3 w 0 0 0 RG 10 10 100 100 re S\n";
    let cmds = interpret_content(content);
    let stroke_cmds: Vec<_> = cmds
        .iter()
        .filter_map(|c| {
            if let DrawCommand::StrokePath { width, .. } = c {
                Some(*width)
            } else {
                None
            }
        })
        .collect();
    assert!(!stroke_cmds.is_empty());
    assert!(
        (stroke_cmds[0] - 3.0).abs() < 0.1,
        "Line width should be 3.0, got {}",
        stroke_cmds[0]
    );
}

#[test]
fn test_interpret_multiple_rects_multiple_fill_commands() {
    let content = b"0 0 0 rg 10 10 50 50 re f 20 20 60 60 re f\n";
    let cmds = interpret_content(content);
    let fill_count = cmds
        .iter()
        .filter(|c| matches!(c, DrawCommand::FillPath { .. }))
        .count();
    assert_eq!(
        fill_count, 2,
        "Two 're f' should produce two FillPath commands"
    );
}

#[test]
fn test_interpret_unknown_operator_does_not_panic() {
    // Unknown operators should be silently ignored (logged as trace)
    let content = b"SomeUnknownOp 42 AnotherUnknown\n";
    let result = {
        use crate::parser::PdfDocument;
        let pdf = build_minimal_pdf_with_content(content);
        let doc = PdfDocument::from_bytes(&pdf).expect("parse");
        let page = doc.get_page(0).expect("page 0");
        let diagnostics = Diagnostics::default();
        let mut interp = ContentInterpreter::new(&doc, &page.resources, 792.0, &diagnostics);
        interp.interpret(&page.content)
    };
    assert!(result.is_ok(), "Unknown operators should not cause error");
}

// -----------------------------------------------------------------------
// pop_* helper tests via effect in operator execution
// -----------------------------------------------------------------------

#[test]
fn test_cmyk_to_rgb_conversion_k_operator() {
    // Pure black in CMYK: 0 0 0 1 k → RGB (0, 0, 0)
    let content = b"0 0 0 1 k 10 10 50 50 re f\n";
    let cmds = interpret_content(content);
    let fill_cmds: Vec<_> = cmds
        .iter()
        .filter_map(|c| {
            if let DrawCommand::FillPath { color, .. } = c {
                Some(color)
            } else {
                None
            }
        })
        .collect();
    assert!(!fill_cmds.is_empty());
    let col = fill_cmds[0];
    assert!(
        col.r < 0.1,
        "Pure CMYK black: r should be ~0, got {}",
        col.r
    );
}

#[test]
fn test_close_and_stroke_s_operator() {
    // 's' closes path and strokes
    let content = b"0 0 0 RG 1 w 10 10 m 60 10 l 60 60 l s\n";
    let cmds = interpret_content(content);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, DrawCommand::StrokePath { .. })),
        "Expected StrokePath from 's' operator"
    );
}

// -----------------------------------------------------------------------
// Clipping (W / W*) — PDF spec §8.5.4 sequencing
// -----------------------------------------------------------------------

/// Collect the clip state of every emitted `FillPath` command, in order.
fn fill_clips(cmds: &[DrawCommand]) -> Vec<&ClipState> {
    cmds.iter()
        .filter_map(|c| {
            if let DrawCommand::FillPath { clip, .. } = c {
                Some(clip)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn test_interpret_fill_without_clip_is_unclipped() {
    // Regression: an ordinary fill carries no clip (mask-free, as before).
    let cmds = interpret_content(b"0 0 0 rg 10 10 50 50 re f\n");
    let clips = fill_clips(&cmds);
    assert_eq!(clips.len(), 1);
    assert!(
        clips[0].is_unclipped(),
        "a fill with no preceding W must be unclipped"
    );
}

#[test]
fn test_interpret_w_n_establishes_clip_for_following_fill() {
    // `re W n` sets the clip; the subsequent fill must carry it.
    let content = b"50 50 100 100 re W n 0 0 0 rg 0 0 600 700 re f\n";
    let cmds = interpret_content(content);
    let clips = fill_clips(&cmds);
    assert_eq!(clips.len(), 1);
    assert!(
        !clips[0].is_unclipped(),
        "a fill after `re W n` must be clipped"
    );
    assert_eq!(clips[0].paths().len(), 1, "exactly one clip outline");
}

#[test]
fn test_interpret_w_clip_takes_effect_after_paint_operator() {
    // Per §8.5.4 the clip applies AFTER the painting operator that follows
    // W. So in `re W f`, the fill itself uses the prior (empty) clip; only a
    // SUBSEQUENT fill sees the new clip.
    let content = b"50 50 100 100 re W f 0 0 100 100 re f\n";
    let cmds = interpret_content(content);
    let clips = fill_clips(&cmds);
    assert_eq!(clips.len(), 2);
    assert!(
        clips[0].is_unclipped(),
        "the W-painting fill uses the prior (empty) clip"
    );
    assert!(
        !clips[1].is_unclipped(),
        "the following fill is clipped by the W path"
    );
}

#[test]
fn test_interpret_w_star_records_even_odd_clip() {
    let content = b"50 50 100 100 re W* n 0 0 0 rg 0 0 600 700 re f\n";
    let cmds = interpret_content(content);
    let clips = fill_clips(&cmds);
    assert_eq!(clips.len(), 1);
    let paths = clips[0].paths();
    assert_eq!(paths.len(), 1);
    assert!(paths[0].even_odd, "W* must record an even-odd clip outline");
}

#[test]
fn test_interpret_clip_saved_and_restored_by_q_q() {
    // q ... re W n ... f(clipped) ... Q ... f(unclipped)
    let content = b"q 50 50 100 100 re W n 0 0 0 rg 0 0 600 700 re f Q 0 0 600 700 re f\n";
    let cmds = interpret_content(content);
    let clips = fill_clips(&cmds);
    assert_eq!(clips.len(), 2);
    assert!(
        !clips[0].is_unclipped(),
        "fill inside q (after the clip) is clipped"
    );
    assert!(
        clips[1].is_unclipped(),
        "fill after Q is unclipped — Q restored the prior clip"
    );
}

#[test]
fn test_interpret_nested_clips_intersect() {
    // Two nested clips accumulate (intersection), so the inner fill carries
    // both outlines.
    let content = b"10 10 180 180 re W n 50 50 100 100 re W n 0 0 0 rg 0 0 600 700 re f\n";
    let cmds = interpret_content(content);
    let clips = fill_clips(&cmds);
    assert_eq!(clips.len(), 1);
    assert_eq!(
        clips[0].paths().len(),
        2,
        "two W clips must intersect into two outlines"
    );
}
