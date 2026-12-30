//! Rules about content streams and what they use (part 1, 6.2 and 6.4; parts 2 and 3, 6.2)

use std::collections::BTreeSet;

use super::fonts::FontUse;
use super::{operand_count, Checker, Rule, BLEND_MODES, FILTERS, MAX_DEPTH};
use crate::pdf::document::object::{PdfDict, PdfValue};
use crate::pdf::document::parse::{ContentItem, SyntaxReader};
use crate::pdf::validator::file::Stream;

/// The part of the graphics state that text needs
#[derive(Clone, Copy, Default)]
struct State<'a> {
    font: Option<&'a PdfDict>,
    /// The mode in which text is painted; 3 is invisible.
    mode: i64,
}

impl<'a> Checker<'a> {
    pub(super) fn check_form_content(
        &mut self,
        form: &'a Stream,
        resources: Option<&'a PdfDict>,
        what: &str,
    ) {
        let resources = self.file.dict(&form.dict, "Resources").or(resources);
        let Some(resources) = resources else {
            return;
        };
        let key = (std::ptr::from_ref(form), std::ptr::from_ref(resources));
        if let Some(is_transparent) = self.seen.get(&key) {
            self.is_transparent |= is_transparent;
            return;
        }
        if self.depth >= MAX_DEPTH {
            return;
        }
        // A form in itself finds this.
        self.seen.insert(key, false);
        if let Ok(Some(content)) = self.file.decode(form) {
            let around = std::mem::replace(&mut self.is_transparent, false);
            self.depth += 1;
            self.check_content(&content, resources, what);
            self.depth -= 1;
            self.seen.insert(key, self.is_transparent);
            self.is_transparent |= around;
        }
    }

    pub(super) fn check_content(&mut self, content: &[u8], resources: &'a PdfDict, what: &str) {
        let mut reader = SyntaxReader::new(content, 0);
        let mut operands: Vec<PdfValue> = Vec::new();
        let mut states = vec![State::default()];
        let mut deepest = 0;
        // Errors of the syntax were reported before.
        while let Ok(Some(item)) = reader.content_item() {
            let operator = match item {
                ContentItem::Operand(operand) => {
                    operands.push(operand);
                    continue;
                }
                ContentItem::Operator(operator) => operator,
            };
            let used = std::mem::take(&mut operands);
            for operand in &used {
                self.check_limits(operand, what);
            }
            if operand_count(&operator).is_err() {
                let message = format!("{what} has the operator {operator}");
                self.found.add(Rule::Operator, message);
            }
            match operator.as_str() {
                "q" => {
                    states.push(states.last().copied().unwrap_or_default());
                    deepest = deepest.max(states.len() - 1);
                }
                "Q" if states.len() > 1 => {
                    states.pop();
                }
                _ => {
                    if let Some(state) = states.last_mut() {
                        self.check_operator(&operator, &used, state, resources, what);
                    }
                }
            }
        }
        if reader.odd_strings() > 0 {
            let message = format!("{what} has a string with an odd number of hexadecimal digits");
            self.found.add(Rule::HexString, message);
        }
        if deepest > 28 {
            let message = format!("{what} nests {deepest} graphics states");
            self.found.add(Rule::NestedStates, message);
        }
    }

    fn resource(
        &self,
        resources: &'a PdfDict,
        category: &str,
        name: Option<&PdfValue>,
    ) -> Option<&'a PdfValue> {
        let category = self.file.dict(resources, category)?;
        category.get(name?.as_name()?)
    }

    fn check_operator(
        &mut self,
        operator: &str,
        used: &[PdfValue],
        state: &mut State<'a>,
        resources: &'a PdfDict,
        what: &str,
    ) {
        let file = self.file;
        let first = used.first();
        match operator {
            "Tf" => {
                let font = self.resource(resources, "Font", first);
                state.font = font.and_then(|font| file.resolve(font)?.as_dict());
            }
            "Tr" => state.mode = first.and_then(PdfValue::as_integer).unwrap_or(0),
            "Tj" | "'" | "\"" => self.show(used.last(), state),
            "TJ" => {
                let parts = first.and_then(PdfValue::as_array).unwrap_or_default();
                parts.iter().for_each(|part| self.show(Some(part), state));
            }
            "g" | "G" => self.check_device("DeviceGray", what),
            "rg" | "RG" => self.check_device("DeviceRGB", what),
            "k" | "K" => self.check_device("DeviceCMYK", what),
            "cs" | "CS" => {
                if let Some(space) = first {
                    self.check_named_space(space, resources, what);
                }
            }
            "scn" | "SCN" => {
                if let Some(pattern) = self.resource(resources, "Pattern", used.last()) {
                    self.check_pattern(pattern, resources);
                }
            }
            "sh" => {
                let shading = self.resource(resources, "Shading", first);
                if let Some(shading) = shading {
                    self.check_shading(shading, resources);
                }
            }
            "ri" => self.check_intent(first.and_then(PdfValue::as_name), what),
            "gs" => {
                let states = self.resource(resources, "ExtGState", first);
                if let Some(dict) = states.and_then(|state| file.resolve(state)?.as_dict()) {
                    self.check_graphics_state(dict, resources);
                }
            }
            "Do" => {
                let object = self.resource(resources, "XObject", first);
                if let Some(object) = object.and_then(|object| file.stream(object)) {
                    self.check_used_object(object, resources);
                }
            }
            "EI" => self.check_inline_image(used, resources, what),
            _ => {}
        }
    }

    fn check_used_object(&mut self, object: &'a Stream, resources: &'a PdfDict) {
        match self.name(&object.dict, "Subtype") {
            Some("Image") => {
                self.is_transparent |= self.is_soft_mask(&object.dict);
                let is_mask = self.is_true(&object.dict, "ImageMask");
                if let Some(space) = object.dict.get("ColorSpace").filter(|_| !is_mask) {
                    self.check_color_space(space, Some(resources), "an image");
                }
            }
            Some("Form") => {
                self.is_transparent |= self.is_transparency_group(&object.dict);
                self.check_form_content(object, Some(resources), "a form");
            }
            _ => {}
        }
    }

    /// The keys of an image in the content can be abbreviated (ISO 32000-1, tables 93 and 94).
    fn check_inline_image(&mut self, used: &[PdfValue], resources: &'a PdfDict, what: &str) {
        for pair in used.chunks_exact(2) {
            match (pair[0].as_name(), &pair[1]) {
                (Some("F" | "Filter"), filters) => {
                    for filter in super::one_or_more(filters) {
                        let name = filter.as_name().unwrap_or("?");
                        let is_short = matches!(name, "AHx" | "A85" | "Fl" | "RL" | "CCF" | "DCT");
                        if !is_short && !FILTERS.contains(&name) {
                            let message = format!("an image in {what} has the filter {name}");
                            self.found.add(Rule::InlineFilter, message);
                        }
                    }
                }
                (Some("CS" | "ColorSpace"), PdfValue::Name(space)) => {
                    let space = match space.as_str() {
                        "G" => "DeviceGray",
                        "RGB" => "DeviceRGB",
                        "CMYK" => "DeviceCMYK",
                        other => other,
                    };
                    self.check_named_space(&PdfValue::name(space), resources, what);
                }
                (Some("I" | "Interpolate"), PdfValue::Boolean(true)) => {
                    let message = format!("an image in {what} is interpolated");
                    self.found.add(Rule::ImageKeys, message);
                }
                _ => {}
            }
        }
    }

    fn check_graphics_state(&mut self, dict: &'a PdfDict, resources: &'a PdfDict) {
        let file = self.file;
        let what = "a graphics state";
        let second = file.get(dict, "TR2");
        let is_default = second.is_none_or(|tr| tr.as_name() == Some("Default"));
        if dict.get("TR").is_some() || !is_default {
            self.found.add(
                Rule::TransferFunction,
                "a graphics state has a transfer function",
            );
        }
        self.check_intent(self.name(dict, "RI"), what);
        for key in ["CA", "ca"] {
            let opacity = file.get(dict, key).and_then(PdfValue::as_number);
            if opacity.is_some_and(|opacity| opacity != 1.0) {
                self.is_transparent = true;
                let message = format!("{what} has an opacity other than 1");
                self.found.add(Rule::Opacity, message);
            }
        }
        if let Some(modes) = file.get(dict, "BM") {
            for mode in super::one_or_more(modes) {
                let mode = file
                    .resolve(mode)
                    .and_then(PdfValue::as_name)
                    .unwrap_or("?");
                let is_plain = matches!(mode, "Normal" | "Compatible");
                self.is_transparent |= !is_plain;
                let known: &[&str] = self.level.of_part(&BLEND_MODES[..2], &BLEND_MODES[..]);
                if !known.contains(&mode) {
                    let message = format!("{what} has the blend mode {mode}");
                    self.found.add(Rule::BlendMode, message);
                }
            }
        }
        if self.is_soft_mask(dict) {
            self.is_transparent = true;
            self.found
                .add(Rule::SoftMask, "a graphics state has a soft mask");
            let group = file.dict(dict, "SMask").and_then(|mask| mask.get("G"));
            if let Some(form) = group.and_then(|group| file.stream(group)) {
                self.check_form_content(form, Some(resources), "a soft mask");
            }
        }
    }

    fn check_pattern(&mut self, pattern: &'a PdfValue, resources: &'a PdfDict) {
        if let Some(tiling) = self.file.stream(pattern) {
            self.check_form_content(tiling, Some(resources), "a pattern");
            return;
        }
        let dict = self.file.resolve(pattern).and_then(PdfValue::as_dict);
        if let Some(shading) = dict.and_then(|dict| dict.get("Shading")) {
            self.check_shading(shading, resources);
        }
    }

    fn check_shading(&mut self, shading: &'a PdfValue, resources: &'a PdfDict) {
        let stream = self.file.stream(shading).map(|stream| &stream.dict);
        let dict = stream.or_else(|| self.file.resolve(shading)?.as_dict());
        if let Some(space) = dict.and_then(|dict| dict.get("ColorSpace")) {
            self.check_color_space(space, Some(resources), "a shading");
        }
    }

    /// A colour space that content names
    fn check_named_space(&mut self, space: &PdfValue, resources: &'a PdfDict, what: &str) {
        match space.as_name() {
            Some(device @ ("DeviceGray" | "DeviceRGB" | "DeviceCMYK")) => {
                self.check_device(device, what);
            }
            _ => {
                if let Some(space) = self.resource(resources, "ColorSpace", Some(space)) {
                    self.check_color_space(space, Some(resources), what);
                }
            }
        }
    }

    pub(super) fn check_color_space(
        &mut self,
        space: &'a PdfValue,
        resources: Option<&'a PdfDict>,
        what: &str,
    ) {
        // A space can name itself as its base.
        if self.depth < MAX_DEPTH {
            self.depth += 1;
            self.check_parts_of_space(space, resources, what);
            self.depth -= 1;
        }
    }

    fn check_parts_of_space(
        &mut self,
        space: &'a PdfValue,
        resources: Option<&'a PdfDict>,
        what: &str,
    ) {
        let file = self.file;
        let parts = match file.resolve(space) {
            Some(PdfValue::Name(name)) => {
                match (name.as_str(), resources) {
                    (device @ ("DeviceGray" | "DeviceRGB" | "DeviceCMYK"), _) => {
                        self.check_device(device, what);
                    }
                    ("Pattern", _) | (_, None) => {}
                    (_, Some(resources)) => {
                        let own = PdfValue::name(name.as_str());
                        let space = self.resource(resources, "ColorSpace", Some(&own));
                        // Without the resources again there is no circle.
                        if let Some(space) = space {
                            self.check_color_space(space, None, what);
                        }
                    }
                }
                return;
            }
            Some(PdfValue::Array(parts)) => parts,
            _ => return,
        };
        let kind = parts.first().and_then(|kind| file.resolve(kind)?.as_name());
        match (kind, &parts[..]) {
            (Some("ICCBased"), [_, profile, ..]) => {
                let stream = file.stream(profile);
                let read = stream.and_then(|stream| {
                    let components = file.get(&stream.dict, "N").and_then(PdfValue::as_integer);
                    Some((components, file.decode(stream).ok()??))
                });
                let classes = [b"scnr", b"mntr", b"prtr", b"spac"];
                let result = match &read {
                    Some((components, data)) => self.icc_space(data, *components, &classes),
                    None => Err("cannot be read".to_string()),
                };
                if let Err(why) = result {
                    let message = format!("the ICC profile of {what} {why}");
                    self.found.add(Rule::Profile, message);
                }
            }
            (Some("Indexed" | "Pattern"), [_, base, ..])
            | (Some("Separation" | "DeviceN"), [_, _, base, ..]) => {
                self.check_color_space(base, None, what);
            }
            _ => {}
        }
    }

    fn check_device(&mut self, space: &str, what: &str) {
        let is_known = match self.intent {
            None => false,
            Some(intent) => match space {
                "DeviceRGB" => intent == *b"RGB ",
                "DeviceCMYK" => intent == *b"CMYK",
                _ => true,
            },
        };
        if !is_known {
            let message = format!("{what} uses {space} without an output intent for it");
            self.found.add(Rule::DeviceColor, message);
        }
    }

    /// Notes the codes of a string.
    fn show(&mut self, text: Option<&PdfValue>, state: &State<'a>) {
        let (Some(font), Some(text)) = (state.font, text.and_then(PdfValue::as_bytes)) else {
            return;
        };
        let is_composite = self.name(font, "Subtype") == Some("Type0");
        let order = self.fonts.len();
        let used = (self.fonts)
            .entry(std::ptr::from_ref(font))
            .or_insert_with(|| FontUse {
                font,
                order,
                codes: BTreeSet::new(),
                is_visible: false,
            });
        used.is_visible |= state.mode != 3;
        if is_composite {
            let codes = text.chunks(2).map(|pair| {
                let low = pair.get(1).copied().unwrap_or(0);
                u16::from_be_bytes([pair[0], low])
            });
            used.codes.extend(codes);
        } else {
            used.codes.extend(text.iter().copied().map(u16::from));
        }
    }
}
