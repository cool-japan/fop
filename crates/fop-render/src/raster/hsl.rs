//! The composite modes of colour glyphs that take hue, saturation and luminosity apart, as
//! in "Compositing and Blending Level 1", section 10.
//!
//! Those of tiny-skia 0.12 are wrong for colours that have to be brought back into the
//! range: they look at the largest component where the smallest one is meant.

use tiny_skia::{Mask, Pixmap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// The hue of the source
    Hue,
    /// The saturation of the source
    Saturation,
    /// Hue and saturation of the source
    Color,
    /// The luminosity of the source
    Luminosity,
}

type Rgb = [f32; 3];

/// Composes `source` with the picture below it, which has the same size, as far as the
/// mask lets it.
pub(super) fn compose(source: &Pixmap, mode: Mode, mask: Option<&Mask>, backdrop: &mut Pixmap) {
    let pixels = backdrop.data_mut().chunks_exact_mut(4);
    for (index, (below, above)) in pixels.zip(source.data().chunks_exact(4)).enumerate() {
        let part = match mask {
            Some(mask) => mask.data().get(index).copied().unwrap_or(0),
            None => 255,
        };
        // Nothing changes without a source.
        if part == 0 || above[3] == 0 {
            continue;
        }
        let read = |pixel: &[u8]| [0, 1, 2, 3].map(|i| f32::from(pixel[i]) / 255.0);
        let part = f32::from(part) / 255.0;
        let (old, new) = (read(below), composed(read(above), read(below), mode));
        let mixed = [0, 1, 2, 3].map(|i| old[i] + (new[i] - old[i]) * part);
        let alpha = (mixed[3] * 255.0).round();
        for (sample, value) in below.iter_mut().zip(mixed) {
            *sample = (value * 255.0).round().clamp(0.0, alpha) as u8;
        }
    }
}

/// Both colours and the result are multiplied by their opacity, the last component.
fn composed(source: [f32; 4], backdrop: [f32; 4], mode: Mode) -> [f32; 4] {
    let (alpha, below) = (source[3], backdrop[3]);
    let pure = |[r, g, b, alpha]: [f32; 4]| {
        [r, g, b].map(|value| if alpha > 0.0 { value / alpha } else { 0.0 })
    };
    let (s, d) = (pure(source), pure(backdrop));
    let blended = match mode {
        Mode::Hue => with_luminosity(with_saturation(s, saturation(d)), luminosity(d)),
        Mode::Saturation => with_luminosity(with_saturation(d, saturation(s)), luminosity(d)),
        Mode::Color => with_luminosity(s, luminosity(d)),
        Mode::Luminosity => with_luminosity(d, luminosity(s)),
    };
    let part = |i: usize| {
        source[i] * (1.0 - below) + backdrop[i] * (1.0 - alpha) + blended[i] * alpha * below
    };
    [part(0), part(1), part(2), alpha + below - alpha * below]
}

fn luminosity([r, g, b]: Rgb) -> f32 {
    0.3 * r + 0.59 * g + 0.11 * b
}

fn least([r, g, b]: Rgb) -> f32 {
    r.min(g).min(b)
}

fn greatest([r, g, b]: Rgb) -> f32 {
    r.max(g).max(b)
}

fn saturation(color: Rgb) -> f32 {
    greatest(color) - least(color)
}

/// `SetSat`: the least component becomes 0, the greatest one this saturation.
fn with_saturation(color: Rgb, value: f32) -> Rgb {
    let (low, range) = (least(color), saturation(color));
    color.map(|component| {
        if range > 0.0 {
            (component - low) * value / range
        } else {
            0.0
        }
    })
}

/// `SetLum` with `ClipColor`
fn with_luminosity(color: Rgb, value: f32) -> Rgb {
    let change = value - luminosity(color);
    let mut color = color.map(|component| component + change);
    let (low, high) = (least(color), greatest(color));
    if low < 0.0 && value > low {
        color = color.map(|c| value + (c - value) * value / (value - low));
    }
    if high > 1.0 && high > value {
        color = color.map(|c| value + (c - value) * (1.0 - value) / (high - value));
    }
    color.map(|component| component.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, FillRule, PathBuilder, Rect, Transform};

    const RED: Rgb = [1.0, 0.0, 0.0];
    const BLUE: Rgb = [0.0, 0.0, 1.0];

    fn opaque([r, g, b]: Rgb) -> [f32; 4] {
        [r, g, b, 1.0]
    }

    /// From the formulas of the specification with Lum = 0.3 R + 0.59 G + 0.11 B
    #[test]
    fn colours_are_brought_back_into_the_range() {
        for (source, backdrop, mode, expected) in [
            // Lum 0.11: 1 - 0.19 = 0.81 and -0.19 twice, then 0.11 + (c - 0.11) 0.11 / 0.3
            (RED, BLUE, Mode::Hue, [0.366_667, 0.0, 0.0]),
            (RED, BLUE, Mode::Color, [0.366_667, 0.0, 0.0]),
            // Lum 0.3: 1.19 and 0.19 twice, then 0.3 + (c - 0.3) 0.7 / 0.89
            (BLUE, RED, Mode::Color, [0.213_483, 0.213_483, 1.0]),
            // The colour is that below, with the luminosity 0.11
            (BLUE, RED, Mode::Luminosity, [0.366_667, 0.0, 0.0]),
            ([0.0; 3], RED, Mode::Luminosity, [0.0; 3]),
            ([1.0; 3], RED, Mode::Luminosity, [1.0; 3]),
            // Without saturation it is gray.
            ([0.5; 3], RED, Mode::Saturation, [0.3; 3]),
            // In the range from the start: 0.4 and 0.6 with the saturation 0.2
            (
                [0.2, 0.2, 0.4],
                [0.4, 0.6, 0.4],
                Mode::Saturation,
                [0.4, 0.6, 0.4],
            ),
        ] {
            let found = composed(opaque(source), opaque(backdrop), mode);
            let expected = opaque(expected);
            let near = found
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-5);
            assert!(near, "{source:?} {backdrop:?} {mode:?}: {found:?}");
        }
    }

    /// Red at half opacity on blue at half opacity: a quarter each of red, of blue and of
    /// the blended colour
    #[test]
    fn opacities_and_the_mask_count() {
        let [r, g, b, a] = composed([0.5, 0.0, 0.0, 0.5], [0.0, 0.0, 0.5, 0.5], Mode::Hue);
        let expected = [0.25 + 0.25 * 0.366_667, 0.0, 0.25, 0.75];
        for (found, expected) in [r, g, b, a].into_iter().zip(expected) {
            assert!((found - expected).abs() < 1e-5, "{found} {expected}");
        }
        let picture = |color| {
            let mut pixmap = Pixmap::new(2, 1).expect("test: picture");
            pixmap.fill(color);
            pixmap
        };
        let source = picture(Color::from_rgba8(255, 0, 0, 255));
        let mut backdrop = picture(Color::from_rgba8(0, 0, 255, 255));
        let mut mask = Mask::new(2, 1).expect("test: mask");
        let left = Rect::from_xywh(0.0, 0.0, 1.0, 1.0).map(PathBuilder::from_rect);
        let left = left.expect("test: path");
        mask.fill_path(&left, FillRule::Winding, false, Transform::identity());
        compose(&source, Mode::Color, Some(&mask), &mut backdrop);
        // 0.366667 * 255 = 93.5
        assert!(matches!(
            backdrop.data(),
            [93 | 94, 0, 0, 255, 0, 0, 255, 255]
        ));
    }
}
