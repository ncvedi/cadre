//! Research tools: entities and the supply-chain graph, source documents,
//! claims with mechanical verification, the as-of metric store, and a Python
//! analysis kernel in the sandbox.
//!
//! Taint follows the quarantined-reader pattern. Raw source text from an
//! untrusted origin taints whoever reads it. Claims are different: a claim's
//! typed fields (entity, metric, value, unit, period, source id, status) are
//! validated data that cannot carry instructions, so agents read other
//! agents' claims without being tainted; only the free-text statement of a
//! claim written by a tainted agent is withheld.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use cadre_core::{Classification, ToolSpec};
use cadre_store::{NewClaim, NewEntity, NewSource};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::builtin::{obj, parse, workspace};
use super::{Tool, ToolCx, ToolOutput};

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(FindEntity),
        Arc::new(UpsertEntity),
        Arc::new(LinkEntities),
        Arc::new(GraphNeighbors),
        Arc::new(AddSource),
        Arc::new(SearchSources),
        Arc::new(ReadSource),
        Arc::new(RecordClaim),
        Arc::new(SearchClaims),
        Arc::new(QueryMetric),
        Arc::new(RunPython),
    ]
}

/// Resolve an entity reference given by an agent (id, ticker, CIK, name, alias).
pub(crate) async fn entity_ref(cx: &ToolCx<'_>, r: Option<&str>) -> Result<Option<Uuid>> {
    match r.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(r) => match cx.store.resolve_entity(r).await? {
            Some(e) => Ok(Some(e.id)),
            None => bail!("no entity matches {r:?}; use find_entity or upsert_entity first"),
        },
    }
}

/// The task's point-in-time fence, if it runs as of a past date (backtests).
pub(crate) async fn fence(cx: &ToolCx<'_>) -> Result<Option<DateTime<Utc>>> {
    Ok(cx.store.task_options(cx.agent.task.id).await?.as_of)
}

async fn agent_label(cx: &ToolCx<'_>) -> Result<(Classification, bool)> {
    let row = cx.store.get_agent(cx.agent.agent_id).await?;
    Ok((row.max_label.max(cx.agent.task.classification), row.tainted))
}

fn parse_time(s: Option<&str>) -> Result<Option<DateTime<Utc>>> {
    let Some(s) = s.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(Some(t.with_timezone(&Utc)));
    }
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .map_err(|_| anyhow!("{s:?} is not a date (use YYYY-MM-DD or RFC 3339)"))?;
    Ok(Some(
        d.and_hms_opt(23, 59, 59).unwrap_or_default().and_utc(),
    ))
}

// ---------------------------------------------------------------------------
// Entities and graph
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct QueryIn {
    query: String,
}

tool!(
    FindEntity,
    "find_entity",
    "Look up companies, facilities, products, people or labs by name, ticker or alias. Returns ids, identifiers and the metrics recorded for the best match.",
    obj(json!({"query": {"type": "string"}}), &["query"]),
    |cx, input| {
        let i: QueryIn = parse(input)?;
        let found = cx.store.find_entities(&i.query, 8).await?;
        if found.is_empty() {
            return Ok(ToolOutput::ok("No matching entity. Create one with upsert_entity."));
        }
        let mut s = String::new();
        for e in &found {
            s.push_str(&format!(
                "- {} [{}] id={} ticker={} cik={} aliases={:?}\n",
                e.name,
                e.kind,
                e.id,
                e.ticker.as_deref().unwrap_or("-"),
                e.cik.as_deref().unwrap_or("-"),
                e.aliases
            ));
        }
        let metrics = cx.store.entity_metrics(found[0].id).await?;
        if !metrics.is_empty() {
            s.push_str(&format!("Metrics recorded for {}:\n", found[0].name));
            for (m, latest, n) in metrics {
                s.push_str(&format!("  {m}: {n} points, latest period {latest}\n"));
            }
        }
        Ok(ToolOutput::ok(s))
    }
);

tool!(screened UpsertEntity, "upsert_entity",
    "Create an entity or add identifiers and aliases to an existing one (matched by ticker, CIK or kind+name). kind: issuer, person, facility, product, contract, lab or other. parent is the owning entity (id, ticker or name).",
    obj(json!({
        "kind": {"type": "string", "enum": ["issuer", "person", "facility", "product", "contract", "lab", "other"]},
        "name": {"type": "string"},
        "ticker": {"type": "string"}, "exchange": {"type": "string"}, "cik": {"type": "string"},
        "isin": {"type": "string"}, "cusip": {"type": "string"}, "figi": {"type": "string"}, "lei": {"type": "string"},
        "aliases": {"type": "array", "items": {"type": "string"}},
        "parent": {"type": "string"},
        "attrs": {"type": "object"}
    }), &["kind", "name"]),
    |cx, input| {
        let parent = entity_ref(cx, input.get("parent").and_then(Value::as_str)).await?;
        let mut v = input.clone();
        if let Some(o) = v.as_object_mut() {
            o.remove("parent");
        }
        let mut e: NewEntity = parse(v)?;
        e.parent_id = parent;
        let saved = cx.store.upsert_entity(&e, &cx.agent.actor()).await?;
        Ok(ToolOutput::ok(format!("Entity {} saved (id {}).", saved.name, saved.id)))
    }
);

#[derive(Deserialize)]
struct LinkIn {
    src: String,
    dst: String,
    kind: String,
    #[serde(default)]
    weight: Option<f64>,
    #[serde(default)]
    source_id: Option<Uuid>,
    #[serde(default)]
    note: Option<String>,
}

tool!(LinkEntities, "link_entities",
    "Add a typed edge to the entity graph, e.g. src=TSMC kind=supplies dst=NVIDIA, or src=campus kind=powered_by dst=plant. Kinds: supplies, customer_of, owns, builds, operates, powered_by, competes_with, located_in, invests_in. weight is a share or size (e.g. share of revenue). Cite source_id where you can.",
    obj(json!({
        "src": {"type": "string"}, "dst": {"type": "string"},
        "kind": {"type": "string"}, "weight": {"type": "number"},
        "source_id": {"type": "string"}, "note": {"type": "string"}
    }), &["src", "dst", "kind"]),
    |cx, input| {
        let i: LinkIn = parse(input)?;
        let src = entity_ref(cx, Some(&i.src)).await?.ok_or_else(|| anyhow!("src is required"))?;
        let dst = entity_ref(cx, Some(&i.dst)).await?.ok_or_else(|| anyhow!("dst is required"))?;
        let attrs = match i.note { Some(n) => json!({"note": n}), None => json!({}) };
        let id = cx.store.link_entities(src, dst, &i.kind, i.weight, i.source_id, attrs, &cx.agent.actor()).await?;
        Ok(ToolOutput::ok(format!("Linked (edge {id}).")))
    }
);

#[derive(Deserialize)]
struct NeighborsIn {
    entity: String,
    #[serde(default)]
    kinds: Vec<String>,
    #[serde(default)]
    depth: Option<i32>,
    #[serde(default)]
    direction: Option<String>,
}

tool!(GraphNeighbors, "graph_neighbors",
    "Walk the entity graph from an entity: direction \"out\" follows its edges (what it supplies, owns, is powered by), \"in\" finds what points at it (its suppliers, owners, customers). depth 1-6.",
    obj(json!({
        "entity": {"type": "string"},
        "kinds": {"type": "array", "items": {"type": "string"}},
        "depth": {"type": "integer", "minimum": 1, "maximum": 6},
        "direction": {"type": "string", "enum": ["out", "in"]}
    }), &["entity"]),
    |cx, input| {
        let i: NeighborsIn = parse(input)?;
        let id = entity_ref(cx, Some(&i.entity)).await?.ok_or_else(|| anyhow!("entity is required"))?;
        let inbound = i.direction.as_deref() == Some("in");
        let edges = cx.store.neighbors(id, &i.kinds, i.depth.unwrap_or(1), inbound).await?;
        if edges.is_empty() {
            return Ok(ToolOutput::ok("No edges."));
        }
        let lines: Vec<String> = edges.iter().map(|e| format!(
            "{}{} -[{}{}]-> {}",
            "  ".repeat((e.depth - 1) as usize), e.src_name, e.kind,
            e.weight.map(|w| format!(" {w}")).unwrap_or_default(), e.dst_name
        )).collect();
        Ok(ToolOutput::ok(lines.join("\n")))
    }
);

// ---------------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct AddSourceIn {
    kind: String,
    title: String,
    content: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    publisher: Option<String>,
    #[serde(default)]
    entity: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    classification: Option<Classification>,
    #[serde(default)]
    format: Option<String>,
}

tool!(screened AddSource, "add_source",
    "Store a document (filing excerpt, transcript, article, note, expert call) so claims can cite it. Store the exact text: claims are verified by finding their quotes in it. Expert-network and channel-check material is labeled restricted automatically.",
    obj(json!({
        "kind": {"type": "string", "enum": ["filing", "transcript", "web", "note", "dataset", "expert_call", "other"]},
        "title": {"type": "string"},
        "content": {"type": "string"},
        "url": {"type": "string"},
        "publisher": {"type": "string"},
        "entity": {"type": "string", "description": "entity id, ticker or name the document is about"},
        "published_at": {"type": "string", "description": "YYYY-MM-DD or RFC 3339"},
        "classification": {"type": "string", "enum": ["public", "internal", "confidential", "restricted"]},
        "format": {"type": "string", "enum": ["auto", "text", "html", "layout_text", "transcript"], "description": "how to parse content: html keeps tables as cells; layout_text is form-feed separated pages; transcript attributes speaker turns. Default auto."}
    }), &["kind", "title", "content"]),
    |cx, input| {
        let i: AddSourceIn = parse(input)?;
        let (label, tainted) = agent_label(cx).await?;
        let mut classification = i.classification.unwrap_or(Classification::Public).max(label);
        let detected = cadre_core::mnpi::detect(&i.kind, &format!("{}\n{}", i.title, i.content));
        if let Some(reason) = &detected {
            classification = Classification::Restricted;
            cx.store.raise_agent_label(cx.agent.agent_id, Classification::Restricted).await?;
            cx.store.log(cadre_store::NewEvent::new("mnpi_flagged", cx.agent.actor())
                .project(cx.agent.project.id).task(cx.agent.task.id).agent(cx.agent.agent_id)
                .label(Classification::Restricted)
                .payload(json!({"title": i.title, "reason": reason}))).await?;
        }
        let entity_id = entity_ref(cx, i.entity.as_deref()).await?;
        let fmt = i.format.clone().or_else(|| (i.kind == "transcript" || i.kind == "expert_call").then(|| "transcript".to_string()));
        let raw = crate::ingest::RawDoc::from_parts(fmt.as_deref(), Some(i.content.clone()), None)?;
        let (id, new, doc) = crate::ingest::store_document(cx.store, cx.config.embedder.as_ref(), NewSource {
            project_id: Some(cx.agent.project.id),
            kind: i.kind.clone(),
            title: i.title.clone(),
            url: i.url.clone(),
            publisher: i.publisher.clone(),
            entity_id,
            published_at: parse_time(i.published_at.as_deref())?,
            content: i.content.clone(),
            classification,
            // Text an agent passes on after reading untrusted content, or that came from the web, is untrusted.
            tainted: tainted || i.kind == "web",
            license: None,
            added_by: cx.agent.actor(),
        }, &raw).await?;
        let tables = doc.segments.iter().filter_map(|s| s.cell.map(|c| c.table)).max().unwrap_or(0);
        let mut msg = format!("{} source {id} (labeled {classification}; {} pages, {} segments, {tables} tables).",
            if new { "Stored" } else { "Already stored as" }, doc.pages, doc.segments.len());
        if raw.format() != "text" {
            msg.push_str(" The stored text is the parsed document: quote from read_source, not from your input.");
        }
        if let Some(reason) = detected {
            msg.push_str(&format!(" Flagged as possible MNPI ({reason}): labeled restricted and walled off."));
        }
        Ok(ToolOutput::ok(msg).with_label(classification))
    }
);

#[derive(Deserialize)]
struct SearchSourcesIn {
    query: String,
    #[serde(default)]
    entity: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}

tool!(SearchSources, "search_sources",
    "Hybrid search over stored documents (this project's and firm-wide filings): full-text ranking fused with embedding similarity, so conceptual queries also find differently worded passages. Returns ids, how each matched, and snippets; read_source for the full text (offset jumps to the matching passage).",
    obj(json!({"query": {"type": "string"}, "entity": {"type": "string"}, "limit": {"type": "integer"}}), &["query"]),
    |cx, input| {
        let i: SearchSourcesIn = parse(input)?;
        let entity = entity_ref(cx, i.entity.as_deref()).await?;
        let limit = i.limit.unwrap_or(8).min(25);
        let e = cx.config.embedder.as_ref();
        let qvec = crate::ingest::embed_query(e, &i.query).await?;
        let mut hits = cx.store.hybrid_search_sources(cx.agent.project.id, &i.query, e.model(), &qvec, cx.agent.role.clearance, entity, if fence(cx).await?.is_some() { 100 } else { limit }).await?;
        if let Some(f) = fence(cx).await? {
            hits.retain(|h| h.published_at.is_some_and(|p| p <= f));
            hits.truncate(limit as usize);
        }
        if hits.is_empty() {
            return Ok(ToolOutput::ok("No matching sources."));
        }
        let label = hits.iter().map(|h| h.classification).max().unwrap_or(Classification::Public);
        let tainted = hits.iter().any(|h| h.tainted);
        let text = hits.iter().map(|h| {
            let how = match (h.fts_rank, h.vector_rank) {
                (Some(_), Some(_)) => "keyword+semantic".to_string(),
                (Some(_), None) => "keyword".to_string(),
                (None, Some(_)) => format!("semantic {:.2}", h.similarity.unwrap_or(0.0)),
                _ => "-".to_string(),
            };
            let at = h.char_start.map(|a| format!(" offset={a}")).unwrap_or_default();
            format!(
                "- {} [{}] id={} published={} match={how}{at}\n  {}",
                h.title, h.kind, h.id,
                h.published_at.map(|t| t.date_naive().to_string()).unwrap_or_else(|| "-".into()),
                h.snippet.replace('\n', " ")
            )
        }).collect::<Vec<_>>().join("\n");
        let mut out = ToolOutput::ok(text).with_label(label);
        if tainted {
            out = out.untrusted("stored source from an untrusted origin");
        }
        Ok(out)
    }
);

#[derive(Deserialize)]
struct ReadSourceIn {
    id: Uuid,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    length: Option<usize>,
}

tool!(ReadSource, "read_source",
    "Read a stored document, 20,000 characters at a time from offset. Quote from it exactly when you record claims.",
    obj(json!({"id": {"type": "string"}, "offset": {"type": "integer", "minimum": 0}, "length": {"type": "integer", "minimum": 1}}), &["id"]),
    |cx, input| {
        let i: ReadSourceIn = parse(input)?;
        let s = cx.store.get_source(i.id).await?;
        if s.classification > cx.agent.role.clearance {
            bail!("source {} is above your clearance", i.id);
        }
        if let Some(f) = fence(cx).await? {
            if s.published_at.is_none_or(|p| p > f) {
                bail!("source {} was not public as of {} (this task is fenced at that date)", i.id, f.date_naive());
            }
        }
        if let Some(p) = s.project_id {
            if p != cx.agent.project.id {
                bail!("source {} belongs to another project", i.id);
            }
        }
        let chars: Vec<char> = s.content.chars().collect();
        let start = i.offset.unwrap_or(0).min(chars.len());
        let end = (start + i.length.unwrap_or(20_000).min(20_000)).min(chars.len());
        let body: String = chars[start..end].iter().collect();
        let text = format!(
            "{} [{}] published={} url={}\ncharacters {start}-{end} of {}\n\n{body}",
            s.title, s.kind,
            s.published_at.map(|t| t.to_rfc3339()).unwrap_or_else(|| "-".into()),
            s.url.as_deref().unwrap_or("-"), chars.len()
        );
        let mut out = ToolOutput::ok(text).with_label(s.classification);
        if s.tainted {
            out = out.untrusted(format!("source {}", s.id));
        }
        Ok(out)
    }
);

// ---------------------------------------------------------------------------
// Claims and metrics
// ---------------------------------------------------------------------------

tool!(screened RecordClaim, "record_claim",
    "Record one atomic, sourced assertion; it is verified mechanically on the spot. Either quote a stored source (source_id + quote: the exact supporting text, and value must appear in it) or derive it (formula over other claims, e.g. formula \"gp / rev\" with inputs {\"gp\": <claim id>, \"rev\": <claim id>}). Give entity, metric (snake_case, e.g. revenue, gross_margin, hbm_bit_shipments), value, unit and period_end so it enters the metric store. Every number in an analysis deliverable must be a verified claim.",
    obj(json!({
        "statement": {"type": "string"},
        "entity": {"type": "string"},
        "metric": {"type": "string"},
        "value": {"type": "number"},
        "unit": {"type": "string", "description": "e.g. USD, USDm, percent, ratio, units, MW"},
        "period": {"type": "string", "description": "e.g. FY2025, Q3 FY2026"},
        "period_end": {"type": "string", "description": "YYYY-MM-DD"},
        "source_id": {"type": "string"},
        "quote": {"type": "string"},
        "formula": {"type": "string"},
        "inputs": {"type": "object", "additionalProperties": {"type": "string"}},
        "confidence": {"type": "number", "minimum": 0, "maximum": 1}
    }), &["statement"]),
    |cx, input| {
        let entity = entity_ref(cx, input.get("entity").and_then(Value::as_str)).await?;
        let mut v = input.clone();
        if let Some(o) = v.as_object_mut() {
            o.remove("entity");
        }
        let mut c: NewClaim = parse(v)?;
        let (label, tainted) = agent_label(cx).await?;
        let mut classification = label;
        if let Some(sid) = c.source_id {
            let s = cx.store.get_source(sid).await.map_err(|_| anyhow!("source {sid} does not exist"))?;
            if s.classification > cx.agent.role.clearance {
                bail!("source {sid} is above your clearance");
            }
            if let Some(f) = fence(cx).await? {
                if s.published_at.is_none_or(|p| p > f) {
                    bail!("source {sid} was not public as of {} (this task is fenced at that date)", f.date_naive());
                }
            }
            classification = classification.max(s.classification);
        }
        c.project_id = cx.agent.project.id;
        c.task_id = Some(cx.agent.task.id);
        c.entity_id = entity;
        c.classification = classification;
        c.tainted = tainted;
        c.author = cx.agent.actor();
        let saved = cx.store.record_claim(&c).await?;
        let msg = format!(
            "Claim {} {}: {}{}",
            saved.id, saved.status, saved.verify_note,
            if saved.status == "verified" { "" } else { ". Fix it and record it again; failed claims block submission." }
        );
        Ok(if saved.status == "verified" { ToolOutput::ok(msg) } else { ToolOutput::err(msg) }.with_label(classification))
    }
);

#[derive(Deserialize)]
struct SearchClaimsIn {
    #[serde(default)]
    entity: Option<String>,
    #[serde(default)]
    metric: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

tool!(SearchClaims, "search_claims",
    "Find claims already recorded in this project, by entity, metric or text. Verified claims can be used as formula inputs.",
    obj(json!({"entity": {"type": "string"}, "metric": {"type": "string"}, "text": {"type": "string"}}), &[]),
    |cx, input| {
        let i: SearchClaimsIn = parse(input)?;
        let entity = entity_ref(cx, i.entity.as_deref()).await?;
        let claims = cx.store.search_claims(cx.agent.project.id, entity, i.metric.as_deref(), i.text.as_deref(), cx.agent.role.clearance, 25).await?;
        if claims.is_empty() {
            return Ok(ToolOutput::ok("No matching claims."));
        }
        let label = claims.iter().map(|c| c.classification).max().unwrap_or(Classification::Public);
        // Claims by tainted authors are shown as typed fields only, so reading them never taints.
        let lines: Vec<String> = claims.iter().map(|c| if c.tainted {
            format!("- {} (statement withheld: author had read untrusted content)", c.typed_view())
        } else {
            format!("- [{}] {} | id={} value={} {} period={} source={}", c.status, c.statement, c.id,
                c.value.map(|v| v.to_string()).unwrap_or_else(|| "-".into()), c.unit.as_deref().unwrap_or(""),
                c.period.as_deref().unwrap_or("-"), c.source_id.map(|s| s.to_string()).unwrap_or_else(|| "-".into()))
        }).collect();
        Ok(ToolOutput::ok(lines.join("\n")).with_label(label))
    }
);

#[derive(Deserialize)]
struct MetricIn {
    #[serde(default)]
    entity: Option<String>,
    metric: String,
    #[serde(default)]
    as_of: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}

tool!(QueryMetric, "query_metric",
    "Read a metric's history from the metric store as it was knowable at as_of (default now): each period's latest value that had been published and recorded by then. Use as_of for backtests so you never use information from the future.",
    obj(json!({"entity": {"type": "string"}, "metric": {"type": "string"}, "as_of": {"type": "string"}, "limit": {"type": "integer"}}), &["metric"]),
    |cx, input| {
        let i: MetricIn = parse(input)?;
        let entity = entity_ref(cx, i.entity.as_deref()).await?;
        let mut as_of = parse_time(i.as_of.as_deref())?;
        if let Some(f) = fence(cx).await? {
            as_of = Some(as_of.map_or(f, |a| a.min(f)));
        }
        let pts = cx.store.metric_series(entity, &i.metric, as_of, cx.agent.role.clearance, i.limit.unwrap_or(20)).await?;
        if pts.is_empty() {
            return Ok(ToolOutput::ok("No points."));
        }
        let label = pts.iter().map(|p| p.classification).max().unwrap_or(Classification::Public);
        let lines: Vec<String> = pts.iter().map(|p| format!(
            "{} {}: {} {} (public {}, recorded {}, claim {})",
            p.period_end, p.period.as_deref().unwrap_or(""), p.value, p.unit.as_deref().unwrap_or(""),
            p.valid_at.date_naive(), p.known_at.date_naive(),
            p.claim_id.map(|c| c.to_string()).unwrap_or_else(|| "-".into())
        )).collect();
        Ok(ToolOutput::ok(lines.join("\n")).with_label(label))
    }
);

#[derive(Deserialize)]
struct PythonIn {
    code: String,
    #[serde(default)]
    timeout_secs: Option<u64>,
}

tool!(RunPython, "run_python",
    "Run Python 3 code in your sandbox (no network). The code is saved as analysis/<n>.py in your workspace so a reviewer can re-run it. Print results; write tables to files under analysis/.",
    obj(json!({"code": {"type": "string"}, "timeout_secs": {"type": "integer", "minimum": 1}}), &["code"]),
    |cx, input| {
        let i: PythonIn = parse(input)?;
        let ws = workspace(cx)?;
        let sandbox = cx.sandbox.ok_or_else(|| anyhow!("this role has no sandbox"))?;
        let dir = ws.join("analysis");
        tokio::fs::create_dir_all(&dir).await?;
        let mut n = 1;
        while dir.join(format!("{n}.py")).exists() {
            n += 1;
        }
        let name = format!("analysis/{n}.py");
        tokio::fs::write(ws.join(&name), &i.code).await?;
        let timeout = Duration::from_secs(i.timeout_secs.unwrap_or(120)).min(cx.config.max_command_timeout);
        let out = sandbox.exec(&format!("python3 {name}"), timeout).await?;
        let text = format!("saved as {name}\n{}", out.render(8000));
        Ok(if out.success() { ToolOutput::ok(text) } else { ToolOutput::err(text) }.with_label(cx.agent.task.classification))
    }
);

/// Check an analysis or document deliverable before it may enter review:
/// every claim the task recorded must be verified, there must be at least one
/// claim, and every figure in the summary must be backed by a claim value.
/// Returns a description of the problems, or None.
pub async fn citation_problems(cx: &ToolCx<'_>, summary: &str) -> Result<Option<String>> {
    let claims = cx.store.claims_for_task(cx.agent.task.id).await?;
    let mut problems = vec![];
    let failed: Vec<String> = claims
        .iter()
        .filter(|c| c.status != "verified")
        .map(|c| format!("{} ({}: {})", c.id, c.status, c.verify_note))
        .collect();
    if !failed.is_empty() {
        problems.push(format!(
            "these claims are not verified: {}. Fix and re-record them",
            failed.join("; ")
        ));
    }
    let values: Vec<f64> = claims
        .iter()
        .filter(|c| c.status == "verified")
        .filter_map(|c| c.value)
        .collect();
    let uncited = cadre_core::evidence::uncited_numbers(summary, &values);
    if !uncited.is_empty() {
        problems.push(format!(
            "these figures in your summary are not backed by a verified claim: {}. Record each with record_claim (quote a source, or derive it with a formula)",
            uncited.join(", ")
        ));
    }
    if claims.is_empty() && !uncited.is_empty() {
        problems.push("analysis deliverables must record their key figures as claims".into());
    }
    Ok(if problems.is_empty() {
        None
    } else {
        Some(problems.join("\n"))
    })
}
