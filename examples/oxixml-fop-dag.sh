#!/usr/bin/env bash
# ==============================================================================
# oxixml-fop-dag.sh — OxiXML 0.2.x + FOP Rust 0.2.x Closed-Loop Audit Pipeline
# ==============================================================================
# End-to-end publishing and provenance verification with two pure Rust programs:
# no libxml2, no JVM, no Node.js. 19 stages across both of them:
#
#   Stage 1 (oxixml)        : lint -> parallel RNC + phased Schematron -> fmt --xinclude
#   Stage 2 (oxixml + fop)  : Exc-C14N, RDF/XML -> Turtle -> JSON-LD -> N-Triples -> HDT ||
#                             sandboxed FOP XML+XSLT -> FO + Tagged PDF
#                             (--allow, --strict-limits, --validate, --render-verify)
#   Stage 3 (closed loop)   : HDT dump -> RDFC-1.0 blank-node isomorphism proof
#                             FOP --foout -> oxixml lint + canon + fop --validate-only
#                             FOP --svg - -> 3-way FIFO -> oxixml svg (lint/stats/min)
#                             Parallel fan-out: TXT, PS, AES-256 PDF, PDF/A-2b, PDF/UA-1
#
# Prerequisites:
#   fop    (cargo install fop-cli)
#   oxixml (cargo install oxixml-cli)
#
# Usage:
#   ./examples/oxixml-fop-dag.sh                      # Built-in XInclude invoice self-test
#   ./examples/oxixml-fop-dag.sh path/to/input.xml    # Any XML document (without schemas: 17 stages)
#   ./examples/oxixml-fop-dag.sh --keep-dir ./out     # Save generated PDF/SVG/PS/HDT artifacts
#
# Environment overrides:
#   FOP=path/to/fop  OXI=path/to/oxixml  RUN_ID=custom-id
#   FOP_FONT_REGULAR=/path/to/Regular.ttf  FOP_FONT_BOLD=/path/to/Bold.ttf
#   FOP_FONT_FAMILY="DejaVu Sans"         (the name of the family in these files)
#
# Exit status: 0 all stages passed; 1 a stage failed, or the command line is wrong;
# 2 a program is missing; that of `oxixml lint` if the input is not well-formed
# ==============================================================================
set -Eeuo pipefail
IFS=$'\n\t'

: "${OXI:=oxixml}" "${FOP:=fop}" "${RUN_ID:=oxixml-fop-dag}"

IN=""
KEEP_DIR=""

usage() {
  cat <<'EOF'
Usage: oxixml-fop-dag.sh [OPTIONS] [INPUT.xml]

Options:
  --keep-dir <DIR>   Copy generated artifacts (PDF, PDF/A-2b, PDF/UA-1, AES-256 PDF,
                     PostScript, minified SVG, XSL-FO, HDT, JSON stats) into <DIR>
  -h, --help         Show this help and exit

With no INPUT.xml, runs the built-in XInclude invoice fixture with RELAX NG Compact
and phased Schematron validation.
EOF
}
usage_error() { usage >&2; exit 1; }

while (( $# > 0 )); do
  case "$1" in
    --keep-dir) [[ $# -ge 2 && -n $2 ]] || usage_error; KEEP_DIR=$2; shift 2 ;;
    -h|--help)  usage; exit 0 ;;
    -*)         printf 'error: unknown option: %s\n' "$1" >&2; usage_error ;;
    *)          [[ -z $IN && -n $1 ]] || usage_error; IN=$1; shift ;;
  esac
done

# --- Dependency checks ---
if ! command -v "$FOP" >/dev/null 2>&1; then
  printf 'error: `%s` not found in PATH. Build/install FOP Rust (e.g. `cargo install fop-cli`) or set FOP=...\n' "$FOP" >&2
  exit 2
fi
if ! command -v "$OXI" >/dev/null 2>&1; then
  printf 'error: `%s` not found in PATH. Install OxiXML CLI (`cargo install oxixml-cli`) or set OXI=...\n' "$OXI" >&2
  exit 2
fi

# awk reads to the end: a program that writes into a closed pipe fails
oxi_ver=$("$OXI" --version 2>/dev/null | awk 'NR == 1' || true)
fop_ver=$("$FOP" --version 2>/dev/null | awk '/^Version:/ { print "fop " $2 }' || true)
if [[ -z $fop_ver ]]; then
  printf 'error: `%s` is not FOP Rust (the program of Apache FOP has the same name); set FOP=...\n' "$FOP" >&2
  exit 2
fi

_sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum | awk '{print $1}'
  else shasum -a 256 | awk '{print $1}'; fi
}

# The file: IRI of an absolute path: every byte that is not unreserved is percent-encoded
file_iri() {
  local LC_ALL=C path=$1 out="" c n i
  for (( i = 0; i < ${#path}; i++ )); do
    c=${path:i:1}
    case "$c" in
      [A-Za-z0-9/._~-]) out+=$c ;;
      *) printf -v n '%d' "'$c"; printf -v c '%%%02X' $(( n & 255 )); out+=$c ;;
    esac
  done
  printf 'file://%s' "$out"
}

# --- Deterministic font selection (--no-system-fonts avoids full OS scan & duplicate-face warnings) ---
FONT_FAMILY="sans-serif"
FONT_OPTS=()
if [[ -n ${FOP_FONT_REGULAR:-} && -f ${FOP_FONT_REGULAR} ]]; then
  FONT_OPTS=(--no-system-fonts --font-file "$FOP_FONT_REGULAR")
  [[ -n ${FOP_FONT_BOLD:-} && -f ${FOP_FONT_BOLD} ]] && FONT_OPTS+=(--font-file "$FOP_FONT_BOLD")
  FONT_FAMILY=${FOP_FONT_FAMILY:-"DejaVu Sans"}
elif command -v fc-match >/dev/null 2>&1; then
  reg_file=$(fc-match -f '%{file}' 'DejaVu Sans:style=Book' 2>/dev/null || true)
  reg_fam=$(fc-match -f '%{family}' 'DejaVu Sans:style=Book' 2>/dev/null | cut -d',' -f1 || true)
  if [[ -n $reg_file && -f $reg_file ]]; then
    FONT_OPTS=(--no-system-fonts --font-file "$reg_file")
    if [[ -n $reg_fam ]]; then
      FONT_FAMILY="$reg_fam"
      bold_file=$(fc-match -f '%{file}' "${reg_fam}:bold" 2>/dev/null || true)
      [[ -n $bold_file && -f $bold_file && $bold_file != "$reg_file" ]] && FONT_OPTS+=(--font-file "$bold_file")
    fi
  fi
fi

D=$(mktemp -d)
trap 'rc=$?; rm -rf -- "$D"; exit "$rc"' EXIT
mkfifo "$D"/{f_rdfc_dir,f_svg_lint,f_svg_stats,f_svg_min}

# --- 1. XSLT 1.0: Source XML -> RDF/XML with an anonymous blank node ---
cat > "$D/to_rdf.xsl" <<'XSL'
<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0"
  xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
  xmlns:ox="urn:oxixml:audit#">
  <xsl:output method="xml" encoding="UTF-8" indent="yes"/>
  <xsl:param name="run_id" select="'default'"/>
  <xsl:template match="/">
    <rdf:RDF>
      <rdf:Description rdf:about="urn:oxixml:fop:document">
        <ox:runId><xsl:value-of select="$run_id"/></ox:runId>
        <ox:rootElement><xsl:value-of select="local-name(*)"/></ox:rootElement>
        <ox:elementCount rdf:datatype="http://www.w3.org/2001/XMLSchema#integer"><xsl:value-of select="count(//*)"/></ox:elementCount>
        <ox:summary>
          <rdf:Description>
            <ox:attrCount rdf:datatype="http://www.w3.org/2001/XMLSchema#integer"><xsl:value-of select="count(//@*)"/></ox:attrCount>
            <ox:leafCount rdf:datatype="http://www.w3.org/2001/XMLSchema#integer"><xsl:value-of select="count(//*[not(*)])"/></ox:leafCount>
          </rdf:Description>
        </ox:summary>
      </rdf:Description>
    </rdf:RDF>
  </xsl:template>
</xsl:stylesheet>
XSL

# --- 2. XSLT 1.0: Source XML -> XSL-FO 1.1 (PDF/A-2b & PDF/UA-1 ready, zero warnings) ---
cat > "$D/to_fo.xsl" <<'XSL'
<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0"
  xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:fo="http://www.w3.org/1999/XSL/Format"
  xmlns:d="urn:oxixml:demo"
  exclude-result-prefixes="d">
  <xsl:output method="xml" encoding="UTF-8" indent="yes"/>
  <xsl:param name="run_id" select="'default'"/>
  <xsl:param name="programs" select="'fop'"/>
  <xsl:param name="font_family" select="'sans-serif'"/>
  <xsl:template match="/">
    <fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xml:lang="en">
      <fo:layout-master-set>
        <fo:simple-page-master master-name="A4"
          page-height="297mm" page-width="210mm"
          margin-top="20mm" margin-bottom="20mm"
          margin-left="20mm" margin-right="20mm">
          <fo:region-body margin-top="14mm" margin-bottom="14mm"/>
          <fo:region-before extent="10mm"/>
          <fo:region-after extent="10mm"/>
        </fo:simple-page-master>
      </fo:layout-master-set>

      <fo:page-sequence master-reference="A4" xml:lang="en">
        <fo:static-content flow-name="xsl-region-before">
          <fo:block font-family="{$font_family}" font-size="8pt" color="#64748b"
                    border-bottom="0.5pt solid #cbd5e1" padding-bottom="2mm">
            <xsl:value-of select="$programs"/> | Run: <xsl:value-of select="$run_id"/>
          </fo:block>
        </fo:static-content>

        <fo:static-content flow-name="xsl-region-after">
          <fo:block font-family="{$font_family}" font-size="8pt" color="#64748b"
                    text-align="right" border-top="0.5pt solid #cbd5e1" padding-top="2mm">
            Page <fo:page-number/>
          </fo:block>
        </fo:static-content>

        <fo:flow flow-name="xsl-region-body" font-family="{$font_family}" font-size="10pt" color="#0f172a">
          <fo:block role="H1" font-size="16pt" font-weight="bold" space-after="4mm" color="#0f172a">
            Pure Rust Publishing and Provenance Audit
          </fo:block>
          <fo:block role="P" space-after="6mm" color="#334155">
            Root element: <xsl:value-of select="local-name(*)"/>
            | Elements: <xsl:value-of select="count(//*)"/>
            | Attributes: <xsl:value-of select="count(//@*)"/>
          </fo:block>

          <fo:table table-layout="fixed" width="170mm" border="0.5pt solid #94a3b8" border-collapse="collapse">
            <fo:table-column column-width="35mm"/>
            <fo:table-column column-width="95mm"/>
            <fo:table-column column-width="40mm"/>
            <fo:table-header background-color="#0f172a" color="#ffffff" font-weight="bold">
              <fo:table-row>
                <fo:table-cell padding="2.5mm" border="0.5pt solid #94a3b8"><fo:block>ID / Tag</fo:block></fo:table-cell>
                <fo:table-cell padding="2.5mm" border="0.5pt solid #94a3b8"><fo:block>Description</fo:block></fo:table-cell>
                <fo:table-cell padding="2.5mm" border="0.5pt solid #94a3b8" text-align="right"><fo:block>
                  <xsl:choose>
                    <xsl:when test="d:invoice/d:item">Amount</xsl:when>
                    <xsl:otherwise>Position</xsl:otherwise>
                  </xsl:choose>
                </fo:block></fo:table-cell>
              </fo:table-row>
            </fo:table-header>
            <fo:table-body>
              <xsl:choose>
                <xsl:when test="d:invoice/d:item">
                  <xsl:for-each select="d:invoice/d:item">
                    <fo:table-row>
                      <fo:table-cell padding="2.5mm" border="0.5pt solid #cbd5e1"><fo:block><xsl:value-of select="@id"/></fo:block></fo:table-cell>
                      <fo:table-cell padding="2.5mm" border="0.5pt solid #cbd5e1"><fo:block><xsl:value-of select="."/></fo:block></fo:table-cell>
                      <fo:table-cell padding="2.5mm" border="0.5pt solid #cbd5e1" text-align="right"><fo:block><xsl:value-of select="@amount"/> USD</fo:block></fo:table-cell>
                    </fo:table-row>
                  </xsl:for-each>
                  <fo:table-row background-color="#f1f5f9" font-weight="bold">
                    <fo:table-cell padding="2.5mm" border="0.5pt solid #94a3b8"><fo:block>TOTAL</fo:block></fo:table-cell>
                    <fo:table-cell padding="2.5mm" border="0.5pt solid #94a3b8"><fo:block>Sum of all items</fo:block></fo:table-cell>
                    <fo:table-cell padding="2.5mm" border="0.5pt solid #94a3b8" text-align="right"><fo:block><xsl:value-of select="sum(d:invoice/d:item/@amount)"/> USD</fo:block></fo:table-cell>
                  </fo:table-row>
                </xsl:when>
                <xsl:otherwise>
                  <xsl:for-each select="(//*)[position() &lt;= 10]">
                    <fo:table-row>
                      <fo:table-cell padding="2.5mm" border="0.5pt solid #cbd5e1"><fo:block><xsl:value-of select="local-name()"/></fo:block></fo:table-cell>
                      <fo:table-cell padding="2.5mm" border="0.5pt solid #cbd5e1"><fo:block>attrs=<xsl:value-of select="count(@*)"/></fo:block></fo:table-cell>
                      <fo:table-cell padding="2.5mm" border="0.5pt solid #cbd5e1" text-align="right"><fo:block><xsl:value-of select="position()"/></fo:block></fo:table-cell>
                    </fo:table-row>
                  </xsl:for-each>
                </xsl:otherwise>
              </xsl:choose>
            </fo:table-body>
          </fo:table>
        </fo:flow>
      </fo:page-sequence>
    </fo:root>
  </xsl:template>
</xsl:stylesheet>
XSL

# --- 3. Input setup (built-in ISO-8859-1 XInclude invoice fixture when no input is given) ---
USE_SCHEMAS=0
if [[ -z $IN ]]; then
  USE_SCHEMAS=1
  cat > "$D/line2.xml" <<'XML'
<item xmlns="urn:oxixml:demo" id="L-002" amount="1500">FOP Rust Typesetting Engine</item>
XML
  cat > "$D/in.xml" <<'XML'
<?xml version="1.0" encoding="ISO-8859-1"?>
<invoice xmlns="urn:oxixml:demo" number="INV-2026-001">
  <item id="L-001" amount="2500">OxiXML Verification Core</item>
  <xi:include xmlns:xi="http://www.w3.org/2001/XInclude" href="line2.xml"/>
</invoice>
XML
  cat > "$D/invoice.rnc" <<'RNC'
default namespace = "urn:oxixml:demo"
start = element invoice {
  attribute number { text },
  element item {
    attribute id { text },
    attribute amount { xsd:integer },
    attribute xml:base { text }?,
    attribute xml:lang { text }?,
    text
  }+
}
RNC
  cat > "$D/invoice.sch" <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<schema xmlns="http://purl.oclc.org/dsdl/schematron" defaultPhase="strict">
  <ns prefix="d" uri="urn:oxixml:demo"/>
  <phase id="strict"><active pattern="totals"/></phase>
  <pattern id="totals">
    <rule context="d:invoice">
      <assert test="count(d:item) = 2">Expected 2 line items after XInclude</assert>
      <assert test="sum(d:item/@amount) = 4000">Expected invoice total of 4000 USD</assert>
    </rule>
  </pattern>
</schema>
XML
  BASE=$(file_iri "$D/in.xml")
else
  cat -- "$IN" > "$D/in.xml"
  BASE=$(file_iri "$(cd -- "$(dirname -- "$IN")" && pwd)/$(basename -- "$IN")")
fi

rec() { printf '%s=%d\n' "$1" "$2" > "$D/rc_$1"; }

# ==============================================================================
# Stage 1: Structural lint, parallel schema validation, XInclude expansion
# ==============================================================================
rc=0; "$OXI" lint --quiet "$D/in.xml" >"$D/lint.out" 2>"$D/lint.err" || rc=$?
rec "01_oxi_lint" "$rc"
(( rc == 0 )) || { cat "$D/lint.out" "$D/lint.err" >&2; exit "$rc"; }

P1=()
if (( USE_SCHEMAS )); then
  ( r=0; "$OXI" validate --rnc "$D/invoice.rnc" --xinclude --base "$BASE" --quiet "$D/in.xml" >"$D/rnc.out" 2>"$D/rnc.err" || r=$?; rec "02_oxi_val_rnc" "$r"; exit "$r" ) & P1+=($!)
  ( r=0; "$OXI" validate --schematron "$D/invoice.sch" --phase strict --xinclude --base "$BASE" --quiet "$D/in.xml" >"$D/sch.out" 2>"$D/sch.err" || r=$?; rec "03_oxi_val_sch" "$r"; exit "$r" ) & P1+=($!)
fi
( r=0; "$OXI" fmt --xinclude --base "$BASE" --quiet "$D/in.xml" >"$D/expanded.xml" 2>"$D/fmt.err" || r=$?; rec "04_oxi_fmt_xi" "$r"; exit "$r" ) & P1+=($!)

for p in "${P1[@]}"; do wait "$p" || true; done

# ==============================================================================
# Stage 2: Provenance hashing (C14N + RDFC-1.0/HDT) || Primary FOP PDF build
# ==============================================================================
P2=()

( r=0; "$OXI" canon --algorithm exc-c14n --quiet "$D/expanded.xml" 2>"$D/c14n.err" | _sha256 >"$D/hash.xml" || r=$?; rec "05_oxi_c14n" "$r"; exit "$r" ) & P2+=($!)

# Downstream FIFO consumer started first to prevent blocking
{
  r=0
  "$OXI" canon --algorithm rdfc10 --from rdfxml --quiet - 2>"$D/rdfc_dir.err" | _sha256 >"$D/hash.rdfc.dir" || r=$?
  cat >/dev/null; rec "06_oxi_rdfc_dir" "$r"; exit "$r"
} < "$D/f_rdfc_dir" & P2+=($!)

(
  r=0
  "$OXI" transform --xsl "$D/to_rdf.xsl" --param "run_id=$RUN_ID" --quiet "$D/expanded.xml" 2>"$D/rdf_xsl.err" \
    | tee "$D/f_rdfc_dir" \
    | "$OXI" convert --from rdfxml --to turtle --quiet - 2>"$D/c1.err" \
    | "$OXI" convert --from turtle --to jsonld --quiet - 2>"$D/c2.err" \
    | "$OXI" convert --from jsonld --to ntriples --quiet - 2>"$D/c3.err" \
    | "$OXI" hdt build --output "$D/audit.hdt" --from ntriples - >"$D/hdt_b.out" 2>"$D/hdt_b.err" || r=$?
  rec "07_oxi_hdt_build" "$r"; exit "$r"
) & P2+=($!)

# Sandboxed FOP build with --foout, tagged PDF, structural validation, and re-raster verification
(
  r=0
  "$FOP" --xml "$D/expanded.xml" --xsl "$D/to_fo.xsl" \
    --param run_id "$RUN_ID" \
    --param programs "$oxi_ver + $fop_ver" \
    --param font_family "$FONT_FAMILY" \
    --foout "$D/doc.fo" \
    --allow "$D" --strict-limits --timeout 30 --no-progress -q \
    --accessibility \
    --title "OxiXML + FOP Rust Audit Report" \
    --author "$oxi_ver + $fop_ver" \
    --subject "Closed-Loop Verification" \
    --validate --render-verify \
    --stats --output-format json \
    ${FONT_OPTS[@]+"${FONT_OPTS[@]}"} \
    --pdf "$D/doc.pdf" >"$D/fop.stats.json" 2>"$D/fop_pdf.err" || r=$?
  rec "08_fop_pdf_verify" "$r"; exit "$r"
) & P2+=($!)

for p in "${P2[@]}"; do wait "$p" || true; done

# ==============================================================================
# Stage 3: Closed-loop reverse audits (fop -> oxixml) & multi-format fan-out
# ==============================================================================
P3=()

# HDT dump -> RDFC-1.0 round-trip isomorphism check
(
  r=0
  "$OXI" hdt dump "$D/audit.hdt" 2>"$D/hdt_d.err" \
    | "$OXI" canon --algorithm rdfc10 --from ntriples --quiet - 2>"$D/rdfc_hdt.err" \
    | _sha256 >"$D/hash.rdfc.hdt" || r=$?
  rec "09_oxi_hdt_rdfc" "$r"; exit "$r"
) & P3+=($!)

# Reverse audit generated XSL-FO with both oxixml and fop --validate-only --strict
(
  r=0
  "$OXI" lint --quiet "$D/doc.fo" 2>"$D/fo_lint.err" \
    && "$OXI" canon --algorithm exc-c14n --quiet "$D/doc.fo" 2>"$D/fo_c14n.err" | _sha256 >"$D/hash.fo" \
    && "$FOP" --validate-only --strict --no-progress -q "$D/doc.fo" 2>"$D/fo_val.err" || r=$?
  rec "10_closed_fo_audit" "$r"; exit "$r"
) & P3+=($!)

# Reverse audit FOP's SVG output through 3-way parallel FIFO into oxixml svg
{ r=0; "$OXI" svg --quiet -       >"$D/fop_svg.lint"  2>"$D/fop_svg.lint.err"  || r=$?; cat >/dev/null; rec "11_closed_svg_lint"  "$r"; exit "$r"; } < "$D/f_svg_lint"  & P3+=($!)
{ r=0; "$OXI" svg --quiet --stats >"$D/fop_svg.stats" 2>"$D/fop_svg.stats.err" || r=$?; cat >/dev/null; rec "12_closed_svg_stats" "$r"; exit "$r"; } < "$D/f_svg_stats" & P3+=($!)
{ r=0; "$OXI" svg --quiet --min - >"$D/fop_svg.min"   2>"$D/fop_svg.min.err"   || r=$?; cat >/dev/null; rec "13_closed_svg_min"   "$r"; exit "$r"; } < "$D/f_svg_min"   & P3+=($!)
(
  r=0
  "$FOP" -f "$D/doc.fo" --no-progress -q ${FONT_OPTS[@]+"${FONT_OPTS[@]}"} --svg - 2>"$D/fop_svg.err" \
    | tee "$D/f_svg_lint" "$D/f_svg_stats" "$D/f_svg_min" >/dev/null || r=$?
  rec "14_fop_svg_emit" "$r"; exit "$r"
) & P3+=($!)

# Other output formats in parallel: TXT, PostScript, AES-256 PDF, PDF/A-2b, PDF/UA-1.
# Other users of the computer can read passwords on a command line: these two are for show
( r=0; "$FOP" -f "$D/doc.fo" --no-progress -q ${FONT_OPTS[@]+"${FONT_OPTS[@]}"} --txt - >"$D/doc.txt" 2>"$D/fop_txt.err" || r=$?; rec "15_fop_txt" "$r"; exit "$r" ) & P3+=($!)
( r=0; "$FOP" -f "$D/doc.fo" --no-progress -q ${FONT_OPTS[@]+"${FONT_OPTS[@]}"} --ps "$D/doc.ps" 2>"$D/fop_ps.err" || r=$?; rec "16_fop_ps" "$r"; exit "$r" ) & P3+=($!)
(
  r=0
  "$FOP" -f "$D/doc.fo" --no-progress -q ${FONT_OPTS[@]+"${FONT_OPTS[@]}"} \
    --owner-password "owner-secret" --user-password "user-secret" \
    --encryption aes256 --noprint --nocopy --validate \
    --pdf "$D/doc.enc.pdf" 2>"$D/fop_enc.err" || r=$?
  rec "17_fop_aes256_pdf" "$r"; exit "$r"
) & P3+=($!)
(
  r=0
  "$FOP" -f "$D/doc.fo" --no-progress -q ${FONT_OPTS[@]+"${FONT_OPTS[@]}"} \
    --pdfa=2b --title "OxiXML + FOP Rust Audit Report" --validate \
    --pdf "$D/doc.pdfa2b.pdf" 2>"$D/fop_pdfa.err" || r=$?
  rec "18_fop_pdfa_2b" "$r"; exit "$r"
) & P3+=($!)
(
  r=0
  "$FOP" -f "$D/doc.fo" --no-progress -q ${FONT_OPTS[@]+"${FONT_OPTS[@]}"} \
    --pdf-ua --title "OxiXML + FOP Rust Audit Report" --validate \
    --pdf "$D/doc.pdfua.pdf" 2>"$D/fop_pdfua.err" || r=$?
  rec "19_fop_pdf_ua1" "$r"; exit "$r"
) & P3+=($!)

for p in "${P3[@]}"; do wait "$p" || true; done

# --- Optional artifact export ---
if [[ -n $KEEP_DIR ]]; then
  mkdir -p -- "$KEEP_DIR"
  for artifact in doc.pdf doc.enc.pdf doc.pdfa2b.pdf doc.pdfua.pdf doc.ps doc.fo doc.txt fop_svg.min audit.hdt fop.stats.json; do
    [[ -f "$D/$artifact" ]] && cp -- "$D/$artifact" "$KEEP_DIR/$artifact"
  done
fi

# ==============================================================================
# Summary Report
# ==============================================================================
FAIL=0
RCS=""
for f in "$D"/rc_*; do
  line=$(<"$f")
  RCS+="$line "
  [[ ${line#*=} != "0" ]] && FAIL=$(( FAIL + 1 ))
done

h_xml=$(tr -d ' \t\r\n' 2>/dev/null < "$D/hash.xml" || echo "-")
h_fo=$(tr -d ' \t\r\n' 2>/dev/null < "$D/hash.fo" || echo "-")
h_dir=$(tr -d ' \t\r\n' 2>/dev/null < "$D/hash.rdfc.dir" || echo "-")
h_hdt=$(tr -d ' \t\r\n' 2>/dev/null < "$D/hash.rdfc.hdt" || echo "-")
if [[ $(cat "$D/rc_06_oxi_rdfc_dir" "$D/rc_09_oxi_hdt_rdfc") != $'06_oxi_rdfc_dir=0\n09_oxi_hdt_rdfc=0' ]]; then
  rdf_proof="FAILED: a graph could not be canonicalized"
elif [[ $h_dir == "$h_hdt" ]]; then
  rdf_proof="MATCH (blank-node isomorphic) (${h_dir:0:24}...)"
else
  rdf_proof="MISMATCH"
  FAIL=$(( FAIL + 1 ))
fi

sz() { [[ -f $1 ]] && wc -c < "$1" | tr -d ' ' || echo 0; }

cat <<EOF
=== OxiXML + FOP Rust Closed-Loop Audit ===
versions         : $oxi_ver | $fop_ver
font_mode        : ${FONT_FAMILY} ($( (( ${#FONT_OPTS[@]} > 0 )) && echo "--no-system-fonts" || echo "system-fonts" ))
failed_stages    : $FAIL
stage_rcs        : $RCS
xml_excc14n_sha  : ${h_xml:0:24}...
fo_excc14n_sha   : ${h_fo:0:24}...
rdfc10_proof     : $rdf_proof
artifact_bytes   : pdf=$(sz "$D/doc.pdf")B  enc_aes256=$(sz "$D/doc.enc.pdf")B  pdfa2b=$(sz "$D/doc.pdfa2b.pdf")B  pdfua1=$(sz "$D/doc.pdfua.pdf")B  ps=$(sz "$D/doc.ps")B  svg_min=$(sz "$D/fop_svg.min")B
--- FOP JSON stats (--validate --render-verify) ---
$(cat "$D/fop.stats.json" 2>/dev/null || echo "(none)")
--- Closed-loop: fop --svg -> oxixml svg --stats (excerpt) ---
$(head -n 8 "$D/fop_svg.stats" 2>/dev/null || echo "(none)")
--- fop --txt extract (excerpt) ---
$(head -n 10 "$D/doc.txt" 2>/dev/null || echo "(none)")
EOF

if [[ -n $KEEP_DIR ]]; then
  printf 'saved_artifacts  : %s\n' "$KEEP_DIR"
fi

if (( FAIL > 0 )); then
  printf '\n--- error / diagnostic logs ---\n' >&2
  for f in "$D"/*.err "$D"/*.out "$D"/fop_svg.lint; do
    if [[ -s $f ]]; then
      printf '[%s]\n' "$(basename "$f")" >&2
      cat "$f" >&2
    fi
  done
  exit 1
fi