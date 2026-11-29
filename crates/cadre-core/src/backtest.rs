//! Walk-forward backtesting: forecasting strategies over point-in-time
//! histories, and the scores that compare them.
//!
//! A runner steps a clock through history; at each step a strategy sees only
//! the metric history that was public at that moment and forecasts the next
//! period. Scores: absolute percentage error, 80% interval coverage, Brier
//! score of the up/down call, directional hit rate, and (when prices exist) a
//! simulated long/short P&L with its Sharpe ratio.

use chrono::NaiveDate;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Obs {
    pub period_end: NaiveDate,
    pub value: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Prediction {
    pub point: f64,
    pub p10: f64,
    pub p90: f64,
    /// Probability the next value exceeds the last known one.
    pub p_up: f64,
}

pub trait Strategy: Send + Sync {
    fn name(&self) -> &str;
    /// `history` is oldest first and holds only what was knowable.
    fn predict(&self, history: &[Obs]) -> Option<Prediction>;
}

fn changes(h: &[Obs]) -> Vec<f64> {
    h.windows(2)
        .filter(|w| w[0].value != 0.0)
        .map(|w| w[1].value / w[0].value - 1.0)
        .collect()
}

fn quantile(mut v: Vec<f64>, q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let pos = q * (v.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    v[lo] + (v[hi] - v[lo]) * (pos - lo as f64)
}

/// Interval and up-probability from the empirical distribution of past
/// period-over-period changes around a point forecast.
fn around(last: f64, point: f64, hist: &[Obs]) -> Prediction {
    let ch = changes(hist);
    let base = point / last.max(1e-12) - 1.0;
    let resid: Vec<f64> = ch.iter().map(|c| c - mean(&ch)).collect();
    let (lo, hi) = if resid.len() >= 3 {
        (quantile(resid.clone(), 0.1), quantile(resid, 0.9))
    } else {
        (-0.1, 0.1)
    };
    let p10 = last * (1.0 + base + lo);
    let p90 = last * (1.0 + base + hi);
    // P(up): share of residual-shifted outcomes above zero growth, smoothed.
    let ups = ch.iter().filter(|c| base + (*c - mean(&ch)) > 0.0).count() as f64;
    let p_up = (ups + 1.0) / (ch.len() as f64 + 2.0);
    Prediction {
        point,
        p10: p10.min(point),
        p90: p90.max(point),
        p_up,
    }
}

fn mean(v: &[f64]) -> f64 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f64>() / v.len() as f64
    }
}

/// Next value equals the last one.
pub struct Naive;
impl Strategy for Naive {
    fn name(&self) -> &str {
        "naive"
    }
    fn predict(&self, h: &[Obs]) -> Option<Prediction> {
        let last = h.last()?.value;
        Some(around(last, last, h))
    }
}

/// Last value grown at the mean of the last four period-over-period changes.
pub struct Trend;
impl Strategy for Trend {
    fn name(&self) -> &str {
        "trend"
    }
    fn predict(&self, h: &[Obs]) -> Option<Prediction> {
        if h.len() < 3 {
            return None;
        }
        let last = h.last()?.value;
        let ch = changes(&h[h.len().saturating_sub(5)..]);
        Some(around(last, last * (1.0 + mean(&ch)), h))
    }
}

/// Seasonal naive with year-over-year drift: the value four periods ago grown
/// by the latest year-over-year change (quarterly series).
pub struct Seasonal;
impl Strategy for Seasonal {
    fn name(&self) -> &str {
        "seasonal"
    }
    fn predict(&self, h: &[Obs]) -> Option<Prediction> {
        if h.len() < 5 {
            return None;
        }
        let n = h.len();
        let last = h[n - 1].value;
        let yoy = if h[n - 5].value != 0.0 {
            h[n - 1].value / h[n - 5].value - 1.0
        } else {
            0.0
        };
        let point = h[n - 4].value * (1.0 + yoy);
        Some(around(last, point, h))
    }
}

pub fn by_name(name: &str) -> Option<Box<dyn Strategy>> {
    match name {
        "naive" => Some(Box::new(Naive)),
        "trend" => Some(Box::new(Trend)),
        "seasonal" => Some(Box::new(Seasonal)),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub strategy: String,
    pub entity: String,
    pub as_of: NaiveDate,
    pub target_period: NaiveDate,
    pub last: f64,
    pub actual: f64,
    pub prediction: Prediction,
    pub abs_pct_error: f64,
    pub in_interval: bool,
    pub brier: f64,
    pub hit: bool,
    /// Long/short return over the holding window, if prices were available.
    pub trade_return: Option<f64>,
}

pub fn score(
    strategy: &str,
    entity: &str,
    as_of: NaiveDate,
    target: Obs,
    last: f64,
    p: Prediction,
    prices: Option<(f64, f64)>,
) -> Outcome {
    let up = target.value > last;
    let brier = (p.p_up - if up { 1.0 } else { 0.0 }).powi(2);
    let ape = if target.value != 0.0 {
        ((p.point - target.value) / target.value).abs()
    } else {
        (p.point - target.value).abs()
    };
    let side = if p.p_up >= 0.5 { 1.0 } else { -1.0 };
    Outcome {
        strategy: strategy.into(),
        entity: entity.into(),
        as_of,
        target_period: target.period_end,
        last,
        actual: target.value,
        prediction: p,
        abs_pct_error: ape,
        in_interval: target.value >= p.p10 && target.value <= p.p90,
        brier,
        hit: (p.p_up >= 0.5) == up,
        trade_return: prices
            .filter(|(a, _)| *a > 0.0)
            .map(|(a, b)| side * (b / a - 1.0)),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub strategy: String,
    pub n: usize,
    pub mean_abs_pct_error: f64,
    pub median_abs_pct_error: f64,
    pub interval_coverage: f64,
    pub mean_brier: f64,
    pub hit_rate: f64,
    pub trades: usize,
    pub cumulative_return: Option<f64>,
    pub mean_return: Option<f64>,
    /// Annualised for quarterly steps: mean / sd * sqrt(4).
    pub sharpe: Option<f64>,
}

pub fn summarize(strategy: &str, outs: &[&Outcome]) -> Summary {
    let n = outs.len().max(1) as f64;
    let rets: Vec<f64> = outs.iter().filter_map(|o| o.trade_return).collect();
    let (cum, mr, sharpe) = if rets.is_empty() {
        (None, None, None)
    } else {
        let m = mean(&rets);
        let sd = (rets.iter().map(|r| (r - m).powi(2)).sum::<f64>()
            / (rets.len().max(2) - 1) as f64)
            .sqrt();
        (
            Some(rets.iter().fold(1.0, |a, r| a * (1.0 + r)) - 1.0),
            Some(m),
            (sd > 0.0).then(|| m / sd * 2.0),
        )
    };
    Summary {
        strategy: strategy.into(),
        n: outs.len(),
        mean_abs_pct_error: outs.iter().map(|o| o.abs_pct_error).sum::<f64>() / n,
        median_abs_pct_error: quantile(outs.iter().map(|o| o.abs_pct_error).collect(), 0.5),
        interval_coverage: outs.iter().filter(|o| o.in_interval).count() as f64 / n,
        mean_brier: outs.iter().map(|o| o.brier).sum::<f64>() / n,
        hit_rate: outs.iter().filter(|o| o.hit).count() as f64 / n,
        trades: rets.len(),
        cumulative_return: cum,
        mean_return: mr,
        sharpe,
    }
}

/// Quarter ends from `start` to `end` inclusive.
pub fn quarter_ends(start: NaiveDate, end: NaiveDate) -> Vec<NaiveDate> {
    use chrono::Datelike;
    let mut out = vec![];
    let (mut y, mut q) = (start.year(), (start.month0() / 3) as i32);
    loop {
        let (m, d) = [(3, 31), (6, 30), (9, 30), (12, 31)][q as usize];
        let Some(qe) = NaiveDate::from_ymd_opt(y, m, d) else {
            break;
        };
        if qe > end {
            break;
        }
        if qe >= start {
            out.push(qe);
        }
        q += 1;
        if q == 4 {
            q = 0;
            y += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(vals: &[f64]) -> Vec<Obs> {
        quarter_ends(
            NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2030, 1, 1).unwrap(),
        )
        .into_iter()
        .zip(vals)
        .map(|(d, v)| Obs {
            period_end: d,
            value: *v,
        })
        .collect()
    }

    #[test]
    fn trend_beats_naive_on_growth() {
        let h = series(&[100.0, 110.0, 121.0, 133.1, 146.4]);
        let t = Trend.predict(&h).unwrap();
        let n = Naive.predict(&h).unwrap();
        assert!((t.point - 161.0).abs() < 1.0, "{t:?}");
        assert_eq!(n.point, 146.4);
        assert!(t.p_up > 0.5 && t.p10 <= t.point && t.point <= t.p90);
        let target = Obs {
            period_end: NaiveDate::from_ymd_opt(2025, 6, 30).unwrap(),
            value: 161.05,
        };
        let st = score(
            "trend",
            "x",
            h[4].period_end,
            target,
            146.4,
            t,
            Some((10.0, 11.0)),
        );
        let sn = score(
            "naive",
            "x",
            h[4].period_end,
            target,
            146.4,
            n,
            Some((10.0, 11.0)),
        );
        assert!(st.abs_pct_error < sn.abs_pct_error);
        assert!(st.hit && st.trade_return.unwrap() > 0.0);
    }

    #[test]
    fn quarters_and_summary() {
        let q = quarter_ends(
            NaiveDate::from_ymd_opt(2025, 2, 1).unwrap(),
            NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
        );
        assert_eq!(q.len(), 4);
        assert_eq!(q[0], NaiveDate::from_ymd_opt(2025, 3, 31).unwrap());
        let h = series(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        let p = Seasonal.predict(&h).unwrap();
        let o = score(
            "seasonal",
            "x",
            h[5].period_end,
            Obs {
                period_end: h[5].period_end,
                value: 7.0,
            },
            6.0,
            p,
            None,
        );
        let s = summarize("seasonal", &[&o]);
        assert_eq!(s.n, 1);
        assert!(s.sharpe.is_none());
    }
}
