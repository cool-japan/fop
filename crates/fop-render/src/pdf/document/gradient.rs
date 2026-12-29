//! Function dictionaries of gradients (ISO 32000-1, 7.10)

use fop_types::Color;

use super::object::{PdfDict, PdfValue};

/// The function for stops from 0 to 1. `piece` gives that between two different ones.
///
/// Two stops at one place are a sudden change. There is no interval between them, and bounds
/// have to increase (7.10.4).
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

    fn numbers(dict: &PdfDict, key: &str) -> Vec<f64> {
        let array = dict.get(key).and_then(PdfValue::as_array);
        let array = array.unwrap_or_else(|| panic!("test: /{key}"));
        array.iter().filter_map(PdfValue::as_number).collect()
    }

    #[test]
    fn two_stops_give_one_interpolation() {
        let function = between(&[(0.0, Color::BLACK), (1.0, Color::WHITE)], interpolation);
        assert_eq!(function.get("FunctionType"), Some(&PdfValue::Integer(2)));
        assert_eq!(numbers(&function, "C0"), [0.0; 3]);
        assert_eq!(numbers(&function, "C1"), [1.0; 3]);
    }

    /// ISO 32000-1, 7.10.4: `k - 1` bounds and `2k` numbers in `/Encode` for `k`
    /// functions, which together cover the domain.
    #[test]
    fn every_interval_has_a_function() {
        let red = Color::rgb(255, 0, 0);
        let stops = [
            (0.0, red),
            (0.25, red),
            (0.75, Color::WHITE),
            (1.0, Color::BLACK),
        ];
        let function = between(&stops, interpolation);
        assert_eq!(function.get("FunctionType"), Some(&PdfValue::Integer(3)));
        assert_eq!(numbers(&function, "Bounds"), [0.25, 0.75]);
        assert_eq!(numbers(&function, "Encode"), [0.0, 1.0, 0.0, 1.0, 0.0, 1.0]);
        let functions = function.get("Functions").and_then(PdfValue::as_array);
        let ends = functions.expect("test: functions").iter().map(|part| {
            let part = part.as_dict().expect("test: dictionary");
            (numbers(part, "C0"), numbers(part, "C1"))
        });
        let colors = [[1.0, 0.0, 0.0], [1.0; 3], [0.0; 3]].map(|color| color.to_vec());
        let [red, white, black] = colors;
        assert_eq!(
            ends.collect::<Vec<_>>(),
            [
                (red.clone(), red.clone()),
                (red, white.clone()),
                (white, black)
            ]
        );
    }

    /// ISO 32000-1, 7.10.4: `Domain0 < Bounds0 < ... < Bounds(k-2) < Domain1`
    #[test]
    fn a_sudden_change_has_no_interval() {
        let red = Color::rgb(255, 0, 0);
        let stops = [
            (0.0, red),
            (0.5, red),
            (0.5, Color::WHITE),
            (1.0, Color::WHITE),
        ];
        let function = between(&stops, interpolation);
        assert_eq!(numbers(&function, "Bounds"), [0.5]);
        assert_eq!(numbers(&function, "Encode").len(), 4);
    }
}
