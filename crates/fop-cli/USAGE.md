# FOP CLI - Complete Usage Guide

## Quick Start

### Installation

```bash
# Install from crates.io (needs Rust 1.89 or later)
cargo install fop-cli

# Or build from source
cargo build --release --package fop-cli

# Install to system
sudo cp target/release/fop /usr/local/bin/

# Or install to user bin
cp target/release/fop ~/.local/bin/
```

### First Conversion

```bash
# Create a simple XSL-FO file
cat > hello.fo <<'EOF'
<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm">
      <fo:region-body margin="1in"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="18pt">Hello, World!</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
EOF

# Convert to PDF
fop hello.fo hello.pdf

# View result
xdg-open hello.pdf
```

## Common Use Cases

### 1. Simple Document Conversion

```bash
# Basic conversion
fop document.fo document.pdf

# With debug log lines
fop document.fo document.pdf --verbose

# Quiet mode (for scripts)
fop document.fo document.pdf --quiet
```

### 2. Document Validation

```bash
# Check that the document can be parsed, without generating PDF
fop document.fo --validate-only

# Read the generated PDF back and render its pages
fop document.fo document.pdf --render-verify
```

### 3. Performance Optimization

```bash
# Render each page in its own thread
fop document.fo document.pdf -j 8
```

### 4. Metadata and PDF Options

```bash
# Encrypt with AES-256
fop document.fo document.pdf \
  --encryption aes256 \
  --owner-password "owner-secret" \
  --user-password "reader-pass"

# Forbid printing and copying
fop document.fo document.pdf --encryption aes256 --noprint --nocopy

# PDF/A-1b identification
fop document.fo document.pdf --pdfa
```

Title, author, and subject of the PDF come from an XMP packet in `fo:declarations`; see the [README](README.md#pdf-metadata). The options `--title`, `--author`, `--subject`, `--keywords`, `--compress`, and `--pdf-version` are accepted but have no effect.

### 5. Statistics and Monitoring

```bash
# Show text statistics
fop document.fo document.pdf --stats

# JSON output for monitoring
fop document.fo document.pdf --stats --output-format json

# Write only the JSON to a file
fop document.fo document.pdf --quiet --stats --output-format json > stats.json
```

### 6. Custom Resources

```bash
# Paths of images are relative to the current directory
cd docs && fop document.fo document.pdf
```

`--images-dir` and `--font-dir` are accepted but have no effect. An image that is missing, or is neither PNG nor JPEG, is left out with a warning.

## Batch Processing

### Simple Batch Script

```bash
#!/bin/bash
# Convert all .fo files in a directory

for fo_file in *.fo; do
  pdf_file="${fo_file%.fo}.pdf"
  echo "Converting $fo_file to $pdf_file..."
  fop "$fo_file" "$pdf_file" --quiet
done

echo "Batch conversion complete!"
```

### Parallel Processing

```bash
#!/bin/bash
# Process multiple files in parallel using GNU parallel

parallel fop {} {.}.pdf --quiet ::: *.fo
```

### With Error Handling

```bash
#!/bin/bash
# Batch processing with error handling

SUCCESS=0
FAILED=0

for fo_file in *.fo; do
  pdf_file="${fo_file%.fo}.pdf"

  if fop "$fo_file" "$pdf_file" --quiet; then
    echo "✓ $fo_file → $pdf_file"
    SUCCESS=$((SUCCESS + 1))
  else
    echo "✗ Failed: $fo_file" >&2
    FAILED=$((FAILED + 1))
  fi
done

echo ""
echo "Results: $SUCCESS success, $FAILED failed"

if [ $FAILED -gt 0 ]; then
  exit 1
fi
```

## CI/CD Integration

### GitHub Actions

```yaml
name: Generate PDF Documentation

on:
  push:
    paths:
      - 'docs/**/*.fo'

jobs:
  generate-pdfs:
    runs-on: ubuntu-latest

    steps:
      - uses: actions/checkout@v4

      - name: Install Rust
        uses: dtolnay/rust-toolchain@stable

      - name: Install FOP CLI
        run: cargo install fop-cli

      - name: Generate PDFs
        run: |
          mkdir -p output
          for fo_file in docs/*.fo; do
            filename=$(basename "$fo_file" .fo)
            fop "$fo_file" "output/${filename}.pdf" --quiet
          done

      - name: Upload Artifacts
        uses: actions/upload-artifact@v4
        with:
          name: pdf-documentation
          path: output/*.pdf
```

### GitLab CI

```yaml
stages:
  - build
  - generate

build-fop:
  stage: build
  image: rust:latest
  script:
    - cargo build --release --package fop-cli
  artifacts:
    paths:
      - target/release/fop

generate-pdfs:
  stage: generate
  dependencies:
    - build-fop
  script:
    - mkdir -p output
    - |
      for fo_file in docs/*.fo; do
        filename=$(basename "$fo_file" .fo)
        ./target/release/fop "$fo_file" "output/${filename}.pdf" --quiet
      done
  artifacts:
    paths:
      - output/*.pdf
```

### Jenkins Pipeline

```groovy
pipeline {
    agent any

    stages {
        stage('Build') {
            steps {
                sh 'cargo build --release --package fop-cli'
            }
        }

        stage('Generate PDFs') {
            steps {
                sh '''
                    mkdir -p output
                    for fo_file in docs/*.fo; do
                        filename=$(basename "$fo_file" .fo)
                        ./target/release/fop "$fo_file" "output/${filename}.pdf" --quiet
                    done
                '''
            }
        }

        stage('Archive') {
            steps {
                archiveArtifacts artifacts: 'output/*.pdf', fingerprint: true
            }
        }
    }
}
```

## Advanced Usage

### Environment Variables

```bash
# Set log level
export RUST_LOG=debug
fop document.fo document.pdf

# Module-specific logging
export RUST_LOG=fop_core=debug,fop_layout=info
fop document.fo document.pdf

# Disable all logging
export RUST_LOG=off
fop document.fo document.pdf --quiet
```

### Integration with Other Tools

```bash
# Convert XSLT + XML to FO to PDF (runs xsltproc)
fop --xml data.xml --xsl stylesheet.xsl --pdf output.pdf

# The same as a pipeline
xsltproc stylesheet.xsl data.xml | fop - output.pdf

# Generate from template
cat template.fo | sed 's/{{title}}/My Document/' | fop - output.pdf

# Validate and convert in pipeline
fop document.fo --validate-only && fop document.fo document.pdf
```

## Troubleshooting

### Common Issues

#### 1. Input file not found
```bash
# Error: Input file does not exist
# Solution: Check path
ls -l document.fo
fop "$(pwd)/document.fo" output.pdf
```

#### 2. Output directory doesn't exist
```bash
# Error: Output directory does not exist
# Solution: Create directory first
mkdir -p output
fop document.fo output/document.pdf
```

#### 3. Permission denied
```bash
# Error: Permission denied
# Solution: Check permissions
chmod 644 document.fo
chmod 755 output/
```

### Debug Mode

```bash
# Enable verbose logging
RUST_LOG=debug fop document.fo document.pdf --verbose

# Trace all operations
RUST_LOG=trace fop document.fo document.pdf --verbose
```

### Performance Profiling

```bash
# Time the conversion
time fop document.fo document.pdf

# With statistics
fop document.fo document.pdf --quiet --stats --output-format json | sed -n '/^{/,$p' > profile.json
```

## Best Practices

### 1. Development Workflow

```bash
# 1. Validate first
fop document.fo --validate-only

# 2. If valid, generate PDF
if [ $? -eq 0 ]; then
  fop document.fo document.pdf
fi
```

### 2. Production Deployment

```bash
# Check the PDF after it is generated
fop document.fo document.pdf --render-verify
```

### 3. Monitoring

```bash
# Collect metrics in JSON
fop document.fo document.pdf \
  --stats \
  --output-format json \
  --quiet | sed -n '/^{/,$p' > metrics.json

# Send to monitoring system
curl -X POST http://metrics-server/api/fop \
  -H "Content-Type: application/json" \
  -d @metrics.json
```

### 4. Error Handling

```bash
# Always check exit codes
if ! fop document.fo document.pdf --quiet; then
  echo "Conversion failed" >&2
  exit 1
fi
```

## Performance Tips

### For Large Documents

Render the pages in threads with `-j 2` or more:

```bash
fop large-doc.fo large-doc.pdf -j 8 --quiet
```

### For Batch Processing

1. **Use parallel processing**: Process multiple files simultaneously
2. **Plain status lines on standard error**: Use `--quiet` for scripts

```bash
# Process in parallel with GNU parallel
ls *.fo | parallel -j 4 fop {} {.}.pdf --quiet
```

## Output Examples

### Standard Output
```
Apache FOP
Rust Implementation

✓ Read input file: document.fo (5ms)
✓ Parsed FO tree (1243 nodes) (245ms)
✓ Layout complete (3456 areas) (1.2s)
✓ PDF rendered (42 pages) (890ms)
✓ Saved to document.pdf (15ms)

✓ Success!

  Input:   document.fo
  Output:  document.pdf
  Size:    234.5 KB → 1.2 MB
  Pages:   42
  Time:    2.35s
```

### Statistics (Text)
```
Processing Statistics:

  ⚙️ Parsing:      245ms
  ⚙️ Layout:       1.20s
  ⚙️ Rendering:    890ms
  ✨Total:        2.35s

  •FO Nodes:     1243
  •Areas:        3456
  📄Pages:        42

  Input size:    234.5 KB
  Output size:   1.2 MB
  Size ratio:    5.12x

  Throughput:    17.87 pages/sec
```

### Statistics (JSON)
```json
{
  "parsing": {
    "duration_ms": 245,
    "nodes": 1243
  },
  "layout": {
    "duration_ms": 1200,
    "areas": 3456
  },
  "rendering": {
    "duration_ms": 890,
    "pages": 42
  },
  "total": {
    "duration_ms": 2350,
    "input_bytes": 240128,
    "output_bytes": 1258291,
    "warnings": 0,
    "errors": 0
  }
}
```

## Support

For issues, questions, or contributions:

- GitHub Issues: https://github.com/cool-japan/fop/issues
- Documentation: See README.md in the fop-cli crate
- Examples: Check the examples/ directory

## License

Apache License 2.0
