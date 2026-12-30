//! Form XObjects, transparency groups and soft masks (ISO 32000-1, 8.10 and 11.6)

use super::{
    report_default_spaces, ColorSpace, ContentInterpreter, DrawCommand, Effects, MaskKind, Matrix,
    Sink, SoftMask,
};
use crate::diagnostics::printable;
use crate::error::{PdfRenderError, Result};
use crate::graphics::{ClipPath, Color, GraphicsState, GraphicsStateStack};
use crate::parser::{PdfDictionary, PdfDocument, PdfObject};
use std::sync::Arc;
use tiny_skia::BlendMode;

/// Deepest nesting of forms, masks and patterns in each other
pub(crate) const MAX_FORM_DEPTH: usize = 32;

/// What the entry `/Group` of a form says
#[derive(Clone, Copy)]
struct Group {
    is_isolated: bool,
}

impl<'a> ContentInterpreter<'a> {
    /// Paint a form (`Do`)
    pub(super) fn draw_form(
        &mut self,
        name: &str,
        dict: &'a PdfDictionary,
        raw: &[u8],
        sink: &mut Sink<'_>,
    ) -> Result<()> {
        let doc: &'a PdfDocument = self.doc;
        if doc.objects().get(dict, "OC").is_some() {
            self.diagnostics
                .unsupported("optional content is always drawn, even if the document hides it");
        }
        let Some(content) = self.open_form(name, dict, raw)? else {
            return Ok(());
        };
        let outer = self.gs_stack.current().clone();
        let mut state = outer.clone();
        let Some(bounds) = self.enter_form(dict, &mut state) else {
            self.open_forms.pop();
            self.diagnostics
                .malformed(format!("form {name} has no usable /BBox"));
            return Ok(());
        };
        let resources = doc.objects().dict(dict, "Resources");
        let resources = resources.unwrap_or(self.resources);

        // The objects of a group that is not isolated look the same without it, unless the
        // group as a whole is changed (11.4.8).
        let group = self.group(dict);
        let changes = outer.fill_alpha < 1.0 || !outer.effects.is_empty();
        let result = match group.filter(|group| group.is_isolated || changes) {
            None => {
                if group.is_some() {
                    state.stroke_alpha = 1.0;
                }
                let in_open_group = self.in_open_group;
                self.run_stream(&content, resources, state, in_open_group, sink)
            }
            Some(group) => {
                self.check_blending();
                sink(DrawCommand::BeginGroup {
                    bounds,
                    clip: outer.clip.clone(),
                })?;
                // 11.6.6: a group begins without these. What is outside of the clipping
                // region is cut off when the finished group is painted.
                state.fill_alpha = 1.0;
                state.stroke_alpha = 1.0;
                state.effects = Effects::default();
                state.clip = state.clip.only_newest();
                let is_open = !group.is_isolated;
                self.run_stream(&content, resources, state, is_open, sink)?;
                sink(DrawCommand::EndGroup {
                    opacity: outer.fill_alpha,
                    effects: outer.effects,
                    clip: outer.clip,
                })
            }
        };
        self.open_forms.pop();
        result
    }

    /// Draw the appearances of annotations over the page (12.5.5)
    pub(crate) fn draw_annotations(
        &mut self,
        annotations: impl Iterator<Item = &'a PdfDictionary>,
        sink: &mut Sink<'_>,
    ) -> Result<()> {
        let doc: &'a PdfDocument = self.doc;
        let objects = doc.objects();
        for annotation in annotations {
            self.count_operation()?;
            let normal = objects
                .dict(annotation, "AP")
                .and_then(|appearances| objects.get(appearances, "N"));
            // Several states of, say, a check box: `/AS` selects one.
            let normal = match (normal, objects.name(annotation, "AS")) {
                (Some(PdfObject::Dictionary(states)), Some(state)) => objects.get(states, state),
                (Some(PdfObject::Dictionary(_)), None) | (None, _) => continue,
                (normal, _) => normal,
            };
            let form = match normal {
                Some(PdfObject::Stream(form, raw)) => Some((form, raw)),
                None => continue, // e.g. the state /Off
                Some(_) => None,
            };
            let place = form.and_then(|(form, _)| self.annotation_matrix(annotation, form));
            let Some(((form, raw), matrix)) = form.zip(place) else {
                self.diagnostics
                    .malformed("the appearance of an annotation cannot be used");
                continue;
            };
            let state = GraphicsState {
                ctm: matrix.concat(&self.base),
                ..GraphicsState::default()
            };
            self.gs_stack = GraphicsStateStack::starting_with(state);
            self.draw_form("of an annotation", form, raw, sink)?;
        }
        Ok(())
    }

    /// Moves and scales the box of an appearance, as its matrix leaves it, into the
    /// rectangle of the annotation (12.5.5, algorithm 8.1).
    fn annotation_matrix(
        &self,
        annotation: &PdfDictionary,
        form: &PdfDictionary,
    ) -> Option<Matrix> {
        let sorted = |a: f32, b: f32| (a.min(b), a.max(b));
        let [x0, y0, x1, y1] = self.numbers_of(annotation, "Rect")?;
        let ((left, right), (bottom, top)) = (sorted(x0, x1), sorted(y0, y1));
        let [x0, y0, x1, y1] = self.numbers_of(form, "BBox")?;
        let matrix = self.matrix_of(form).unwrap_or(Matrix::identity());
        let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        let corners = corners.map(|(x, y)| matrix.transform_point(x, y));
        let edges = |values: [f32; 4]| {
            let first = values.into_iter().fold(f32::INFINITY, f32::min);
            (first, values.into_iter().fold(f32::NEG_INFINITY, f32::max))
        };
        let (x0, x1) = edges(corners.map(|(x, _)| x));
        let (y0, y1) = edges(corners.map(|(_, y)| y));
        let factor = |size: f32, own: f32| if own > 0.0 { size / own } else { 1.0 };
        let (a, d) = (factor(right - left, x1 - x0), factor(top - bottom, y1 - y0));
        let (e, f) = (left - x0 * a, bottom - y0 * d);
        let is_finite = [a, d, e, f].iter().all(|value| value.is_finite());
        is_finite.then_some(Matrix {
            a,
            b: 0.0,
            c: 0.0,
            d,
            e,
            f,
        })
    }

    /// The content of a form, which is open from now on. `None`, with a report, if it cannot
    /// be used.
    pub(super) fn open_form(
        &mut self,
        name: &str,
        dict: &PdfDictionary,
        raw: &[u8],
    ) -> Result<Option<Arc<Vec<u8>>>> {
        let key = std::ptr::from_ref(dict) as usize;
        if self.open_forms.contains(&key) {
            self.diagnostics
                .malformed(format!("form {name} contains itself"));
            return Ok(None);
        }
        if self.open_forms.len() >= MAX_FORM_DEPTH {
            return Err(PdfRenderError::LimitExceeded(format!(
                "forms are nested deeper than {MAX_FORM_DEPTH}"
            )));
        }
        let content = match self.forms.get(&key) {
            Some(content) => Arc::clone(content),
            None => {
                let content = match self.doc.decode_stream_data(dict, raw) {
                    Ok(content) => Arc::new(content),
                    Err(e @ PdfRenderError::LimitExceeded(_)) => return Err(e),
                    Err(e) => {
                        self.diagnostics
                            .malformed(format!("form {name} cannot be read: {e}"));
                        Arc::default()
                    }
                };
                self.form_bytes = self.form_bytes.saturating_add(content.len());
                if self.form_bytes > self.doc.limits().max_decoded_stream_bytes {
                    return Err(PdfRenderError::LimitExceeded(
                        "the forms of a page are too large".to_string(),
                    ));
                }
                self.forms.insert(key, Arc::clone(&content));
                content
            }
        };
        self.open_forms.push(key);
        Ok(Some(content))
    }

    /// Changes a state to that at the beginning of a form (8.10.1): its matrix comes before
    /// the current one, and its box is a clipping path. Returns the edges of the box in
    /// screen space.
    fn enter_form(&self, dict: &PdfDictionary, state: &mut GraphicsState) -> Option<[f32; 4]> {
        if let Some(matrix) = self.matrix_of(dict) {
            state.ctm = matrix.concat(&state.ctm);
        }
        let [x0, y0, x1, y1] = self.numbers_of(dict, "BBox")?;
        let to_screen = state.ctm.flip_y(self.page_height);
        let corners =
            [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| to_screen.transform_point(x, y));
        let mut path = tiny_skia::PathBuilder::new();
        for (i, (x, y)) in corners.into_iter().enumerate() {
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        path.close();
        let path = path.finish()?;
        let edges = path.bounds();
        let even_odd = false;
        state.clip.intersect(ClipPath { path, even_odd });
        Some([edges.left(), edges.top(), edges.right(), edges.bottom()])
    }

    /// The matrix of a form or pattern, if it has one
    pub(super) fn matrix_of(&self, dict: &PdfDictionary) -> Option<Matrix> {
        self.doc.objects().get(dict, "Matrix")?;
        let Some([a, b, c, d, e, f]) = self.numbers_of(dict, "Matrix") else {
            self.diagnostics.malformed("a /Matrix is not six numbers");
            return None;
        };
        Some(Matrix { a, b, c, d, e, f })
    }

    /// The first `N` numbers of an array; `None` if they are not there or not finite
    pub(super) fn numbers_of<const N: usize>(
        &self,
        dict: &PdfDictionary,
        key: &str,
    ) -> Option<[f32; N]> {
        let objects = self.doc.objects();
        let array = objects.array(dict, key)?;
        let mut numbers = [0.0; N];
        for (i, number) in numbers.iter_mut().enumerate() {
            let value = objects.resolve(array.get(i)?)?.as_real()? as f32;
            *number = Some(value).filter(|value| value.is_finite())?;
        }
        Some(numbers)
    }

    fn group(&self, dict: &PdfDictionary) -> Option<Group> {
        let objects = self.doc.objects();
        let group = objects.dict(dict, "Group")?;
        if objects.name(group, "S") != Some("Transparency") {
            self.diagnostics.malformed("a form has an unknown group");
            return None;
        }
        let is_set = |key| matches!(objects.get(group, key), Some(PdfObject::Boolean(true)));
        if is_set("K") {
            self.diagnostics
                .unsupported("the objects of a knockout group are painted over each other");
        }
        Some(Group {
            is_isolated: is_set("I"),
        })
    }

    /// Interprets another content stream that begins with this state, and comes back.
    pub(super) fn run_stream(
        &mut self,
        content: &[u8],
        resources: &'a PdfDictionary,
        state: GraphicsState,
        in_open_group: bool,
        sink: &mut Sink<'_>,
    ) -> Result<()> {
        report_default_spaces(self.doc, resources, self.diagnostics);
        let base = std::mem::replace(&mut self.base, state.ctm);
        let stack = GraphicsStateStack::starting_with(state);
        let stack = std::mem::replace(&mut self.gs_stack, stack);
        let path = std::mem::take(&mut self.path);
        let clip = self.pending_clip.take();
        let resources = std::mem::replace(&mut self.resources, resources);
        let depth = std::mem::take(&mut self.compatibility_depth);
        let group = std::mem::replace(&mut self.in_open_group, in_open_group);
        let result = self.interpret_into(content, sink);
        self.base = base;
        self.gs_stack = stack;
        self.path = path;
        self.pending_clip = clip;
        self.resources = resources;
        self.compatibility_depth = depth;
        self.in_open_group = group;
        result
    }

    // -----------------------------------------------------------------------
    // Modes of mixing and soft masks
    // -----------------------------------------------------------------------

    /// Set the mode of mixing (11.3.5). Of an array, the first known name counts.
    pub(super) fn set_blend_mode(&mut self, value: &PdfObject) {
        let objects = self.doc.objects();
        let names = match value {
            PdfObject::Array(names) => names.as_slice(),
            name => std::slice::from_ref(name),
        };
        let mode = names
            .iter()
            .filter_map(|name| objects.resolve(name)?.as_name())
            .find_map(blend_mode);
        if mode.is_none() {
            let name = value.as_name().unwrap_or("?");
            self.diagnostics
                .unsupported(format!("blend mode {}; Normal is used", printable(name)));
        }
        self.gs_stack.current_mut().effects.blend = mode.unwrap_or_default();
    }

    /// In a group that is not isolated, a mode of mixing also sees what is below the group.
    /// Here every group begins empty.
    pub(super) fn check_blending(&self) {
        let is_normal = self.gs_stack.current().effects.blend == BlendMode::SourceOver;
        if self.in_open_group && !is_normal {
            self.diagnostics.unsupported(
                "a blend mode in a group that is not isolated; what is below the group is ignored",
            );
        }
    }

    /// Set the soft mask (11.6.5.3): the group is painted now, in the coordinates that are in
    /// use now.
    pub(super) fn set_soft_mask(
        &mut self,
        value: &'a PdfObject,
        sink: &mut Sink<'_>,
    ) -> Result<()> {
        self.gs_stack.current_mut().effects.mask = None;
        if value.as_name() == Some("None") {
            return Ok(());
        }
        let doc: &'a PdfDocument = self.doc;
        let objects = doc.objects();
        let group = value.as_dict().and_then(|mask| objects.get(mask, "G"));
        let (Some(mask), Some(PdfObject::Stream(form, raw))) = (value.as_dict(), group) else {
            self.diagnostics
                .malformed("a soft mask has no group; it is ignored");
            return Ok(());
        };
        let is_identity = |value: &PdfObject| value.as_name() == Some("Identity");
        if objects.get(mask, "TR").is_some_and(|tr| !is_identity(tr)) {
            self.diagnostics
                .unsupported("the transfer function of a soft mask is ignored");
        }
        let kind = match objects.name(mask, "S") {
            Some("Alpha") => MaskKind::Alpha,
            Some("Luminosity") => MaskKind::Luminosity(self.backdrop(mask, form)),
            _ => {
                self.diagnostics
                    .malformed("a soft mask has no known subtype; it is ignored");
                return Ok(());
            }
        };
        let Some(content) = self.open_form("of a soft mask", form, raw)? else {
            return Ok(());
        };
        let mut state = GraphicsState {
            ctm: self.gs_stack.current().ctm,
            ..GraphicsState::default()
        };
        if let Some(bounds) = self.enter_form(form, &mut state) {
            let resources = objects.dict(form, "Resources").unwrap_or(self.resources);
            let clip = Default::default();
            sink(DrawCommand::BeginGroup { bounds, clip })?;
            // 11.6.5.3: the group is always taken as isolated.
            self.run_stream(&content, resources, state, false, sink)?;
            let mask = Arc::new(SoftMask::default());
            sink(DrawCommand::EndMask {
                mask: Arc::clone(&mask),
                kind,
            })?;
            self.gs_stack.current_mut().effects.mask = Some(mask);
        } else {
            self.diagnostics
                .malformed("the form of a soft mask has no usable /BBox");
        }
        self.open_forms.pop();
        Ok(())
    }

    /// The colour below the group of a mask: `/BC`, or else black
    fn backdrop(&self, mask: &PdfDictionary, form: &PdfDictionary) -> Color {
        let objects = self.doc.objects();
        let Some(values) = objects.array(mask, "BC") else {
            return Color::BLACK;
        };
        let number = |value| objects.resolve(value)?.as_real().map(|v| v as f32);
        let values: Option<Vec<f32>> = values.iter().take(32).map(number).collect();
        let space = objects
            .dict(form, "Group")
            .and_then(|group| objects.get(group, "CS"));
        let space = ColorSpace::from_definition(objects, space, self.diagnostics);
        let color = values.and_then(|values| {
            let values: Vec<f32> = values.iter().map(|v| v.clamp(0.0, 1.0)).collect();
            space.convert(&values)
        });
        color.unwrap_or_else(|| {
            self.diagnostics
                .malformed("the backdrop of a soft mask does not fit its colour space");
            Color::BLACK
        })
    }
}

/// The names of ISO 32000-1, tables 136 and 137
fn blend_mode(name: &str) -> Option<BlendMode> {
    Some(match name {
        "Normal" | "Compatible" => BlendMode::SourceOver,
        "Multiply" => BlendMode::Multiply,
        "Screen" => BlendMode::Screen,
        "Overlay" => BlendMode::Overlay,
        "Darken" => BlendMode::Darken,
        "Lighten" => BlendMode::Lighten,
        "ColorDodge" => BlendMode::ColorDodge,
        "ColorBurn" => BlendMode::ColorBurn,
        "HardLight" => BlendMode::HardLight,
        "SoftLight" => BlendMode::SoftLight,
        "Difference" => BlendMode::Difference,
        "Exclusion" => BlendMode::Exclusion,
        "Hue" => BlendMode::Hue,
        "Saturation" => BlendMode::Saturation,
        "Color" => BlendMode::Color,
        "Luminosity" => BlendMode::Luminosity,
        _ => return None,
    })
}
