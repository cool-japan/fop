//! Shading and function dictionaries of gradients (ISO 32000-1, 7.10 and 8.7.4.5)

use fop_types::{Color, ColorStop, FopError, Gradient, Result};

use super::object::{ObjectRef, PdfDict, PdfValue};

/// The shading dictionary of a gradient, whose colours come from `function`
pub(super) fn shading(gradient: &Gradient, function: ObjectRef) -> PdfDict {
    let (kind, coordinates) = match gradient {
        // Axial
        Gradient::Linear {
            start_point,
            end_point,
            ..
        } => (
            2,
            PdfValue::numbers(&[
                start_point.x.to_pt(),
                start_point.y.to_pt(),
                end_point.x.to_pt(),
                end_point.y.to_pt(),
            ]),
        ),
        // Radial, from a point to a circle around it
        Gradient::Radial { center, radius, .. } => {
            let (x, y) = (center.x.to_pt(), center.y.to_pt());
            // The radius is normalised; the other lengths are in units of 1/100.
            (3, PdfValue::numbers(&[x, y, 0.0, x, y, radius * 100.0]))
        }
    };
    PdfDict::new()
        .with("ShadingType", kind)
        .with("ColorSpace", PdfValue::name("DeviceRGB"))
        .with("Coords", coordinates)
        .with("Function", function)
        .with("Extend", vec![true.into(), true.into()])
}

/// The function that gives the colours of a gradient between 0 and 1.
///
/// Before the first and after the last stop the colour does not change, so a single
/// stop gives one colour.
///
/// # Errors
///
/// When the gradient has no stop.
pub(super) fn function(gradient: &Gradient) -> Result<PdfDict> {
    let (Gradient::Linear { color_stops, .. } | Gradient::Radial { color_stops, .. }) = gradient;
    let (Some(first), Some(last)) = (color_stops.first(), color_stops.last()) else {
        return Err(FopError::Generic(
            "a gradient has no colour stops".to_string(),
        ));
    };
    let mut stops: Vec<ColorStop> = Vec::with_capacity(color_stops.len() + 2);
    if first.offset > 0.0 {
        stops.push(ColorStop::new(0.0, first.color));
    }
    for stop in color_stops {
        // Offsets lie between 0 and 1 and never go back; one that does counts as the one
        // before it.
        let offset = stop.offset.clamp(0.0, 1.0);
        let offset = stops
            .last()
            .map_or(offset, |previous| offset.max(previous.offset));
        stops.push(ColorStop::new(offset, stop.color));
    }
    if stops.len() == 1 || stops.last().is_some_and(|stop| stop.offset < 1.0) {
        stops.push(ColorStop::new(1.0, last.color));
    }

    // Two stops at one offset are a sudden change. There is no interval between them, and
    // bounds have to increase (7.10.4).
    let stops: Vec<_> = stops.iter().map(|stop| (stop.offset, stop.color)).collect();
    Ok(between(&stops, interpolation))
}

/// The function for stops from 0 to 1. `piece` gives that between two different ones.
pub(super) fn between(stops: &[(f64, Color)], piece: impl Fn(Color, Color) -> PdfDict) -> PdfDict {
    let intervals: Vec<_> = stops
        .windows(2)
        .filter(|pair| pair[0].0 < pair[1].0)
        .collect();
    let mut functions: Vec<PdfDict> = intervals
        .iter()
        .map(|pair| piece(pair[0].1, pair[1].1))
        .collect();
    if functions.len() == 1 {
        return functions.remove(0);
    }
    let bounds: Vec<f64> = intervals.iter().skip(1).map(|p| p[0].0).collect();
    let encode = [0.0, 1.0].repeat(functions.len());
    PdfDict::new()
        .with("FunctionType", 3)
        .with("Domain", PdfValue::numbers(&[0.0, 1.0]))
        .with(
            "Functions",
            functions
                .into_iter()
                .map(PdfValue::from)
                .collect::<Vec<_>>(),
        )
        .with("Bounds", PdfValue::numbers(&bounds))
        .with("Encode", PdfValue::numbers(&encode))
}

/// Linear interpolation between two colours
pub(super) fn interpolation(from: Color, to: Color) -> PdfDict {
    let components = |c: Color| [c.r_f32(), c.g_f32(), c.b_f32()].map(f64::from);
    linear(&components(from), &components(to))
}

/// Linear interpolation between the opacities of two colours
pub(super) fn opacities(from: Color, to: Color) -> PdfDict {
    linear(&[f64::from(from.a) / 255.0], &[f64::from(to.a) / 255.0])
}

fn linear(from: &[f64], to: &[f64]) -> PdfDict {
    PdfDict::new()
        .with("FunctionType", 2)
        .with("Domain", PdfValue::numbers(&[0.0, 1.0]))
        .with("C0", PdfValue::numbers(from))
        .with("C1", PdfValue::numbers(to))
        .with("N", 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_types::{Length, Point};

    fn linear_gradient(stops: &[(f64, Color)]) -> Gradient {
        let point = |x| Point::new(Length::from_pt(x), Length::ZERO);
        let stops = stops.iter().map(|&(o, c)| ColorStop::new(o, c)).collect();
        Gradient::linear(point(0.0), point(100.0), stops)
    }

    fn numbers(dict: &PdfDict, key: &str) -> Vec<f64> {
        let array = dict.get(key).and_then(PdfValue::as_array);
        let array = array.unwrap_or_else(|| panic!("test: /{key}"));
        array.iter().filter_map(PdfValue::as_number).collect()
    }

    #[test]
    fn two_stops_give_one_interpolation() {
        let gradient = linear_gradient(&[(0.0, Color::BLACK), (1.0, Color::WHITE)]);
        let function = function(&gradient).expect("test: two stops");
        assert_eq!(function.get("FunctionType"), Some(&PdfValue::Integer(2)));
        assert_eq!(numbers(&function, "C0"), [0.0; 3]);
        assert_eq!(numbers(&function, "C1"), [1.0; 3]);
    }

    /// ISO 32000-1, 7.10.4: `k - 1` bounds and `2k` numbers in `/Encode` for `k`
    /// functions, which together cover the domain.
    #[test]
    fn stops_inside_the_range_are_continued_to_its_ends() {
        let gradient = linear_gradient(&[(0.25, Color::BLACK), (0.75, Color::WHITE)]);
        let function = function(&gradient).expect("test: two stops");
        assert_eq!(numbers(&function, "Bounds"), [0.25, 0.75]);
        assert_eq!(numbers(&function, "Encode"), [0.0, 1.0, 0.0, 1.0, 0.0, 1.0]);
        let functions = function
            .get("Functions")
            .and_then(PdfValue::as_array)
            .expect("test: functions");
        let first = functions[0].as_dict().expect("test: dictionary");
        assert_eq!(numbers(first, "C0"), numbers(first, "C1"));
    }

    /// ISO 32000-1, 7.10.4: `Domain0 < Bounds0 < ... < Bounds(k-2) < Domain1`
    #[test]
    fn bounds_lie_within_the_domain() {
        let red = Color::rgb(255, 0, 0);
        for stops in [
            [
                (-0.5, Color::BLACK),
                (0.0, red),
                (0.5, Color::WHITE),
                (1.0, red),
            ],
            [
                (0.0, red),
                (0.5, Color::WHITE),
                (1.0, red),
                (1.5, Color::BLACK),
            ],
        ] {
            let function = function(&linear_gradient(&stops)).expect("test: stops");
            assert_eq!(numbers(&function, "Bounds"), [0.5]);
            let parts = function.get("Functions").and_then(PdfValue::as_array);
            let parts = parts.expect("test: functions");
            let first = parts[0].as_dict().expect("test: dictionary");
            let last = parts[1].as_dict().expect("test: dictionary");
            assert_eq!(numbers(first, "C0"), [1.0, 0.0, 0.0]);
            assert_eq!(numbers(last, "C1"), [1.0, 0.0, 0.0]);
        }
        let edge = linear_gradient(&[
            (0.0, red),
            (0.5, red),
            (0.5, Color::WHITE),
            (1.0, Color::WHITE),
        ]);
        let function = function(&edge).expect("test: stops");
        assert_eq!(numbers(&function, "Bounds"), [0.5]);
        assert_eq!(numbers(&function, "Encode").len(), 4);
    }

    #[test]
    fn one_stop_is_one_colour_and_none_is_an_error() {
        for offset in [0.0, 0.5, 1.0] {
            let function =
                function(&linear_gradient(&[(offset, Color::WHITE)])).expect("test: one stop");
            assert!(!format!("{function:?}").contains("Real(0.0), Real(0.0), Real(0.0)"));
        }
        assert!(function(&linear_gradient(&[])).is_err());
    }
}
