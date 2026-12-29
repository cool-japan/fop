//! Compares the field that every property sets with its definition
//!
//! `property_table_tests` shows that a property has an effect. Here it has to be
//! the right one: the value of the attribute in the field of that name, and no
//! other change. Margins, spaces and indents of a region correspond to each other
//! (XSL-FO 1.1 sections 5.3.1 and 5.3.2), so there it is both of them.

use super::property_table_tests::{
    difference, is_kept_elsewhere, requirement, style, subject, table,
};
use super::*;
use fop_types::{Color, Length};
use oxixml_fo::FoElement;

const RED: Color = Color::RED;

fn length(points: f64) -> Length {
    Length::from_pt(points)
}

fn pt(points: f64) -> LengthPercent {
    LengthPercent::fixed(length(points))
}

fn auto_length(points: f64) -> AutoLength {
    AutoLength::Length(pt(points))
}

/// XSL-FO 1.1 section 5.11: a length stands for all three components.
fn range(points: f64) -> LengthRange {
    LengthRange {
        minimum: auto_length(points),
        optimum: auto_length(points),
        maximum: auto_length(points),
    }
}

/// The same for a space, whose other components keep their initial values
fn space(points: f64) -> Space {
    Space {
        minimum: pt(points),
        optimum: pt(points),
        maximum: pt(points),
        ..Space::default()
    }
}

fn always() -> Keep {
    Keep {
        within_line: KeepStrength::Always,
        within_column: KeepStrength::Always,
        within_page: KeepStrength::Always,
    }
}

/// Defines what the sample value of a property in `xsl11-properties.tsv` changes.
macro_rules! fields {
    ($($name:literal => { $($group:ident . $($field:ident).+ = $value:expr;)+ })+) => {
        const NAMES: &[&str] = &[$($name),+];

        /// Makes the change to a style without the property.
        fn change(name: &str, style: &mut ComputedStyle) {
            match name {
                $($name => {
                    $(Arc::make_mut(&mut style.$group).$($field).+ = $value;)+
                })+
                _ => panic!("test: {name} is not in the list"),
            }
        }
    };
}

fields! {
    "absolute-position" => { position.absolute = AbsolutePosition::Fixed; }
    "alignment-adjust" => { inline.alignment_adjust = AlignmentAdjust::Length(pt(7.0)); }
    "alignment-baseline" => { inline.alignment_baseline = AlignmentBaseline::Middle; }
    "allowed-height-scale" => { miscellaneous.allowed_height_scale = [50.0].into(); }
    "allowed-width-scale" => { miscellaneous.allowed_width_scale = [50.0].into(); }
    "auto-restore" => { miscellaneous.auto_restore = true; }
    "background" => { background.color = RED; }
    "background-attachment" => { background.attachment = BackgroundAttachment::Fixed; }
    "background-color" => { background.color = RED; }
    "background-image" => { background.image = BackgroundImage::Uri("a.png".into()); }
    "background-position" => { background.position_horizontal = pt(7.0); background.position_vertical = LengthPercent::new(Length::ZERO, 50.0, PercentBase::PaddingRectangle); }
    "background-position-horizontal" => { background.position_horizontal = pt(7.0); }
    "background-position-vertical" => { background.position_vertical = pt(7.0); }
    "background-repeat" => { background.repeat = BackgroundRepeat::NoRepeat; }
    "baseline-shift" => { inline.baseline_shift = BaselineShift::Super; }
    "block-progression-dimension" => { dimensions.block_progression = range(70.0); }
    "border" => { border.sides.before.style = BorderStyle::Solid; border.sides.before.width.length = pt(7.0); border.sides.before.color = RED; border.sides.after.style = BorderStyle::Solid; border.sides.after.width.length = pt(7.0); border.sides.after.color = RED; border.sides.start.style = BorderStyle::Solid; border.sides.start.width.length = pt(7.0); border.sides.start.color = RED; border.sides.end.style = BorderStyle::Solid; border.sides.end.width.length = pt(7.0); border.sides.end.color = RED; }
    "border-after-color" => { border.sides.after.color = RED; }
    "border-after-precedence" => { border.sides.after.precedence = BorderPrecedence::Value(9); }
    "border-after-style" => { border.sides.after.style = BorderStyle::Solid; border.sides.after.width.length = pt(1.0); }
    "border-after-width" => { border.sides.after.width.length = pt(7.0); }
    "border-before-color" => { border.sides.before.color = RED; }
    "border-before-precedence" => { border.sides.before.precedence = BorderPrecedence::Value(9); }
    "border-before-style" => { border.sides.before.style = BorderStyle::Solid; border.sides.before.width.length = pt(1.0); }
    "border-before-width" => { border.sides.before.width.length = pt(7.0); }
    "border-bottom" => { border.sides.after.style = BorderStyle::Solid; border.sides.after.width.length = pt(7.0); border.sides.after.color = RED; }
    "border-bottom-color" => { border.sides.after.color = RED; }
    "border-bottom-style" => { border.sides.after.style = BorderStyle::Solid; border.sides.after.width.length = pt(1.0); }
    "border-bottom-width" => { border.sides.after.width.length = pt(7.0); }
    "border-collapse" => { stacking.border_collapse = BorderCollapse::Separate; }
    "border-color" => { border.sides.before.color = RED; border.sides.after.color = RED; border.sides.start.color = RED; border.sides.end.color = RED; }
    "border-end-color" => { border.sides.end.color = RED; }
    "border-end-precedence" => { border.sides.end.precedence = BorderPrecedence::Value(9); }
    "border-end-style" => { border.sides.end.style = BorderStyle::Solid; border.sides.end.width.length = pt(1.0); }
    "border-end-width" => { border.sides.end.width.length = pt(7.0); }
    "border-left" => { border.sides.start.style = BorderStyle::Solid; border.sides.start.width.length = pt(7.0); border.sides.start.color = RED; }
    "border-left-color" => { border.sides.start.color = RED; }
    "border-left-style" => { border.sides.start.style = BorderStyle::Solid; border.sides.start.width.length = pt(1.0); }
    "border-left-width" => { border.sides.start.width.length = pt(7.0); }
    "border-right" => { border.sides.end.style = BorderStyle::Solid; border.sides.end.width.length = pt(7.0); border.sides.end.color = RED; }
    "border-right-color" => { border.sides.end.color = RED; }
    "border-right-style" => { border.sides.end.style = BorderStyle::Solid; border.sides.end.width.length = pt(1.0); }
    "border-right-width" => { border.sides.end.width.length = pt(7.0); }
    "border-separation" => { stacking.border_separation_block = length(7.0); stacking.border_separation_inline = length(7.0); }
    "border-spacing" => { stacking.border_separation_block = length(7.0); stacking.border_separation_inline = length(7.0); }
    "border-start-color" => { border.sides.start.color = RED; }
    "border-start-precedence" => { border.sides.start.precedence = BorderPrecedence::Value(9); }
    "border-start-style" => { border.sides.start.style = BorderStyle::Solid; border.sides.start.width.length = pt(1.0); }
    "border-start-width" => { border.sides.start.width.length = pt(7.0); }
    "border-style" => { border.sides.before.style = BorderStyle::Solid; border.sides.before.width.length = pt(1.0); border.sides.after.style = BorderStyle::Solid; border.sides.after.width.length = pt(1.0); border.sides.start.style = BorderStyle::Solid; border.sides.start.width.length = pt(1.0); border.sides.end.style = BorderStyle::Solid; border.sides.end.width.length = pt(1.0); }
    "border-top" => { border.sides.before.style = BorderStyle::Solid; border.sides.before.width.length = pt(7.0); border.sides.before.color = RED; }
    "border-top-color" => { border.sides.before.color = RED; }
    "border-top-style" => { border.sides.before.style = BorderStyle::Solid; border.sides.before.width.length = pt(1.0); }
    "border-top-width" => { border.sides.before.width.length = pt(7.0); }
    "border-width" => { border.sides.before.width.length = pt(7.0); border.sides.after.width.length = pt(7.0); border.sides.start.width.length = pt(7.0); border.sides.end.width.length = pt(7.0); }
    "bottom" => { position.bottom = auto_length(7.0); }
    "break-after" => { breaks.after = Break::OddPage; }
    "break-before" => { breaks.before = Break::OddPage; }
    "caption-side" => { stacking.caption_side = CaptionSide::Right; }
    "change-bar-color" => { miscellaneous.change_bar_color = RED; }
    "change-bar-offset" => { miscellaneous.change_bar_offset = length(7.0); }
    "change-bar-placement" => { miscellaneous.change_bar_placement = ChangeBarPlacement::Alternate; }
    "change-bar-style" => { miscellaneous.change_bar_style = BorderStyle::Solid; }
    "change-bar-width" => { miscellaneous.change_bar_width = length(7.0); }
    "clear" => { position.clear = Clear::Both; }
    "clip" => { dimensions.clip = Some(ClipRect { top: auto_length(1.0), right: auto_length(2.0), bottom: auto_length(3.0), left: auto_length(4.0) }); }
    "color" => { text.color = RED; }
    "column-count" => { page.column_count = 2; }
    "column-gap" => { page.column_gap = pt(7.0); }
    "column-number" => { table.column_number = 3; }
    "column-width" => { table.column_width = ColumnWidth::Given { fixed: pt(70.0), share: 0.0 }; }
    "content-height" => { graphic.content_height = ContentSize::ScaleUpToFit; }
    "content-type" => { graphic.content_type = Some("image/png".into()); }
    "content-width" => { graphic.content_width = ContentSize::ScaleUpToFit; }
    "country" => { language.country = Some("JP".into()); }
    "destination-placement-offset" => { semantics.destination_placement_offset = length(7.0); }
    "direction" => { language.direction = Direction::Rtl; }
    "display-align" => { stacking.display_align = DisplayAlign::Center; }
    "dominant-baseline" => { inline.dominant_baseline = DominantBaseline::TextBeforeEdge; }
    "empty-cells" => { stacking.show_empty_cells = false; }
    "end-indent" => { stacking.end_indent = pt(7.0); margin.right = auto_length(7.0); }
    "ends-row" => { table.ends_row = true; }
    "extent" => { page.extent = pt(70.0); }
    "float" => { position.float = Float::Start; }
    "font" => { font.family = [FontFamily::Generic(GenericFamily::Monospace)].into(); font.size = length(7.0); font.style = FontStyle::Italic; }
    "font-family" => { font.family = [FontFamily::Generic(GenericFamily::Monospace)].into(); }
    "font-selection-strategy" => { font.selection_strategy = FontSelectionStrategy::CharacterByCharacter; }
    "font-size" => { font.size = length(7.0); }
    "font-size-adjust" => { font.size_adjust = Some(0.5); }
    "font-stretch" => { font.stretch = FontStretch::Condensed; }
    "font-style" => { font.style = FontStyle::Italic; }
    "font-variant" => { font.variant = FontVariant::SmallCaps; }
    "font-weight" => { font.weight = 700; }
    "force-page-count" => { page.force_page_count = ForcePageCount::NoForce; }
    "format" => { page.format = "i".into(); }
    "glyph-orientation-horizontal" => { language.glyph_orientation_horizontal = 90.0; }
    "glyph-orientation-vertical" => { language.glyph_orientation_vertical = Some(90.0); }
    "grouping-separator" => { page.grouping_separator = Some(','); }
    "grouping-size" => { page.grouping_size = Some(3); }
    "height" => { dimensions.block_progression = range(70.0); }
    "hyphenate" => { language.hyphenate = true; }
    "hyphenation-character" => { language.hyphenation_character = Some('~'); }
    "hyphenation-keep" => { language.hyphenation_keep = HyphenationKeep::Page; }
    "hyphenation-ladder-count" => { language.hyphenation_ladder_count = Some(3); }
    "hyphenation-push-character-count" => { language.hyphenation_push_character_count = 3; }
    "hyphenation-remain-character-count" => { language.hyphenation_remain_character_count = 3; }
    "indicate-destination" => { semantics.indicate_destination = true; }
    "initial-page-number" => { page.initial_page_number = InitialPageNumber::Number(5); }
    "inline-progression-dimension" => { dimensions.inline_progression = range(70.0); }
    "intrinsic-scale-value" => { miscellaneous.intrinsic_scale_value = 50.0; }
    "intrusion-displace" => { stacking.intrusion_displace = IntrusionDisplace::Block; }
    "keep-together" => { stacking.keep_together = always(); }
    "keep-with-next" => { breaks.keep_with_next = always(); }
    "keep-with-previous" => { breaks.keep_with_previous = always(); }
    "language" => { language.language = Some("ja".into()); }
    "last-line-end-indent" => { text.last_line_end_indent = pt(7.0); }
    "leader-alignment" => { leader.alignment = LeaderAlignment::Page; }
    "leader-length" => { leader.length = range(70.0); }
    "leader-pattern" => { leader.pattern = LeaderPattern::UseContent; }
    "leader-pattern-width" => { leader.pattern_width = auto_length(7.0); }
    "left" => { position.left = auto_length(7.0); }
    "letter-spacing" => { text.letter_spacing = Spacing::Space(space(1.0)); }
    "letter-value" => { page.letter_value = LetterValue::Traditional; }
    "line-height" => { text.line_height = LineHeight::Factor(2.0); }
    "line-height-shift-adjustment" => { text.line_height_shift_adjustment = LineHeightShiftAdjustment::DisregardShifts; }
    "line-stacking-strategy" => { text.line_stacking_strategy = LineStackingStrategy::FontHeight; }
    "linefeed-treatment" => { text.linefeed_treatment = LinefeedTreatment::TreatAsZeroWidthSpace; }
    "margin" => { margin.top = auto_length(7.0); margin.space_before = Space { conditionality: Conditionality::Retain, ..space(7.0) }; margin.right = auto_length(7.0); stacking.end_indent = pt(7.0); margin.bottom = auto_length(7.0); margin.space_after = Space { conditionality: Conditionality::Retain, ..space(7.0) }; margin.left = auto_length(7.0); stacking.start_indent = pt(7.0); }
    "margin-bottom" => { margin.bottom = auto_length(7.0); margin.space_after = Space { conditionality: Conditionality::Retain, ..space(7.0) }; }
    "margin-left" => { margin.left = auto_length(7.0); stacking.start_indent = pt(7.0); }
    "margin-right" => { margin.right = auto_length(7.0); stacking.end_indent = pt(7.0); }
    "margin-top" => { margin.top = auto_length(7.0); margin.space_before = Space { conditionality: Conditionality::Retain, ..space(7.0) }; }
    "max-height" => { dimensions.block_progression.maximum = auto_length(70.0); }
    "max-width" => { dimensions.inline_progression.maximum = auto_length(70.0); }
    "media-usage" => { page.media_usage = MediaUsage::Unbounded; }
    "merge-pages-across-index-key-references" => { miscellaneous.merge_pages_across_index_key_references = Merge::LeaveSeparate; }
    "merge-ranges-across-index-key-references" => { miscellaneous.merge_ranges_across_index_key_references = Merge::LeaveSeparate; }
    "merge-sequential-page-numbers" => { miscellaneous.merge_sequential_page_numbers = Merge::LeaveSeparate; }
    "min-height" => { dimensions.block_progression.minimum = auto_length(7.0); }
    "min-width" => { dimensions.inline_progression.minimum = auto_length(7.0); }
    "number-columns-repeated" => { table.number_columns_repeated = 2; }
    "number-columns-spanned" => { table.number_columns_spanned = 2; }
    "number-rows-spanned" => { table.number_rows_spanned = 2; }
    "orphans" => { stacking.orphans = 5; }
    "overflow" => { dimensions.overflow = Overflow::Hidden; }
    "padding" => { border.padding.before.length = pt(7.0); border.padding.after.length = pt(7.0); border.padding.start.length = pt(7.0); border.padding.end.length = pt(7.0); }
    "padding-after" => { border.padding.after.length = pt(7.0); }
    "padding-before" => { border.padding.before.length = pt(7.0); }
    "padding-bottom" => { border.padding.after.length = pt(7.0); }
    "padding-end" => { border.padding.end.length = pt(7.0); }
    "padding-left" => { border.padding.start.length = pt(7.0); }
    "padding-right" => { border.padding.end.length = pt(7.0); }
    "padding-start" => { border.padding.start.length = pt(7.0); }
    "padding-top" => { border.padding.before.length = pt(7.0); }
    "page-break-after" => { breaks.after = Break::Page; }
    "page-break-before" => { breaks.before = Break::Page; }
    "page-break-inside" => { stacking.keep_together = always(); }
    "page-citation-strategy" => { page.citation_strategy = PageCitationStrategy::NonBlank; }
    "page-height" => { page.height = PageSize::Length(length(700.0)); }
    "page-number-treatment" => { miscellaneous.page_number_treatment = PageNumberTreatment::Link; }
    "page-width" => { page.width = PageSize::Length(length(700.0)); }
    "position" => { position.absolute = AbsolutePosition::Absolute; }
    "precedence" => { page.precedence = true; }
    "provisional-distance-between-starts" => { stacking.provisional_distance_between_starts = pt(70.0); }
    "provisional-label-separation" => { stacking.provisional_label_separation = pt(7.0); }
    "reference-orientation" => { dimensions.reference_orientation = 90; }
    "relative-align" => { stacking.relative_align = RelativeAlign::Baseline; }
    "relative-position" => { position.relative = RelativePosition::Relative; }
    "rendering-intent" => { semantics.rendering_intent = RenderingIntent::AbsoluteColorimetric; }
    "right" => { position.right = auto_length(7.0); }
    "role" => { semantics.role = Some("note".into()); }
    "rule-style" => { leader.rule_style = RuleStyle::Ridge; }
    "rule-thickness" => { leader.rule_thickness = length(7.0); }
    "scale-option" => { miscellaneous.scale_option = ScaleOption::Height; }
    "scaling" => { graphic.scaling = Scaling::NonUniform; }
    "scaling-method" => { graphic.scaling_method = ScalingMethod::ResampleAnyMethod; }
    "score-spaces" => { text.score_spaces = false; }
    "script" => { language.script = Some("Jpan".into()); }
    "show-destination" => { semantics.show_destination = ShowDestination::New; }
    "size" => { page.width = PageSize::Length(length(700.0)); page.height = PageSize::Length(length(500.0)); }
    "source-document" => { semantics.source_document = Some("a.xml".into()); }
    "space-after" => { margin.space_after = space(7.0); margin.bottom = auto_length(7.0); }
    "space-before" => { margin.space_before = space(7.0); margin.top = auto_length(7.0); }
    "space-end" => { margin.space_end = space(7.0); }
    "space-start" => { margin.space_start = space(7.0); }
    "span" => { breaks.span = Span::All; }
    "start-indent" => { stacking.start_indent = pt(7.0); margin.left = auto_length(7.0); }
    "starts-row" => { table.starts_row = true; }
    "suppress-at-line-break" => { inline.suppress_at_line_break = SuppressAtLineBreak::Retain; }
    "table-layout" => { table.layout = TableLayout::Fixed; }
    "table-omit-footer-at-break" => { table.omit_footer_at_break = true; }
    "table-omit-header-at-break" => { table.omit_header_at_break = true; }
    "target-presentation-context" => { semantics.target_presentation_context = Some("a.xml".into()); }
    "target-processing-context" => { semantics.target_processing_context = Some("a.xml".into()); }
    "target-stylesheet" => { semantics.target_stylesheet = Some("a.xsl".into()); }
    "text-align" => { text.align = TextAlign::Center; }
    "text-align-last" => { text.align_last = TextAlignLast::Center; }
    "text-altitude" => { inline.text_altitude = Some(length(7.0)); }
    "text-decoration" => { text.decoration.underline = Some(Color::BLACK); }
    "text-depth" => { inline.text_depth = Some(length(7.0)); }
    "text-indent" => { text.indent = pt(7.0); }
    "text-shadow" => { inline.text_shadow = vec![TextShadow { color: Some(RED), horizontal: length(1.0), vertical: length(1.0), blur: Length::ZERO }]; }
    "text-transform" => { text.transform = TextTransform::Lowercase; }
    "top" => { position.top = auto_length(7.0); }
    "treat-as-word-space" => { inline.treat_as_word_space = TreatAsWordSpace::False; }
    "unicode-bidi" => { inline.unicode_bidi = UnicodeBidi::BidiOverride; }
    "vertical-align" => { inline.baseline_shift = BaselineShift::Super; inline.alignment_baseline = AlignmentBaseline::Baseline; }
    "visibility" => { stacking.visibility = Visibility::Hidden; }
    "white-space" => { text.linefeed_treatment = LinefeedTreatment::Preserve; text.white_space_collapse = false; text.white_space_treatment = WhiteSpaceTreatment::Preserve; text.wrap = false; }
    "white-space-collapse" => { text.white_space_collapse = false; }
    "white-space-treatment" => { text.white_space_treatment = WhiteSpaceTreatment::IgnoreIfAfterLinefeed; }
    "widows" => { stacking.widows = 5; }
    "width" => { dimensions.inline_progression = range(70.0); }
    "word-spacing" => { text.word_spacing = Spacing::Space(space(1.0)); }
    "wrap-option" => { text.wrap = false; }
    "writing-mode" => { language.writing_mode = WritingMode::RlTb; }
    "xml:lang" => { language.language = Some("ja".into()); language.tag = Some("ja".into()); }
    "z-index" => { position.z_index = Some(5); }
}

#[test]
fn every_property_sets_its_own_field() {
    let mut names: Vec<&str> = Vec::new();
    let mut failures = Vec::new();
    for row in table() {
        let Some(sample) = row.sample.filter(|_| !is_kept_elsewhere(row.name)) else {
            continue;
        };
        names.push(row.name);
        let element = subject(&row);
        let plain: Vec<_> = requirement(row.name).into_iter().collect();
        let mut set = plain.clone();
        set.push((row.name, sample));
        let mut expected = (*style(&[(FoElement::Root, &[]), (element, &plain)])).clone();
        change(row.name, &mut expected);
        let found = style(&[(FoElement::Root, &[]), (element, &set)]);
        if *found != expected {
            let difference = difference(&found, &expected);
            failures.push(format!(
                "{}={sample} on {element:?}: {difference:?}",
                row.name
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    names.sort_unstable();
    assert_eq!(names, NAMES);
}
