//! Decision tools: forecasts, the book's risk pack, and position proposals.
//!
//! Agents never trade. `propose_position` computes the proposal's effect on
//! the book (leverage, margin headroom, scenario losses, limit breaches) and
//! compliance flags (restricted list, 5% ownership threshold) *before* a
//! person sees it, then files an approval request carrying all of that. Only
//! an approved request runs `execute_position`, which writes the order to the
//! outbox for the OMS adapter a person operates.

use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use cadre_core::risk::{self, Position};
use cadre_core::{Classification, ToolSpec};
use cadre_store::{NewEvent, NewForecast};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::builtin::{obj, parse};
use super::research::entity_ref;
use super::{Tool, ToolCx, ToolOutput, TurnEnd};

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(MakeForecast),
        Arc::new(RiskReport),
        Arc::new(ProposePosition),
        Arc::new(ExecutePosition),
    ]
}

tool!(screened MakeForecast, "make_forecast",
    "Make a dated, resolvable forecast about a metric that will appear in the metric store, so the platform can score it when the value is published. Numeric: point plus an 80% interval (p10, p90). Binary: probability that \"metric op threshold\" will hold. Forecast what you actually believe; calibration is tracked per role and model.",
    obj(json!({
        "question": {"type": "string"},
        "entity": {"type": "string"},
        "metric": {"type": "string"},
        "period_end": {"type": "string", "description": "YYYY-MM-DD of the period being forecast"},
        "point": {"type": "number"}, "p10": {"type": "number"}, "p90": {"type": "number"},
        "op": {"type": "string", "enum": ["<", "<=", ">", ">="]},
        "threshold": {"type": "number"},
        "probability": {"type": "number", "minimum": 0, "maximum": 1},
        "rationale": {"type": "string"}
    }), &["question", "metric", "period_end"]),
    |cx, input| {
        let entity = entity_ref(cx, input.get("entity").and_then(Value::as_str)).await?;
        let mut v = input.clone();
        if let Some(o) = v.as_object_mut() {
            o.remove("entity");
        }
        let mut f: NewForecast = parse(v)?;
        let row = cx.store.get_agent(cx.agent.agent_id).await?;
        f.project_id = cx.agent.project.id;
        f.task_id = Some(cx.agent.task.id);
        f.author = cx.agent.actor();
        f.role = cx.agent.role.name.clone();
        f.model = row.model.clone();
        f.entity_id = entity;
        f.classification = row.max_label.max(cx.agent.task.classification);
        let saved = cx.store.make_forecast(&f).await?;
        Ok(ToolOutput::ok(format!("Forecast {} recorded ({}); it resolves when {} for {} is published.",
            saved.id, saved.kind, saved.metric, saved.period_end)))
    }
);

#[derive(Deserialize)]
struct BookIn {
    #[serde(default)]
    book: Option<String>,
}

fn pct(x: f64) -> String {
    format!("{:.1}%", x * 100.0)
}

pub fn render_report(name: &str, r: &risk::RiskReport) -> String {
    let e = &r.exposures;
    let mut s = format!(
        "Book {name}: NAV {:.0}; gross {:.2}x, net {:.2}x, beta-adjusted net {}\n",
        e.nav,
        e.gross_leverage,
        e.net_leverage,
        pct(e.beta_adjusted_net / e.nav.max(1.0))
    );
    s.push_str(&format!(
        "Margin: requirement {:.0}, excess {:.0} ({} used); correlated market fall to margin call: {}\n",
        r.margin.requirement, r.margin.excess, pct(r.margin.utilization),
        r.margin.market_drawdown_to_call.map(pct).unwrap_or_else(|| "none up to -100%".into())
    ));
    s.push_str(&format!(
        "Liquidity: {} of gross exits in 1 day, {} in 5, {} in 20 ({} has no ADV)\n",
        pct(r.liquidity.exit_1d),
        pct(r.liquidity.exit_5d),
        pct(r.liquidity.exit_20d),
        pct(r.liquidity.unknown_share)
    ));
    s.push_str("Themes (share of NAV): ");
    s.push_str(
        &e.themes
            .iter()
            .map(|(k, v)| format!("{k} {}", pct(*v)))
            .collect::<Vec<_>>()
            .join(", "),
    );
    s.push_str("\nLargest: ");
    s.push_str(
        &e.top
            .iter()
            .take(5)
            .map(|(k, v)| format!("{k} {}", pct(*v)))
            .collect::<Vec<_>>()
            .join(", "),
    );
    s.push_str("\nScenarios:\n");
    for sc in &r.scenarios {
        s.push_str(&format!(
            "  {}: P&L {} of NAV{}; worst: {}\n",
            sc.name,
            pct(sc.pnl_pct_nav),
            if sc.margin_call {
                " — MARGIN CALL"
            } else {
                ""
            },
            sc.worst
                .iter()
                .take(3)
                .map(|(k, v)| format!("{k} {:.0}", v))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if r.breaches.is_empty() {
        s.push_str("Breaches: none\n");
    } else {
        s.push_str("Breaches:\n");
        for b in &r.breaches {
            s.push_str(&format!("  - {b}\n"));
        }
    }
    s
}

tool!(RiskReport, "risk_report",
    "Run the risk pack for a book (default \"main\"): exposures, theme concentration, margin headroom and the correlated market fall that would trigger a margin call, liquidity (days to exit), stress scenarios, and limit breaches.",
    obj(json!({"book": {"type": "string"}}), &[]),
    |cx, input| {
        let i: BookIn = parse(input)?;
        let name = i.book.unwrap_or_else(|| "main".into());
        let (book, settings, positions) = cx.store.get_book(&name).await?;
        let scenarios = cx.store.scenarios().await?;
        let r = risk::report(&positions, book.nav, &settings, &scenarios);
        let mut ev = NewEvent::new(if r.breaches.is_empty() { "risk_report" } else { "risk_breach" }, cx.agent.actor())
            .project(cx.agent.project.id).task(cx.agent.task.id).label(Classification::Confidential)
            .payload(json!({"book": name, "breaches": r.breaches, "gross_leverage": r.exposures.gross_leverage,
                            "drawdown_to_call": r.margin.market_drawdown_to_call}));
        ev = ev.agent(cx.agent.agent_id);
        cx.store.log(ev).await?;
        Ok(ToolOutput::ok(render_report(&name, &r)).with_label(Classification::Confidential))
    }
);

#[derive(Deserialize)]
struct ProposeIn {
    instrument: String,
    side: String,
    quantity: f64,
    price: f64,
    #[serde(default)]
    book: Option<String>,
    #[serde(default)]
    entity: Option<String>,
    #[serde(default)]
    thesis_id: Option<Uuid>,
    rationale: String,
    #[serde(default)]
    beta: Option<f64>,
    #[serde(default)]
    themes: Vec<String>,
    #[serde(default)]
    adv: Option<f64>,
}

/// Agents propose; people decide. Computes impact and compliance flags, then
/// files an approval request. Arguments are screened against the restricted list.
pub struct ProposePosition;

#[async_trait]
impl Tool for ProposePosition {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "propose_position".into(),
            description: "Propose a trade for a person to approve: instrument, side (buy, sell, short, cover), quantity, reference price, book, linked thesis and rationale. The platform computes the effect on leverage, margin headroom, scenario losses and limits, checks the restricted list and the 5% ownership threshold, and files it for approval. You never trade; your task pauses until a person decides.".into(),
            input_schema: obj(json!({
                "instrument": {"type": "string"},
                "side": {"type": "string", "enum": ["buy", "sell", "short", "cover"]},
                "quantity": {"type": "number", "exclusiveMinimum": 0},
                "price": {"type": "number", "exclusiveMinimum": 0},
                "book": {"type": "string"},
                "entity": {"type": "string"},
                "thesis_id": {"type": "string"},
                "rationale": {"type": "string"},
                "beta": {"type": "number"},
                "themes": {"type": "array", "items": {"type": "string"}},
                "adv": {"type": "number"}
            }), &["instrument", "side", "quantity", "price", "rationale"]),
        }
    }
    fn checks_restricted(&self) -> bool {
        true
    }
    async fn call(&self, cx: &ToolCx<'_>, input: Value) -> Result<ToolOutput> {
        let i: ProposeIn = parse(input.clone())?;
        let signed = match i.side.as_str() {
            "buy" | "cover" => i.quantity,
            "sell" | "short" => -i.quantity,
            s => bail!("unknown side {s}"),
        };
        let book_name = i.book.clone().unwrap_or_else(|| "main".into());
        let (book, settings, positions) = cx.store.get_book(&book_name).await?;
        let scenarios = cx.store.scenarios().await?;
        let before = risk::report(&positions, book.nav, &settings, &scenarios);
        let mut after_positions = positions.clone();
        match after_positions
            .iter_mut()
            .find(|p| p.instrument.eq_ignore_ascii_case(&i.instrument) && p.option_type.is_none())
        {
            Some(p) => p.quantity += signed,
            None => after_positions.push(Position {
                instrument: i.instrument.clone(),
                quantity: signed,
                price: i.price,
                multiplier: 1.0,
                beta: i.beta.unwrap_or(1.0),
                adv: i.adv,
                themes: i.themes.clone(),
                option_type: None,
                underlying_price: None,
                delta: None,
                gamma: None,
                vega: None,
            }),
        }
        let after = risk::report(&after_positions, book.nav, &settings, &scenarios);
        let new_breaches: Vec<String> = after
            .breaches
            .iter()
            .filter(|b| !before.breaches.contains(b))
            .cloned()
            .collect();

        let mut flags = vec![];
        let entity = entity_ref(cx, i.entity.as_deref().or(Some(i.instrument.as_str())))
            .await
            .ok()
            .flatten();
        if let Some(eid) = entity {
            if let Some(shares) = cx.store.shares_outstanding(eid).await? {
                let held = after_positions
                    .iter()
                    .filter(|p| {
                        p.instrument.eq_ignore_ascii_case(&i.instrument) && p.option_type.is_none()
                    })
                    .map(|p| p.quantity)
                    .sum::<f64>();
                let own = held / shares;
                if own.abs() >= 0.05 {
                    flags.push(format!("ownership would be {} of shares outstanding: Schedule 13D/13G filing threshold", pct(own)));
                } else if own.abs() >= 0.04 {
                    flags.push(format!("ownership would be {} of shares outstanding: within 1 point of the 5% threshold", pct(own)));
                }
            } else {
                flags.push("shares outstanding unknown: ownership threshold not checked".into());
            }
        }
        if let Some(t) = i.thesis_id {
            let th = cx
                .store
                .get_thesis(t)
                .await
                .map_err(|_| anyhow!("thesis {t} not found"))?;
            if th.status != "active" {
                flags.push(format!("linked thesis \"{}\" is {}", th.title, th.status));
            }
        }
        let impact = json!({
            "book": book_name,
            "gross_leverage": [before.exposures.gross_leverage, after.exposures.gross_leverage],
            "net_leverage": [before.exposures.net_leverage, after.exposures.net_leverage],
            "margin_excess": [before.margin.excess, after.margin.excess],
            "drawdown_to_call": [before.margin.market_drawdown_to_call, after.margin.market_drawdown_to_call],
            "worst_scenario": after.scenarios.iter().min_by(|a, b| a.pnl.total_cmp(&b.pnl)).map(|s| json!({"name": s.name, "pnl_pct_nav": s.pnl_pct_nav, "margin_call": s.margin_call})),
            "new_breaches": new_breaches,
        });
        let args = json!({"trade": input, "impact": impact, "compliance_flags": flags});
        let a = cx
            .store
            .hold_for_approval(
                cx.agent.project.id,
                cx.agent.task.id,
                cx.agent.agent_id,
                "execute_position",
                &args,
                "position proposal: a person must approve any trade",
                cx.config.approval_ttl_secs,
            )
            .await?;
        cx.store.log(NewEvent::new("position_proposed", cx.agent.actor())
            .project(cx.agent.project.id).task(cx.agent.task.id).agent(cx.agent.agent_id)
            .label(Classification::Confidential)
            .payload(json!({"approval": a.id, "instrument": i.instrument, "side": i.side, "quantity": i.quantity,
                            "rationale": i.rationale, "flags": flags, "new_breaches": impact["new_breaches"]}))).await?;
        Ok(ToolOutput::end(format!(
            "Proposal filed for approval (request {}). Gross leverage {:.2}x -> {:.2}x; margin call drawdown {} -> {}; new breaches: {}; flags: {}. Your task is paused until a person decides. Stop here.",
            a.id, before.exposures.gross_leverage, after.exposures.gross_leverage,
            before.margin.market_drawdown_to_call.map(pct).unwrap_or_else(|| "none".into()),
            after.margin.market_drawdown_to_call.map(pct).unwrap_or_else(|| "none".into()),
            if impact["new_breaches"].as_array().map(|a| a.is_empty()).unwrap_or(true) { "none".to_string() } else { impact["new_breaches"].to_string() },
            if flags.is_empty() { "none".to_string() } else { flags.join("; ") }
        ), TurnEnd::AwaitingApproval).with_label(Classification::Confidential))
    }
}

/// Runs only from an approved request (no role lists it): writes the order to
/// the outbox for the OMS adapter.
pub struct ExecutePosition;

#[async_trait]
impl Tool for ExecutePosition {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "execute_position".into(),
            description: "Internal: queue an approved position proposal for the OMS.".into(),
            input_schema: obj(
                json!({"trade": {"type": "object"}, "impact": {"type": "object"}, "compliance_flags": {"type": "array"}}),
                &["trade"],
            ),
        }
    }
    fn high_risk(&self) -> bool {
        true
    }
    async fn call(&self, cx: &ToolCx<'_>, input: Value) -> Result<ToolOutput> {
        let id = cx
            .store
            .add_outbox(
                cx.agent.project.id,
                Some(cx.agent.task.id),
                "oms",
                &serde_json::to_string_pretty(&input)?,
            )
            .await?;
        sqlx_label(cx, id).await?;
        Ok(ToolOutput::ok(format!(
            "Approved order queued for the OMS (outbox {id})."
        )))
    }
}

async fn sqlx_label(cx: &ToolCx<'_>, outbox_id: i64) -> Result<()> {
    // Orders are confidential: they never leave through a chat webhook.
    cx.store
        .set_outbox_label(outbox_id, Classification::Confidential)
        .await
}
