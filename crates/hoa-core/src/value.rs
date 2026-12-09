//! `Probability` and `Confidence` (RFC-0005, HOA-010, HOA-013).
//!
//! They are separate types with no conversion between them: Jev defines a probability per
//! outcome and a confidence per answer. Both refuse non-finite values and values outside
//! [0, 1]; neither ever clamps.

use core::fmt;

/// Why a number is not a valid probability or confidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueError {
    /// NaN or an infinity.
    NotFinite,
    /// Finite but below 0 or above 1.
    OutOfRange,
}

impl fmt::Display for ValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFinite => "value is not finite",
            Self::OutOfRange => "value is outside [0, 1]",
        })
    }
}

impl core::error::Error for ValueError {}

fn unit(value: f64) -> Result<f64, ValueError> {
    if !value.is_finite() {
        return Err(ValueError::NotFinite);
    }
    if !(0.0..=1.0).contains(&value) {
        return Err(ValueError::OutOfRange);
    }
    Ok(value)
}

/// The probability of one outcome: finite, in [0, 1], exactly as received.
///
/// A `Confidence` never converts into a `Probability`:
///
/// ```compile_fail
/// let c = hoa_core::Confidence::try_new(0.5).unwrap();
/// let p: hoa_core::Probability = c.into();
/// ```
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Probability(f64);

impl Probability {
    /// Accept `value` unchanged if it is finite and in [0, 1].
    ///
    /// # Errors
    /// [`ValueError::NotFinite`] or [`ValueError::OutOfRange`]; the value is never clamped.
    pub fn try_new(value: f64) -> Result<Self, ValueError> {
        unit(value).map(Self)
    }

    /// The value as received.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// Jev's confidence in a whole answer: finite, in [0, 1]. Not a probability.
///
/// A `Probability` never converts into a `Confidence`:
///
/// ```compile_fail
/// let p = hoa_core::Probability::try_new(0.5).unwrap();
/// let c: hoa_core::Confidence = p.into();
/// ```
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Confidence(f64);

impl Confidence {
    /// Accept `value` unchanged if it is finite and in [0, 1].
    ///
    /// # Errors
    /// [`ValueError::NotFinite`] or [`ValueError::OutOfRange`]; the value is never clamped.
    pub fn try_new(value: f64) -> Result<Self, ValueError> {
        unit(value).map(Self)
    }

    /// The value as received.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_are_inclusive_and_values_unchanged() {
        for v in [0.0, 1.0, 0.5, f64::MIN_POSITIVE, 1.0 - f64::EPSILON / 2.0] {
            assert_eq!(
                Probability::try_new(v).unwrap().get().to_bits(),
                v.to_bits()
            );
            assert_eq!(Confidence::try_new(v).unwrap().get().to_bits(), v.to_bits());
        }
        assert_eq!(
            Probability::try_new(-0.0).unwrap().get().to_bits(),
            (-0.0f64).to_bits()
        );
    }

    #[test]
    fn refuses_outside_unit_interval_and_non_finite() {
        for v in [1.000_000_1, -0.0001, 1.5, -1.0, f64::MAX] {
            assert_eq!(Probability::try_new(v), Err(ValueError::OutOfRange));
            assert_eq!(Confidence::try_new(v), Err(ValueError::OutOfRange));
        }
        for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(Probability::try_new(v), Err(ValueError::NotFinite));
        }
        let next_above_one = f64::from_bits(1.0f64.to_bits() + 1);
        assert_eq!(
            Probability::try_new(next_above_one),
            Err(ValueError::OutOfRange)
        );
    }
}
