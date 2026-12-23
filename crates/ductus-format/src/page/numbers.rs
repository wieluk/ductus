//! Numbers as pages hold them.

use std::fmt::{self, Write as _};

const POWERS: [f64; 8] = [1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7];

/// Rounded to some decimals, without trailing zeros. Pages hold millions of these.
pub(super) struct Num(f64, usize);

pub(super) fn n2(v: f64) -> Num {
    Num(v, 2)
}

pub(super) fn n3(v: f64) -> Num {
    Num(v, 3)
}

impl fmt::Display for Num {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let Num(v, decimals) = *self;
        let scaled = (v * POWERS[decimals]).round();
        if !scaled.is_finite() || scaled.abs() >= 1e15 {
            return write!(out, "{v}");
        }
        let mut n = scaled as i64;
        if n < 0 {
            out.write_char('-')?;
            n = -n;
        }
        let mut digits = [0u8; 20];
        let mut len = 0;
        while n > 0 || len <= decimals {
            digits[len] = b'0' + (n % 10) as u8;
            n /= 10;
            len += 1;
        }
        // Trailing zeros of the fraction are dropped, and the point with them.
        let zeros = digits[..decimals]
            .iter()
            .take_while(|&&d| d == b'0')
            .count();
        for &d in digits[decimals..len].iter().rev() {
            out.write_char(char::from(d))?;
        }
        if zeros < decimals {
            out.write_char('.')?;
            for &d in digits[zeros..decimals].iter().rev() {
                out.write_char(char::from(d))?;
            }
        }
        Ok(())
    }
}

/// Plain decimals like the ones pages are written with, quickly; anything else the usual way.
pub(super) fn parse_decimal(s: &str) -> Option<f64> {
    let (negative, digits) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    let mut mantissa: u64 = 0;
    let mut fraction = None;
    let mut count = 0;
    for (i, b) in digits.bytes().enumerate() {
        match b {
            b'0'..=b'9' if count < 15 => {
                mantissa = mantissa * 10 + u64::from(b - b'0');
                count += 1;
            }
            b'.' if fraction.is_none() => fraction = Some(digits.len() - i - 1),
            _ => return s.parse().ok(),
        }
    }
    let decimals = fraction.unwrap_or(0);
    if count == 0 || decimals >= POWERS.len() {
        return s.parse().ok();
    }
    // Both are exact, so one division rounds as correctly as parsing does.
    let v = mantissa as f64 / POWERS[decimals];
    Some(if negative { -v } else { v })
}
