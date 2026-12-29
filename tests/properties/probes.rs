//! Documents in which properties show what the others have no opportunity for

/// Values for properties whose sample in the table of the specification does nothing in the
/// documents, or that have none there
pub const VALUES_OF: &[(&str, &[&str])] = &[
    ("azimuth", &["left"]),
    ("case-name", &["z"]),
    ("case-title", &["z"]),
    ("change-bar-class", &["z"]),
    ("character", &["z"]),
    ("color-profile-name", &["z"]),
    ("cue", &["url(a.wav)"]),
    ("cue-after", &["url(a.wav)"]),
    ("cue-before", &["url(a.wav)"]),
    ("elevation", &["above"]),
    ("external-destination", &["url(http://example.org/)"]),
    ("flow-map-name", &["z"]),
    ("flow-map-reference", &["f"]),
    ("flow-name", &["z"]),
    ("flow-name-reference", &["z"]),
    ("force-page-count", &["end-on-odd", "end-on-even"]),
    ("id", &["z"]),
    ("index-class", &["z"]),
    ("index-key", &["z"]),
    ("internal-destination", &["one"]),
    ("marker-class-name", &["z"]),
    ("master-name", &["z"]),
    ("master-reference", &["q"]),
    ("maximum-repeats", &["0"]),
    ("min-height", &["90pt"]),
    ("min-width", &["90pt"]),
    ("pause", &["1s"]),
    ("pause-after", &["1s"]),
    ("pause-before", &["1s"]),
    ("pitch", &["low"]),
    ("pitch-range", &["7"]),
    ("play-during", &["none"]),
    ("ref-id", &["one", "z"]),
    ("ref-index-key", &["z"]),
    ("region-name-reference", &["z"]),
    ("retrieve-class-name", &["z"]),
    ("richness", &["7"]),
    ("speak", &["none"]),
    ("speak-header", &["always"]),
    ("speak-numeral", &["digits"]),
    ("speak-punctuation", &["code"]),
    ("speech-rate", &["slow"]),
    ("src", &["url(data:image/gif;base64,AAAA)"]),
    ("stress", &["7"]),
    ("voice-family", &["male"]),
    ("volume", &["soft"]),
];

/// The name of a property, a value, and the content of a flow or of `fo:root`, in which ` @`
/// stands for the attribute
pub const PROBES: &[(&str, &str, &str)] = &[
    (
        "allowed-height-scale",
        "50%",
        r#"<fo:block><fo:external-graphic content-height="scale-to-fit" height="9pt" src="url(data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='30'%20height='20'/%3E)" @/></fo:block>"#,
    ),
    (
        "allowed-width-scale",
        "50%",
        r#"<fo:block><fo:external-graphic content-width="scale-to-fit" width="9pt" src="url(data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='30'%20height='20'/%3E)" @/></fo:block>"#,
    ),
    (
        "background-attachment",
        "fixed",
        r#"<fo:block background-image="url(data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='30'%20height='20'%3E%3Crect%20width='9'%20height='9'/%3E%3C/svg%3E)" @>x</fo:block>"#,
    ),
    (
        "background-image",
        "url(data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='30'%20height='20'%3E%3Crect%20width='9'%20height='9'/%3E%3C/svg%3E)",
        "<fo:block @>x</fo:block>",
    ),
    (
        "background-position",
        "7pt",
        r#"<fo:block background-image="url(data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='30'%20height='20'%3E%3Crect%20width='9'%20height='9'/%3E%3C/svg%3E)" @>x</fo:block>"#,
    ),
    (
        "background-position-horizontal",
        "7pt",
        r#"<fo:block background-image="url(data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='30'%20height='20'%3E%3Crect%20width='9'%20height='9'/%3E%3C/svg%3E)" @>x</fo:block>"#,
    ),
    (
        "background-position-vertical",
        "7pt",
        r#"<fo:block background-image="url(data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='30'%20height='20'%3E%3Crect%20width='9'%20height='9'/%3E%3C/svg%3E)" @>x</fo:block>"#,
    ),
    (
        "background-repeat",
        "no-repeat",
        r#"<fo:block background-image="url(data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='30'%20height='20'%3E%3Crect%20width='9'%20height='9'/%3E%3C/svg%3E)" @>x</fo:block>"#,
    ),
    (
        "blank-or-not-blank",
        "blank",
        r#"<fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master><fo:simple-page-master master-name="q" page-width="9in"><fo:region-body/></fo:simple-page-master><fo:page-sequence-master master-name="s"><fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="q" @/><fo:conditional-page-master-reference master-reference="p"/></fo:repeatable-page-master-alternatives></fo:page-sequence-master></fo:layout-master-set><fo:page-sequence master-reference="s" force-page-count="even"><fo:flow flow-name="xsl-region-body"><fo:block>x</fo:block></fo:flow></fo:page-sequence>"#,
    ),
    (
        "border-after-precedence",
        "9",
        r#"<fo:table border-collapse="collapse-with-precedence"><fo:table-body><fo:table-row border-after-style="solid" border-after-color="red" @><fo:table-cell border-after-style="solid"><fo:block>x</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
    ),
    (
        "border-before-precedence",
        "9",
        r#"<fo:table border-collapse="collapse-with-precedence"><fo:table-body><fo:table-row border-before-style="solid" border-before-color="red" @><fo:table-cell border-before-style="solid"><fo:block>x</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
    ),
    (
        "border-end-precedence",
        "9",
        r#"<fo:table border-collapse="collapse-with-precedence"><fo:table-body><fo:table-row border-end-style="solid" border-end-color="red" @><fo:table-cell border-end-style="solid"><fo:block>x</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
    ),
    (
        "border-start-precedence",
        "9",
        r#"<fo:table border-collapse="collapse-with-precedence"><fo:table-body><fo:table-row border-start-style="solid" border-start-color="red" @><fo:table-cell border-start-style="solid"><fo:block>x</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
    ),
    (
        "bottom",
        "7pt",
        r#"<fo:block-container absolute-position="absolute" @><fo:block>x</fo:block></fo:block-container>"#,
    ),
    (
        "clear",
        "both",
        r#"<fo:float float="start"><fo:block-container width="20pt" height="30pt"><fo:block>f</fo:block></fo:block-container></fo:float><fo:block @>x</fo:block>"#,
    ),
    (
        "clip",
        "rect(1pt 2pt 3pt 4pt)",
        r#"<fo:block-container overflow="hidden" @><fo:block>x</fo:block></fo:block-container>"#,
    ),
    (
        "country",
        "GB",
        r#"<fo:block language="en" @>x</fo:block>"#,
    ),
    (
        "font-stretch",
        "condensed",
        r#"<fo:block font-family="Probe" @>x</fo:block>"#,
    ),
    (
        "hyphenate",
        "true",
        r#"<fo:block-container width="50pt"><fo:block language="en" @>characteristically</fo:block></fo:block-container>"#,
    ),
    (
        "hyphenation-character",
        "~",
        r#"<fo:block-container width="50pt"><fo:block language="en" hyphenate="true" @>characteristically</fo:block></fo:block-container>"#,
    ),
    (
        "hyphenation-keep",
        "page",
        r#"<fo:block-container width="50pt"><fo:block language="en" hyphenate="true" space-before.conditionality="retain" space-before="58pt" orphans="1" widows="1" @>a b c d e f g h i characteristically</fo:block></fo:block-container>"#,
    ),
    (
        "hyphenation-ladder-count",
        "1",
        r#"<fo:block-container width="66pt"><fo:block font="10pt Courier" language="de" hyphenate="true" @>Eisenbahn in Eisenbahn um Eisenbahn um Eisenbahn</fo:block></fo:block-container>"#,
    ),
    (
        "hyphenation-push-character-count",
        "7",
        r#"<fo:block-container width="50pt"><fo:block language="en" hyphenate="true" @>hyphenation</fo:block></fo:block-container>"#,
    ),
    (
        "hyphenation-remain-character-count",
        "7",
        r#"<fo:block-container width="50pt"><fo:block language="en" hyphenate="true" @>hyphenation</fo:block></fo:block-container>"#,
    ),
    (
        "intrusion-displace",
        "block",
        r#"<fo:block><fo:float float="start"><fo:block-container width="20pt" height="30pt"><fo:block>f</fo:block></fo:block-container></fo:float>x</fo:block><fo:block border="1pt solid black" @>x</fo:block>"#,
    ),
    (
        "letter-value",
        "traditional",
        r#"<fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="p" format="&#x3B1;" initial-page-number="7" @><fo:flow flow-name="xsl-region-body"><fo:block><fo:page-number/></fo:block></fo:flow></fo:page-sequence>"#,
    ),
    (
        "line-height-shift-adjustment",
        "disregard-shifts",
        r#"<fo:block @>x<fo:inline baseline-shift="9pt">y</fo:inline></fo:block><fo:block>z</fo:block>"#,
    ),
    (
        "linefeed-treatment",
        "treat-as-zero-width-space",
        "<fo:block @>x&#10;y</fo:block>",
    ),
    (
        "odd-or-even",
        "even",
        r#"<fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master><fo:simple-page-master master-name="q" page-width="9in"><fo:region-body/></fo:simple-page-master><fo:page-sequence-master master-name="s"><fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="q" @/><fo:conditional-page-master-reference master-reference="p"/></fo:repeatable-page-master-alternatives></fo:page-sequence-master></fo:layout-master-set><fo:page-sequence master-reference="s"><fo:flow flow-name="xsl-region-body"><fo:block>x</fo:block></fo:flow></fo:page-sequence>"#,
    ),
    (
        "page-citation-strategy",
        "non-blank",
        r#"<fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence id="s" master-reference="p" force-page-count="even"><fo:flow flow-name="xsl-region-body"><fo:block><fo:page-number-citation-last ref-id="s" @/></fo:block></fo:flow></fo:page-sequence>"#,
    ),
    (
        "page-position",
        "first",
        r#"<fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master><fo:simple-page-master master-name="q" page-width="9in"><fo:region-body/></fo:simple-page-master><fo:page-sequence-master master-name="s"><fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="q" @/><fo:conditional-page-master-reference master-reference="p"/></fo:repeatable-page-master-alternatives></fo:page-sequence-master></fo:layout-master-set><fo:page-sequence master-reference="s"><fo:flow flow-name="xsl-region-body"><fo:block>x</fo:block><fo:block break-before="page">y</fo:block></fo:flow></fo:page-sequence>"#,
    ),
    (
        "relative-position",
        "relative",
        r#"<fo:block top="3pt" @>x</fo:block>"#,
    ),
    (
        "retrieve-boundary",
        "document",
        r#"<fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body margin="1in"/><fo:region-before extent="1in"/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body"><fo:block><fo:marker marker-class-name="m">mark</fo:marker>x</fo:block></fo:flow></fo:page-sequence><fo:page-sequence master-reference="p"><fo:static-content flow-name="xsl-region-before"><fo:block>h<fo:retrieve-marker retrieve-class-name="m" @/></fo:block></fo:static-content><fo:flow flow-name="xsl-region-body"><fo:block>x</fo:block></fo:flow></fo:page-sequence>"#,
    ),
    (
        "retrieve-boundary-within-table",
        "page",
        r#"<fo:table><fo:table-header><fo:table-cell><fo:block>h<fo:retrieve-table-marker retrieve-class-name="m" retrieve-position-within-table="first-including-carryover" @/></fo:block></fo:table-cell></fo:table-header><fo:table-body><fo:table-row><fo:marker marker-class-name="m">mark</fo:marker><fo:table-cell><fo:block>x</fo:block></fo:table-cell></fo:table-row><fo:table-row break-before="page"><fo:table-cell><fo:block>y</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
    ),
    (
        "right",
        "7pt",
        r#"<fo:block-container absolute-position="absolute" width="20pt" @><fo:block>x</fo:block></fo:block-container>"#,
    ),
    (
        "script",
        "Latn",
        r#"<fo:block language="sr" @>x</fo:block>"#,
    ),
    (
        "size",
        "300pt 200pt",
        r#"<fo:layout-master-set><fo:simple-page-master master-name="p" @><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body"><fo:block>x</fo:block></fo:flow></fo:page-sequence>"#,
    ),
    (
        "suppress-at-line-break",
        "suppress",
        r#"<fo:block-container width="20pt"><fo:block border-start-style="solid">aaa<fo:character character="-" border="1pt solid black" @/>bbb</fo:block></fo:block-container>"#,
    ),
    (
        "table-layout",
        "fixed",
        r#"<fo:table width="100%" @><fo:table-body><fo:table-row><fo:table-cell><fo:block>x</fo:block></fo:table-cell><fo:table-cell><fo:block>a longer text</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
    ),
    (
        "treat-as-word-space",
        "true",
        r#"<fo:block word-spacing="9pt">a<fo:character character="b" @/>c</fo:block>"#,
    ),
    (
        "z-index",
        "5",
        r#"<fo:block-container absolute-position="absolute" background-color="red" @><fo:block>x</fo:block></fo:block-container><fo:block-container absolute-position="absolute"><fo:block>y</fo:block></fo:block-container>"#,
    ),
];

const INTERACTION: &str = "none: a page has no interaction";

/// Why properties and objects do nothing, and no warning says so
pub const NO_EFFECT_MEANT: &[(&[&str], &str)] = &[
    (
        &[
            "active-state",
            "auto-restore",
            "case-name",
            "case-title",
            "switch-to",
            "fo:multi-property-set",
        ],
        INTERACTION,
    ),
    (
        &["index-class", "index-key"],
        "none, like the objects for indexes",
    ),
    (
        &["change-bar-class", "fo:change-bar-end"],
        "none, like `fo:change-bar-begin`",
    ),
    (&["flow-map-reference"], "none, like `fo:flow-map`"),
    (
        &["font-selection-strategy"],
        "none: a font is always chosen for each character",
    ),
    (
        &["content-type"],
        "none: the type of a picture is seen from its content",
    ),
    (
        &["glyph-orientation-vertical"],
        "none, because lines are always horizontal",
    ),
];
