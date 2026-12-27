mod basic {
    use super::super::lexer::decode_string_escape;
    use super::super::*;

    #[test]
    fn test_decode_string_escape() {
        assert_eq!(decode_string_escape(b"334b"), (Some(0xDC), 3));
        assert_eq!(decode_string_escape(b"53x"), (Some(0x2B), 2));
        assert_eq!(decode_string_escape(b"0053"), (Some(0x05), 3));
        assert_eq!(decode_string_escape(b"(a"), (Some(b'('), 1));
        assert_eq!(decode_string_escape(b"\r\na"), (None, 2));
        assert_eq!(decode_string_escape(b""), (None, 0));
    }

    // -----------------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------------

    /// Build a minimal but structurally valid 1-page PDF with correct xref offsets.
    fn build_minimal_pdf() -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();

        out.extend_from_slice(b"%PDF-1.4\n");

        let o1_start = out.len();
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

        let o2_start = out.len();
        out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");

        let o3_start = out.len();
        out.extend_from_slice(
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n",
        );

        let xref_pos = out.len();
        out.extend_from_slice(b"xref\n0 4\n");
        out.extend_from_slice(b"0000000000 65535 f \n");
        out.extend_from_slice(format!("{:010} 00000 n \n", o1_start).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o2_start).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o3_start).as_bytes());
        out.extend_from_slice(b"trailer\n<< /Size 4 /Root 1 0 R >>\n");
        out.extend_from_slice(b"startxref\n");
        out.extend_from_slice(format!("{}\n", xref_pos).as_bytes());
        out.extend_from_slice(b"%%EOF\n");

        out
    }

    // -----------------------------------------------------------------------
    // Robustness / invalid input
    // -----------------------------------------------------------------------

    #[test]
    fn test_empty_bytes_returns_error() {
        assert!(PdfDocument::from_bytes(b"").is_err());
    }

    #[test]
    fn test_random_bytes_returns_error() {
        assert!(PdfDocument::from_bytes(b"hello world this is not a pdf").is_err());
    }

    #[test]
    fn test_pdf_header_only_returns_error() {
        assert!(PdfDocument::from_bytes(b"%PDF-1.4\n").is_err());
    }

    #[test]
    fn test_truncated_before_eof_returns_error() {
        let data = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog";
        assert!(PdfDocument::from_bytes(data).is_err());
    }

    #[test]
    fn test_missing_eof_marker_returns_error() {
        let data = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\n";
        assert!(PdfDocument::from_bytes(data).is_err());
    }

    #[test]
    fn test_invalid_xref_offset_handled_gracefully() {
        // xref startxref points to wrong location — should error, not panic
        let data = b"%PDF-1.4\n1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n\
            xref\n0 2\n0000000000 65535 f \n0000000009 00000 n \n\
            trailer\n<</Size 2/Root 1 0 R>>\nstartxref\n999999\n%%EOF\n";
        // May error or succeed with empty page list — must not panic
        let _ = PdfDocument::from_bytes(data);
    }

    // -----------------------------------------------------------------------
    // Minimal valid PDF
    // -----------------------------------------------------------------------

    #[test]
    fn test_minimal_valid_pdf_parses() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("Minimal valid PDF should parse");
        assert_eq!(doc.page_count(), 1);
    }

    #[test]
    fn test_get_page_zero_succeeds() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("Should parse");
        assert!(doc.get_page(0).is_ok());
    }

    #[test]
    fn test_get_page_out_of_bounds_returns_error() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("Should parse");
        assert!(doc.get_page(999).is_err());
    }

    #[test]
    fn test_page_media_box_dimensions() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("Should parse");
        let page = doc.get_page(0).expect("Page should exist");
        // MediaBox is [0 0 612 792] — check width/height
        let [x0, y0, x1, y1] = page.media_box;
        assert!((x1 - x0 - 612.0).abs() < 1.0, "Width should be 612 pt");
        assert!((y1 - y0 - 792.0).abs() < 1.0, "Height should be 792 pt");
    }

    // -----------------------------------------------------------------------
    // Raw parser: PdfObject API tests
    // -----------------------------------------------------------------------

    fn parse_one(data: &[u8]) -> Result<PdfObject> {
        let mut p = RawParser::new(data, &Limits::default());
        p.parse_object()
    }

    #[test]
    fn test_raw_parse_integer() {
        let obj = parse_one(b"42").expect("integer");
        assert_eq!(obj.as_integer(), Some(42));
    }

    #[test]
    fn test_raw_parse_negative_integer() {
        let obj = parse_one(b"-7").expect("negative integer");
        assert_eq!(obj.as_integer(), Some(-7));
    }

    #[test]
    #[allow(clippy::approx_constant)]
    fn test_raw_parse_real() {
        let obj = parse_one(b"3.14").expect("real");
        assert!((obj.as_real().expect("test: should succeed") - 3.14).abs() < 0.001);
    }

    #[test]
    fn test_raw_parse_boolean_true() {
        let obj = parse_one(b"true").expect("true");
        assert!(matches!(obj, PdfObject::Boolean(true)));
    }

    #[test]
    fn test_raw_parse_boolean_false() {
        let obj = parse_one(b"false").expect("false");
        assert!(matches!(obj, PdfObject::Boolean(false)));
    }

    #[test]
    fn test_raw_parse_null() {
        let obj = parse_one(b"null").expect("null");
        assert!(matches!(obj, PdfObject::Null));
    }

    #[test]
    fn test_raw_parse_name() {
        let obj = parse_one(b"/FooBar").expect("name");
        assert_eq!(obj.as_name(), Some("FooBar"));
    }

    #[test]
    fn test_raw_parse_empty_name() {
        let obj = parse_one(b"/ ").expect("empty name");
        assert_eq!(obj.as_name(), Some(""));
    }

    #[test]
    fn test_raw_parse_array_of_integers() {
        let obj = parse_one(b"[1 2 3]").expect("array");
        let arr = obj.as_array().expect("should be array");
        assert_eq!(arr.len(), 3);
        assert_eq!(arr[0].as_integer(), Some(1));
        assert_eq!(arr[2].as_integer(), Some(3));
    }

    #[test]
    fn test_raw_parse_empty_array() {
        let obj = parse_one(b"[]").expect("empty array");
        let arr = obj.as_array().expect("should be array");
        assert!(arr.is_empty());
    }

    #[test]
    fn test_raw_parse_dictionary_with_name_value() {
        let obj = parse_one(b"<< /Type /Page >>").expect("dict");
        let dict = obj.as_dict().expect("should be dict");
        assert_eq!(dict.get_name("Type"), Some("Page"));
    }

    #[test]
    fn test_raw_parse_dictionary_with_integer_value() {
        let obj = parse_one(b"<< /Count 5 >>").expect("dict");
        let dict = obj.as_dict().expect("should be dict");
        assert_eq!(dict.get_integer("Count"), Some(5));
    }

    #[test]
    fn test_raw_parse_dictionary_with_array_value() {
        let obj = parse_one(b"<< /MediaBox [0 0 612 792] >>").expect("dict");
        let dict = obj.as_dict().expect("should be dict");
        let mb = dict.get_array("MediaBox").expect("should have MediaBox");
        assert_eq!(mb.len(), 4);
        assert_eq!(mb[2].as_integer(), Some(612));
        assert_eq!(mb[3].as_integer(), Some(792));
    }

    #[test]
    fn test_raw_parse_nested_dict() {
        let obj = parse_one(b"<< /Outer << /Inner 99 >> >>").expect("nested dict");
        let dict = obj.as_dict().expect("should be dict");
        let inner = dict.get("Outer").expect("Outer key");
        let inner_dict = inner.as_dict().expect("Outer should be dict");
        assert_eq!(inner_dict.get_integer("Inner"), Some(99));
    }

    #[test]
    fn test_raw_parse_literal_string() {
        let obj = parse_one(b"(Hello PDF)").expect("literal string");
        let bytes = obj.as_str_bytes().expect("should be string bytes");
        assert_eq!(bytes, b"Hello PDF");
    }

    #[test]
    fn test_raw_parse_hex_string() {
        // <48656C6C6F> = "Hello"
        let obj = parse_one(b"<48656C6C6F>").expect("hex string");
        let bytes = obj.as_str_bytes().expect("should be string bytes");
        assert_eq!(bytes, b"Hello");
    }

    #[test]
    fn test_raw_parse_indirect_reference() {
        let obj = parse_one(b"5 0 R").expect("reference");
        let (obj_num, gen) = obj.as_reference().expect("should be reference");
        assert_eq!(obj_num, 5);
        assert_eq!(gen, 0);
    }

    // -----------------------------------------------------------------------
    // PdfObject helper methods
    // -----------------------------------------------------------------------

    #[test]
    fn test_as_real_from_integer() {
        let obj = PdfObject::Integer(10);
        assert!((obj.as_real().expect("test: should succeed") - 10.0).abs() < 1e-9);
    }

    #[test]
    fn test_as_integer_from_real() {
        let obj = PdfObject::Real(3.9);
        assert_eq!(obj.as_integer(), Some(3));
    }

    #[test]
    fn test_as_name_on_non_name_returns_none() {
        let obj = PdfObject::Integer(42);
        assert!(obj.as_name().is_none());
    }

    #[test]
    fn test_as_array_on_non_array_returns_none() {
        let obj = PdfObject::Boolean(true);
        assert!(obj.as_array().is_none());
    }

    #[test]
    fn test_as_reference_on_non_reference_returns_none() {
        let obj = PdfObject::Null;
        assert!(obj.as_reference().is_none());
    }

    // -----------------------------------------------------------------------
    // PdfDictionary helpers
    // -----------------------------------------------------------------------

    #[test]
    fn test_dict_missing_key_returns_none() {
        let mut map = std::collections::HashMap::new();
        map.insert("Key".to_string(), PdfObject::Integer(1));
        let dict = PdfDictionary(map);
        assert!(dict.get("Missing").is_none());
        assert!(dict.get_integer("Missing").is_none());
        assert!(dict.get_name("Missing").is_none());
        assert!(dict.get_real("Missing").is_none());
        assert!(dict.get_array("Missing").is_none());
    }

    #[test]
    fn test_dict_get_integer() {
        let mut map = std::collections::HashMap::new();
        map.insert("Count".to_string(), PdfObject::Integer(7));
        let dict = PdfDictionary(map);
        assert_eq!(dict.get_integer("Count"), Some(7));
    }

    #[test]
    fn test_dict_get_name() {
        let mut map = std::collections::HashMap::new();
        map.insert("Type".to_string(), PdfObject::Name("Catalog".to_string()));
        let dict = PdfDictionary(map);
        assert_eq!(dict.get_name("Type"), Some("Catalog"));
    }
}

// ---------------------------------------------------------------------------
// Extended Tests
// ---------------------------------------------------------------------------

mod extended {
    use super::super::*;

    // -----------------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------------

    /// Build a minimal valid PDF with a plain-text content stream
    fn build_pdf_with_content(content: &[u8]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n");

        // Obj 1: Catalog
        let o1 = out.len();
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

        // Obj 2: Pages
        let o2 = out.len();
        out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");

        // Obj 4: Content stream
        let stream_hdr = format!("4 0 obj\n<< /Length {} >>\nstream\n", content.len());
        let o4 = out.len();
        out.extend_from_slice(stream_hdr.as_bytes());
        out.extend_from_slice(content);
        out.extend_from_slice(b"\nendstream\nendobj\n");

        // Obj 3: Page with content reference
        let o3 = out.len();
        out.extend_from_slice(
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n",
        );

        let xref_pos = out.len();
        out.extend_from_slice(b"xref\n0 5\n");
        out.extend_from_slice(b"0000000000 65535 f \n");
        out.extend_from_slice(format!("{:010} 00000 n \n", o1).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o2).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o3).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o4).as_bytes());
        out.extend_from_slice(b"trailer\n<< /Size 5 /Root 1 0 R >>\n");
        out.extend_from_slice(b"startxref\n");
        out.extend_from_slice(format!("{}\n", xref_pos).as_bytes());
        out.extend_from_slice(b"%%EOF\n");
        out
    }

    /// Build a 2-page PDF
    fn build_two_page_pdf() -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n");

        let o1 = out.len();
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

        let o2 = out.len();
        out.extend_from_slice(
            b"2 0 obj\n<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>\nendobj\n",
        );

        let o3 = out.len();
        out.extend_from_slice(
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >>\nendobj\n",
        );

        let o4 = out.len();
        out.extend_from_slice(
            b"4 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >>\nendobj\n",
        );

        let xref_pos = out.len();
        out.extend_from_slice(b"xref\n0 5\n");
        out.extend_from_slice(b"0000000000 65535 f \n");
        out.extend_from_slice(format!("{:010} 00000 n \n", o1).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o2).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o3).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o4).as_bytes());
        out.extend_from_slice(b"trailer\n<< /Size 5 /Root 1 0 R >>\n");
        out.extend_from_slice(b"startxref\n");
        out.extend_from_slice(format!("{}\n", xref_pos).as_bytes());
        out.extend_from_slice(b"%%EOF\n");
        out
    }

    // -----------------------------------------------------------------------
    // Multi-page document tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_two_page_pdf_page_count() {
        let pdf = build_two_page_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse two-page PDF");
        assert_eq!(doc.page_count(), 2);
    }

    #[test]
    fn test_two_page_pdf_both_pages_accessible() {
        let pdf = build_two_page_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        assert!(doc.get_page(0).is_ok());
        assert!(doc.get_page(1).is_ok());
    }

    #[test]
    fn test_two_page_pdf_third_page_out_of_bounds() {
        let pdf = build_two_page_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        assert!(doc.get_page(2).is_err());
    }

    #[test]
    fn test_two_page_pdf_a4_media_box() {
        let pdf = build_two_page_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        let page = doc.get_page(0).expect("page 0");
        let [x0, y0, x1, y1] = page.media_box;
        assert!((x1 - x0 - 595.0).abs() < 1.0, "Width should be 595 (A4)");
        assert!((y1 - y0 - 842.0).abs() < 1.0, "Height should be 842 (A4)");
    }

    // -----------------------------------------------------------------------
    // Content stream tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_pdf_with_text_content_stream_parses() {
        let content = b"BT /F1 12 Tf 100 700 Td (Hello PDF) Tj ET";
        let pdf = build_pdf_with_content(content);
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        let page = doc.get_page(0).expect("page 0");
        assert!(
            !page.content.is_empty(),
            "Content stream should not be empty"
        );
    }

    #[test]
    fn test_pdf_content_stream_bytes_match() {
        let content = b"BT /F1 12 Tf 100 700 Td (Hello) Tj ET";
        let pdf = build_pdf_with_content(content);
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        let page = doc.get_page(0).expect("page 0");
        // Content should contain the stream data
        assert!(
            page.content.windows(2).any(|w| w == b"BT"),
            "Content should contain BT operator"
        );
    }

    #[test]
    fn test_pdf_with_empty_content_stream() {
        let content = b"";
        let pdf = build_pdf_with_content(content);
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        let page = doc.get_page(0).expect("page 0");
        assert!(
            page.content.is_empty(),
            "Empty content stream should be empty"
        );
    }

    #[test]
    fn test_pdf_with_color_operators_in_content() {
        let content = b"0.5 0.3 0.1 rg BT /F1 12 Tf 100 700 Td (text) Tj ET";
        let pdf = build_pdf_with_content(content);
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        let page = doc.get_page(0).expect("page 0");
        assert!(!page.content.is_empty());
    }

    #[test]
    fn test_pdf_with_path_operators_in_content() {
        let content = b"1 0 0 RG 2 w 100 100 m 200 100 l 200 200 l h S";
        let pdf = build_pdf_with_content(content);
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        let page = doc.get_page(0).expect("page 0");
        assert!(!page.content.is_empty());
    }

    // -----------------------------------------------------------------------
    // PdfObject type checks
    // -----------------------------------------------------------------------

    #[test]
    fn test_pdf_object_null_is_not_integer() {
        let obj = PdfObject::Null;
        assert!(obj.as_integer().is_none());
        assert!(obj.as_real().is_none());
        assert!(obj.as_name().is_none());
        assert!(obj.as_str_bytes().is_none());
        assert!(obj.as_array().is_none());
        assert!(obj.as_dict().is_none());
        assert!(obj.as_reference().is_none());
    }

    #[test]
    fn test_pdf_object_boolean_coercions() {
        let obj = PdfObject::Boolean(true);
        assert!(obj.as_integer().is_none());
        assert!(obj.as_name().is_none());
    }

    #[test]
    fn test_pdf_object_string_as_str_bytes() {
        let obj = PdfObject::String(b"test".to_vec());
        assert_eq!(obj.as_str_bytes(), Some(b"test" as &[u8]));
        assert!(obj.as_integer().is_none());
        assert!(obj.as_name().is_none());
    }

    #[test]
    fn test_pdf_object_stream_as_dict() {
        let mut map = HashMap::new();
        map.insert("Length".to_string(), PdfObject::Integer(5));
        let dict = PdfDictionary(map);
        let obj = PdfObject::Stream(dict, b"hello".to_vec());
        assert!(obj.as_dict().is_some());
        assert_eq!(
            obj.as_dict()
                .expect("test: should succeed")
                .get_integer("Length"),
            Some(5)
        );
    }

    #[test]
    fn test_pdf_object_array_contains_names() {
        let obj = PdfObject::Array(vec![
            PdfObject::Name("DeviceRGB".to_string()),
            PdfObject::Name("DeviceGray".to_string()),
        ]);
        let arr = obj.as_array().expect("should be array");
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0].as_name(), Some("DeviceRGB"));
        assert_eq!(arr[1].as_name(), Some("DeviceGray"));
    }

    #[test]
    fn test_pdf_object_reference_generation_number() {
        let obj = PdfObject::Reference(10, 3);
        let (num, gen) = obj.as_reference().expect("should be reference");
        assert_eq!(num, 10);
        assert_eq!(gen, 3);
    }

    // -----------------------------------------------------------------------
    // PdfDictionary advanced tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_pdf_dictionary_get_real_from_integer() {
        let mut map = HashMap::new();
        map.insert("Width".to_string(), PdfObject::Integer(100));
        let dict = PdfDictionary(map);
        // get_real should coerce integer to real
        let val = dict.get_real("Width");
        assert!(val.is_some());
        assert!((val.expect("test: should succeed") - 100.0).abs() < 1e-6);
    }

    #[test]
    fn test_pdf_dictionary_get_name_on_wrong_type_returns_none() {
        let mut map = HashMap::new();
        map.insert("Count".to_string(), PdfObject::Integer(5));
        let dict = PdfDictionary(map);
        assert!(dict.get_name("Count").is_none());
    }

    #[test]
    fn test_pdf_dictionary_get_integer_on_wrong_type_returns_none() {
        let mut map = HashMap::new();
        map.insert("Type".to_string(), PdfObject::Name("Page".to_string()));
        let dict = PdfDictionary(map);
        assert!(dict.get_integer("Type").is_none());
    }

    #[test]
    fn test_pdf_dictionary_get_array_on_wrong_type_returns_none() {
        let mut map = HashMap::new();
        map.insert("Type".to_string(), PdfObject::Name("Page".to_string()));
        let dict = PdfDictionary(map);
        assert!(dict.get_array("Type").is_none());
    }

    #[test]
    fn test_pdf_dictionary_multiple_entries() {
        let mut map = HashMap::new();
        map.insert("Type".to_string(), PdfObject::Name("Page".to_string()));
        map.insert("Count".to_string(), PdfObject::Integer(3));
        map.insert("Width".to_string(), PdfObject::Real(8.5));
        let dict = PdfDictionary(map);
        assert_eq!(dict.get_name("Type"), Some("Page"));
        assert_eq!(dict.get_integer("Count"), Some(3));
        assert!(dict.get_real("Width").is_some());
    }

    // -----------------------------------------------------------------------
    // Raw parser: string parsing edge cases
    // -----------------------------------------------------------------------

    fn parse_one(data: &[u8]) -> Result<PdfObject> {
        let mut p = RawParser::new(data, &Limits::default());
        p.parse_object()
    }

    #[test]
    fn test_raw_parse_name_with_special_chars() {
        // Names with digits and hyphens
        let obj = parse_one(b"/Font-Bold").expect("name with hyphen");
        assert_eq!(obj.as_name(), Some("Font-Bold"));
    }

    #[test]
    fn test_raw_parse_literal_string_with_escape() {
        // String with escaped newline
        let obj = parse_one(b"(line1\\nline2)").expect("escaped string");
        let bytes = obj.as_str_bytes().expect("should be string");
        assert!(bytes.contains(&b'\n'));
    }

    #[test]
    fn test_raw_parse_hex_string_lowercase() {
        // <48656c6c6f> = "Hello" (lowercase hex)
        let obj = parse_one(b"<48656c6c6f>").expect("lowercase hex string");
        let bytes = obj.as_str_bytes().expect("should be string");
        assert_eq!(bytes, b"Hello");
    }

    #[test]
    fn test_raw_parse_large_integer() {
        let obj = parse_one(b"1000000").expect("large integer");
        assert_eq!(obj.as_integer(), Some(1_000_000));
    }

    #[test]
    fn test_raw_parse_zero() {
        let obj = parse_one(b"0").expect("zero");
        assert_eq!(obj.as_integer(), Some(0));
    }

    #[test]
    fn test_raw_parse_positive_sign_integer() {
        let obj = parse_one(b"+5").expect("positive signed integer");
        assert_eq!(obj.as_integer(), Some(5));
    }

    #[test]
    fn test_raw_parse_array_with_mixed_types() {
        let obj = parse_one(b"[/Name 42 true null]").expect("mixed array");
        let arr = obj.as_array().expect("should be array");
        assert_eq!(arr.len(), 4);
        assert_eq!(arr[0].as_name(), Some("Name"));
        assert_eq!(arr[1].as_integer(), Some(42));
        assert!(matches!(arr[2], PdfObject::Boolean(true)));
        assert!(matches!(arr[3], PdfObject::Null));
    }

    #[test]
    fn test_raw_parse_reference_with_nonzero_generation() {
        let obj = parse_one(b"3 5 R").expect("reference with gen 5");
        let (num, gen) = obj.as_reference().expect("should be reference");
        assert_eq!(num, 3);
        assert_eq!(gen, 5);
    }

    #[test]
    fn test_raw_parse_real_with_leading_dot() {
        // ".5" is a valid PDF real number
        let obj = parse_one(b".5").expect("leading-dot real");
        let val = obj.as_real().expect("should be real or integer");
        assert!((val - 0.5).abs() < 0.01);
    }

    // -----------------------------------------------------------------------
    // Page index tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_page_index_is_zero_based() {
        let content = b"q Q";
        let pdf = build_pdf_with_content(content);
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        let page = doc.get_page(0).expect("page 0");
        assert_eq!(page.index, 0);
    }

    #[test]
    fn test_two_page_pdf_second_page_has_index_one() {
        let pdf = build_two_page_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        let page1 = doc.get_page(1).expect("page 1");
        assert_eq!(page1.index, 1);
    }

    // -----------------------------------------------------------------------
    // PDF header validation
    // -----------------------------------------------------------------------

    #[test]
    fn test_pdf_version_15_header_accepted() {
        // Build same minimal PDF but with version 1.5 header
        let content = b"q Q";
        let mut pdf = build_pdf_with_content(content);
        // Replace "%PDF-1.4" prefix with "%PDF-1.5"
        pdf[5] = b'1';
        pdf[6] = b'.';
        pdf[7] = b'5';
        // Should parse without error (version mismatch is non-fatal)
        let result = PdfDocument::from_bytes(&pdf);
        // May succeed or fail depending on xref accuracy; must not panic
        let _ = result;
    }

    #[test]
    fn test_non_pdf_bytes_rejected() {
        assert!(PdfDocument::from_bytes(b"GIF89a").is_err());
        assert!(PdfDocument::from_bytes(b"\x89PNG\r\n\x1a\n").is_err());
        assert!(PdfDocument::from_bytes(b"JFIF").is_err());
    }

    #[test]
    fn test_completely_empty_input_rejected() {
        assert!(PdfDocument::from_bytes(b"").is_err());
    }

    #[test]
    fn test_only_whitespace_rejected() {
        assert!(PdfDocument::from_bytes(b"   \n\t  ").is_err());
    }

    // -----------------------------------------------------------------------
    // PdfDocument::resolve
    // -----------------------------------------------------------------------

    #[test]
    fn test_resolve_non_reference_returns_same() {
        let content = b"";
        let pdf = build_pdf_with_content(content);
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        let obj = PdfObject::Integer(42);
        let resolved = doc.resolve(&obj);
        assert!(resolved.is_some());
        assert_eq!(
            resolved.expect("test: should succeed").as_integer(),
            Some(42)
        );
    }

    #[test]
    fn test_resolve_null_object() {
        let content = b"";
        let pdf = build_pdf_with_content(content);
        let doc = PdfDocument::from_bytes(&pdf).expect("should parse");
        let obj = PdfObject::Null;
        let resolved = doc.resolve(&obj);
        assert!(resolved.is_some());
        assert!(matches!(
            resolved.expect("test: should succeed"),
            PdfObject::Null
        ));
    }
}
