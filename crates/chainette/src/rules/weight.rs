use crate::Event;

/// The weight of the events of a kind, see
/// [`RuleSetBuilder::weight`](crate::RuleSetBuilder::weight).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Weight {
    /// The same weight for all events, from 0 to 1,000,000.
    Fixed(f64),
    /// The weight is log2(1 + value) for the value with this name. An event without a number in
    /// this value has the weight 1, and a negative number is treated as 0.
    Value(String),
}

/// A weight in thousandths. Sums of integers do not depend on the order of the events.
pub(crate) type Thousandths = u64;

/// The weight of an event without a definition.
pub(crate) const DEFAULT: Thousandths = 1_000;

const LARGEST: f64 = 1_000_000.0;

impl Weight {
    /// Creates a weight that is the same for all events of the kind.
    pub fn fixed(weight: f64) -> Self {
        Self::Fixed(weight)
    }

    /// Creates a weight that increases by about 1 if the number in the value doubles.
    pub fn value(name: impl Into<String>) -> Self {
        Self::Value(name.into())
    }

    pub(super) fn is_valid(&self) -> bool {
        match self {
            Self::Fixed(weight) => (0.0..=LARGEST).contains(weight),
            Self::Value(name) => !name.trim().is_empty(),
        }
    }

    pub(super) fn of(&self, event: &Event) -> Thousandths {
        match self {
            Self::Fixed(weight) => (weight * 1_000.0).round() as Thousandths,
            Self::Value(name) => match event.value(name).and_then(crate::Value::as_number) {
                Some(number) => log2(1.0 + number.max(0.0)),
                None => DEFAULT,
            },
        }
    }
}

/// Returns the logarithm of a finite number that is at least 1. The precision of `f64::log2`
/// depends on the platform, and the multiplications used here do not.
fn log2(number: f64) -> Thousandths {
    const MANTISSA: u64 = (1 << 52) - 1;
    const DIGITS: u32 = 30;
    let bits = number.to_bits();
    let whole = (bits >> 52) - 1_023;
    let mut rest = f64::from_bits((bits & MANTISSA) | (1_023 << 52));
    let mut fraction = 0;
    for _ in 0..DIGITS {
        rest *= rest;
        fraction <<= 1;
        if rest >= 2.0 {
            rest /= 2.0;
            fraction |= 1;
        }
    }
    whole * 1_000 + ((fraction * 1_000 + (1 << (DIGITS - 1))) >> DIGITS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logarithm_is_rounded_to_thousandths() {
        for (number, expected) in [
            (1.0, 0),
            (2.0, 1_000),
            (3.0, 1_585),
            (4.0, 2_000),
            (31.0, 4_954),
            (1_001.0, 9_967),
            (f64::MAX, 1_024_000),
        ] {
            assert_eq!(log2(number), expected, "{number}");
        }
        let mut number: f64 = 1.0;
        while number < 1e300 {
            let difference = log2(number) as f64 / 1_000.0 - number.log2();
            assert!(difference.abs() < 0.000_501, "{number}");
            number *= 1.37;
        }
    }
}
