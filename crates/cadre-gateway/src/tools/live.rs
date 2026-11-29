//! Test-time compute tools: the ensemble judge's mechanical comparison.

use std::sync::Arc;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use cadre_core::ensemble::{compare, Member, MemberClaim};
use cadre_core::ToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::builtin::{obj, parse};
use super::{Tool, ToolCx, ToolOutput};

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![Arc::new(EnsembleReport)]
}

/// Tools that reach live data outside the store; refused to tasks fenced at a
/// point in time (backtests), since they would leak the future.
pub const LIVE_DATA_TOOLS: &[&str] = &[
    "edgar_lookup",
    "edgar_filings",
    "edgar_fetch_filing",
    "edgar_xbrl_facts",
    "fetch_url",
];

#[derive(Deserialize)]
struct ReportIn {
    #[serde(default)]
    ensemble: Option<Uuid>,
}

/// Build the comparison for an ensemble and save it on the ensemble.
pub async fn ensemble_comparison(
    store: &cadre_store::Store,
    ensemble: Uuid,
) -> Result<(Value, Value)> {
    let (meta, members) = store.ensemble_members(ensemble).await?;
    let tol = meta["tolerance"].as_f64().unwrap_or(0.02);
    let ms: Vec<Member> = members
        .iter()
        .map(|m| Member {
            index: m.index,
            task_id: m.task_id,
            model: m.model.clone(),
            done: m.state == "done",
            claims: m
                .claims
                .iter()
                .map(|c| MemberClaim {
                    claim_id: c.id,
                    entity: c.entity_id,
                    metric: c.metric.clone(),
                    period_end: c.period_end,
                    value: c.value,
                    unit: c.unit.clone(),
                    verified: c.status == "verified",
                })
                .collect(),
        })
        .collect();
    let report = serde_json::to_value(compare(&ms, tol))?;
    store.save_ensemble_report(ensemble, &report).await?;
    let summaries: Vec<Value> = members
        .iter()
        .map(|m| json!({"member": m.index + 1, "task": m.task_id, "model": m.model, "state": m.state, "summary": m.summary}))
        .collect();
    Ok((report, json!({"meta": meta, "members": summaries})))
}

tool!(EnsembleReport, "ensemble_report",
    "For the judge of an ensemble: each member's summary and a mechanical comparison of their verified claims by entity, metric and period: agreements (within tolerance), disagreements (with every member's value and claim id) and findings only one member made.",
    obj(json!({"ensemble": {"type": "string", "description": "defaults to the ensemble of your task"}}), &[]),
    |cx, input| {
        let i: ReportIn = parse(input)?;
        let eid = match i.ensemble {
            Some(e) => e,
            None => cx.store.task_options(cx.agent.task.id).await?.ensemble_id.ok_or_else(|| anyhow!("your task is not part of an ensemble"))?,
        };
        let (report, ctx) = ensemble_comparison(cx.store, eid).await?;
        let mut out = String::new();
        for m in ctx["members"].as_array().into_iter().flatten() {
            out.push_str(&format!("member {} ({}; {}): {}\n", m["member"], m["model"].as_str().unwrap_or("default model"), m["state"].as_str().unwrap_or(""), m["summary"].as_str().unwrap_or("")));
        }
        let fmt_key = |k: &Value| format!("{}{} {}", k["metric"].as_str().unwrap_or(""), k["period_end"].as_str().map(|p| format!(" @{p}")).unwrap_or_default(),
            k["entity"].as_str().map(|e| format!("(entity {e})")).unwrap_or_default());
        let readings = |k: &Value| k["readings"].as_array().into_iter().flatten().map(|r| format!("m{}={} [{}]", r["member"].as_i64().unwrap_or(0) + 1, r["value"], r["claim_id"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ");
        out.push_str(&format!("\nDisagreements ({}):\n", report["disagreements"].as_array().map(|a| a.len()).unwrap_or(0)));
        for k in report["disagreements"].as_array().into_iter().flatten() {
            out.push_str(&format!("- {} spread {:.1}%: {}\n", fmt_key(k), k["spread"].as_f64().unwrap_or(0.0) * 100.0, readings(k)));
        }
        out.push_str(&format!("Agreements ({}):\n", report["agreements"].as_array().map(|a| a.len()).unwrap_or(0)));
        for k in report["agreements"].as_array().into_iter().flatten() {
            out.push_str(&format!("- {} median {}: {}\n", fmt_key(k), k["median"], readings(k)));
        }
        out.push_str(&format!("Unique findings ({}):\n", report["unique"].as_array().map(|a| a.len()).unwrap_or(0)));
        for k in report["unique"].as_array().into_iter().flatten() {
            out.push_str(&format!("- {}: {}\n", fmt_key(k), readings(k)));
        }
        Ok(ToolOutput::ok(out).with_label(cx.agent.task.classification))
    }
);
