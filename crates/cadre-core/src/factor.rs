//! Factor and covariance risk for a book.
//!
//! Inputs: each position's delta-adjusted exposure and a matrix of aligned
//! periodic returns per instrument (from price history in the metric store).
//! Outputs:
//! - a shrunk covariance matrix (sample covariance pulled towards its diagonal
//!   by a Ledoit-Wolf style intensity, so short histories stay well behaved);
//! - portfolio volatility, parametric (normal) VaR/CVaR at 95% and 99%, and
//!   historical VaR/CVaR from the replayed portfolio returns;
//! - a factor model: market (exposure-weighted mean of all names) and theme
//!   factors (equal-weighted members of each theme, orthogonalised to market)
//!   with each name's betas from least squares, the factor/idiosyncratic split
//!   of portfolio variance and each factor's contribution;
//! - marginal and component contributions to risk per position;
//! - correlation clusters (single linkage above a threshold);
//! - crowding: overlap with a supplied crowded basket (e.g. most-owned names
//!   in 13F filings), weighted by exposure.

// Matrix code reads most clearly with explicit indices.
#![allow(clippy::needless_range_loop)]

use std::collections::BTreeMap;

use serde::Serialize;

#[derive(Debug, Clone)]
pub struct Asset {
    pub instrument: String,
    /// Delta-adjusted exposure in currency (signed).
    pub exposure: f64,
    pub themes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Contribution {
    pub instrument: String,
    pub exposure: f64,
    /// d(sigma)/d(exposure).
    pub marginal: f64,
    /// exposure * marginal; sums to portfolio sigma.
    pub component: f64,
    pub share: f64,
    pub idio_vol: f64,
    pub betas: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FactorReport {
    pub periods: usize,
    pub periods_per_year: f64,
    pub shrinkage: f64,
    /// Portfolio standard deviation per period, in currency.
    pub sigma: f64,
    pub sigma_annual: f64,
    pub var95: f64,
    pub cvar95: f64,
    pub var99: f64,
    pub cvar99: f64,
    pub hist_var95: Option<f64>,
    pub hist_cvar95: Option<f64>,
    pub factor_variance_share: f64,
    pub idio_variance_share: f64,
    pub factor_contributions: BTreeMap<String, f64>,
    pub contributions: Vec<Contribution>,
    pub clusters: Vec<Vec<String>>,
    pub crowding: Option<Crowding>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Crowding {
    /// Share of gross exposure in crowded names.
    pub gross_share: f64,
    /// Net exposure to the crowded basket as a share of gross (same-side crowding).
    pub net_share: f64,
    pub names: Vec<(String, f64)>,
}

fn mean(v: &[f64]) -> f64 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f64>() / v.len() as f64
    }
}

/// Sample covariance (columns are assets), and the shrinkage intensity used.
pub fn shrunk_cov(r: &[Vec<f64>]) -> (Vec<Vec<f64>>, f64) {
    let t = r.len();
    let n = r.first().map(|x| x.len()).unwrap_or(0);
    let means: Vec<f64> = (0..n)
        .map(|j| mean(&r.iter().map(|row| row[j]).collect::<Vec<_>>()))
        .collect();
    let mut s = vec![vec![0.0; n]; n];
    for row in r {
        for i in 0..n {
            for j in 0..n {
                s[i][j] += (row[i] - means[i]) * (row[j] - means[j]);
            }
        }
    }
    let denom = (t.max(2) - 1) as f64;
    for row in s.iter_mut() {
        for x in row.iter_mut() {
            *x /= denom;
        }
    }
    // Ledoit-Wolf towards the diagonal: intensity = sum Var(s_ij) / sum s_ij^2 (off-diagonal).
    let mut num = 0.0;
    let mut den = 0.0;
    for i in 0..n {
        for j in 0..n {
            if i == j {
                continue;
            }
            let mut v = 0.0;
            for row in r {
                let x = (row[i] - means[i]) * (row[j] - means[j]) - s[i][j];
                v += x * x;
            }
            num += v / (t.max(1) as f64).powi(2);
            den += s[i][j] * s[i][j];
        }
    }
    let delta = if den > 0.0 {
        (num / den).clamp(0.0, 1.0)
    } else {
        1.0
    };
    for i in 0..n {
        for j in 0..n {
            if i != j {
                s[i][j] *= 1.0 - delta;
            }
        }
    }
    (s, delta)
}

/// Solve least squares y = X b via normal equations with a tiny ridge.
pub fn ols(x: &[Vec<f64>], y: &[f64]) -> Option<Vec<f64>> {
    let k = x.first()?.len();
    let mut a = vec![vec![0.0; k + 1]; k];
    for (row, yi) in x.iter().zip(y) {
        for i in 0..k {
            for j in 0..k {
                a[i][j] += row[i] * row[j];
            }
            a[i][k] += row[i] * yi;
        }
    }
    for (i, row) in a.iter_mut().enumerate() {
        row[i] += 1e-10;
    }
    // Gaussian elimination with partial pivoting.
    for c in 0..k {
        let p = (c..k).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        a.swap(c, p);
        if a[c][c].abs() < 1e-14 {
            return None;
        }
        for r2 in 0..k {
            if r2 != c {
                let f = a[r2][c] / a[c][c];
                for cc in c..=k {
                    a[r2][cc] -= f * a[c][cc];
                }
            }
        }
    }
    Some((0..k).map(|i| a[i][k] / a[i][i]).collect())
}

fn mat_vec(m: &[Vec<f64>], v: &[f64]) -> Vec<f64> {
    m.iter()
        .map(|row| row.iter().zip(v).map(|(a, b)| a * b).sum())
        .collect()
}

fn normal_quantile(p: f64) -> f64 {
    // Acklam's rational approximation.
    let a = [
        -3.969683028665376e1,
        2.209460984245205e2,
        -2.759285104469687e2,
        1.383_577_518_672_69e2,
        -3.066479806614716e1,
        2.506628277459239,
    ];
    let b = [
        -5.447609879822406e1,
        1.615858368580409e2,
        -1.556989798598866e2,
        6.680131188771972e1,
        -1.328068155288572e1,
    ];
    let c = [
        -7.784894002430293e-3,
        -3.223964580411365e-1,
        -2.400758277161838,
        -2.549732539343734,
        4.374664141464968,
        2.938163982698783,
    ];
    let d = [
        7.784695709041462e-3,
        3.224671290700398e-1,
        2.445134137142996,
        3.754408661907416,
    ];
    let pl = 0.02425;
    if p < pl {
        let q = (-2.0 * p.ln()).sqrt();
        (((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5])
            / ((((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1.0)
    } else if p <= 1.0 - pl {
        let q = p - 0.5;
        let r = q * q;
        (((((a[0] * r + a[1]) * r + a[2]) * r + a[3]) * r + a[4]) * r + a[5]) * q
            / (((((b[0] * r + b[1]) * r + b[2]) * r + b[3]) * r + b[4]) * r + 1.0)
    } else {
        -normal_quantile(1.0 - p)
    }
}

fn normal_pdf(z: f64) -> f64 {
    (-0.5 * z * z).exp() / (2.0 * std::f64::consts::PI).sqrt()
}

/// Losses are reported as positive numbers.
fn parametric(sigma: f64, conf: f64) -> (f64, f64) {
    let z = normal_quantile(conf);
    (z * sigma, sigma * normal_pdf(z) / (1.0 - conf))
}

fn historical(pnl: &[f64], conf: f64) -> Option<(f64, f64)> {
    if pnl.len() < 20 {
        return None;
    }
    let mut v = pnl.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let k = (((1.0 - conf) * v.len() as f64).floor() as usize).max(1);
    let var = -v[k - 1];
    let cvar = -mean(&v[..k]);
    Some((var, cvar))
}

/// Single-linkage clusters of names whose correlation is at least `threshold`.
pub fn clusters(names: &[String], cov: &[Vec<f64>], threshold: f64) -> Vec<Vec<String>> {
    let n = names.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut Vec<usize>, i: usize) -> usize {
        if p[i] != i {
            let r = find(p, p[i]);
            p[i] = r;
        }
        p[i]
    }
    for i in 0..n {
        for j in (i + 1)..n {
            let d = (cov[i][i] * cov[j][j]).sqrt();
            if d > 0.0 && cov[i][j] / d >= threshold {
                let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                parent[a] = b;
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(names[i].clone());
    }
    let mut out: Vec<Vec<String>> = groups.into_values().filter(|g| g.len() > 1).collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.len()));
    out
}

/// `returns[t][i]` is asset i's return in period t (rows with any missing value removed by the caller).
pub fn analyze(
    assets: &[Asset],
    returns: &[Vec<f64>],
    periods_per_year: f64,
    crowded: &BTreeMap<String, f64>,
    cluster_threshold: f64,
) -> Option<FactorReport> {
    let n = assets.len();
    let t = returns.len();
    if n == 0 || t < 3 || returns.iter().any(|r| r.len() != n) {
        return None;
    }
    let w: Vec<f64> = assets.iter().map(|a| a.exposure).collect();
    let (cov, shrink) = shrunk_cov(returns);
    let cw = mat_vec(&cov, &w);
    let var: f64 = w.iter().zip(&cw).map(|(a, b)| a * b).sum();
    let sigma = var.max(0.0).sqrt();
    let (var95, cvar95) = parametric(sigma, 0.95);
    let (var99, cvar99) = parametric(sigma, 0.99);
    let pnl: Vec<f64> = returns
        .iter()
        .map(|r| r.iter().zip(&w).map(|(a, b)| a * b).sum())
        .collect();
    let hist = historical(&pnl, 0.95);

    // Factors: market = gross-exposure-weighted mean return; themes = equal-weight
    // member returns minus market.
    let gross: f64 = w.iter().map(|x| x.abs()).sum::<f64>().max(1e-12);
    let market: Vec<f64> = returns
        .iter()
        .map(|r| r.iter().zip(&w).map(|(x, wi)| x * wi.abs()).sum::<f64>() / gross)
        .collect();
    let mut themes: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, a) in assets.iter().enumerate() {
        for th in &a.themes {
            themes.entry(th.clone()).or_default().push(i);
        }
    }
    themes.retain(|_, m| m.len() >= 2);
    let mut factor_names = vec!["market".to_string()];
    let mut factors: Vec<Vec<f64>> = vec![market.clone()];
    for (th, members) in &themes {
        factor_names.push(format!("theme:{th}"));
        factors.push(
            (0..t)
                .map(|k| {
                    mean(&members.iter().map(|&i| returns[k][i]).collect::<Vec<_>>()) - market[k]
                })
                .collect(),
        );
    }
    let kf = factors.len();
    // Each asset's betas (with intercept) and residuals.
    let x: Vec<Vec<f64>> = (0..t)
        .map(|k| {
            std::iter::once(1.0)
                .chain(factors.iter().map(|f| f[k]))
                .collect()
        })
        .collect();
    let mut betas = vec![vec![0.0; kf]; n];
    let mut idio = vec![0.0; n];
    for i in 0..n {
        let y: Vec<f64> = returns.iter().map(|r| r[i]).collect();
        if let Some(b) = ols(&x, &y) {
            betas[i] = b[1..].to_vec();
            let resid: Vec<f64> = (0..t)
                .map(|k| y[k] - x[k].iter().zip(&b).map(|(a, c)| a * c).sum::<f64>())
                .collect();
            let m = mean(&resid);
            idio[i] = resid.iter().map(|e| (e - m).powi(2)).sum::<f64>() / (t.max(2) - 1) as f64;
        }
    }
    let fcov = shrunk_cov(
        &(0..t)
            .map(|k| factors.iter().map(|f| f[k]).collect())
            .collect::<Vec<Vec<f64>>>(),
    )
    .0;
    // Portfolio factor exposures b_p = sum_i w_i * beta_i.
    let bp: Vec<f64> = (0..kf)
        .map(|f| (0..n).map(|i| w[i] * betas[i][f]).sum())
        .collect();
    let fvar: f64 = (0..kf)
        .map(|a| (0..kf).map(|b| bp[a] * fcov[a][b] * bp[b]).sum::<f64>())
        .sum();
    let ivar: f64 = (0..n).map(|i| w[i] * w[i] * idio[i]).sum();
    let tot = (fvar + ivar).max(1e-18);
    let mut factor_contributions = BTreeMap::new();
    for a in 0..kf {
        let c: f64 = (0..kf).map(|b| bp[a] * fcov[a][b] * bp[b]).sum();
        factor_contributions.insert(factor_names[a].clone(), c / tot);
    }
    let contributions = (0..n)
        .map(|i| {
            let marginal = if sigma > 0.0 { cw[i] / sigma } else { 0.0 };
            Contribution {
                instrument: assets[i].instrument.clone(),
                exposure: w[i],
                marginal,
                component: w[i] * marginal,
                share: if sigma > 0.0 {
                    w[i] * marginal / sigma
                } else {
                    0.0
                },
                idio_vol: idio[i].sqrt(),
                betas: factor_names
                    .iter()
                    .cloned()
                    .zip(betas[i].iter().copied())
                    .collect(),
            }
        })
        .collect();
    let names: Vec<String> = assets.iter().map(|a| a.instrument.clone()).collect();
    let crowding = (!crowded.is_empty()).then(|| {
        let hits: Vec<(String, f64)> = assets
            .iter()
            .filter_map(|a| {
                crowded
                    .get(&a.instrument.to_uppercase())
                    .map(|wt| (a.instrument.clone(), a.exposure * wt))
            })
            .collect();
        Crowding {
            gross_share: assets
                .iter()
                .filter(|a| crowded.contains_key(&a.instrument.to_uppercase()))
                .map(|a| a.exposure.abs())
                .sum::<f64>()
                / gross,
            net_share: hits.iter().map(|(_, x)| *x).sum::<f64>() / gross,
            names: hits,
        }
    });
    Some(FactorReport {
        periods: t,
        periods_per_year,
        shrinkage: shrink,
        sigma,
        sigma_annual: sigma * periods_per_year.sqrt(),
        var95,
        cvar95,
        var99,
        cvar99,
        hist_var95: hist.map(|h| h.0),
        hist_cvar95: hist.map(|h| h.1),
        factor_variance_share: fvar / tot,
        idio_variance_share: ivar / tot,
        factor_contributions,
        contributions,
        clusters: clusters(&names, &cov, cluster_threshold),
        crowding,
    })
}

/// Turn aligned price series into simple returns.
pub fn returns_from_prices(prices: &[Vec<f64>]) -> Vec<Vec<f64>> {
    prices
        .windows(2)
        .map(|w| {
            w[0].iter()
                .zip(&w[1])
                .map(|(a, b)| if *a > 0.0 { b / a - 1.0 } else { 0.0 })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lcg(seed: &mut u64) -> f64 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((*seed >> 33) as f64 / (1u64 << 31) as f64) - 0.5
    }

    #[test]
    fn quantiles() {
        assert!((normal_quantile(0.95) - 1.6449).abs() < 1e-3);
        assert!((normal_quantile(0.99) - 2.3263).abs() < 1e-3);
        let (v, c) = parametric(100.0, 0.95);
        assert!((v - 164.49).abs() < 0.1 && c > v);
    }

    #[test]
    fn hedged_book_has_less_risk_and_clusters_are_found() {
        // Two AI names driven by one factor, one unrelated utility.
        let mut s = 7u64;
        let r: Vec<Vec<f64>> = (0..250)
            .map(|_| {
                let f = lcg(&mut s) * 0.04;
                vec![
                    f + lcg(&mut s) * 0.005,
                    1.2 * f + lcg(&mut s) * 0.005,
                    lcg(&mut s) * 0.01,
                ]
            })
            .collect();
        let mk = |e: [f64; 3]| -> Vec<Asset> {
            ["NVDA", "AMD", "UTIL"]
                .iter()
                .zip(e)
                .map(|(n, x)| Asset {
                    instrument: n.to_string(),
                    exposure: x,
                    themes: if *n == "UTIL" {
                        vec![]
                    } else {
                        vec!["ai".into()]
                    },
                })
                .collect()
        };
        let crowded: BTreeMap<String, f64> = [("NVDA".to_string(), 1.0)].into();
        let long = analyze(&mk([1e6, 1e6, 1e6]), &r, 252.0, &crowded, 0.7).unwrap();
        let hedged = analyze(&mk([1e6, -0.83e6, 1e6]), &r, 252.0, &crowded, 0.7).unwrap();
        assert!(
            hedged.sigma < long.sigma * 0.5,
            "{} vs {}",
            hedged.sigma,
            long.sigma
        );
        assert!(long.factor_variance_share > 0.8);
        let comp: f64 = long.contributions.iter().map(|c| c.component).sum();
        assert!(
            (comp - long.sigma).abs() / long.sigma < 1e-6,
            "components sum to sigma"
        );
        assert_eq!(
            long.clusters,
            vec![vec!["NVDA".to_string(), "AMD".to_string()]]
        );
        assert!(long.hist_var95.unwrap() > 0.0 && long.cvar99 > long.var99);
        let c = long.crowding.unwrap();
        assert!((c.gross_share - 1.0 / 3.0).abs() < 1e-9);
        let nv = long
            .contributions
            .iter()
            .find(|c| c.instrument == "NVDA")
            .unwrap();
        assert!(nv.betas["market"] > 0.5);
    }

    #[test]
    fn ols_recovers_coefficients() {
        let x: Vec<Vec<f64>> = (0..20).map(|i| vec![1.0, i as f64]).collect();
        let y: Vec<f64> = (0..20).map(|i| 3.0 + 2.0 * i as f64).collect();
        let b = ols(&x, &y).unwrap();
        assert!((b[0] - 3.0).abs() < 1e-6 && (b[1] - 2.0).abs() < 1e-6);
    }
}
