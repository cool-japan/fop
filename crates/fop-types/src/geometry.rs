//! Positions in two dimensions

use crate::Length;
use std::fmt;

/// A 2D point with x and y coordinates
#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub struct Point {
    pub x: Length,
    pub y: Length,
}

impl Point {
    /// Origin point (0, 0)
    pub const ZERO: Self = Self {
        x: Length::ZERO,
        y: Length::ZERO,
    };

    /// Create a new point
    #[inline]
    #[must_use = "this returns a new value without modifying anything"]
    pub const fn new(x: Length, y: Length) -> Self {
        Self { x, y }
    }

    /// Translate the point by an offset
    #[inline]
    #[must_use = "this returns a new value without modifying the original"]
    pub fn translate(self, dx: Length, dy: Length) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
        }
    }
}

impl fmt::Debug for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Point({}, {})", self.x, self.y)
    }
}

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({}, {})", self.x, self.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_point() {
        let p = Point::new(Length::from_pt(10.0), Length::from_pt(20.0));
        assert_eq!(p.x, Length::from_pt(10.0));
        assert_eq!(p.y, Length::from_pt(20.0));

        let translated = p.translate(Length::from_pt(5.0), Length::from_pt(3.0));
        assert_eq!(translated.x, Length::from_pt(15.0));
        assert_eq!(translated.y, Length::from_pt(23.0));
    }

    #[test]
    fn test_point_display() {
        let p = Point::new(Length::from_pt(10.0), Length::from_pt(20.0));
        assert_eq!(format!("{}", p), "(10pt, 20pt)");

        let p_zero = Point::ZERO;
        assert_eq!(format!("{}", p_zero), "(0pt, 0pt)");

        let p_neg = Point::new(Length::from_pt(-5.5), Length::from_pt(12.25));
        assert_eq!(format!("{}", p_neg), "(-5.5pt, 12.25pt)");
    }
}

#[cfg(test)]
mod geometry_extra_tests {
    use super::*;

    // --- Point ---

    #[test]
    fn test_point_zero() {
        assert_eq!(Point::ZERO.x, Length::ZERO);
        assert_eq!(Point::ZERO.y, Length::ZERO);
    }

    #[test]
    fn test_point_translate_positive() {
        let p = Point::new(Length::from_pt(5.0), Length::from_pt(10.0));
        let t = p.translate(Length::from_pt(3.0), Length::from_pt(7.0));
        assert_eq!(t.x, Length::from_pt(8.0));
        assert_eq!(t.y, Length::from_pt(17.0));
    }

    #[test]
    fn test_point_translate_negative() {
        let p = Point::new(Length::from_pt(20.0), Length::from_pt(30.0));
        let t = p.translate(Length::from_pt(-5.0), Length::from_pt(-10.0));
        assert_eq!(t.x, Length::from_pt(15.0));
        assert_eq!(t.y, Length::from_pt(20.0));
    }

    #[test]
    fn test_point_translate_zero() {
        let p = Point::new(Length::from_pt(5.0), Length::from_pt(5.0));
        let t = p.translate(Length::ZERO, Length::ZERO);
        assert_eq!(t, p);
    }

    #[test]
    fn test_point_equality() {
        let a = Point::new(Length::from_pt(3.0), Length::from_pt(4.0));
        let b = Point::new(Length::from_pt(3.0), Length::from_pt(4.0));
        assert_eq!(a, b);
    }

    #[test]
    fn test_point_inequality() {
        let a = Point::new(Length::from_pt(3.0), Length::from_pt(4.0));
        let b = Point::new(Length::from_pt(3.0), Length::from_pt(5.0));
        assert_ne!(a, b);
    }

    #[test]
    fn test_point_debug_format() {
        let p = Point::new(Length::from_pt(10.0), Length::from_pt(20.0));
        let s = format!("{:?}", p);
        assert!(s.contains("10pt"));
        assert!(s.contains("20pt"));
    }

    // --- Size ---

    // --- Rect ---
}
