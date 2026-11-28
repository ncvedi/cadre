//! Forecast scoring. Numeric forecasts carry a point estimate and an 80%
//! interval (p10, p90); binary forecasts carry a probability that
//! "metric op threshold" will be true. Both are scored against the realized
//! value from the metric store.

use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Score {
    pub outcome: Option<bool>,
    pub brier: Option<f64>,
    pub log_score: Option<f64>,
    pub abs_pct_error: Option<f64>,
    pub in_interval: Option<bool>,
}

pub fn holds(op: &str, value: f64, threshold: f64) -> Option<bool> {
    Some(match op {
        "<" => value < threshold,
        "<=" => value <= threshold,
        ">" => value > threshold,
        ">=" => value >= threshold,
        _ => return None,
    })
}

/// Score a binary forecast: Brier score (lower is better, 0.25 is a coin flip)
/// and log score (natural log of the probability given to what happened;
/// probabilities are clipped to [0.01, 0.99] so one bad call is not infinite).
pub fn score_binary(probability: f64, op: &str, threshold: f64, actual: f64) -> Option<Score> {
    let outcome = holds(op, actual, threshold)?;
    let p = probability.clamp(0.0, 1.0);
    let o = if outcome { 1.0 } else { 0.0 };
    let pc = p.clamp(0.01, 0.99);
    Some(Score {
        outcome: Some(outcome),
        brier: Some((p - o).powi(2)),
        log_score: Some(if outcome { pc.ln() } else { (1.0 - pc).ln() }),
        ..Default::default()
    })
}

/// Score a numeric forecast: absolute percentage error of the point estimate
/// and whether the realized value fell inside the 80% interval.
pub fn score_numeric(point: f64, p10: Option<f64>, p90: Option<f64>, actual: f64) -> Score {
    let ape = if actual != 0.0 {
        Some(((point - actual) / actual).abs())
    } else {
        None
    };
    let in_interval = match (p10, p90) {
        (Some(lo), Some(hi)) => Some(actual >= lo.min(hi) && actual <= hi.max(lo)),
        _ => None,
    };
    Score {
        abs_pct_error: ape,
        in_interval,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_scores() {
        let s = score_binary(0.8, ">", 100.0, 120.0).unwrap();
        assert_eq!(s.outcome, Some(true));
        assert!((s.brier.unwrap() - 0.04).abs() < 1e-12);
        assert!((s.log_score.unwrap() - 0.8f64.ln()).abs() < 1e-12);
        let s = score_binary(0.8, ">", 100.0, 90.0).unwrap();
        assert!((s.brier.unwrap() - 0.64).abs() < 1e-12);
        assert!(score_binary(0.5, "==", 1.0, 1.0).is_none());
        // Certainty that turns out wrong is clipped, not infinite.
        assert!(score_binary(1.0, "<", 0.0, 1.0)
            .unwrap()
            .log_score
            .unwrap()
            .is_finite());
    }

    #[test]
    fn numeric_scores() {
        let s = score_numeric(110.0, Some(95.0), Some(120.0), 100.0);
        assert!((s.abs_pct_error.unwrap() - 0.1).abs() < 1e-12);
        assert_eq!(s.in_interval, Some(true));
        assert_eq!(
            score_numeric(110.0, Some(105.0), Some(120.0), 100.0).in_interval,
            Some(false)
        );
    }
}
