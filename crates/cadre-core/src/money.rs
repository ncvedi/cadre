//! Money is stored as integer micro-dollars (1 USD = 1,000,000 micros).
//!
//! A convenient identity: a price in USD per million tokens, multiplied by a
//! token count, is exactly a cost in micro-dollars.

pub fn usd_to_micros(usd: f64) -> i64 {
    (usd * 1_000_000.0).round() as i64
}

pub fn micros_to_usd(micros: i64) -> f64 {
    micros as f64 / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        assert_eq!(usd_to_micros(1.5), 1_500_000);
        assert!((micros_to_usd(2_500_000) - 2.5).abs() < 1e-9);
    }
}
