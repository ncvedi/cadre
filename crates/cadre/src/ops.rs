//! Operational commands: operators and wall crossings, the audit chain,
//! signals, the morning brief, the risk pack, calibration, and an EDGAR XBRL
//! backfill of the metric store.

use anyhow::{anyhow, bail, Result};
use cadre_core::{risk, Classification};
use cadre_gateway::tools::edgar::{cik10, parse_companyfacts, parse_ticker_file, DEFAULT_CONCEPTS};
use cadre_store::{NewEntity, NewMetricPoint, NewSource, Store};
use chrono::{TimeZone, Utc};
use clap::Subcommand;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::config;

#[derive(Subcommand)]
pub enum OperatorCmd {
    /// Create an operator and print their token (shown once). The first
    /// operator switches the control room to per-person tokens.
    Add {
        name: String,
        /// viewer, analyst, pm, compliance or admin
        #[arg(long)]
        role: String,
        #[arg(long, default_value = "confidential")]
        clearance: String,
    },
    List,
    Disable {
        name: String,
    },
    Enable {
        name: String,
    },
}

#[derive(Subcommand)]
pub enum WallCmd {
    /// Wall-cross an operator onto a project: they see its restricted material until the crossing ends.
    Cross {
        operator: String,
        #[arg(long)]
        project: Uuid,
        #[arg(long)]
        reason: String,
    },
    End {
        id: Uuid,
    },
    List {
        #[arg(long)]
        project: Option<Uuid>,
    },
}

#[derive(Subcommand)]
pub enum AuditCmd {
    /// Recompute the hash chain from the events and report the first break.
    Verify,
    /// Seal settled events into the chain now (the server does this continuously).
    Seal {
        /// Also append sealed events as JSON lines under this directory.
        #[arg(long, env = "CADRE_AUDIT_SINK_DIR")]
        sink: Option<String>,
    },
}

fn me() -> String {
    format!(
        "human:{}",
        std::env::var("CADRE_OPERATOR")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_else(|_| "operator".into())
    )
}

pub async fn operators(c: OperatorCmd) -> Result<()> {
    let store = config::connect(2).await?;
    match c {
        OperatorCmd::Add {
            name,
            role,
            clearance,
        } => {
            let c = Classification::parse(&clearance)
                .ok_or_else(|| anyhow!("unknown clearance {clearance}"))?;
            let (op, token) = store.create_operator(&name, &role, c, &me()).await?;
            println!(
                "Operator {} ({}, clearance {}) created.",
                op.name, op.role, op.clearance
            );
            println!("Token (shown once; store it in a password manager):\n{token}");
        }
        OperatorCmd::List => {
            for o in store.list_operators().await? {
                println!(
                    "{:<20} {:<11} {:<13} {} last seen {}",
                    o.name,
                    o.role,
                    o.clearance,
                    if o.active { "active  " } else { "disabled" },
                    o.last_seen_at
                        .map(|t| t.to_rfc3339())
                        .unwrap_or_else(|| "never".into())
                );
            }
        }
        OperatorCmd::Disable { name } => store.set_operator_active(&name, false, &me()).await?,
        OperatorCmd::Enable { name } => store.set_operator_active(&name, true, &me()).await?,
    }
    Ok(())
}

pub async fn wall(c: WallCmd) -> Result<()> {
    let store = config::connect(2).await?;
    match c {
        WallCmd::Cross {
            operator,
            project,
            reason,
        } => {
            let id = store.wall_cross(&operator, project, &reason, &me()).await?;
            println!("Wall crossing {id} recorded.");
        }
        WallCmd::End { id } => store.end_wall_crossing(id, &me()).await?,
        WallCmd::List { project } => println!(
            "{}",
            serde_json::to_string_pretty(&store.list_wall_crossings(project).await?)?
        ),
    }
    Ok(())
}

pub async fn audit(c: AuditCmd) -> Result<()> {
    let store = config::connect(2).await?;
    match c {
        AuditCmd::Verify => {
            let r = store.verify_audit_chain().await?;
            println!("{}", serde_json::to_string_pretty(&r)?);
            if !r.ok {
                bail!("audit chain verification failed");
            }
        }
        AuditCmd::Seal { sink } => {
            let mut total = 0;
            loop {
                let n = store
                    .seal_events(0.0, 5000, sink.as_deref().map(std::path::Path::new))
                    .await?;
                total += n;
                if n == 0 {
                    break;
                }
            }
            println!("Sealed {total} events.");
        }
    }
    Ok(())
}

pub async fn signal(kind: String, entity: Option<String>, payload: Option<String>) -> Result<()> {
    let store = config::connect(2).await?;
    let entity_id = match entity.as_deref() {
        Some(r) => Some(
            store
                .resolve_entity(r)
                .await?
                .ok_or_else(|| anyhow!("no entity matches {r}"))?
                .id,
        ),
        None => None,
    };
    let payload: Value = match payload {
        Some(p) => serde_json::from_str(&p)?,
        None => json!({}),
    };
    let r = store
        .ingest_signal(&kind, entity_id, &payload, &me())
        .await?;
    println!(
        "Signal {} fired {} task(s): {:?}",
        r.signal_id,
        r.tasks.len(),
        r.tasks
    );
    Ok(())
}

/// The morning brief as Markdown: thesis status and criteria, what changed,
/// new verified figures, and what waits on people.
pub async fn brief(project: Uuid, since_hours: f64) -> Result<()> {
    let store = config::connect(2).await?;
    let p = store.get_project(project).await?;
    let since = Utc::now() - chrono::Duration::seconds((since_hours * 3600.0) as i64);
    let d = store
        .changes_since(project, since, Classification::Restricted)
        .await?;
    println!(
        "# {} — what changed in the last {since_hours} hours\n",
        p.name
    );
    println!("## Theses");
    for t in d["theses"].as_array().into_iter().flatten() {
        println!(
            "- **{}** ({}, confidence {:.2}) — new evidence: {} for, {} against",
            t["title"].as_str().unwrap_or(""),
            t["status"].as_str().unwrap_or(""),
            t["confidence"].as_f64().unwrap_or(0.0),
            t["evidence_for"],
            t["evidence_against"]
        );
        for c in t["criteria"].as_array().into_iter().flatten() {
            let flag = match c["state"].as_str() {
                Some("breached") => "BREACHED",
                Some("warning") => "warning",
                Some(s) => s,
                None => "",
            };
            println!(
                "  - [{flag}] {} ({} {} {}; latest {})",
                c["description"].as_str().unwrap_or(""),
                c["kind"].as_str().unwrap_or(""),
                c["op"].as_str().unwrap_or(""),
                c["threshold"],
                c["value"]
            );
        }
    }
    println!("\n## Alerts and movements");
    for e in d["events"].as_array().into_iter().flatten() {
        println!(
            "- {} — {} {}",
            e["at"].as_str().unwrap_or(""),
            e["kind"].as_str().unwrap_or(""),
            e["payload"]
        );
    }
    println!("\n## Newly verified figures");
    for c in d["verified_claims"]
        .as_array()
        .into_iter()
        .flatten()
        .take(40)
    {
        println!(
            "- {} {} {} {} {}",
            c["entity"].as_str().unwrap_or("-"),
            c["metric"].as_str().unwrap_or(""),
            c["value"],
            c["unit"].as_str().unwrap_or(""),
            c["statement"].as_str().unwrap_or("(statement withheld)")
        );
    }
    println!("\n## Finished, escalated or waiting on a person");
    for t in d["tasks"].as_array().into_iter().flatten() {
        println!(
            "- [{}] {}",
            t["state"].as_str().unwrap_or(""),
            t["title"].as_str().unwrap_or("")
        );
    }
    println!(
        "\nPending approvals: {}   New metric points: {}",
        d["pending_approvals"], d["new_metric_points"]
    );
    Ok(())
}

pub async fn risk_pack(book: String) -> Result<()> {
    let store = config::connect(2).await?;
    let (b, settings, positions) = store.get_book(&book).await?;
    let r = risk::report(&positions, b.nav, &settings, &store.scenarios().await?);
    print!(
        "{}",
        cadre_gateway::tools::decision::render_report(&book, &r)
    );
    Ok(())
}

pub async fn calibration(project: Option<Uuid>) -> Result<()> {
    let store = config::connect(2).await?;
    let rows = store.calibration(project).await?;
    if rows.is_empty() {
        println!("No resolved forecasts yet.");
    }
    for c in rows {
        println!(
            "{:<10} {:<20} n={:<4} brier={} log={} median|err|={} 80%-interval coverage={}",
            c.role,
            c.model,
            c.resolved,
            c.mean_brier
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "-".into()),
            c.mean_log_score
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "-".into()),
            c.median_abs_pct_error
                .map(|v| format!("{:.1}%", v * 100.0))
                .unwrap_or_else(|| "-".into()),
            c.interval_coverage
                .map(|v| format!("{:.0}%", v * 100.0))
                .unwrap_or_else(|| "-".into()),
        );
    }
    Ok(())
}

/// Load XBRL facts for tickers straight into the metric store (point-in-time,
/// dated by filing) without running agents. Needs CADRE_SEC_USER_AGENT.
pub async fn edgar_backfill(tickers: Vec<String>, concepts: Vec<String>) -> Result<()> {
    let ua = std::env::var("CADRE_SEC_USER_AGENT").map_err(|_| {
        anyhow!("set CADRE_SEC_USER_AGENT to a name and contact address (the SEC requires it)")
    })?;
    let http = reqwest::Client::builder().user_agent(ua).build()?;
    let store: Store = config::connect(4).await?;
    let tmap = parse_ticker_file(
        &http
            .get("https://www.sec.gov/files/company_tickers.json")
            .send()
            .await?
            .json()
            .await?,
    );
    let concepts: Vec<String> = if concepts.is_empty() {
        DEFAULT_CONCEPTS.iter().map(|s| s.to_string()).collect()
    } else {
        concepts
    };
    let forms = vec![
        "10-K".to_string(),
        "10-Q".into(),
        "20-F".into(),
        "40-F".into(),
    ];
    for t in tickers {
        let t = t.to_uppercase();
        let Some((cik, name)) = tmap.get(&t).cloned() else {
            eprintln!("{t}: not in the SEC ticker list, skipped");
            continue;
        };
        let e = store
            .upsert_entity(
                &NewEntity {
                    kind: "issuer".into(),
                    name: name.clone(),
                    ticker: Some(t.clone()),
                    cik: Some(cik.clone()),
                    ..Default::default()
                },
                "edgar-backfill",
            )
            .await?;
        let url = format!(
            "https://data.sec.gov/api/xbrl/companyfacts/CIK{}.json",
            cik10(&cik)
        );
        let v: Value = http
            .get(&url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let points = parse_companyfacts(&v, &concepts, &forms);
        let content = std::iter::once(format!(
            "XBRL financial facts for {name} (CIK {cik}) from SEC companyfacts."
        ))
        .chain(points.iter().map(|p| {
            format!(
                "{name} {} {}: {} {} (form {} filed {} accession {})",
                p.metric, p.period, p.value, p.unit, p.form, p.filed, p.accession
            )
        }))
        .collect::<Vec<_>>()
        .join("\n");
        let (source_id, _) = store
            .add_source(&NewSource {
                project_id: None,
                kind: "xbrl".into(),
                title: format!("{name} XBRL facts"),
                url: Some(url.clone()),
                publisher: Some("SEC EDGAR".into()),
                entity_id: Some(e.id),
                published_at: None,
                content,
                classification: Classification::Public,
                tainted: false,
                license: Some("public".into()),
                added_by: "edgar-backfill".into(),
            })
            .await?;
        let mut added = 0;
        for p in &points {
            let filed = Utc.from_utc_datetime(&p.filed.and_hms_opt(0, 0, 0).unwrap_or_default());
            if store
                .add_metric_point(&NewMetricPoint {
                    entity_id: Some(e.id),
                    metric: p.metric.clone(),
                    period_end: p.period_end,
                    period: Some(p.period.clone()),
                    value: p.value,
                    unit: Some(p.unit.clone()),
                    valid_at: filed,
                    known_at: Some(filed),
                    claim_id: None,
                    source_id: Some(source_id),
                    classification: Classification::Public,
                    author: format!("sec:{}", p.accession),
                })
                .await?
            {
                added += 1;
            }
        }
        println!("{t} ({name}): {} facts, {added} new points", points.len());
        // The SEC asks for no more than 10 requests a second.
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
    Ok(())
}
