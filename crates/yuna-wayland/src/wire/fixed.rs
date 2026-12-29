//! Wayland's fractional number.

/// A signed number of 24 bits before the point and 8 after, as the protocol carries it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fixed(i32);

impl Fixed {
    /// The number whose 32 bits on the wire are `bits`.
    pub const fn from_bits(bits: i32) -> Self {
        Self(bits)
    }

    /// Its 32 bits on the wire.
    pub const fn to_bits(self) -> i32 {
        self.0
    }
}

impl From<Fixed> for f64 {
    fn from(fixed: Fixed) -> Self {
        Self::from(fixed.0) / 256.0
    }
}

/// The nearest 256th, the one away from zero of two as near, as libwayland rounds. A number out of range gives the
/// nearest that the protocol can carry, and one that is not a number gives 0.
impl From<f64> for Fixed {
    fn from(number: f64) -> Self {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the cast saturates, as documented"
        )]
        Self((number * 256.0).round() as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// libwayland's `fixed_double_conversions`.
    #[test]
    fn a_number_and_its_bits() {
        for (number, bits) in [
            (62.125, 0x3e20),
            (-1200.625, -0x4b0a0),
            (0.0, 0),
            (1.0, 0x100),
            (-1.0, -0x100),
        ] {
            assert_eq!(Fixed::from(number), Fixed::from_bits(bits));
            assert_eq!(f64::from(Fixed::from_bits(bits)), number);
        }
    }

    #[test]
    fn a_number_out_of_range_is_the_nearest_carried() {
        assert_eq!(Fixed::from(1e12).to_bits(), i32::MAX);
        assert_eq!(Fixed::from(-1e12).to_bits(), i32::MIN);
        assert_eq!(Fixed::from(f64::NAN).to_bits(), 0);
    }

    /// As libwayland's `wl_fixed_from_double`.
    #[test]
    fn the_one_away_from_zero_of_two_as_near() {
        assert_eq!(Fixed::from(0.5 / 256.0).to_bits(), 1);
        assert_eq!(Fixed::from(1.5 / 256.0).to_bits(), 2);
        assert_eq!(Fixed::from(-0.5 / 256.0).to_bits(), -1);
    }
}
