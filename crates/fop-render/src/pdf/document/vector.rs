//! The objects that SVG images need in addition: shadings, masks, modes and any patterns

use fop_types::{Color, Result};
use std::io::Write;

use super::gradient::{between, interpolation, opacities};
use super::object::{PdfDict, PdfValue, StreamData};
use super::parse::ContentUse;
use super::stream::{DocumentStream, FormKind, PageParts};

/// The prefixes of the graphics states with a mask or a mode
const MASK: &str = "GM";
const MODE: &str = "GB";

/// Whether the name of a graphics state is that of one with a mask or a mode
pub(super) fn is_transparency(name: &str) -> bool {
    name.starts_with(MASK) || name.starts_with(MODE)
}

/// A gradient in its own coordinates, which goes on beyond both ends
#[derive(Debug, Clone, Copy)]
pub(in crate::pdf) struct ShadingUse<'a> {
    /// `x`, `y` and the radius; a gradient without radii goes along a line
    pub from: [f64; 3],
    pub to: [f64; 3],
    pub stops: &'a [(f64, Color)],
    /// Whether it shows the opacities in shades of gray instead of the colours
    pub is_mask: bool,
}

fn shading(of: ShadingUse<'_>) -> PdfDict {
    let ([x0, y0, r0], [x1, y1, r1]) = (of.from, of.to);
    let (kind, coordinates) = if r0 == 0.0 && r1 == 0.0 {
        (2, PdfValue::numbers(&[x0, y0, x1, y1]))
    } else {
        (3, PdfValue::numbers(&[x0, y0, r0, x1, y1, r1]))
    };
    let (space, function) = if of.is_mask {
        ("DeviceGray", between(of.stops, opacities))
    } else {
        ("DeviceRGB", between(of.stops, interpolation))
    };
    PdfDict::new()
        .with("ShadingType", kind)
        .with("ColorSpace", PdfValue::name(space))
        .with("Coords", coordinates)
        .with("Function", function)
        .with("Extend", vec![true.into(), true.into()])
}

impl<W: Write> DocumentStream<W> {
    /// Writes a gradient as a pattern and returns its name on the page. `matrix` leads from
    /// its coordinates to those that the stream with the shape begins with.
    pub fn gradient(
        &mut self,
        page: &mut PageParts,
        gradient: ShadingUse<'_>,
        matrix: [f64; 6],
    ) -> Result<String> {
        let dict = PdfDict::of_type("Pattern")
            .with("PatternType", 2)
            .with("Matrix", PdfValue::numbers(&matrix))
            .with("Shading", shading(gradient));
        let target = self.writer.allocate();
        self.writer.write_dict(target, dict)?;
        let name = format!("P{}", page.own.len());
        page.own.push(("Pattern", name.clone(), target));
        Ok(name)
    }

    /// Writes a pattern with any content; otherwise as [`Self::gradient`]. `cell` has the
    /// left, lower, right and upper edge of what is repeated.
    pub fn tiling(
        &mut self,
        page: &mut PageParts,
        cell: [f64; 4],
        matrix: [f64; 6],
        content: &[u8],
    ) -> Result<String> {
        let used = ContentUse::of(content);
        let resources = self.resources(used.as_ref(), &page.own)?;
        page.uses(used);
        let dict = PdfDict::of_type("Pattern")
            .with("PatternType", 1)
            .with("PaintType", 1)
            .with("TilingType", 1)
            .with("BBox", PdfValue::numbers(&cell))
            .with("XStep", cell[2] - cell[0])
            .with("YStep", cell[3] - cell[1])
            .with("Matrix", PdfValue::numbers(&matrix))
            .with("Resources", resources);
        let target = self.writer.allocate();
        let kind = StreamData::Compressible;
        self.writer.write_stream(target, dict, content, kind)?;
        let name = format!("P{}", page.own.len());
        page.own.push(("Pattern", name.clone(), target));
        Ok(name)
    }

    /// Writes a mask with this content, and returns the name of the graphics state that has
    /// it. The coordinates are those of the place where that is set.
    pub fn mask(
        &mut self,
        page: &mut PageParts,
        bounds: [f64; 4],
        content: &[u8],
    ) -> Result<String> {
        let form = self.writer.allocate();
        self.write_form(page, form, bounds, content, FormKind::Mask, &[])?;
        let mask = PdfDict::of_type("Mask")
            .with("S", PdfValue::name("Luminosity"))
            .with("G", form);
        let target = self.writer.allocate();
        let state = PdfDict::of_type("ExtGState").with("SMask", mask);
        self.writer.write_dict(target, state)?;
        let name = format!("{MASK}{}", page.own.len());
        page.own.push(("ExtGState", name.clone(), target));
        Ok(name)
    }

    /// The name of the graphics state with a mode of mixing, such as `Multiply`
    pub fn mode(&mut self, mode: &str) -> Result<String> {
        let name = format!("{MODE}{mode}");
        if !self.names.contains_key(&name) {
            let target = self.writer.allocate();
            let state = PdfDict::of_type("ExtGState").with("BM", PdfValue::name(mode));
            self.writer.write_dict(target, state)?;
            self.share("ExtGState", name.clone(), target);
        }
        Ok(name)
    }

    /// Writes a form that all pages can show, and returns its name.
    pub fn shared_form(
        &mut self,
        page: &mut PageParts,
        bounds: [f64; 4],
        content: &[u8],
    ) -> Result<String> {
        let target = self.writer.allocate();
        self.write_form(page, target, bounds, content, FormKind::Plain, &[])?;
        let name = format!("Fs{}", self.shared.len());
        self.share("XObject", name.clone(), target);
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of 10 from black to a red that is half transparent
    #[test]
    fn colours_and_opacities_have_functions_of_their_own() {
        let half = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 51,
        };
        let stops = [(0.0, Color::BLACK), (1.0, half)];
        let of = |is_mask| {
            shading(ShadingUse {
                from: [0.0; 3],
                to: [10.0, 0.0, 0.0],
                stops: &stops,
                is_mask,
            })
        };
        let end = |dict: &PdfDict| {
            let function = dict.get("Function").and_then(PdfValue::as_dict);
            function.and_then(|function| function.get("C1").cloned())
        };
        let (colors, mask) = (of(false), of(true));
        assert_eq!(colors.get("ShadingType"), Some(&PdfValue::Integer(2)));
        assert_eq!(end(&colors), Some(PdfValue::numbers(&[1.0, 0.0, 0.0])));
        assert_eq!(end(&mask), Some(PdfValue::numbers(&[0.2])));
        assert_eq!(mask.get("ColorSpace"), Some(&PdfValue::name("DeviceGray")));
    }

    #[test]
    fn transparency_is_known_by_its_name() {
        assert!(is_transparency("GM3") && is_transparency("GBMultiply"));
        assert!(!is_transparency("GS0") && !is_transparency("Im1"));
    }
}
