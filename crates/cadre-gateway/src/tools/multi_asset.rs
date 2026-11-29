//! Multi-asset, quant-guard, and section-targeted document-navigation tools
//! exposed through `ToolGateway` (Tracks A1, B1, C, D, E, F + Core Hardening).

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{bail, Result};
use async_trait::async_trait;
use cadre_core::multi_asset::{
    analyze_resolution_rule, correlated_kelly_sizing, scan_covenant_lme_traps,
    solve_combinatorial_arb, verify_sd_balance, BinaryBetInput, LogicalConstraint, MarketQuote,
    SdBalanceSheet,
};
use cadre_core::quant_guard::lint_lookahead;
use cadre_core::redline;
use cadre_core::ToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::builtin::{obj, parse};
use super::{Tool, ToolCx, ToolOutput};

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(ListSections),
        Arc::new(ReadSection),
        Arc::new(SearchWithinSource),
        Arc::new(PatchWorkbook),
        Arc::new(AuditPredictionRule),
        Arc::new(SolveMarketArb),
        Arc::new(SizeKellyBook),
        Arc::new(VerifySdBalance),
        Arc::new(ScanCovenants),
        Arc::new(LintLookahead),
    ]
}

async fn load_visible_source(cx: &ToolCx<'_>, id: Uuid) -> Result<cadre_store::Source> {
    let s = cx.store.get_source(id).await?;
    if s.classification > cx.agent.role.clearance {
        bail!("source {id} is above your clearance");
    }
    if let Some(p) = s.project_id {
        if p != cx.agent.project.id {
            bail!("source {id} belongs to another project");
        }
    }
    Ok(s)
}

#[derive(Deserialize)]
struct SourceIdIn {
    source_id: Uuid,
}

tool!(ListSections, "list_sections",
    "List canonical table-of-contents sections of a stored document with character counts so you can read only the exact section you need without burning context.",
    obj(json!({"source_id": {"type": "string"}}), &["source_id"]),
    |cx, input| {
        let i: SourceIdIn = parse(input)?;
        let src = load_visible_source(cx, i.source_id).await?;
        let secs = redline::sections(&src.content);
        let summary: Vec<Value> = secs.iter().map(|s| json!({
            "key": s.key,
            "title": s.title,
            "chars": s.text.len(),
        })).collect();
        let mut o = ToolOutput::ok(serde_json::to_string_pretty(&summary)?).with_label(src.classification);
        if src.tainted {
            o = o.untrusted(format!("source {}", src.id));
        }
        Ok(o)
    }
);

#[derive(Deserialize)]
struct ReadSectionIn {
    source_id: Uuid,
    section_key: String,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_limit")]
    limit: usize,
}
fn default_limit() -> usize {
    12_000
}

tool!(ReadSection, "read_section",
    "Read a specific section (by section_key from list_sections) of a stored document with optional offset/limit.",
    obj(json!({
        "source_id": {"type": "string"},
        "section_key": {"type": "string"},
        "offset": {"type": "integer", "minimum": 0},
        "limit": {"type": "integer", "minimum": 100, "maximum": 40000}
    }), &["source_id", "section_key"]),
    |cx, input| {
        let i: ReadSectionIn = parse(input)?;
        let src = load_visible_source(cx, i.source_id).await?;
        let secs = redline::sections(&src.content);
        let Some(sec) = secs.iter().find(|s| s.key.eq_ignore_ascii_case(&i.section_key)) else {
            bail!("section '{}' not found; call list_sections first", i.section_key);
        };
        let chars: Vec<char> = sec.text.chars().collect();
        let start = i.offset.min(chars.len());
        let end = (start + i.limit).min(chars.len());
        let slice: String = chars[start..end].iter().collect();
        let header = format!("# {} ({}) [chars {start}..{end} of {}]\n\n", sec.title, sec.key, chars.len());
        let mut o = ToolOutput::ok(format!("{header}{slice}")).with_label(src.classification);
        if src.tainted {
            o = o.untrusted(format!("source {}", src.id));
        }
        Ok(o)
    }
);

#[derive(Deserialize)]
struct SearchWithinIn {
    source_id: Uuid,
    query: String,
    #[serde(default = "default_max_hits")]
    max_hits: usize,
}
fn default_max_hits() -> usize {
    10
}

tool!(SearchWithinSource, "search_within_source",
    "Search within a single stored source document for exact keyword/phrase occurrences and return surrounding context snippets with char offsets.",
    obj(json!({
        "source_id": {"type": "string"},
        "query": {"type": "string"},
        "max_hits": {"type": "integer", "minimum": 1, "maximum": 50}
    }), &["source_id", "query"]),
    |cx, input| {
        let i: SearchWithinIn = parse(input)?;
        let src = load_visible_source(cx, i.source_id).await?;
        let q = i.query.to_lowercase();
        let low = src.content.to_lowercase();
        let mut hits = vec![];
        let mut start_pos = 0;
        while hits.len() < i.max_hits {
            let Some(rel) = low[start_pos..].find(&q) else {
                break;
            };
            let pos = start_pos + rel;
            let mut lo = pos.saturating_sub(140);
            while lo > 0 && !src.content.is_char_boundary(lo) {
                lo -= 1;
            }
            let mut hi = (pos + q.len() + 180).min(src.content.len());
            while hi < src.content.len() && !src.content.is_char_boundary(hi) {
                hi += 1;
            }
            hits.push(json!({"offset": pos, "snippet": &src.content[lo..hi]}));
            start_pos = pos + q.len().max(1);
        }
        let mut o = ToolOutput::ok(serde_json::to_string_pretty(&hits)?).with_label(src.classification);
        if src.tainted {
            o = o.untrusted(format!("source {}", src.id));
        }
        Ok(o)
    }
);

#[derive(Deserialize)]
struct PatchWorkbookIn {
    base_spec: cadre_core::sheet::WorkbookSpec,
    patches: BTreeMap<String, Value>, // "Sheet!A1" -> new Value (claim binding or input)
}

tool!(PatchWorkbook, "patch_workbook",
    "Patch designated cells (e.g. 'Model!B2') on an existing WorkbookSpec while preserving all other sheets, styles, and formulas, verify every formula in Rust, and return a cell-by-cell diff.",
    obj(json!({
        "base_spec": {"type": "object"},
        "patches": {"type": "object"}
    }), &["base_spec", "patches"]),
    |cx, input| {
        let mut i: PatchWorkbookIn = parse(input)?;
        let mut diffs = vec![];
        for (target, new_val) in &i.patches {
            let Some((sheet_name, cell_ref)) = target.split_once('!') else {
                bail!("patch key '{target}' must use 'Sheet!Cell' format");
            };
            let Some(sh) = i.base_spec.sheets.iter_mut().find(|s| s.name == sheet_name) else {
                bail!("sheet '{sheet_name}' not found in base_spec");
            };
            let prev = sh.cells.insert(cell_ref.to_string(), new_val.clone());
            diffs.push(json!({"cell": target, "before": prev, "after": new_val}));
        }
        let (verified, maybe_bytes, label) = super::deliverables::verify_and_write(
            cx.store,
            cx.agent.project.id,
            cx.agent.role.clearance,
            &i.base_spec,
        )
        .await?;
        let Some(xlsx_bytes) = maybe_bytes else {
            bail!(
                "patched workbook failed formula/provenance verification: {:?}",
                verified.problems
            );
        };
        let ws = cx
            .workspace
            .ok_or_else(|| anyhow::anyhow!("patch_workbook requires a task workspace"))?;
        let rel = format!(
            "deliverables/{}-patched.xlsx",
            i.base_spec.name.to_lowercase().replace(' ', "_")
        );
        let full = ws.join(&rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&full, &xlsx_bytes)?;
        Ok(ToolOutput::ok(serde_json::to_string_pretty(&json!({
            "path": rel,
            "bytes": xlsx_bytes.len(),
            "diffs": diffs,
            "outputs_verified": verified.outputs.len(),
        }))?)
        .with_label(label))
    }
);

#[derive(Deserialize)]
struct RuleAuditIn {
    rule_text: String,
}

tool!(AuditPredictionRule, "audit_prediction_rule",
    "Run deterministic rule_lawyer forensics on prediction-market resolution rules: returns ambiguity score (0-100), risk tier (clean/caution/trap), detected official authorities, timezone/fallback checks, and dispute flags.",
    obj(json!({"rule_text": {"type": "string"}}), &["rule_text"]),
    |_cx, input| {
        let i: RuleAuditIn = parse(input)?;
        let audit = analyze_resolution_rule(&i.rule_text);
        Ok(ToolOutput::ok(serde_json::to_string_pretty(&audit)?))
    }
);

#[derive(Deserialize)]
struct SolveArbIn {
    quotes: Vec<MarketQuote>,
    constraints: Vec<LogicalConstraint>,
}

tool!(SolveMarketArb, "solve_market_arb",
    "Detect combinatorial arbitrage across prediction markets (partition under/overround, logical implication violations A=>B, and cross-venue spreads with resolution-basis warnings).",
    obj(json!({
        "quotes": {"type": "array"},
        "constraints": {"type": "array"}
    }), &["quotes", "constraints"]),
    |_cx, input| {
        let i: SolveArbIn = parse(input)?;
        let arbs = solve_combinatorial_arb(&i.quotes, &i.constraints);
        Ok(ToolOutput::ok(serde_json::to_string_pretty(&arbs)?))
    }
);

#[derive(Deserialize)]
struct KellyIn {
    bankroll_usd: f64,
    #[serde(default = "default_kelly_mult")]
    kelly_multiplier: f64,
    #[serde(default = "default_max_single")]
    max_single_fraction: f64,
    #[serde(default = "default_max_cluster")]
    max_cluster_fraction: f64,
    bets: Vec<BinaryBetInput>,
}
fn default_kelly_mult() -> f64 {
    0.5
}
fn default_max_single() -> f64 {
    0.10
}
fn default_max_cluster() -> f64 {
    0.20
}

tool!(SizeKellyBook, "size_kelly_book",
    "Compute correlated multi-bet fractional Kelly sizing across prediction markets with uncertainty shrinkage, rule-ambiguity haircuts, cluster collapse caps, and annualized lockup IRR.",
    obj(json!({
        "bankroll_usd": {"type": "number"},
        "kelly_multiplier": {"type": "number"},
        "max_single_fraction": {"type": "number"},
        "max_cluster_fraction": {"type": "number"},
        "bets": {"type": "array"}
    }), &["bankroll_usd", "bets"]),
    |_cx, input| {
        let i: KellyIn = parse(input)?;
        let plan = correlated_kelly_sizing(
            i.bankroll_usd,
            i.kelly_multiplier,
            i.max_single_fraction,
            i.max_cluster_fraction,
            &i.bets,
        );
        Ok(ToolOutput::ok(serde_json::to_string_pretty(&plan)?))
    }
);

#[derive(Deserialize)]
struct SdIn {
    balance: SdBalanceSheet,
    #[serde(default = "default_tol")]
    tolerance: f64,
}
fn default_tol() -> f64 {
    0.05
}

tool!(VerifySdBalance, "verify_sd_balance",
    "Verify physical commodity Supply & Demand balance conservation (Opening + Supply + Imports - Demand - Exports == Closing) and compute stock change and stocks-to-use ratio.",
    obj(json!({"balance": {"type": "object"}, "tolerance": {"type": "number"}}), &["balance"]),
    |_cx, input| {
        let i: SdIn = parse(input)?;
        let res = verify_sd_balance(&i.balance, i.tolerance);
        Ok(ToolOutput::ok(serde_json::to_string_pretty(&res)?))
    }
);

#[derive(Deserialize)]
struct CovenantIn {
    agreement_text: String,
}

tool!(ScanCovenants, "scan_covenants",
    "Scan credit-agreement or indenture text for Liability Management Exercise (LME) traps: J.Crew UnSub IP leakage, Serta open-market uptiers, Chewy guarantor release, double-dip, and uncapped EBITDA add-backs.",
    obj(json!({"agreement_text": {"type": "string"}}), &["agreement_text"]),
    |_cx, input| {
        let i: CovenantIn = parse(input)?;
        let traps = scan_covenant_lme_traps(&i.agreement_text);
        Ok(ToolOutput::ok(serde_json::to_string_pretty(&traps)?))
    }
);

#[derive(Deserialize)]
struct LookaheadIn {
    code: String,
}

tool!(LintLookahead, "lint_lookahead",
    "Run the static lookahead & data-leakage linter over Python or SQL alpha-research code before backtesting.",
    obj(json!({"code": {"type": "string"}}), &["code"]),
    |_cx, input| {
        let i: LookaheadIn = parse(input)?;
        let report = lint_lookahead(&i.code);
        Ok(ToolOutput::ok(serde_json::to_string_pretty(&report)?))
    }
);
