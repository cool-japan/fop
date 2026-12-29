//! Length type for dimensional measurements
//!
//! All lengths are stored internally as millipoints (1/1000 of a point).
//! This provides sufficient precision while using integer arithmetic.

use std::fmt;

/// Millipoints in sums over a paragraph or a flow
///
/// [`Length`] ends at 2.1 million points. One paragraph with 50 000 inlines of 40
/// characters is longer when it is measured as a single line.
pub type Mpt = i64;

/// Length measurement stored as millipoints (1/1000 point)
///
/// Conversion factors:
/// - 1 point = 1/72 inch
/// - 1 inch = 72 points = 72000 millipoints
/// - 1 mm = 2.834645669 points
/// - 1 cm = 28.34645669 points
///
/// Arithmetic saturates at [`Length::MIN`] and [`Length::MAX`] in every build
/// profile, so an extreme value in a document can neither panic nor wrap round
/// to the opposite sign. Use the `checked_*` methods where the caller has to
/// know that a result did not fit.
#[derive(Copy, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Length {
    millipoints: i32,
}

impl Length {
    /// Zero length constant
    pub const ZERO: Self = Self { millipoints: 0 };

    /// The largest length that can be represented (about 2 147 483pt)
    pub const MAX: Self = Self {
        millipoints: i32::MAX,
    };

    /// The smallest (most negative) length that can be represented
    pub const MIN: Self = Self {
        millipoints: i32::MIN,
    };

    /// Create a length from a sum of millipoints
    ///
    /// Sums beyond [`Length::MIN`] and [`Length::MAX`] give these values, as in
    /// the arithmetic of lengths.
    #[inline]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn from_mpt(sum: Mpt) -> Self {
        let bounded = sum.clamp(i32::MIN.into(), i32::MAX.into());
        Self {
            millipoints: bounded as i32,
        }
    }

    /// This length as the start of, or a part of, a longer sum
    #[inline]
    #[must_use = "the result should be used"]
    pub const fn to_mpt(self) -> Mpt {
        self.millipoints as Mpt
    }

    /// Conversion factor: points to millipoints
    const PT_TO_MILLI: f64 = 1000.0;

    /// Conversion factor: inches to millipoints (72 * 1000)
    const IN_TO_MILLI: f64 = 72000.0;

    /// Conversion factor: millimeters to millipoints
    const MM_TO_MILLI: f64 = 2834.645669;

    /// Conversion factor: centimeters to millipoints
    const CM_TO_MILLI: f64 = 28346.45669;

    /// Create a length from points
    #[inline]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn from_pt(pt: f64) -> Self {
        Self {
            millipoints: (pt * Self::PT_TO_MILLI).round() as i32,
        }
    }

    /// Create a length from inches
    #[inline]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn from_inch(inch: f64) -> Self {
        Self {
            millipoints: (inch * Self::IN_TO_MILLI).round() as i32,
        }
    }

    /// Create a length from millimeters
    #[inline]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn from_mm(mm: f64) -> Self {
        Self {
            millipoints: (mm * Self::MM_TO_MILLI).round() as i32,
        }
    }

    /// Create a length from centimeters
    #[inline]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn from_cm(cm: f64) -> Self {
        Self {
            millipoints: (cm * Self::CM_TO_MILLI).round() as i32,
        }
    }

    /// Create a length from millipoints directly
    #[inline]
    #[must_use = "this returns a new value without modifying anything"]
    pub const fn from_millipoints(millipoints: i32) -> Self {
        Self { millipoints }
    }

    /// Get the value in points
    #[inline]
    #[must_use = "the result should be used"]
    pub fn to_pt(self) -> f64 {
        self.millipoints as f64 / Self::PT_TO_MILLI
    }

    /// Get the value in inches
    #[inline]
    #[must_use = "the result should be used"]
    pub fn to_inch(self) -> f64 {
        self.millipoints as f64 / Self::IN_TO_MILLI
    }

    /// Get the value in millimeters
    #[inline]
    #[must_use = "the result should be used"]
    pub fn to_mm(self) -> f64 {
        self.millipoints as f64 / Self::MM_TO_MILLI
    }

    /// Get the value in centimeters
    #[inline]
    #[must_use = "the result should be used"]
    pub fn to_cm(self) -> f64 {
        self.millipoints as f64 / Self::CM_TO_MILLI
    }

    /// Get the raw millipoint value
    #[inline]
    #[must_use = "the result should be used"]
    pub const fn millipoints(self) -> i32 {
        self.millipoints
    }

    /// Add two lengths, or `None` when the sum cannot be represented
    #[inline]
    #[must_use = "this returns a new value without modifying the original"]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.millipoints
            .checked_add(other.millipoints)
            .map(Self::from_millipoints)
    }

    /// Subtract two lengths, or `None` when the difference cannot be represented
    #[inline]
    #[must_use = "this returns a new value without modifying the original"]
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        self.millipoints
            .checked_sub(other.millipoints)
            .map(Self::from_millipoints)
    }

    /// Multiply by a scalar, or `None` when the product cannot be represented
    #[inline]
    #[must_use = "this returns a new value without modifying the original"]
    pub fn checked_mul(self, scalar: i32) -> Option<Self> {
        self.millipoints
            .checked_mul(scalar)
            .map(Self::from_millipoints)
    }

    /// Create a length from points, or `None` when `pt` is not finite or lies
    /// outside [`Length::MIN`]..=[`Length::MAX`]
    ///
    /// Unlike [`Length::from_pt`], which clamps, this lets a parser reject a
    /// value such as `1e300pt`.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn try_from_pt(pt: f64) -> Option<Self> {
        let millipoints = (pt * Self::PT_TO_MILLI).round();
        (millipoints.is_finite()
            && millipoints >= f64::from(i32::MIN)
            && millipoints <= f64::from(i32::MAX))
        .then_some(Self {
            millipoints: millipoints as i32,
        })
    }

    /// Get the absolute value
    #[inline]
    #[must_use = "this returns a new value without modifying the original"]
    pub fn abs(self) -> Self {
        Self {
            millipoints: self.millipoints.saturating_abs(),
        }
    }
}

impl std::ops::Neg for Length {
    type Output = Self;

    #[inline]
    fn neg(self) -> Self {
        Self {
            millipoints: self.millipoints.saturating_neg(),
        }
    }
}

impl fmt::Debug for Length {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Length({}pt)", self.to_pt())
    }
}

impl fmt::Display for Length {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}pt", self.to_pt())
    }
}

impl std::ops::Add for Length {
    type Output = Self;

    #[inline]
    fn add(self, other: Self) -> Self {
        Self {
            millipoints: self.millipoints.saturating_add(other.millipoints),
        }
    }
}

impl std::ops::Sub for Length {
    type Output = Self;

    #[inline]
    fn sub(self, other: Self) -> Self {
        Self {
            millipoints: self.millipoints.saturating_sub(other.millipoints),
        }
    }
}

impl std::ops::Mul<i32> for Length {
    type Output = Self;

    #[inline]
    fn mul(self, scalar: i32) -> Self {
        Self {
            millipoints: self.millipoints.saturating_mul(scalar),
        }
    }
}

impl std::ops::Div<i32> for Length {
    type Output = Self;

    #[inline]
    fn div(self, scalar: i32) -> Self {
        Self {
            millipoints: self.millipoints.saturating_div(scalar),
        }
    }
}

impl std::ops::AddAssign for Length {
    #[inline]
    fn add_assign(&mut self, other: Self) {
        self.millipoints = self.millipoints.saturating_add(other.millipoints);
    }
}

impl std::ops::SubAssign for Length {
    #[inline]
    fn sub_assign(&mut self, other: Self) {
        self.millipoints = self.millipoints.saturating_sub(other.millipoints);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zero() {
        assert_eq!(Length::ZERO.millipoints(), 0);
        assert_eq!(Length::ZERO.to_pt(), 0.0);
    }

    #[test]
    fn test_point_conversion() {
        let len = Length::from_pt(72.0);
        assert_eq!(len.millipoints(), 72000);
        assert!((len.to_pt() - 72.0).abs() < 0.001);
    }

    #[test]
    fn test_inch_conversion() {
        let len = Length::from_inch(1.0);
        assert_eq!(len.millipoints(), 72000);
        assert!((len.to_inch() - 1.0).abs() < 0.001);
        assert!((len.to_pt() - 72.0).abs() < 0.001);
    }

    #[test]
    fn test_mm_conversion() {
        let len = Length::from_mm(25.4);
        // 25.4 mm = 1 inch = 72 points
        assert!((len.to_inch() - 1.0).abs() < 0.001);
        assert!((len.to_pt() - 72.0).abs() < 0.1);
    }

    #[test]
    fn test_cm_conversion() {
        let len = Length::from_cm(2.54);
        // 2.54 cm = 1 inch = 72 points
        assert!((len.to_inch() - 1.0).abs() < 0.001);
        assert!((len.to_pt() - 72.0).abs() < 0.1);
    }

    #[test]
    fn test_arithmetic() {
        let a = Length::from_pt(10.0);
        let b = Length::from_pt(5.0);

        let sum = a + b;
        assert!((sum.to_pt() - 15.0).abs() < 0.001);

        let diff = a - b;
        assert!((diff.to_pt() - 5.0).abs() < 0.001);

        let prod = a * 2;
        assert!((prod.to_pt() - 20.0).abs() < 0.001);

        let quot = a / 2;
        assert!((quot.to_pt() - 5.0).abs() < 0.001);
    }

    /// Extreme lengths must neither panic nor wrap to the opposite sign.
    #[test]
    fn test_arithmetic_saturates() {
        let one = Length::from_pt(1.0);
        assert_eq!(Length::MAX + one, Length::MAX);
        assert_eq!(Length::MIN - one, Length::MIN);
        assert_eq!(Length::MAX * 2, Length::MAX);
        assert_eq!(Length::MAX * -2, Length::MIN);
        assert_eq!(-Length::MIN, Length::MAX);
        assert_eq!(Length::MIN.abs(), Length::MAX);
        assert_eq!(Length::MIN / -1, Length::MAX);

        let mut sum = Length::MAX;
        sum += one;
        assert_eq!(sum, Length::MAX);
        let mut difference = Length::MIN;
        difference -= one;
        assert_eq!(difference, Length::MIN);

        assert_eq!(Length::from_pt(1e300), Length::MAX);
        assert_eq!(Length::from_pt(-1e300), Length::MIN);
    }

    #[test]
    fn test_checked_arithmetic_reports_overflow() {
        let one = Length::from_pt(1.0);
        assert_eq!(one.checked_add(one), Some(Length::from_pt(2.0)));
        assert_eq!(Length::MAX.checked_add(one), None);
        assert_eq!(Length::MIN.checked_sub(one), None);
        assert_eq!(Length::MAX.checked_mul(2), None);
        assert_eq!(one.checked_mul(3), Some(Length::from_pt(3.0)));
    }

    #[test]
    fn test_try_from_pt_rejects_unrepresentable_values() {
        assert_eq!(Length::try_from_pt(12.5), Some(Length::from_pt(12.5)));
        for pt in [1e300, -1e300, f64::INFINITY, f64::NAN, 2_147_484.0] {
            assert_eq!(Length::try_from_pt(pt), None, "{pt}");
        }
    }

    #[test]
    fn test_abs_neg() {
        let len = Length::from_pt(-10.0);
        assert_eq!(len.abs(), Length::from_pt(10.0));
        assert_eq!(-len, Length::from_pt(10.0));
    }

    #[test]
    fn test_ordering() {
        let a = Length::from_pt(10.0);
        let b = Length::from_pt(20.0);
        assert!(a < b);
        assert!(b > a);
        assert_eq!(a, a);
    }

    #[test]
    fn test_display() {
        let len = Length::from_pt(12.0);
        assert_eq!(format!("{}", len), "12pt");

        let zero = Length::ZERO;
        assert_eq!(format!("{}", zero), "0pt");

        let negative = Length::from_pt(-5.5);
        assert_eq!(format!("{}", negative), "-5.5pt");

        let fractional = Length::from_pt(12.345);
        assert_eq!(format!("{}", fractional), "12.345pt");
    }

    #[test]
    fn test_display_units() {
        // Display always shows points
        let from_inch = Length::from_inch(1.0);
        assert_eq!(format!("{}", from_inch), "72pt");

        let from_mm = Length::from_mm(25.4);
        // 25.4mm ≈ 72pt (1 inch)
        assert!(format!("{}", from_mm).contains("pt"));

        let from_cm = Length::from_cm(2.54);
        // 2.54cm ≈ 72pt (1 inch)
        assert!(format!("{}", from_cm).contains("pt"));
    }
}

#[cfg(test)]
mod length_extra_tests {
    use super::*;

    const TOLERANCE: f64 = 0.01;

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < TOLERANCE
    }

    // --- Unit conversion round-trips ---

    #[test]
    fn test_mm_roundtrip() {
        let mm = Length::from_mm(42.0);
        assert!(approx(mm.to_mm(), 42.0));
    }

    #[test]
    fn test_cm_roundtrip() {
        let cm = Length::from_cm(5.5);
        assert!(approx(cm.to_cm(), 5.5));
    }

    #[test]
    fn test_inch_roundtrip() {
        let inch = Length::from_inch(3.0);
        assert!(approx(inch.to_inch(), 3.0));
    }

    #[test]
    fn test_pt_roundtrip() {
        let pt = Length::from_pt(144.0);
        assert!(approx(pt.to_pt(), 144.0));
    }

    // --- Cross-unit equivalence ---

    #[test]
    fn test_25_4mm_equals_1inch() {
        // 25.4 mm = 1 inch exactly
        let mm = Length::from_mm(25.4);
        let inch = Length::from_inch(1.0);
        assert!(approx(mm.to_pt(), inch.to_pt()));
    }

    #[test]
    fn test_2_54cm_equals_1inch() {
        let cm = Length::from_cm(2.54);
        let inch = Length::from_inch(1.0);
        assert!(approx(cm.to_pt(), inch.to_pt()));
    }

    #[test]
    fn test_1cm_equals_10mm() {
        let cm = Length::from_cm(1.0);
        let mm = Length::from_mm(10.0);
        assert!(approx(cm.to_pt(), mm.to_pt()));
    }

    #[test]
    fn test_1inch_equals_72pt() {
        let inch = Length::from_inch(1.0);
        assert!(approx(inch.to_pt(), 72.0));
    }

    #[test]
    fn test_a4_width_mm_to_pt() {
        // A4 width: 210mm ≈ 595.276 pt
        let w = Length::from_mm(210.0);
        assert!(approx(w.to_pt(), 595.276));
    }

    #[test]
    fn test_a4_height_mm_to_pt() {
        // A4 height: 297mm ≈ 841.890 pt
        let h = Length::from_mm(297.0);
        assert!(approx(h.to_pt(), 841.890));
    }

    #[test]
    fn test_letter_width_in_to_pt() {
        // US Letter: 8.5in × 11in
        let w = Length::from_inch(8.5);
        assert!(approx(w.to_pt(), 612.0));
    }

    #[test]
    fn test_letter_height_in_to_pt() {
        let h = Length::from_inch(11.0);
        assert!(approx(h.to_pt(), 792.0));
    }

    // --- Comparison via Ord ---

    #[test]
    fn test_max_via_ord() {
        let a = Length::from_mm(5.0);
        let b = Length::from_mm(10.0);
        assert_eq!(a.max(b), b);
        assert_eq!(b.max(a), b);
    }

    #[test]
    fn test_min_via_ord() {
        let a = Length::from_mm(5.0);
        let b = Length::from_mm(10.0);
        assert_eq!(a.min(b), a);
        assert_eq!(b.min(a), a);
    }

    #[test]
    fn test_clamp_via_ord() {
        let val = Length::from_mm(15.0);
        let lo = Length::from_mm(0.0);
        let hi = Length::from_mm(10.0);
        assert_eq!(val.clamp(lo, hi), hi);

        let val2 = Length::from_mm(-5.0);
        assert_eq!(val2.clamp(lo, hi), lo);

        let val3 = Length::from_mm(7.0);
        assert_eq!(val3.clamp(lo, hi), val3);
    }

    // --- Arithmetic ---

    #[test]
    fn test_add_assign() {
        let mut a = Length::from_pt(10.0);
        a += Length::from_pt(5.0);
        assert!(approx(a.to_pt(), 15.0));
    }

    #[test]
    fn test_sub_assign() {
        let mut a = Length::from_pt(10.0);
        a -= Length::from_pt(3.0);
        assert!(approx(a.to_pt(), 7.0));
    }

    #[test]
    fn test_mul_i32() {
        let a = Length::from_pt(7.0);
        assert!(approx((a * 3).to_pt(), 21.0));
    }

    #[test]
    fn test_div_i32() {
        let a = Length::from_pt(15.0);
        assert!(approx((a / 5).to_pt(), 3.0));
    }

    #[test]
    fn test_neg_operator() {
        let a = Length::from_pt(8.0);
        assert!(approx((-a).to_pt(), -8.0));
    }

    #[test]
    fn test_abs_positive() {
        let a = Length::from_pt(5.0);
        assert_eq!(a.abs(), a);
    }

    #[test]
    fn test_abs_negative() {
        let a = Length::from_pt(-5.0);
        assert!(approx(a.abs().to_pt(), 5.0));
    }

    // --- Millipoints ---

    #[test]
    fn test_from_millipoints_and_back() {
        let mp = 72000_i32;
        let len = Length::from_millipoints(mp);
        assert_eq!(len.millipoints(), mp);
        assert!(approx(len.to_pt(), 72.0));
    }

    #[test]
    fn test_zero_millipoints() {
        assert_eq!(Length::ZERO.millipoints(), 0);
    }

    #[test]
    fn test_negative_millipoints() {
        let neg = Length::from_pt(-10.0);
        assert!(neg.millipoints() < 0);
    }

    // --- FontContext ---

    // --- Display/Debug ---

    #[test]
    fn test_debug_format() {
        let len = Length::from_pt(36.0);
        let s = format!("{:?}", len);
        assert!(s.contains("36pt"));
    }

    #[test]
    fn test_display_zero() {
        assert_eq!(format!("{}", Length::ZERO), "0pt");
    }

    #[test]
    fn test_display_fractional() {
        let len = Length::from_pt(1.5);
        assert_eq!(format!("{}", len), "1.5pt");
    }

    // --- Sums ---

    #[test]
    fn sums_beyond_the_range_of_a_length_are_exact_until_converted() {
        // 50 000 inlines of 40 characters, each 5pt wide: 10 000 000pt
        let width: Mpt = (0..50_000).map(|_| Length::from_pt(200.0).to_mpt()).sum();
        assert_eq!(width, 10_000_000_000);
        assert_eq!(Length::from_mpt(width), Length::MAX);
        assert_eq!(Length::from_mpt(-width), Length::MIN);
        assert_eq!(Length::from_mpt(-1500), Length::from_pt(-1.5));
        assert_eq!(Length::from_mpt(Length::MIN.to_mpt()), Length::MIN);
    }

    // --- LengthUnit Debug ---
}

#[cfg(test)]
mod length_unit_conversion_tests {
    use super::*;

    const TOL: f64 = 0.001;

    fn approx_eq(a: f64, b: f64) -> bool {
        (a - b).abs() < TOL
    }

    // --- 1mm = 2.8346...pt ---

    #[test]
    fn test_1mm_to_pt_approx_2_8346() {
        let l = Length::from_mm(1.0);
        let pts = l.to_pt();
        assert!(
            (pts - 2.8346).abs() < 0.01,
            "1mm should be ~2.83pt, got {}",
            pts
        );
    }

    // --- 1cm = 10mm ---

    #[test]
    fn test_1cm_equals_10mm_pt_value() {
        let cm = Length::from_cm(1.0);
        let mm = Length::from_mm(10.0);
        assert!(approx_eq(cm.to_pt(), mm.to_pt()), "1cm != 10mm in pt");
    }

    // --- 1in = 72pt ---

    #[test]
    fn test_1in_equals_72pt() {
        let inch = Length::from_inch(1.0);
        assert!(
            approx_eq(inch.to_pt(), 72.0),
            "1in should be 72pt, got {}",
            inch.to_pt()
        );
    }

    // --- pc unit: 1pc = 12pt ---

    #[test]
    fn test_pica_to_pt() {
        // 1 pica = 12 pt (1/6 inch)
        // Build via 12pt directly since we have no from_pc
        let one_pica_via_pt = Length::from_pt(12.0);
        let one_pica_via_inch = Length::from_inch(1.0 / 6.0);
        assert!(approx_eq(
            one_pica_via_pt.to_pt(),
            one_pica_via_inch.to_pt()
        ));
    }

    // --- px equivalence (CSS px = 1/96 inch) ---

    #[test]
    fn test_css_px_to_pt() {
        // 1 CSS px = 1/96 inch = 0.75 pt
        let one_px = Length::from_inch(1.0 / 96.0);
        assert!(
            (one_px.to_pt() - 0.75).abs() < 0.01,
            "1px should be 0.75pt, got {}",
            one_px.to_pt()
        );
    }

    #[test]
    fn test_96px_equals_72pt() {
        // 96px = 1in = 72pt
        let ninety_six_px = Length::from_inch(1.0);
        assert!(
            approx_eq(ninety_six_px.to_pt(), 72.0),
            "96px (=1in) should be 72pt"
        );
    }

    // --- millipoint precision ---

    #[test]
    fn test_millipoint_precision_1pt() {
        let l = Length::from_pt(1.0);
        assert_eq!(l.millipoints(), 1000);
    }

    #[test]
    fn test_millipoint_precision_1inch() {
        let l = Length::from_inch(1.0);
        assert_eq!(l.millipoints(), 72_000);
    }

    // --- round trip: pt -> millipoints -> pt ---

    #[test]
    fn test_pt_millipoints_roundtrip_fractional() {
        let l = Length::from_pt(3.5);
        assert!(approx_eq(l.to_pt(), 3.5));
    }

    // --- zero conversions ---

    #[test]
    fn test_zero_mm_to_pt() {
        let l = Length::from_mm(0.0);
        assert_eq!(l.to_pt(), 0.0);
    }

    #[test]
    fn test_zero_cm_to_pt() {
        assert_eq!(Length::from_cm(0.0).to_pt(), 0.0);
    }

    #[test]
    fn test_zero_inch_to_pt() {
        assert_eq!(Length::from_inch(0.0).to_pt(), 0.0);
    }

    // --- negative values ---

    #[test]
    fn test_negative_mm() {
        let l = Length::from_mm(-5.0);
        assert!(l.millipoints() < 0);
        assert!(l < Length::ZERO);
    }

    #[test]
    fn test_negative_inch() {
        let l = Length::from_inch(-1.0);
        assert!((l.to_pt() - (-72.0)).abs() < 0.1, "got {}pt", l.to_pt());
    }

    // --- multiplication by f64 via millipoints ---

    #[test]
    fn test_mul_by_i32_scalar() {
        let l = Length::from_pt(12.0);
        let result = l * 3;
        assert!(approx_eq(result.to_pt(), 36.0));
    }

    #[test]
    fn test_div_by_i32_scalar() {
        let l = Length::from_pt(30.0);
        let result = l / 5;
        assert!(approx_eq(result.to_pt(), 6.0));
    }

    // --- max/min (inherited from Ord) ---

    #[test]
    fn test_max_of_two_lengths() {
        let a = Length::from_mm(5.0);
        let b = Length::from_mm(10.0);
        assert_eq!(a.max(b), b);
    }

    #[test]
    fn test_min_of_two_lengths() {
        let a = Length::from_mm(5.0);
        let b = Length::from_mm(10.0);
        assert_eq!(a.min(b), a);
    }

    // --- ordering ---

    #[test]
    fn test_ordering_less_than() {
        let a = Length::from_mm(5.0);
        let b = Length::from_mm(10.0);
        assert!(a < b);
    }

    #[test]
    fn test_ordering_greater_than() {
        let a = Length::from_mm(10.0);
        let b = Length::from_mm(5.0);
        assert!(a > b);
    }

    #[test]
    fn test_ordering_equal() {
        let a = Length::from_pt(12.0);
        let b = Length::from_pt(12.0);
        assert!(a <= b && b <= a);
    }

    // --- addition and subtraction across units ---

    #[test]
    fn test_add_mm_and_pt() {
        // 25.4mm + 0pt = 1in = 72pt
        let mm = Length::from_mm(25.4);
        let pt = Length::from_pt(0.0);
        let result = mm + pt;
        assert!((result.to_pt() - 72.0).abs() < 0.1);
    }

    #[test]
    fn test_sub_pt_from_inch() {
        // 1in - 36pt = 0.5in = 36pt
        let inch = Length::from_inch(1.0);
        let half = Length::from_pt(36.0);
        let result = inch - half;
        assert!((result.to_pt() - 36.0).abs() < 0.1);
    }

    // --- abs ---

    #[test]
    fn test_abs_of_negative_mm() {
        let l = Length::from_mm(-7.5);
        let abs = l.abs();
        assert!(approx_eq(abs.to_mm(), 7.5));
    }

    // --- neg operator ---

    #[test]
    fn test_neg_of_positive_length() {
        let l = Length::from_pt(10.0);
        let neg = -l;
        assert!(approx_eq(neg.to_pt(), -10.0));
    }

    #[test]
    fn test_neg_of_negative_length() {
        let l = Length::from_pt(-5.0);
        let pos = -l;
        assert!(approx_eq(pos.to_pt(), 5.0));
    }

    // --- clamp ---

    #[test]
    fn test_clamp_length() {
        let val = Length::from_pt(150.0);
        let lo = Length::from_pt(0.0);
        let hi = Length::from_pt(100.0);
        assert_eq!(val.clamp(lo, hi), hi);
    }

    // --- add_assign / sub_assign ---

    #[test]
    fn test_add_assign_mm() {
        let mut a = Length::from_mm(5.0);
        a += Length::from_mm(3.0);
        assert!(approx_eq(a.to_mm(), 8.0));
    }

    #[test]
    fn test_sub_assign_pt() {
        let mut a = Length::from_pt(20.0);
        a -= Length::from_pt(8.0);
        assert!(approx_eq(a.to_pt(), 12.0));
    }
}
