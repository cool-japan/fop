# FOP Integration Tests

Comprehensive end-to-end integration tests for the XSL-FO processor.

## Overview

This test suite validates the complete FOP pipeline: **Parse → Layout → Render**.

- **392 tests** of whole documents, of which 33 are in the categories described here
- **17 realistic XSL-FO fixture files** representing real-world use cases
- **4 test categories** described here: Basic, Tables, Advanced, Error Handling
- **More test files** in the same directory: conformance, languages, text flow, regressions, verification of the PDF, and the command line

## Test Structure

```
tests/integration/
├── mod.rs                    # Test runner and helper functions
├── basic_tests.rs            # 11 basic document tests
├── table_tests.rs            # 4 table layout tests
├── advanced_tests.rs         # 9 advanced feature tests
├── error_tests.rs            # 9 error handling tests
├── conformance_*.rs          # Short documents for the parts of XSL-FO 1.1
├── i18n_tests.rs             # Japanese, Chinese, Korean, and other languages
├── text_flow_tests.rs        # Widows, orphans, line breaking, pagination
├── real_world_tests.rs       # Realistic documents
├── regression_tests.rs       # Structure of the area tree and size of the PDF
├── pdf_output_regressions.rs # Regressions in the PDF output
├── verify_tests.rs           # Reads and rasterizes the PDF with fop-pdf-renderer
├── cli_tests.rs              # Command line
└── fixtures/                 # 17 XSL-FO test documents
    ├── simple_single_page.fo
    ├── multi_page.fo
    ├── text_formatting.fo
    ├── nested_blocks.fo
    ├── simple_invoice.fo
    ├── complex_report.fo
    ├── table_simple.fo
    ├── table_spanning.fo
    ├── table_header_footer.fo
    ├── lists.fo
    ├── unicode.fo
    ├── long_text.fo
    ├── empty_document.fo
    ├── deeply_nested.fo
    ├── multi_column.fo
    ├── footnote_basic.fo
    └── with_headers_footers.fo
```

## Test Categories

### Basic Documents (11 tests)

Tests fundamental document processing:

- ✅ Simple single-page document
- ✅ Multi-page document with page breaks
- ✅ Document with headers and footers
- ✅ Text formatting (bold, italic, colors)
- ✅ Nested blocks with property inheritance
- ✅ Empty document edge case
- ✅ Long text with line breaking
- ✅ Deeply nested elements (10 levels)
- ✅ Unicode and multilingual text
- ✅ Simple invoice with table
- ✅ Footnotes

### Tables (4 tests)

Tests table layout algorithms:

- ✅ Simple table with borders
- ✅ Table with column spanning
- ✅ Table with header and footer
- ✅ Complex invoice table

### Advanced Features (9 tests)

Tests advanced layout capabilities:

- ✅ Lists with markers
- ✅ Multi-column layout
- ✅ Complex report with multiple features
- ✅ Property inheritance
- ✅ Page breaks
- ✅ Complex formatting
- ✅ Unicode multilingual support
- ✅ Minimal document
- ✅ Comprehensive document

### Error Handling (9 tests)

Tests robustness and error recovery:

- ✅ Invalid XML
- ✅ Missing required elements
- ✅ Unknown properties (graceful handling)
- ✅ Invalid property values
- ✅ Missing namespace
- ✅ Empty page sequence
- ✅ Malformed table
- ✅ Very large values
- ✅ Negative dimensions

## Running Tests

```bash
# Run all integration tests
cargo test --test integration

# Run specific test category
cargo test --test integration basic_tests
cargo test --test integration table_tests
cargo test --test integration advanced_tests
cargo test --test integration error_tests

# Run specific test
cargo test --test integration test_simple_invoice

# Run with verbose output
cargo test --test integration --verbose

# Run with backtrace for debugging
RUST_BACKTRACE=1 cargo test --test integration
```

## Test Fixtures

All fixture files are realistic XSL-FO documents that represent common use cases:

### Simple Documents
- `simple_single_page.fo` - Basic document structure
- `multi_page.fo` - Multiple pages with explicit breaks
- `empty_document.fo` - Edge case: empty content

### Text Processing
- `text_formatting.fo` - Bold, italic, underline, colors
- `nested_blocks.fo` - Deeply nested with inheritance
- `long_text.fo` - Long paragraphs testing line breaking
- `unicode.fo` - Multilingual text and symbols

### Tables
- `table_simple.fo` - Basic table with borders
- `table_spanning.fo` - Column spanning
- `table_header_footer.fo` - Table with header and footer rows
- `simple_invoice.fo` - Real-world invoice table

### Advanced
- `complex_report.fo` - Comprehensive report with tables and lists
- `multi_column.fo` - Multi-column layout
- `with_headers_footers.fo` - Document with static headers/footers
- `footnote_basic.fo` - Footnotes
- `lists.fo` - Ordered and unordered lists

### Edge Cases
- `deeply_nested.fo` - 10 levels of nesting
- `empty_document.fo` - Empty flow

## Helper Functions

The test suite provides helper functions in `mod.rs`:

### `process_fo_document(fo_content: &str) -> Result<Vec<u8>>`

Runs the complete FOP pipeline on an XSL-FO string:

```rust
let fo_content = load_fixture("simple_invoice.fo");
let pdf_bytes = process_fo_document(&fo_content)?;
```

### `load_fixture(filename: &str) -> String`

Loads a fixture file from `fixtures/` directory:

```rust
let fo_content = load_fixture("simple_invoice.fo");
```

### `validate_pdf_bytes(bytes: &[u8])`

Validates PDF output:
- Checks minimum size
- Validates PDF header
- Runs `PdfValidator` and prints what it finds; this does not fail the test

### `verify_pdf_rendering(pdf: &[u8], expected_pages: usize)`

Reads the PDF with `fop-pdf-renderer`, checks the number of pages, and rasterizes each page.

### `process_fo_document_format(fo_content: &str, format: &str) -> Result<Vec<u8>>`

Like `process_fo_document`, for the formats `"pdf"`, `"ps"`, `"svg"`, and `"text"`.

## Success Criteria

All tests, except those for error handling, must:

1. ✅ Parse XSL-FO without errors
2. ✅ Generate an area tree
3. ✅ Produce output that is not empty; a PDF must have the right header

Most conformance tests check no more than this. They do not show that a feature is laid out correctly.

## Coverage

The integration tests cover:

- **56 of the 59 FO element types** that the parser knows (root, page-sequence, flow, block, table, list, etc.)
- **100+ properties** (fonts, colors, spacing, borders, alignment, etc.)
- **Multiple renderers** (PDF, PostScript, SVG, plain text)
- **Error handling** (invalid XML, missing elements, bad values)
- **Edge cases** (empty documents, deep nesting, unicode)

## Performance

The four categories described here complete in approximately **0.1 seconds** in a debug build.

## Future Enhancements

Potential additions:

- [ ] Image embedding tests (PNG, JPEG)
- [ ] Large document stress tests (1000+ pages)
- [ ] Snapshot testing with reference PDFs

## Maintenance

When adding new features:

1. Create realistic fixture file(s) in `fixtures/`
2. Add test(s) to appropriate category file
3. Ensure tests pass: `cargo test --test integration`
4. Verify no warnings: Check output for compiler warnings
5. Update this README with new test count

## Notes

- All tests follow the **NO WARNINGS POLICY**
- The fixtures are realistic XSL-FO documents; the conformance tests contain short documents of their own
- Error tests validate graceful degradation, not just failures
- A new test should check the output, not only that the conversion succeeds
