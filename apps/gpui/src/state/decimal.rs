//! Decimal integers represented as strings.
//!
//! Sequences, row versions and queue revisions are 64-bit counters that the core transports as
//! decimal strings so they survive JSON and JavaScript numeric precision. They are compared by
//! length and then lexicographically, and incremented with a carry, without ever converting to a
//! machine integer.

use std::{cmp::Ordering, fmt};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DecimalString(String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidDecimalString {
    value: String,
}

impl InvalidDecimalString {
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }
}

impl fmt::Display for InvalidDecimalString {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "invalid decimal string: {:?}", self.value)
    }
}

impl std::error::Error for InvalidDecimalString {}

impl DecimalString {
    pub fn parse(value: &str) -> Result<Self, InvalidDecimalString> {
        let valid = !value.is_empty()
            && value.bytes().all(|byte| byte.is_ascii_digit())
            && (value == "0" || !value.starts_with('0'));
        if !valid {
            return Err(InvalidDecimalString {
                value: value.to_owned(),
            });
        }
        Ok(Self(value.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Adds one, preserving the canonical representation (`"9"` becomes `"10"`).
    #[must_use]
    pub fn increment(&self) -> Self {
        let mut digits: Vec<u8> = self.0.bytes().map(|byte| byte - b'0').collect();
        let mut carry = 1;
        for digit in digits.iter_mut().rev() {
            let sum = *digit + carry;
            *digit = sum % 10;
            carry = sum / 10;
            if carry == 0 {
                break;
            }
        }
        if carry > 0 {
            digits.insert(0, carry);
        }
        Self(
            digits
                .into_iter()
                .map(|digit| char::from(b'0' + digit))
                .collect(),
        )
    }
}

impl fmt::Display for DecimalString {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Ord for DecimalString {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0
            .len()
            .cmp(&other.0.len())
            .then_with(|| self.0.cmp(&other.0))
    }
}

impl PartialOrd for DecimalString {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rejects_non_canonical_values() {
        for value in ["", "00", "01", "-1", "1.5", " 1", "1e3", "abc"] {
            assert!(DecimalString::parse(value).is_err(), "accepted {value:?}");
        }
        assert_eq!(DecimalString::parse("0").unwrap().as_str(), "0");
        assert_eq!(
            DecimalString::parse("9007199254740993").unwrap().as_str(),
            "9007199254740993"
        );
    }

    #[test]
    fn comparison_uses_length_before_lexicographic_order() {
        let values = ["0", "1", "9", "10", "99", "100", "9007199254740993"];

        for (left_index, left) in values.iter().enumerate() {
            for (right_index, right) in values.iter().enumerate() {
                let left = DecimalString::parse(left).unwrap();
                let right = DecimalString::parse(right).unwrap();

                assert_eq!(
                    left.cmp(&right),
                    left_index.cmp(&right_index),
                    "{left} compared with {right}"
                );
            }
        }
    }

    #[test]
    fn increment_carries_without_losing_precision() {
        let cases = [
            ("0", "1"),
            ("8", "9"),
            ("9", "10"),
            ("99", "100"),
            ("123456789", "123456790"),
            ("9007199254740993", "9007199254740994"),
            ("999999999999999999999999", "1000000000000000000000000"),
        ];

        for (input, expected) in cases {
            assert_eq!(
                DecimalString::parse(input).unwrap().increment().as_str(),
                expected
            );
        }
    }

    #[test]
    fn sorting_orders_numerically() {
        let mut values: Vec<DecimalString> = ["10", "2", "1", "100", "9"]
            .into_iter()
            .map(|value| DecimalString::parse(value).unwrap())
            .collect();
        values.sort();

        let ordered: Vec<&str> = values.iter().map(DecimalString::as_str).collect();
        assert_eq!(ordered, ["1", "2", "9", "10", "100"]);
    }
}
