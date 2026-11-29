//! Multi-asset, vertical-pack, quant-guard, SSE streaming, and mid-flight
//! steering HTTP API routes and CLI commands.

use std::sync::Arc;

use anyhow::{anyhow, Result};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use cadre_core::multi_asset::{
    analyze_forward_curve, analyze_resolution_rule, black_scholes_higher_greeks,
    compute_crypto_risk, compute_fixed_income_risk, compute_fund_pacing, compute_processing_margin,
    compute_real_estate_stress, compute_recovery_waterfall, correlated_kelly_sizing,
    evaluate_pod_drawdown, forensic_accounting_screen, reconcile_physical_paper_and_span,
    scan_covenant_lme_traps, solve_combinatorial_arb, verify_sd_balance, verify_three_statements,
    verify_vol_surface_no_arb, BinaryBetInput, CurvePoint, DebtTranche, ExecutionEnvelope,
    ForensicAccountingInput, LogicalConstraint, MarketQuote, PodDrawdownLadder, ProcessingSpread,
    SdBalanceSheet, ThreeStatementCheckInput,
};
use cadre_core::packs::{builtin_packs, find_pack};
use cadre_core::quant_guard::{
    benjamini_hochberg_fdr, deflated_sharpe_report, evaluate_latency_gate, lint_lookahead,
    simulate_tca_capacity, LatencySnapshot,
};
use cadre_core::redline::{compare_with_profile, RedlineProfile};
use cadre_store::{EventFilter, NewTrial};
use chrono::{DateTime, Utc};
use clap::Subcommand;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::config;
use crate::server::{user, ApiError, App, St, R};

pub(crate) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/packs", get(list_builtin_packs))
        .route("/api/packs/{id}", get(get_builtin_pack))
        .route(
            "/api/projects/{id}/packs",
            get(list_project_packs).post(enable_project_pack),
        )
        .route("/api/projects/{id}/trials", post(record_project_trial))
        .route(
            "/api/projects/{id}/holdout/configure",
            post(configure_holdout),
        )
        .route("/api/projects/{id}/holdout/consume", post(consume_holdout))
        .route("/api/projects/{id}/envelopes", post(upsert_envelope))
        .route(
            "/api/projects/{id}/envelopes/{name}/check",
            post(check_envelope),
        )
        .route(
            "/api/projects/{id}/catalysts",
            get(list_catalysts).post(add_catalyst),
        )
        .route("/api/projects/{id}/stream", get(project_sse_snapshot))
        .route("/api/prompts", get(list_prompts).post(publish_prompt))
        .route("/api/agents/{id}/steer", post(steer_agent))
        .route("/api/tools/multi-asset/{op}", post(run_multi_asset_op))
}

async fn list_builtin_packs() -> R<Value> {
    Ok(Json(json!({"packs": builtin_packs()})))
}

async fn get_builtin_pack(Path(id): Path<String>) -> R<Value> {
    let pack = find_pack(&id).ok_or_else(|| ApiError(anyhow!("pack '{id}' not found")))?;
    Ok(Json(json!(pack)))
}

async fn list_project_packs(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    let rows = app.deps.store.list_enabled_packs(id).await?;
    Ok(Json(json!({"enabled": rows})))
}

#[derive(Deserialize)]
struct EnablePackBody {
    pack_id: String,
    #[serde(default)]
    config: Value,
}

async fn enable_project_pack(
    State(app): St,
    Path(id): Path<Uuid>,
    h: HeaderMap,
    Json(b): Json<EnablePackBody>,
) -> R<Value> {
    let pack = find_pack(&b.pack_id).ok_or_else(|| {
        ApiError(anyhow!(
            "unknown pack '{}' (check GET /api/packs)",
            b.pack_id
        ))
    })?;
    let row = app
        .deps
        .store
        .enable_pack(id, &pack.id, b.config, &user(&h))
        .await?;
    Ok(Json(json!({"enabled": row, "pack": pack})))
}

#[derive(Deserialize)]
struct RecordTrialBody {
    hypothesis: String,
    observed_sharpe: f64,
    #[serde(default = "default_nobs")]
    n_obs: i32,
    #[serde(default)]
    skewness: f64,
    #[serde(default = "default_kurt")]
    kurtosis: f64,
    #[serde(default)]
    p_value: Option<f64>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    git_sha: Option<String>,
    #[serde(default)]
    data_snapshot_id: Option<String>,
    #[serde(default)]
    params: Value,
}
fn default_nobs() -> i32 {
    252
}
fn default_kurt() -> f64 {
    3.0
}

async fn record_project_trial(
    State(app): St,
    Path(id): Path<Uuid>,
    h: HeaderMap,
    Json(b): Json<RecordTrialBody>,
) -> R<Value> {
    let lint = b.code.as_deref().map(lint_lookahead);
    let clean = lint.as_ref().map(|l| l.clean).unwrap_or(true);
    let (trial, report) = app
        .deps
        .store
        .record_trial(NewTrial {
            project_id: id,
            hypothesis: b.hypothesis,
            author: user(&h),
            git_sha: b.git_sha,
            data_snapshot_id: b.data_snapshot_id,
            observed_sharpe: b.observed_sharpe,
            n_obs: b.n_obs,
            skewness: b.skewness,
            kurtosis: b.kurtosis,
            p_value: b.p_value,
            lookahead_clean: clean,
            params: b.params,
        })
        .await?;
    Ok(Json(json!({
        "trial": trial,
        "multiple_testing": report,
        "lookahead_lint": lint,
    })))
}

#[derive(Deserialize)]
struct HoldoutCfgBody {
    partition_hash: String,
    #[serde(default = "default_holdout_q")]
    max_queries: i32,
}
fn default_holdout_q() -> i32 {
    5
}

async fn configure_holdout(
    State(app): St,
    Path(id): Path<Uuid>,
    Json(b): Json<HoldoutCfgBody>,
) -> R<Value> {
    let row = app
        .deps
        .store
        .configure_holdout_vault(id, &b.partition_hash, b.max_queries)
        .await?;
    Ok(Json(json!(row)))
}

async fn consume_holdout(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    let row = app.deps.store.consume_holdout_query(id).await?;
    Ok(Json(json!(row)))
}

async fn upsert_envelope(
    State(app): St,
    Path(id): Path<Uuid>,
    h: HeaderMap,
    Json(env): Json<ExecutionEnvelope>,
) -> R<Value> {
    let saved = app
        .deps
        .store
        .upsert_execution_envelope(id, &env, &user(&h))
        .await?;
    Ok(Json(json!({"id": saved, "envelope": env})))
}

#[derive(Deserialize)]
struct CheckEnvBody {
    notional_usd: f64,
    expected_edge_bps: f64,
    #[serde(default)]
    ambiguity_score: u32,
    #[serde(default)]
    session_tainted: bool,
}

async fn check_envelope(
    State(app): St,
    Path((id, name)): Path<(Uuid, String)>,
    Json(b): Json<CheckEnvBody>,
) -> R<Value> {
    let dec = app
        .deps
        .store
        .check_and_charge_envelope(
            id,
            &name,
            b.notional_usd,
            b.expected_edge_bps,
            b.ambiguity_score,
            b.session_tainted,
        )
        .await?;
    Ok(Json(json!(dec)))
}

#[derive(Deserialize)]
struct AddCatalystBody {
    asset_class: String,
    entity_ref: String,
    title: String,
    event_kind: String,
    scheduled_at: DateTime<Utc>,
    #[serde(default = "default_pre_days")]
    pre_days: i32,
    #[serde(default)]
    metadata: Value,
}
fn default_pre_days() -> i32 {
    5
}

async fn add_catalyst(
    State(app): St,
    Path(id): Path<Uuid>,
    h: HeaderMap,
    Json(b): Json<AddCatalystBody>,
) -> R<Value> {
    let row = app
        .deps
        .store
        .add_catalyst(
            id,
            &b.asset_class,
            &b.entity_ref,
            &b.title,
            &b.event_kind,
            b.scheduled_at,
            b.pre_days,
            b.metadata,
            &user(&h),
        )
        .await?;
    Ok(Json(json!(row)))
}

async fn list_catalysts(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    let rows = app.deps.store.list_catalysts(id).await?;
    Ok(Json(json!({"catalysts": rows})))
}

#[derive(Deserialize)]
struct PromptQuery {
    role: Option<String>,
}

async fn list_prompts(State(app): St, Query(q): Query<PromptQuery>) -> R<Value> {
    let rows = app
        .deps
        .store
        .list_prompt_versions(q.role.as_deref())
        .await?;
    Ok(Json(json!({"prompts": rows})))
}

#[derive(Deserialize)]
struct PublishPromptBody {
    role_name: String,
    prompt_text: String,
    #[serde(default)]
    canary_weight: f64,
    #[serde(default)]
    active: bool,
}

async fn publish_prompt(
    State(app): St,
    h: HeaderMap,
    Json(b): Json<PublishPromptBody>,
) -> R<Value> {
    let row = app
        .deps
        .store
        .publish_prompt_version(
            &b.role_name,
            &b.prompt_text,
            b.canary_weight,
            b.active,
            &user(&h),
        )
        .await?;
    Ok(Json(json!(row)))
}

#[derive(Deserialize)]
struct SteerBody {
    kind: String, // pause | resume | nudge
    #[serde(default)]
    message: String,
}

async fn steer_agent(
    State(app): St,
    Path(agent_id): Path<Uuid>,
    h: HeaderMap,
    Json(b): Json<SteerBody>,
) -> R<Value> {
    if !matches!(b.kind.as_str(), "pause" | "resume" | "nudge") {
        return Err(ApiError(anyhow!("kind must be pause, resume, or nudge")));
    }
    let id = app
        .deps
        .store
        .push_agent_steering(agent_id, &b.kind, &b.message, &user(&h))
        .await?;
    Ok(Json(
        json!({"steering_id": id, "agent_id": agent_id, "kind": b.kind}),
    ))
}

/// Real-time Server-Sent Events feed (`text/event-stream`) emitting current project telemetry
/// and latest audit events so UI/SDK clients can stream updates without ad-hoc JSON polling.
async fn project_sse_snapshot(
    State(app): St,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let metrics = app.deps.store.project_metrics(id).await?;
    let events = app
        .deps
        .store
        .events(&EventFilter {
            project_id: Some(id),
            limit: 25,
            ..Default::default()
        })
        .await?;
    let mut sse = format!(
        "event: metrics\ndata: {}\n\n",
        serde_json::to_string(&metrics)?
    );
    for e in events.iter().rev() {
        sse.push_str(&format!(
            "id: {}\nevent: audit\ndata: {}\n\n",
            e.id,
            serde_json::to_string(e)?
        ));
    }
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/event-stream; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        sse,
    ))
}

/// Direct deterministic multi-asset calculation endpoint (`/api/tools/multi-asset/{op}`).
async fn run_multi_asset_op(Path(op): Path<String>, Json(body): Json<Value>) -> R<Value> {
    let out = match op.as_str() {
        "rule_audit" => {
            let txt = body["rule_text"]
                .as_str()
                .ok_or_else(|| ApiError(anyhow!("rule_text required")))?;
            json!(analyze_resolution_rule(txt))
        }
        "combinatorial_arb" => {
            let quotes: Vec<MarketQuote> = serde_json::from_value(body["quotes"].clone())?;
            let constraints: Vec<LogicalConstraint> =
                serde_json::from_value(body["constraints"].clone())?;
            json!(solve_combinatorial_arb(&quotes, &constraints))
        }
        "kelly_sizing" => {
            let bankroll = body["bankroll_usd"].as_f64().unwrap_or(100_000.0);
            let mult = body["kelly_multiplier"].as_f64().unwrap_or(0.5);
            let max_s = body["max_single_fraction"].as_f64().unwrap_or(0.10);
            let max_c = body["max_cluster_fraction"].as_f64().unwrap_or(0.20);
            let bets: Vec<BinaryBetInput> = serde_json::from_value(body["bets"].clone())?;
            json!(correlated_kelly_sizing(bankroll, mult, max_s, max_c, &bets))
        }
        "sd_balance" => {
            let sheet: SdBalanceSheet = serde_json::from_value(body["balance"].clone())?;
            let tol = body["tolerance"].as_f64().unwrap_or(0.05);
            json!(verify_sd_balance(&sheet, tol))
        }
        "curve_analysis" => {
            let pts: Vec<CurvePoint> = serde_json::from_value(body["points"].clone())?;
            let store_cost = body["monthly_storage_cost"].as_f64().unwrap_or(0.5);
            let rate = body["annual_financing_rate"].as_f64().unwrap_or(0.05);
            json!(analyze_forward_curve(&pts, store_cost, rate))
        }
        "processing_margin" => {
            let sp: ProcessingSpread = serde_json::from_value(body)?;
            json!({"margin": compute_processing_margin(&sp)})
        }
        "physical_paper_recon" => json!(reconcile_physical_paper_and_span(
            body["commodity"].as_str().unwrap_or("Crude"),
            body["physical_net_units"].as_f64().unwrap_or(0.0),
            body["paper_hedge_units"].as_f64().unwrap_or(0.0),
            body["unit_price"].as_f64().unwrap_or(75.0),
            body["span_rate"].as_f64().unwrap_or(0.12),
            body["spike_move_pct"].as_f64().unwrap_or(0.20),
            body["spec_limit_units"].as_f64().unwrap_or(100_000.0),
            body["days_to_fnd"].as_i64().unwrap_or(10) as i32,
        )),
        "covenant_scan" => {
            let txt = body["agreement_text"]
                .as_str()
                .ok_or_else(|| ApiError(anyhow!("agreement_text required")))?;
            json!(scan_covenant_lme_traps(txt))
        }
        "recovery_waterfall" => {
            let ev = body["enterprise_value"].as_f64().unwrap_or(0.0);
            let tranches: Vec<DebtTranche> = serde_json::from_value(body["tranches"].clone())?;
            json!(compute_recovery_waterfall(ev, &tranches))
        }
        "fixed_income_risk" => json!(compute_fixed_income_risk(
            body["market_value"].as_f64().unwrap_or(0.0),
            body["face_value"].as_f64().unwrap_or(0.0),
            body["modified_duration"].as_f64().unwrap_or(0.0),
            body["spread_duration"].as_f64().unwrap_or(0.0),
            body["oas_bps"].as_f64().unwrap_or(0.0),
            body["assumed_recovery"].as_f64().unwrap_or(0.4),
        )),
        "higher_greeks" => json!(black_scholes_higher_greeks(
            body["spot"].as_f64().unwrap_or(100.0),
            body["strike"].as_f64().unwrap_or(100.0),
            body["t"].as_f64().unwrap_or(0.25),
            body["r"].as_f64().unwrap_or(0.05),
            body["q"].as_f64().unwrap_or(0.0),
            body["vol"].as_f64().unwrap_or(0.25),
            body["is_call"].as_bool().unwrap_or(true),
        )),
        "vol_surface_no_arb" => {
            let tv: Vec<(f64, f64)> = serde_json::from_value(body["total_variances"].clone())?;
            let cp: Vec<(f64, f64)> = serde_json::from_value(body["call_prices"].clone())?;
            json!(verify_vol_surface_no_arb(&tv, &cp))
        }
        "fund_pacing" => json!(compute_fund_pacing(
            body["committed"].as_f64().unwrap_or(100.0),
            body["paid_in"].as_f64().unwrap_or(50.0),
            body["distributed"].as_f64().unwrap_or(20.0),
            body["residual_nav"].as_f64().unwrap_or(60.0),
        )),
        "real_estate_stress" => json!(compute_real_estate_stress(
            body["noi"].as_f64().unwrap_or(5_000_000.0),
            body["debt_balance"].as_f64().unwrap_or(60_000_000.0),
            body["annual_debt_service"].as_f64().unwrap_or(3_600_000.0),
            body["current_cap_rate"].as_f64().unwrap_or(0.055),
            body["cap_rate_expansion_bps"].as_f64().unwrap_or(150.0),
            body["max_refi_ltv"].as_f64().unwrap_or(0.65),
        )),
        "crypto_risk" => json!(compute_crypto_risk(
            body["spot_price"].as_f64().unwrap_or(60_000.0),
            body["perp_price"].as_f64().unwrap_or(60_100.0),
            body["funding_rate_8h"].as_f64().unwrap_or(0.0001),
            body["collateral_usd"].as_f64().unwrap_or(20_000.0),
            body["position_notional_usd"].as_f64().unwrap_or(100_000.0),
            body["maint_margin_rate"].as_f64().unwrap_or(0.05),
            body["stablecoin_collateral_share"].as_f64().unwrap_or(0.8),
            body["depeg_shock_pct"].as_f64().unwrap_or(0.10),
        )),
        "three_statements" => {
            let inp: ThreeStatementCheckInput = serde_json::from_value(body["input"].clone())?;
            let tol = body["tolerance"].as_f64().unwrap_or(0.01);
            json!(verify_three_statements(&inp, tol))
        }
        "forensic_screen" => {
            let inp: ForensicAccountingInput = serde_json::from_value(body)?;
            json!(forensic_accounting_screen(&inp))
        }
        "pod_drawdown" => {
            let hwm = body["high_water_nav"].as_f64().unwrap_or(100.0);
            let cur = body["current_nav"].as_f64().unwrap_or(95.0);
            let ladder: PodDrawdownLadder =
                serde_json::from_value(body["ladder"].clone()).unwrap_or_default();
            json!(evaluate_pod_drawdown(hwm, cur, &ladder))
        }
        "lookahead_lint" => {
            let code = body["code"]
                .as_str()
                .ok_or_else(|| ApiError(anyhow!("code required")))?;
            json!(lint_lookahead(code))
        }
        "profiled_redline" => {
            let prof = RedlineProfile::from_name(body["profile"].as_str().unwrap_or("sec_filing"));
            let old_t = body["old_text"].as_str().unwrap_or_default();
            let new_t = body["new_text"].as_str().unwrap_or_default();
            let thresh = body["threshold"].as_f64().unwrap_or(0.25);
            json!(compare_with_profile(prof, old_t, new_t, thresh))
        }
        "latency_gate" => {
            let base: LatencySnapshot = serde_json::from_value(body["base"].clone())?;
            let cand: LatencySnapshot = serde_json::from_value(body["candidate"].clone())?;
            json!(evaluate_latency_gate(
                &base,
                &cand,
                body["max_p99_regression_pct"].as_f64().unwrap_or(0.05),
                body["max_p999_regression_pct"].as_f64().unwrap_or(0.08),
            ))
        }
        "tca_capacity" => {
            let tiers: Vec<f64> = serde_json::from_value(body["aum_tiers"].clone())?;
            json!(simulate_tca_capacity(
                body["gross_annual_return"].as_f64().unwrap_or(0.18),
                body["annual_vol"].as_f64().unwrap_or(0.10),
                body["daily_turnover"].as_f64().unwrap_or(0.20),
                body["adv_usd"].as_f64().unwrap_or(50_000_000.0),
                body["half_spread_bps"].as_f64().unwrap_or(1.5),
                body["fee_bps"].as_f64().unwrap_or(0.5),
                body["impact_coeff"].as_f64().unwrap_or(0.6),
                &tiers,
            ))
        }
        "fdr" => {
            let ps: Vec<f64> = serde_json::from_value(body["p_values"].clone())?;
            let alpha = body["alpha"].as_f64().unwrap_or(0.05);
            json!(benjamini_hochberg_fdr(&ps, alpha))
        }
        other => return Err(ApiError(anyhow!("unknown multi-asset op '{other}'"))),
    };
    Ok(Json(out))
}

// ── CLI Subcommands: `cadre pack` & `cadre quant` ───────────────────────────

#[derive(Subcommand)]
pub enum PackCmd {
    /// List all built-in vertical asset-class packs.
    List,
    /// Show the full manifest for one vertical pack.
    Show { id: String },
    /// Enable a vertical pack on a project in Postgres.
    Enable { project: Uuid, id: String },
}

#[derive(Subcommand)]
pub enum QuantCmd {
    /// Lint a Python or SQL file for lookahead bias / data leakage.
    Lint { file: String },
    /// Compute Deflated Sharpe Ratio (DSR) & PBO for multiple testing.
    Dsr {
        #[arg(long)]
        sharpe: f64,
        #[arg(long, default_value_t = 252)]
        obs: usize,
        #[arg(long, default_value_t = 20)]
        trials: usize,
        #[arg(long, default_value_t = 0.4)]
        std: f64,
    },
    /// Audit a prediction-market resolution rule file or string for ambiguity traps.
    RuleAudit { text: String },
    /// Scan a credit-agreement text file for LME covenant traps.
    Covenants { file: String },
}

pub async fn run_pack_cmd(c: PackCmd) -> Result<()> {
    match c {
        PackCmd::List => {
            for p in builtin_packs() {
                println!("{:<20} {:<44} [{}]", p.id, p.name, p.redline_profile);
            }
        }
        PackCmd::Show { id } => {
            let p = find_pack(&id).ok_or_else(|| anyhow!("unknown pack '{id}'"))?;
            println!("{}", serde_json::to_string_pretty(&p)?);
        }
        PackCmd::Enable { project, id } => {
            let p = find_pack(&id).ok_or_else(|| anyhow!("unknown pack '{id}'"))?;
            let store = config::connect(4).await?;
            let row = store
                .enable_pack(project, &p.id, json!({}), &crate::operator())
                .await?;
            println!("{}", serde_json::to_string_pretty(&row)?);
        }
    }
    Ok(())
}

pub async fn run_quant_cmd(c: QuantCmd) -> Result<()> {
    match c {
        QuantCmd::Lint { file } => {
            let code = std::fs::read_to_string(&file)?;
            let rep = lint_lookahead(&code);
            println!("{}", serde_json::to_string_pretty(&rep)?);
            if !rep.clean {
                std::process::exit(2);
            }
        }
        QuantCmd::Dsr {
            sharpe,
            obs,
            trials,
            std,
        } => {
            let rep = deflated_sharpe_report(sharpe, obs, trials, std, 0.0, 3.0, &[]);
            println!("{}", serde_json::to_string_pretty(&rep)?);
        }
        QuantCmd::RuleAudit { text } => {
            let content = if std::path::Path::new(&text).exists() {
                std::fs::read_to_string(&text)?
            } else {
                text
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&analyze_resolution_rule(&content))?
            );
        }
        QuantCmd::Covenants { file } => {
            let content = std::fs::read_to_string(&file)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&scan_covenant_lme_traps(&content))?
            );
        }
    }
    Ok(())
}
