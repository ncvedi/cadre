//! Deterministic portfolio risk: exposures, concentration, liquidity, scenario
//! P&L (delta-gamma-vega for options), margin requirement, and the market
//! drawdown that would trigger a margin call.
//!
//! This is a transparent first-order model meant to be read and challenged,
//! not a prime broker's methodology: requirements are a flat rate on market
//! value plus a concentration add-on, configurable per book. The point is to
//! surface the questions a leveraged, concentrated book must answer every
//! morning ("how far can the AI complex fall before we get a margin call, and
//! what can we sell in a day?") from data, with every assumption visible.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Position {
    pub instrument: String,
    /// Signed: negative is short.
    pub quantity: f64,
    pub price: f64,
    #[serde(default = "one")]
    pub multiplier: f64,
    #[serde(default = "one")]
    pub beta: f64,
    /// Average daily volume in units of the instrument.
    #[serde(default)]
    pub adv: Option<f64>,
    #[serde(default)]
    pub themes: Vec<String>,
    /// `call` or `put` for options; None for delta-one.
    #[serde(default)]
    pub option_type: Option<String>,
    #[serde(default)]
    pub underlying_price: Option<f64>,
    /// Per-unit greeks for options (delta in underlying units per option).
    #[serde(default)]
    pub delta: Option<f64>,
    #[serde(default)]
    pub gamma: Option<f64>,
    /// Price change per 1.00 (100 vol points) change in implied vol, per unit.
    #[serde(default)]
    pub vega: Option<f64>,
}

fn one() -> f64 {
    1.0
}

impl Position {
    pub fn market_value(&self) -> f64 {
        self.quantity * self.price * self.multiplier
    }
    pub fn is_option(&self) -> bool {
        self.option_type.is_some()
    }
    /// Delta-adjusted exposure in currency: for an option, delta times the
    /// underlying notional; for delta-one, its market value.
    pub fn delta_exposure(&self) -> f64 {
        match (self.is_option(), self.delta, self.underlying_price) {
            (true, Some(d), Some(s)) => self.quantity * self.multiplier * d * s,
            _ => self.market_value(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookSettings {
    /// Margin requirement as a fraction of long market value.
    #[serde(default = "long_rate")]
    pub long_margin: f64,
    /// Margin requirement as a fraction of short market value.
    #[serde(default = "short_rate")]
    pub short_margin: f64,
    /// Positions above this share of NAV carry an extra requirement.
    #[serde(default = "conc_threshold")]
    pub concentration_threshold: f64,
    #[serde(default = "conc_addon")]
    pub concentration_addon: f64,
    /// Requirement on the premium of short options, as a fraction of underlying notional.
    #[serde(default = "short_option_rate")]
    pub short_option_margin: f64,
    /// Share of ADV the desk is willing to trade per day when exiting.
    #[serde(default = "participation")]
    pub participation: f64,
    /// Limits that produce breaches in the report.
    #[serde(default)]
    pub max_gross_leverage: Option<f64>,
    #[serde(default)]
    pub max_position_pct: Option<f64>,
    #[serde(default)]
    pub max_theme_pct: Option<f64>,
}

fn long_rate() -> f64 {
    0.25
}
fn short_rate() -> f64 {
    0.30
}
fn conc_threshold() -> f64 {
    0.10
}
fn conc_addon() -> f64 {
    0.15
}
fn short_option_rate() -> f64 {
    0.20
}
fn participation() -> f64 {
    0.20
}

impl Default for BookSettings {
    fn default() -> Self {
        serde_json::from_str("{}").expect("defaults")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Shocks {
    /// Market move, applied through each position's beta.
    #[serde(default)]
    pub market: f64,
    /// Extra moves for positions tagged with a theme (summed over the tags).
    #[serde(default)]
    pub themes: BTreeMap<String, f64>,
    /// Absolute change in implied volatility (0.10 = +10 vol points).
    #[serde(default)]
    pub vol: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scenario {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub shocks: Shocks,
}

#[derive(Debug, Clone, Serialize)]
pub struct Exposures {
    pub nav: f64,
    pub long: f64,
    pub short: f64,
    pub gross: f64,
    pub net: f64,
    pub beta_adjusted_net: f64,
    pub gross_leverage: f64,
    pub net_leverage: f64,
    /// Delta-adjusted exposure by theme, as a share of NAV.
    pub themes: BTreeMap<String, f64>,
    /// Largest positions by absolute delta exposure, as a share of NAV.
    pub top: Vec<(String, f64)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Margin {
    pub requirement: f64,
    pub equity: f64,
    pub excess: f64,
    pub utilization: f64,
    /// The uniform market fall (through betas, with all themes falling as much
    /// as the market) at which equity would drop below the requirement, or
    /// None if no fall up to 100% triggers a call.
    pub market_drawdown_to_call: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Liquidity {
    /// Days to exit each position at the participation rate (None: no ADV).
    pub days_to_exit: Vec<(String, Option<f64>)>,
    /// Share of gross exposure that can be exited within 1, 5 and 20 days.
    pub exit_1d: f64,
    pub exit_5d: f64,
    pub exit_20d: f64,
    /// Gross exposure in positions with no ADV figure.
    pub unknown_share: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScenarioResult {
    pub name: String,
    pub pnl: f64,
    pub pnl_pct_nav: f64,
    pub nav_after: f64,
    pub requirement_after: f64,
    pub excess_after: f64,
    pub margin_call: bool,
    /// The positions that lose the most, largest loss first.
    pub worst: Vec<(String, f64)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RiskReport {
    pub exposures: Exposures,
    pub margin: Margin,
    pub liquidity: Liquidity,
    pub scenarios: Vec<ScenarioResult>,
    pub breaches: Vec<String>,
}

/// Change in one position's value under a set of shocks.
pub fn position_pnl(p: &Position, s: &Shocks) -> f64 {
    let theme_move: f64 = p.themes.iter().filter_map(|t| s.themes.get(t)).sum();
    let ret = s.market * p.beta + theme_move;
    if p.is_option() {
        let under = p.underlying_price.unwrap_or(0.0);
        let ds = under * ret;
        let units = p.quantity * p.multiplier;
        let delta = p.delta.unwrap_or(0.0);
        let gamma = p.gamma.unwrap_or(0.0);
        let vega = p.vega.unwrap_or(0.0);
        let change_per_unit = delta * ds + 0.5 * gamma * ds * ds + vega * s.vol;
        // An option cannot lose more than its premium (long) in this model.
        let pnl = units * change_per_unit;
        if p.quantity > 0.0 {
            pnl.max(-p.market_value())
        } else {
            pnl
        }
    } else {
        p.market_value() * ret
    }
}

/// Positions repriced after a shock (delta-one at the shocked price; options at
/// premium plus their scenario P&L).
fn shocked(positions: &[Position], s: &Shocks) -> Vec<Position> {
    positions
        .iter()
        .map(|p| {
            let mut q = p.clone();
            let pnl = position_pnl(p, s);
            let units = p.quantity * p.multiplier;
            if units != 0.0 {
                q.price = (p.price + pnl / units).max(0.0);
            }
            if let Some(u) = p.underlying_price {
                let theme_move: f64 = p.themes.iter().filter_map(|t| s.themes.get(t)).sum();
                q.underlying_price = Some((u * (1.0 + s.market * p.beta + theme_move)).max(0.0));
            }
            q
        })
        .collect()
}

pub fn requirement(positions: &[Position], nav: f64, cfg: &BookSettings) -> f64 {
    positions
        .iter()
        .map(|p| {
            let mv = p.market_value();
            if p.is_option() {
                if p.quantity > 0.0 {
                    mv // long options are paid for in full
                } else {
                    let notional =
                        (p.quantity * p.multiplier * p.underlying_price.unwrap_or(p.price)).abs();
                    mv.abs() + cfg.short_option_margin * notional
                }
            } else {
                let base = if mv >= 0.0 {
                    cfg.long_margin
                } else {
                    cfg.short_margin
                } * mv.abs();
                let addon = if nav > 0.0 && mv.abs() / nav > cfg.concentration_threshold {
                    cfg.concentration_addon * mv.abs()
                } else {
                    0.0
                };
                base + addon
            }
        })
        .sum()
}

pub fn exposures(positions: &[Position], nav: f64) -> Exposures {
    let mut long = 0.0;
    let mut short = 0.0;
    let mut beta_net = 0.0;
    let mut themes: BTreeMap<String, f64> = BTreeMap::new();
    let mut by_name: Vec<(String, f64)> = vec![];
    for p in positions {
        let e = p.delta_exposure();
        if e >= 0.0 {
            long += e;
        } else {
            short += -e;
        }
        beta_net += e * p.beta;
        for t in &p.themes {
            *themes.entry(t.clone()).or_default() += e;
        }
        by_name.push((p.instrument.clone(), e));
    }
    let n = if nav.abs() > 0.0 { nav } else { 1.0 };
    for v in themes.values_mut() {
        *v /= n;
    }
    by_name.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    let top = by_name
        .into_iter()
        .take(10)
        .map(|(k, v)| (k, v / n))
        .collect();
    Exposures {
        nav,
        long,
        short,
        gross: long + short,
        net: long - short,
        beta_adjusted_net: beta_net,
        gross_leverage: (long + short) / n,
        net_leverage: (long - short) / n,
        themes,
        top,
    }
}

pub fn liquidity(positions: &[Position], cfg: &BookSettings) -> Liquidity {
    let gross: f64 = positions.iter().map(|p| p.delta_exposure().abs()).sum();
    let g = if gross > 0.0 { gross } else { 1.0 };
    let mut days = vec![];
    let (mut d1, mut d5, mut d20, mut unknown) = (0.0, 0.0, 0.0, 0.0);
    for p in positions {
        let e = p.delta_exposure().abs();
        match p.adv.filter(|a| *a > 0.0) {
            Some(adv) => {
                let per_day = adv * cfg.participation.max(1e-6);
                let d = p.quantity.abs() / per_day;
                days.push((p.instrument.clone(), Some(d)));
                let share = |n: f64| (n / d).min(1.0) * e;
                d1 += share(1.0);
                d5 += share(5.0);
                d20 += share(20.0);
            }
            None => {
                days.push((p.instrument.clone(), None));
                unknown += e;
            }
        }
    }
    days.sort_by(|a, b| {
        b.1.unwrap_or(f64::INFINITY)
            .total_cmp(&a.1.unwrap_or(f64::INFINITY))
    });
    Liquidity {
        days_to_exit: days,
        exit_1d: d1 / g,
        exit_5d: d5 / g,
        exit_20d: d20 / g,
        unknown_share: unknown / g,
    }
}

/// Run one scenario against the book.
pub fn run_scenario(
    positions: &[Position],
    nav: f64,
    cfg: &BookSettings,
    sc: &Scenario,
) -> ScenarioResult {
    let mut per: Vec<(String, f64)> = positions
        .iter()
        .map(|p| (p.instrument.clone(), position_pnl(p, &sc.shocks)))
        .collect();
    let pnl: f64 = per.iter().map(|x| x.1).sum();
    let after = shocked(positions, &sc.shocks);
    let nav_after = nav + pnl;
    let req_after = requirement(&after, nav_after, cfg);
    per.sort_by(|a, b| a.1.total_cmp(&b.1));
    ScenarioResult {
        name: sc.name.clone(),
        pnl,
        pnl_pct_nav: if nav != 0.0 { pnl / nav } else { 0.0 },
        nav_after,
        requirement_after: req_after,
        excess_after: nav_after - req_after,
        margin_call: nav_after < req_after,
        worst: per.into_iter().filter(|x| x.1 < 0.0).take(5).collect(),
    }
}

/// The uniform market fall that triggers a margin call, found by bisection.
/// Every theme falls with the market (correlations go to one).
pub fn drawdown_to_call(positions: &[Position], nav: f64, cfg: &BookSettings) -> Option<f64> {
    let themes: BTreeMap<String, f64> = BTreeMap::new();
    let excess_at = |x: f64| {
        let s = Shocks {
            market: -x,
            themes: themes.clone(),
            vol: 0.0,
        };
        let pnl: f64 = positions.iter().map(|p| position_pnl(p, &s)).sum();
        let after = shocked(positions, &s);
        let nav_after = nav + pnl;
        nav_after - requirement(&after, nav_after, cfg)
    };
    if excess_at(0.0) < 0.0 {
        return Some(0.0);
    }
    if excess_at(1.0) >= 0.0 {
        return None;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if excess_at(mid) >= 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(hi)
}

/// The full morning risk pack for one book.
pub fn report(
    positions: &[Position],
    nav: f64,
    cfg: &BookSettings,
    scenarios: &[Scenario],
) -> RiskReport {
    let exposures = exposures(positions, nav);
    let req = requirement(positions, nav, cfg);
    let margin = Margin {
        requirement: req,
        equity: nav,
        excess: nav - req,
        utilization: if nav > 0.0 { req / nav } else { f64::INFINITY },
        market_drawdown_to_call: drawdown_to_call(positions, nav, cfg),
    };
    let liquidity = liquidity(positions, cfg);
    let scenarios: Vec<ScenarioResult> = scenarios
        .iter()
        .map(|s| run_scenario(positions, nav, cfg, s))
        .collect();
    let mut breaches = vec![];
    if margin.excess < 0.0 {
        breaches.push(format!(
            "margin deficit today: requirement {:.0} exceeds equity {:.0}",
            req, nav
        ));
    }
    if let Some(d) = margin.market_drawdown_to_call {
        if d < 0.15 {
            breaches.push(format!(
                "a {:.1}% market fall (correlated) would trigger a margin call",
                d * 100.0
            ));
        }
    }
    for s in &scenarios {
        if s.margin_call {
            breaches.push(format!(
                "scenario \"{}\" ends in a margin call (P&L {:.1}% of NAV)",
                s.name,
                s.pnl_pct_nav * 100.0
            ));
        }
    }
    if let Some(m) = cfg.max_gross_leverage {
        if exposures.gross_leverage > m {
            breaches.push(format!(
                "gross leverage {:.2}x exceeds the {:.2}x limit",
                exposures.gross_leverage, m
            ));
        }
    }
    if let Some(m) = cfg.max_position_pct {
        for (name, w) in &exposures.top {
            if w.abs() > m {
                breaches.push(format!(
                    "{name} is {:.1}% of NAV (limit {:.1}%)",
                    w * 100.0,
                    m * 100.0
                ));
            }
        }
    }
    if let Some(m) = cfg.max_theme_pct {
        for (t, w) in &exposures.themes {
            if w.abs() > m {
                breaches.push(format!(
                    "theme {t} is {:.1}% of NAV (limit {:.1}%)",
                    w * 100.0,
                    m * 100.0
                ));
            }
        }
    }
    RiskReport {
        exposures,
        margin,
        liquidity,
        scenarios,
        breaches,
    }
}

/// Scenarios every AI-infrastructure book should see, used when none are stored.
pub fn default_scenarios() -> Vec<Scenario> {
    let s = |name: &str, desc: &str, market: f64, themes: &[(&str, f64)], vol: f64| Scenario {
        name: name.into(),
        description: desc.into(),
        shocks: Shocks {
            market,
            themes: themes.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            vol,
        },
    };
    vec![
        s("AI capex pause", "Hyperscalers pause capex growth for two quarters: AI compute and memory de-rate hard, power less so.",
          -0.08, &[("ai_compute", -0.30), ("memory", -0.35), ("optics", -0.30), ("power", -0.15), ("datacenter", -0.25)], 0.15),
        s("Memory oversupply", "HBM and DRAM prices roll over.", -0.03, &[("memory", -0.40)], 0.10),
        s("Power de-rating", "Power and utility names lose their AI premium.", -0.02, &[("power", -0.30), ("datacenter", -0.15)], 0.05),
        s("Correlation to one", "Broad risk-off: everything in the AI complex falls together.",
          -0.20, &[("ai_compute", -0.20), ("memory", -0.20), ("optics", -0.20), ("power", -0.20), ("datacenter", -0.20)], 0.25),
        s("AI melt-up", "Capex accelerates; shorts and puts hurt.", 0.10, &[("ai_compute", 0.30), ("memory", 0.30), ("optics", 0.25)], -0.05),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stock(
        name: &str,
        qty: f64,
        px: f64,
        beta: f64,
        themes: &[&str],
        adv: Option<f64>,
    ) -> Position {
        Position {
            instrument: name.into(),
            quantity: qty,
            price: px,
            multiplier: 1.0,
            beta,
            adv,
            themes: themes.iter().map(|t| t.to_string()).collect(),
            option_type: None,
            underlying_price: None,
            delta: None,
            gamma: None,
            vega: None,
        }
    }

    #[test]
    fn exposures_and_leverage() {
        let book = vec![
            stock("AAA", 1000.0, 100.0, 1.5, &["ai_compute"], Some(50_000.0)),
            stock("BBB", -500.0, 100.0, 1.0, &["memory"], Some(1_000.0)),
        ];
        let e = exposures(&book, 100_000.0);
        assert_eq!(e.long, 100_000.0);
        assert_eq!(e.short, 50_000.0);
        assert!((e.gross_leverage - 1.5).abs() < 1e-12);
        assert!((e.beta_adjusted_net - 100_000.0).abs() < 1e-9);
        assert!((e.themes["memory"] + 0.5).abs() < 1e-12);
        assert_eq!(e.top[0].0, "AAA");
    }

    #[test]
    fn scenario_pnl_uses_beta_and_themes() {
        let book = vec![stock("AAA", 1000.0, 100.0, 1.5, &["ai_compute"], None)];
        let s = Scenario {
            name: "x".into(),
            description: String::new(),
            shocks: Shocks {
                market: -0.10,
                themes: [("ai_compute".to_string(), -0.20)].into(),
                vol: 0.0,
            },
        };
        let r = run_scenario(&book, 50_000.0, &BookSettings::default(), &s);
        // 100k * (-0.10 * 1.5 - 0.20) = -35k
        assert!((r.pnl + 35_000.0).abs() < 1e-6);
        assert!((r.pnl_pct_nav + 0.70).abs() < 1e-9);
    }

    #[test]
    fn options_use_delta_gamma_vega_and_long_premium_floor() {
        let put = Position {
            instrument: "AAA 90P".into(),
            quantity: 10.0,
            price: 2.0,
            multiplier: 100.0,
            beta: 1.0,
            adv: None,
            themes: vec![],
            option_type: Some("put".into()),
            underlying_price: Some(100.0),
            delta: Some(-0.3),
            gamma: Some(0.02),
            vega: Some(0.15),
        };
        // -10% move, +10 vol: per unit -0.3*-10 + 0.5*0.02*100 + 0.15*0.10*... vega is per 1.00 vol
        let s = Shocks {
            market: -0.10,
            themes: Default::default(),
            vol: 0.10,
        };
        let pnl = position_pnl(&put, &s);
        let expected = 1000.0 * (3.0 + 1.0 + 0.015);
        assert!((pnl - expected).abs() < 1e-9, "{pnl}");
        assert!(put.delta_exposure() < 0.0);
        // A long call can lose at most its premium.
        let call = Position {
            option_type: Some("call".into()),
            delta: Some(0.9),
            gamma: Some(0.0),
            vega: Some(0.0),
            ..put
        };
        let crash = Shocks {
            market: -0.9,
            themes: Default::default(),
            vol: 0.0,
        };
        assert!((position_pnl(&call, &crash) + call.market_value()).abs() < 1e-9);
    }

    #[test]
    fn margin_call_drawdown_and_liquidity() {
        // 3x gross long on 100k NAV with a 25% requirement.
        let book = vec![stock(
            "AAA",
            3000.0,
            100.0,
            1.0,
            &["ai_compute"],
            Some(10_000.0),
        )];
        let cfg = BookSettings {
            concentration_threshold: 10.0,
            ..Default::default()
        };
        let req = requirement(&book, 100_000.0, &cfg);
        assert!((req - 75_000.0).abs() < 1e-9);
        let d = drawdown_to_call(&book, 100_000.0, &cfg).unwrap();
        // equity 100k - 300k x >= 0.25 * 300k (1 - x)  =>  x <= 25k / 225k
        assert!((d - 25_000.0 / 225_000.0).abs() < 1e-6, "{d}");
        let liq = liquidity(&book, &cfg);
        // 3000 shares at 20% of 10k ADV per day = 1.5 days.
        assert!((liq.days_to_exit[0].1.unwrap() - 1.5).abs() < 1e-9);
        assert!((liq.exit_1d - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(liq.exit_5d, 1.0);
        let r = report(&book, 100_000.0, &cfg, &default_scenarios());
        assert!(
            r.breaches.iter().any(|b| b.contains("margin call")),
            "{:?}",
            r.breaches
        );
    }

    #[test]
    fn unlevered_book_never_gets_a_call() {
        let book = vec![stock("AAA", 500.0, 100.0, 1.0, &[], None)];
        assert!(drawdown_to_call(&book, 100_000.0, &BookSettings::default()).is_none());
    }
}
