//! Prime-broker margin schedules, reconciliation against PB drop files, and
//! what-if sizing.
//!
//! Margin profiles:
//! - **Reg-T**: initial 50% long / 150% short (proceeds plus 50%), maintenance
//!   25% long / 30% short, short options at a fixed share of underlying.
//! - **Portfolio margin** (TIMS-style): per underlying, the worst loss over a
//!   symmetric price grid (default ±15% in 10 steps, using delta and gamma for
//!   options), floored at a minimum per-contract charge, plus a concentration
//!   add-on when one underlying dominates.
//! - **House haircuts**, applied on top of either: a liquidity add-on by days
//!   to liquidate at a participation rate of ADV, and a concentration add-on
//!   by share of NAV.

use serde::{Deserialize, Serialize};

use crate::risk::{self, BookSettings, Position, Scenario};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Profile {
    RegT {
        #[serde(default = "half")]
        long_initial: f64,
        #[serde(default = "quarter")]
        long_maintenance: f64,
        #[serde(default = "half")]
        short_initial: f64,
        #[serde(default = "thirty")]
        short_maintenance: f64,
    },
    Portfolio {
        #[serde(default = "fifteen")]
        range: f64,
        #[serde(default = "ten")]
        steps: usize,
        /// Concentration add-on when one underlying exceeds this share of gross.
        #[serde(default = "conc")]
        concentration_threshold: f64,
        #[serde(default = "addon")]
        concentration_addon: f64,
    },
}

fn half() -> f64 {
    0.5
}
fn quarter() -> f64 {
    0.25
}
fn thirty() -> f64 {
    0.3
}
fn fifteen() -> f64 {
    0.15
}
fn ten() -> usize {
    10
}
fn conc() -> f64 {
    0.3
}
fn addon() -> f64 {
    0.05
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Haircuts {
    /// Days-to-liquidate buckets (upper bound in days, add-on as a share of market value).
    #[serde(default = "liq")]
    pub liquidity: Vec<(f64, f64)>,
    /// Position share-of-NAV buckets (lower bound, add-on as a share of market value).
    #[serde(default = "nav_buckets")]
    pub concentration: Vec<(f64, f64)>,
    #[serde(default = "part")]
    pub participation: f64,
}
fn liq() -> Vec<(f64, f64)> {
    vec![(1.0, 0.0), (5.0, 0.05), (20.0, 0.15), (f64::INFINITY, 0.30)]
}
fn nav_buckets() -> Vec<(f64, f64)> {
    vec![(0.10, 0.05), (0.20, 0.10), (0.35, 0.20)]
}
fn part() -> f64 {
    0.2
}

impl Default for Haircuts {
    fn default() -> Self {
        Haircuts {
            liquidity: liq(),
            concentration: nav_buckets(),
            participation: part(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Line {
    pub instrument: String,
    pub market_value: f64,
    pub base: f64,
    pub liquidity_addon: f64,
    pub concentration_addon: f64,
    pub total: f64,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MarginResult {
    pub profile: String,
    pub requirement: f64,
    pub initial: Option<f64>,
    pub equity: f64,
    pub excess: f64,
    pub utilization: f64,
    pub lines: Vec<Line>,
}

fn underlying(p: &Position) -> String {
    p.instrument
        .split_whitespace()
        .next()
        .unwrap_or(&p.instrument)
        .to_uppercase()
}

/// Loss of a position for an underlying move `m` (delta-gamma for options).
fn move_pnl(p: &Position, m: f64) -> f64 {
    if p.is_option() {
        let s = p.underlying_price.unwrap_or(p.price);
        let ds = s * m;
        let d = p.delta.unwrap_or(0.0);
        let g = p.gamma.unwrap_or(0.0);
        p.quantity * p.multiplier * (d * ds + 0.5 * g * ds * ds)
    } else {
        p.market_value() * m
    }
}

pub fn compute(
    positions: &[Position],
    nav: f64,
    profile: &Profile,
    haircuts: &Haircuts,
) -> MarginResult {
    let gross: f64 = positions
        .iter()
        .map(|p| p.market_value().abs())
        .sum::<f64>()
        .max(1e-9);
    let mut lines = vec![];
    let mut initial_total = 0.0;
    let (name, mut base_by_pos): (String, Vec<(f64, String)>) = match profile {
        Profile::RegT {
            long_initial,
            long_maintenance,
            short_initial,
            short_maintenance,
        } => {
            let v = positions
                .iter()
                .map(|p| {
                    let mv = p.market_value();
                    let (maint, init) = if p.is_option() {
                        let und =
                            p.underlying_price.unwrap_or(p.price) * p.multiplier * p.quantity.abs();
                        if p.quantity < 0.0 {
                            (0.2 * und + mv.abs(), 0.2 * und + mv.abs())
                        } else {
                            (mv.abs(), mv.abs())
                        }
                    } else if mv >= 0.0 {
                        (mv * long_maintenance, mv * long_initial)
                    } else {
                        (mv.abs() * short_maintenance, mv.abs() * short_initial)
                    };
                    initial_total += init;
                    (
                        maint,
                        if p.is_option() {
                            "option: premium plus 20% of underlying when short".into()
                        } else {
                            String::new()
                        },
                    )
                })
                .collect();
            ("reg_t".into(), v)
        }
        Profile::Portfolio {
            range,
            steps,
            concentration_threshold,
            concentration_addon,
        } => {
            // Worst loss per underlying across the grid, allocated back to its positions by |mv|.
            let mut by_und: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
            for (i, p) in positions.iter().enumerate() {
                by_und.entry(underlying(p)).or_default().push(i);
            }
            let mut base = vec![(0.0, String::new()); positions.len()];
            for (u, idx) in by_und {
                let mut worst: f64 = 0.0;
                for k in 0..=*steps {
                    let m = -range + 2.0 * range * k as f64 / *steps as f64;
                    let pnl: f64 = idx.iter().map(|&i| move_pnl(&positions[i], m)).sum();
                    worst = worst.min(pnl);
                }
                let und_gross: f64 = idx
                    .iter()
                    .map(|&i| positions[i].market_value().abs())
                    .sum::<f64>()
                    .max(1e-9);
                let floor = 0.0025 * und_gross;
                let mut req = (-worst).max(floor);
                let mut note = format!("worst loss on ±{:.0}% grid", range * 100.0);
                if und_gross / gross > *concentration_threshold {
                    req += concentration_addon * und_gross;
                    note.push_str(&format!(
                        "; {u} is {:.0}% of gross",
                        und_gross / gross * 100.0
                    ));
                }
                for &i in &idx {
                    base[i] = (
                        req * positions[i].market_value().abs() / und_gross,
                        note.clone(),
                    );
                }
            }
            ("portfolio".into(), base)
        }
    };
    let mut total = 0.0;
    for (i, p) in positions.iter().enumerate() {
        let mv = p.market_value();
        let (base, note) = std::mem::take(&mut base_by_pos[i]);
        let days = p
            .adv
            .filter(|a| *a > 0.0)
            .map(|a| p.quantity.abs() / (a * haircuts.participation));
        let liq = match days {
            Some(d) => haircuts
                .liquidity
                .iter()
                .find(|(lim, _)| d <= *lim)
                .map(|(_, h)| h * mv.abs())
                .unwrap_or(0.0),
            None => haircuts
                .liquidity
                .last()
                .map(|(_, h)| h * mv.abs() * 0.5)
                .unwrap_or(0.0),
        };
        let share = if nav > 0.0 { mv.abs() / nav } else { 0.0 };
        let conc = haircuts
            .concentration
            .iter()
            .filter(|(lb, _)| share >= *lb)
            .map(|(_, h)| *h)
            .fold(0.0, f64::max)
            * mv.abs();
        let t = base + liq + conc;
        total += t;
        lines.push(Line {
            instrument: p.instrument.clone(),
            market_value: mv,
            base,
            liquidity_addon: liq,
            concentration_addon: conc,
            total: t,
            note,
        });
    }
    let equity = nav;
    MarginResult {
        profile: name.clone(),
        requirement: total,
        initial: (name == "reg_t").then_some(initial_total),
        equity,
        excess: equity - total,
        utilization: if equity > 0.0 {
            total / equity
        } else {
            f64::INFINITY
        },
        lines,
    }
}

// ---------------------------------------------------------------------------
// Reconciliation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PbPosition {
    pub instrument: String,
    pub quantity: f64,
    #[serde(default)]
    pub price: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Break {
    pub instrument: String,
    pub kind: String,
    pub ours: Option<f64>,
    pub theirs: Option<f64>,
    pub difference: Option<f64>,
    pub note: String,
}

/// Parse a PB positions CSV with headers including instrument (or symbol /
/// ticker) and quantity (or qty / position); price optional.
pub fn parse_pb_csv(text: &str, account: Option<&str>) -> Result<Vec<PbPosition>, String> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header: Vec<String> = lines
        .next()
        .ok_or("empty file")?
        .split(',')
        .map(|h| h.trim().trim_matches('"').to_lowercase())
        .collect();
    let col = |names: &[&str]| header.iter().position(|h| names.contains(&h.as_str()));
    let ci = col(&["instrument", "symbol", "ticker", "security"]).ok_or("no instrument column")?;
    let cq = col(&["quantity", "qty", "position", "shares"]).ok_or("no quantity column")?;
    let cp = col(&["price", "mark", "close"]);
    let ca = col(&["account", "acct"]);
    let mut out: Vec<PbPosition> = vec![];
    for l in lines {
        let f: Vec<&str> = l.split(',').map(|x| x.trim().trim_matches('"')).collect();
        if let (Some(a), Some(c)) = (account, ca) {
            if f.get(c) != Some(&a) {
                continue;
            }
        }
        let inst = f.get(ci).ok_or("short row")?.to_uppercase();
        let q: f64 = f
            .get(cq)
            .ok_or("short row")?
            .replace(['(', ')'], "")
            .replace(',', "")
            .parse()
            .map_err(|_| format!("bad quantity for {inst}"))?;
        let q = if f[cq].starts_with('(') { -q.abs() } else { q };
        let p = cp.and_then(|c| f.get(c)).and_then(|x| x.parse().ok());
        match out.iter_mut().find(|x| x.instrument == inst) {
            Some(x) => x.quantity += q,
            None => out.push(PbPosition {
                instrument: inst,
                quantity: q,
                price: p,
            }),
        }
    }
    Ok(out)
}

/// Compare the book with the PB's positions. Quantities must match exactly
/// (to `qty_tol`); prices within `price_tol` (relative) when the PB supplies one.
pub fn reconcile(
    ours: &[Position],
    theirs: &[PbPosition],
    qty_tol: f64,
    price_tol: f64,
) -> Vec<Break> {
    let mut breaks = vec![];
    let key = |s: &str| s.trim().to_uppercase();
    let mut agg: std::collections::BTreeMap<String, (f64, f64)> = Default::default();
    for p in ours {
        let e = agg.entry(key(&p.instrument)).or_insert((0.0, p.price));
        e.0 += p.quantity;
    }
    for (inst, (q, px)) in &agg {
        match theirs.iter().find(|t| key(&t.instrument) == *inst) {
            None if q.abs() > qty_tol => breaks.push(Break {
                instrument: inst.clone(),
                kind: "missing_at_pb".into(),
                ours: Some(*q),
                theirs: None,
                difference: Some(*q),
                note: "held in the book but not at the prime broker".into(),
            }),
            None => {}
            Some(t) => {
                if (t.quantity - q).abs() > qty_tol {
                    breaks.push(Break {
                        instrument: inst.clone(),
                        kind: "quantity".into(),
                        ours: Some(*q),
                        theirs: Some(t.quantity),
                        difference: Some(t.quantity - q),
                        note: String::new(),
                    });
                }
                if let Some(tp) = t.price {
                    if *px > 0.0 && ((tp - px) / px).abs() > price_tol {
                        breaks.push(Break {
                            instrument: inst.clone(),
                            kind: "price".into(),
                            ours: Some(*px),
                            theirs: Some(tp),
                            difference: Some(tp - px),
                            note: format!("{:.2}% apart", (tp - px) / px * 100.0),
                        });
                    }
                }
            }
        }
    }
    for t in theirs {
        if !agg.contains_key(&key(&t.instrument)) && t.quantity.abs() > qty_tol {
            breaks.push(Break {
                instrument: key(&t.instrument),
                kind: "missing_in_book".into(),
                ours: None,
                theirs: Some(t.quantity),
                difference: Some(t.quantity),
                note: "at the prime broker but not in the book".into(),
            });
        }
    }
    breaks
}

// ---------------------------------------------------------------------------
// What-if sizing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Change {
    pub instrument: String,
    /// New total quantity (replaces), or a delta when `delta` is true.
    pub quantity: f64,
    #[serde(default)]
    pub delta: bool,
    #[serde(default)]
    pub price: Option<f64>,
    #[serde(default)]
    pub beta: Option<f64>,
    #[serde(default)]
    pub adv: Option<f64>,
    #[serde(default)]
    pub themes: Vec<String>,
}

pub fn apply(positions: &[Position], changes: &[Change]) -> Vec<Position> {
    let mut out = positions.to_vec();
    for c in changes {
        match out
            .iter_mut()
            .find(|p| p.instrument.eq_ignore_ascii_case(&c.instrument) && !p.is_option())
        {
            Some(p) => {
                p.quantity = if c.delta {
                    p.quantity + c.quantity
                } else {
                    c.quantity
                };
                if let Some(px) = c.price {
                    p.price = px;
                }
            }
            None => out.push(Position {
                instrument: c.instrument.to_uppercase(),
                quantity: c.quantity,
                price: c.price.unwrap_or(0.0),
                multiplier: 1.0,
                beta: c.beta.unwrap_or(1.0),
                adv: c.adv,
                themes: c.themes.clone(),
                option_type: None,
                underlying_price: None,
                delta: None,
                gamma: None,
                vega: None,
            }),
        }
    }
    out.retain(|p| p.quantity != 0.0);
    out
}

#[derive(Debug, Clone, Serialize)]
pub struct WhatIf {
    pub before: risk::RiskReport,
    pub after: risk::RiskReport,
    pub new_breaches: Vec<String>,
    pub cleared_breaches: Vec<String>,
    pub delta: serde_json::Value,
}

pub fn what_if(
    positions: &[Position],
    nav: f64,
    cfg: &BookSettings,
    scenarios: &[Scenario],
    changes: &[Change],
) -> WhatIf {
    let before = risk::report(positions, nav, cfg, scenarios);
    let after_pos = apply(positions, changes);
    let after = risk::report(&after_pos, nav, cfg, scenarios);
    let new_breaches = after
        .breaches
        .iter()
        .filter(|b| !before.breaches.contains(b))
        .cloned()
        .collect();
    let cleared_breaches = before
        .breaches
        .iter()
        .filter(|b| !after.breaches.contains(b))
        .cloned()
        .collect();
    let d = |a: f64, b: f64| serde_json::json!([a, b, b - a]);
    let delta = serde_json::json!({
        "gross_leverage": d(before.exposures.gross_leverage, after.exposures.gross_leverage),
        "net_leverage": d(before.exposures.net_leverage, after.exposures.net_leverage),
        "margin_excess": d(before.margin.excess, after.margin.excess),
        "margin_utilization": d(before.margin.utilization, after.margin.utilization),
        "drawdown_to_call": [before.margin.market_drawdown_to_call, after.margin.market_drawdown_to_call],
        "exit_1d": d(before.liquidity.exit_1d, after.liquidity.exit_1d),
        "exit_5d": d(before.liquidity.exit_5d, after.liquidity.exit_5d),
        "exit_20d": d(before.liquidity.exit_20d, after.liquidity.exit_20d),
        "worst_scenario_pct_nav": d(
            before.scenarios.iter().map(|s| s.pnl_pct_nav).fold(0.0, f64::min),
            after.scenarios.iter().map(|s| s.pnl_pct_nav).fold(0.0, f64::min)),
    });
    WhatIf {
        before,
        after,
        new_breaches,
        cleared_breaches,
        delta,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(i: &str, q: f64, px: f64, adv: Option<f64>) -> Position {
        Position {
            instrument: i.into(),
            quantity: q,
            price: px,
            multiplier: 1.0,
            beta: 1.0,
            adv,
            themes: vec![],
            option_type: None,
            underlying_price: None,
            delta: None,
            gamma: None,
            vega: None,
        }
    }

    #[test]
    fn reg_t_and_portfolio_margin() {
        let book = vec![
            pos("NVDA", 1000.0, 100.0, Some(1_000_000.0)),
            pos("MU", -500.0, 80.0, Some(1_000_000.0)),
        ];
        let r = compute(
            &book,
            1_000_000.0,
            &serde_json::from_value(serde_json::json!({"kind": "reg_t"})).unwrap(),
            &Haircuts {
                liquidity: vec![(f64::INFINITY, 0.0)],
                concentration: vec![],
                participation: 0.2,
            },
        );
        assert!((r.requirement - (100_000.0 * 0.25 + 40_000.0 * 0.3)).abs() < 1e-6);
        assert_eq!(r.initial, Some(50_000.0 + 20_000.0));
        let pm = compute(
            &book,
            1_000_000.0,
            &serde_json::from_value(serde_json::json!({"kind": "portfolio"})).unwrap(),
            &Haircuts {
                liquidity: vec![(f64::INFINITY, 0.0)],
                concentration: vec![],
                participation: 0.2,
            },
        );
        // Separate underlyings: 15% of each leg, plus the concentration add-on for NVDA
        // (71% of gross); MU is 29% of gross, under the 30% threshold.
        assert!(
            (pm.requirement - (15_000.0 + 0.05 * 100_000.0 + 6_000.0)).abs() < 1.0,
            "{}",
            pm.requirement
        );
    }

    #[test]
    fn liquidity_haircut_applies_to_illiquid_names() {
        let book = vec![pos("TINY", 100_000.0, 10.0, Some(10_000.0))]; // 50 days at 20% of ADV
        let r = compute(
            &book,
            10_000_000.0,
            &serde_json::from_value(serde_json::json!({"kind": "reg_t"})).unwrap(),
            &Haircuts::default(),
        );
        assert!((r.lines[0].liquidity_addon - 0.30 * 1_000_000.0).abs() < 1e-6);
        assert!((r.lines[0].concentration_addon - 0.05 * 1_000_000.0).abs() < 1e-6);
    }

    #[test]
    fn reconciliation_finds_every_break() {
        let ours = vec![
            pos("NVDA", 1000.0, 100.0, None),
            pos("MU", -500.0, 80.0, None),
            pos("TSM", 200.0, 150.0, None),
        ];
        let theirs = parse_pb_csv("account,symbol,qty,price\nA1,NVDA,1000,100.2\nA1,MU,(450),80\nA1,AVGO,10,1500\nB2,TSM,200,150\n", Some("A1")).unwrap();
        let b = reconcile(&ours, &theirs, 0.0, 0.005);
        let kinds: Vec<(&str, &str)> = b
            .iter()
            .map(|x| (x.instrument.as_str(), x.kind.as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("MU", "quantity"),
                ("TSM", "missing_at_pb"),
                ("AVGO", "missing_in_book")
            ],
            "{b:?}"
        );
        assert_eq!(b[0].difference, Some(50.0));
    }

    #[test]
    fn what_if_shows_new_breach() {
        let book = vec![pos("NVDA", 1000.0, 100.0, Some(1e6))];
        let mut cfg: BookSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        cfg.max_position_pct = Some(0.2);
        let w = what_if(
            &book,
            1_000_000.0,
            &cfg,
            &[],
            &[Change {
                instrument: "NVDA".into(),
                quantity: 2500.0,
                delta: false,
                price: None,
                beta: None,
                adv: None,
                themes: vec![],
            }],
        );
        assert!(w.after.exposures.gross_leverage > w.before.exposures.gross_leverage);
        assert_eq!(w.new_breaches.len(), 1, "{:?}", w.after.breaches);
        let w2 = what_if(
            &book,
            1_000_000.0,
            &cfg,
            &[],
            &[Change {
                instrument: "AMD".into(),
                quantity: 100.0,
                delta: true,
                price: Some(150.0),
                beta: Some(1.5),
                adv: None,
                themes: vec!["ai".into()],
            }],
        );
        assert_eq!(w2.after.exposures.top.len(), 2);
    }
}
