//! `linear-gradient()` and `radial-gradient()` as background images, an
//! extension to XSL-FO

use fop_types::{Color, ColorStop, Gradient, Length, Point};

/// Reads a gradient:
///
/// - `linear-gradient(<angle>deg, <color>, <color>, ...)`
/// - `linear-gradient(to top|right|bottom|left, <color>, ...)`
/// - `linear-gradient(<color>, ...)`, from top to bottom
/// - `radial-gradient(<color>, ...)` or `radial-gradient(circle, <color>, ...)`
///
/// The colors are distributed evenly.
pub(super) fn parse(value: &str) -> Option<Gradient> {
    let (function, arguments) = value.trim().strip_suffix(')')?.split_once('(')?;
    let arguments = split_arguments(arguments);
    let (first, rest) = arguments.split_first()?;
    match function {
        "linear-gradient" => {
            let angle = if let Some(angle) = first.strip_suffix("deg") {
                let angle = angle.trim_end().parse::<f64>().ok();
                Some(angle.filter(|angle| angle.is_finite())?)
            } else if let Some(direction) = first.strip_prefix("to ") {
                Some(match direction.trim() {
                    "top" => 0.0,
                    "right" => 90.0,
                    "bottom" => 180.0,
                    "left" => 270.0,
                    _ => return None,
                })
            } else {
                None
            };
            let colors = if angle.is_some() { rest } else { &arguments };
            Some(Gradient::linear_from_angle(
                angle.unwrap_or(180.0),
                color_stops(colors)?,
            ))
        }
        "radial-gradient" => {
            let colors = if *first == "circle" { rest } else { &arguments };
            // The center and radius are relative to the size of the area.
            let center = Point::new(Length::from_pt(50.0), Length::from_pt(50.0));
            Some(Gradient::radial(center, 0.5, color_stops(colors)?))
        }
        _ => None,
    }
}

fn color_stops(colors: &[&str]) -> Option<Vec<ColorStop>> {
    let last = colors.len().checked_sub(1)?;
    let offset = |index: usize| match last {
        0 => 0.5,
        last => index as f64 / last as f64,
    };
    colors
        .iter()
        .enumerate()
        .map(|(index, color)| Some(ColorStop::new(offset(index), Color::parse(color)?)))
        .collect()
}

/// Splits the arguments of a function at commas outside of parentheses.
fn split_arguments(arguments: &str) -> Vec<&str> {
    let mut depth = 0_usize;
    arguments
        .split(move |c: char| {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            c == ',' && depth == 0
        })
        .map(str::trim)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_distributed_evenly() {
        let expected = Gradient::linear_from_angle(
            90.0,
            vec![
                ColorStop::new(0.0, Color::RED),
                ColorStop::new(0.5, Color::rgb(0, 255, 0)),
                ColorStop::new(1.0, Color::BLUE),
            ],
        );
        for value in [
            "linear-gradient(90deg, red, rgb(0, 255, 0), #0000ff)",
            "linear-gradient(to right, red, lime, blue)",
        ] {
            assert_eq!(parse(value), Some(expected.clone()), "{value}");
        }
    }

    #[test]
    fn radial_gradients_may_name_their_shape() {
        let plain = parse("radial-gradient(red, blue)");
        assert!(matches!(plain, Some(Gradient::Radial { radius, .. }) if radius == 0.5));
        assert_eq!(parse("radial-gradient(circle, red, blue)"), plain);
    }

    #[test]
    fn malformed_gradients_are_rejected() {
        for value in [
            "linear-gradient()",
            "linear-gradient(45deg)",
            "linear-gradient(to nowhere, red, blue)",
            "linear-gradient(NaNdeg, red, blue)",
            "radial-gradient(circle)",
            "radial-gradient(red, nonsense)",
            "conic-gradient(red, blue)",
            "linear-gradient",
        ] {
            assert_eq!(parse(value), None, "{value}");
        }
    }
}
