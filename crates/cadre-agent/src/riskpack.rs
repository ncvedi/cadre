//! Book-level risk packs built from the store: the factor/covariance report
//! (returns from `close_price` history in the metric store) and margin under
//! prime-broker profiles.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use cadre_core::factor::{analyze, returns_from_prices, Asset, FactorReport};
use cadre_core::margin::{compute, Haircuts, MarginResult, Profile};
use cadre_core::Classification;
use cadre_store::Store;

/// Crowded names from `CADRE_CROWDED` ("NVDA:1,MSFT:0.8") or a JSON object file path.
pub fn crowded_from_env() -> BTreeMap<String, f64> {
    let Ok(raw) = std::env::var("CADRE_CROWDED") else {
        return BTreeMap::new();
    };
    if let Ok(text) = std::fs::read_to_string(raw.trim()) {
        if let Ok(m) = serde_json::from_str::<BTreeMap<String, f64>>(&text) {
            return m.into_iter().map(|(k, v)| (k.to_uppercase(), v)).collect();
        }
    }
    raw.split(',')
        .filter_map(|p| {
            let (k, v) = p.split_once(':').unwrap_or((p, "1"));
            Some((k.trim().to_uppercase(), v.trim().parse().ok()?))
        })
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

/// Factor report for a book over the last `lookback` price observations.
pub async fn factor_report(
    store: &Store,
    book: &str,
    metric: &str,
    lookback: i64,
    crowded: &BTreeMap<String, f64>,
) -> Result<FactorReport> {
    let (_, _, positions) = store.get_book(book).await?;
    type Series = (String, f64, Vec<String>, BTreeMap<chrono::NaiveDate, f64>);
    let mut series: Vec<Series> = vec![];
    for p in &positions {
        let Some(e) = store.resolve_entity(&p.instrument).await? else {
            continue;
        };
        let pts = store
            .metric_series(
                Some(e.id),
                metric,
                None,
                Classification::Restricted,
                lookback,
            )
            .await?;
        if pts.len() < 4 {
            continue;
        }
        let m: BTreeMap<_, _> = pts.iter().map(|x| (x.period_end, x.value)).collect();
        match series.iter_mut().find(|s| s.0 == p.instrument) {
            Some(s) => s.1 += p.delta_exposure(),
            None => series.push((
                p.instrument.clone(),
                p.delta_exposure(),
                p.themes.clone(),
                m,
            )),
        }
    }
    if series.len() < 2 {
        bail!("need price history ({metric}) for at least two positions in book {book}");
    }
    // Dates every series has.
    let mut dates: Vec<chrono::NaiveDate> = series[0].3.keys().copied().collect();
    dates.retain(|d| series.iter().all(|s| s.3.contains_key(d)));
    if dates.len() < 4 {
        bail!("not enough overlapping price dates across positions");
    }
    let prices: Vec<Vec<f64>> = dates
        .iter()
        .map(|d| series.iter().map(|s| s.3[d]).collect())
        .collect();
    let rets = returns_from_prices(&prices);
    let assets: Vec<Asset> = series
        .iter()
        .map(|s| Asset {
            instrument: s.0.clone(),
            exposure: s.1,
            themes: s.2.clone(),
        })
        .collect();
    // Daily if the median gap is under 5 days, else weekly / monthly.
    let gaps: Vec<i64> = dates.windows(2).map(|w| (w[1] - w[0]).num_days()).collect();
    let mut g = gaps.clone();
    g.sort();
    let med = g[g.len() / 2];
    let ppy = if med <= 4 {
        252.0
    } else if med <= 10 {
        52.0
    } else {
        12.0
    };
    analyze(&assets, &rets, ppy, crowded, 0.7)
        .ok_or_else(|| anyhow::anyhow!("could not compute the factor report"))
}

/// Margin for a book under Reg-T and portfolio margin with house haircuts.
pub async fn margin_profiles(store: &Store, book: &str) -> Result<Vec<MarginResult>> {
    let (b, settings, positions) = store.get_book(book).await?;
    let haircuts: Haircuts = serde_json::from_value(
        serde_json::to_value(&settings)?
            .get("haircuts")
            .cloned()
            .unwrap_or_default(),
    )
    .unwrap_or_default();
    let profiles: Vec<Profile> = vec![
        serde_json::from_value(serde_json::json!({"kind": "reg_t"}))?,
        serde_json::from_value(serde_json::json!({"kind": "portfolio"}))?,
    ];
    Ok(profiles
        .iter()
        .map(|p| compute(&positions, b.nav, p, &haircuts))
        .collect())
}
