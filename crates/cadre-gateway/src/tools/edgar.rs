//! SEC EDGAR connector: company lookup, filing lists, filing text and XBRL
//! financial facts.
//!
//! XBRL facts are written straight into the bitemporal metric store with
//! `valid_at = known_at = filed date`: the companyfacts archive keeps every
//! filed value, including later restatements with their own filing dates, so
//! an as-of query sees exactly what had been filed by then. That makes the
//! store usable for look-ahead-free backtests and replay evals from day one.
//!
//! Requires `CADRE_SEC_USER_AGENT` (the SEC asks automated clients to identify
//! themselves). Filing text is stored once, firm-wide, as a `filing` source.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use cadre_core::{Classification, ToolSpec};
use cadre_store::{NewEntity, NewMetricPoint, NewSource};
use chrono::{NaiveDate, TimeZone, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use super::builtin::{obj, parse};
use super::{Tool, ToolCx, ToolOutput};

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(EdgarLookup),
        Arc::new(EdgarFilings),
        Arc::new(EdgarFetchFiling),
        Arc::new(EdgarXbrlFacts),
    ]
}

fn client<'a>(cx: &'a ToolCx<'_>) -> Result<&'a reqwest::Client> {
    cx.config.sec_http.as_ref().ok_or_else(|| {
        anyhow!("EDGAR access is not configured: set CADRE_SEC_USER_AGENT to a name and contact address")
    })
}

async fn get_json(cx: &ToolCx<'_>, url: &str) -> Result<Value> {
    let resp = client(cx)?.get(url).send().await?;
    if !resp.status().is_success() {
        bail!("SEC returned HTTP {} for {url}", resp.status());
    }
    Ok(resp.json().await?)
}

pub fn cik10(cik: &str) -> String {
    format!("{:0>10}", cik.trim().trim_start_matches("CIK"))
}

static TICKERS: tokio::sync::OnceCell<HashMap<String, (String, String)>> =
    tokio::sync::OnceCell::const_new();

/// Ticker -> (CIK, company name), from the SEC's ticker file (cached per process).
async fn ticker_map(cx: &ToolCx<'_>) -> Result<&'static HashMap<String, (String, String)>> {
    TICKERS
        .get_or_try_init(|| async {
            let v = get_json(cx, "https://www.sec.gov/files/company_tickers.json").await?;
            Ok::<_, anyhow::Error>(parse_ticker_file(&v))
        })
        .await
}

pub fn parse_ticker_file(v: &Value) -> HashMap<String, (String, String)> {
    let mut m = HashMap::new();
    if let Some(o) = v.as_object() {
        for row in o.values() {
            if let (Some(t), Some(c), Some(n)) = (
                row["ticker"].as_str(),
                row["cik_str"].as_u64(),
                row["title"].as_str(),
            ) {
                m.insert(t.to_uppercase(), (c.to_string(), n.to_string()));
            }
        }
    }
    m
}

/// Resolve a company reference to (CIK, name, entity id), creating or updating
/// the entity with its ticker and CIK.
async fn company(cx: &ToolCx<'_>, reference: &str) -> Result<(String, String, uuid::Uuid)> {
    let r = reference.trim().trim_start_matches('$');
    if let Some(e) = cx.store.resolve_entity(r).await? {
        if let Some(cik) = &e.cik {
            return Ok((cik.clone(), e.name.clone(), e.id));
        }
    }
    let (cik, name, ticker) = if r.chars().all(|c| c.is_ascii_digit()) {
        (r.trim_start_matches('0').to_string(), r.to_string(), None)
    } else {
        let map = ticker_map(cx).await?;
        let (c, n) = map
            .get(&r.to_uppercase())
            .ok_or_else(|| anyhow!("{r} is not a ticker in the SEC's list; pass a CIK instead"))?;
        (c.clone(), n.clone(), Some(r.to_uppercase()))
    };
    let e = cx
        .store
        .upsert_entity(
            &NewEntity {
                kind: "issuer".into(),
                name: name.clone(),
                ticker,
                cik: Some(cik.clone()),
                ..Default::default()
            },
            &cx.agent.actor(),
        )
        .await?;
    Ok((cik, e.name, e.id))
}

#[derive(Deserialize)]
struct CompanyIn {
    company: String,
}

tool!(egress EdgarLookup, "edgar_lookup",
    "Resolve a ticker or CIK with the SEC and record the company as an entity (with ticker and CIK).",
    obj(json!({"company": {"type": "string", "description": "ticker (NVDA) or CIK"}}), &["company"]),
    |cx, input| {
        let i: CompanyIn = parse(input)?;
        let (cik, name, id) = company(cx, &i.company).await?;
        Ok(ToolOutput::ok(format!("{name}: CIK {cik}, entity {id}")).with_label(Classification::Public))
    }
);

#[derive(Debug, Clone, PartialEq)]
pub struct Filing {
    pub form: String,
    pub filed: String,
    pub report_date: String,
    pub accession: String,
    pub url: String,
}

pub fn parse_submissions(v: &Value, cik: &str, forms: &[String], limit: usize) -> Vec<Filing> {
    let r = &v["filings"]["recent"];
    let col = |k: &str| -> Vec<String> {
        r[k].as_array()
            .map(|a| {
                a.iter()
                    .map(|x| x.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default()
    };
    let (form, filed, report, accn, doc) = (
        col("form"),
        col("filingDate"),
        col("reportDate"),
        col("accessionNumber"),
        col("primaryDocument"),
    );
    let mut out = vec![];
    for (i, kind) in form.iter().enumerate() {
        if !forms.is_empty() && !forms.iter().any(|f| f.eq_ignore_ascii_case(kind)) {
            continue;
        }
        let a = accn.get(i).cloned().unwrap_or_default();
        out.push(Filing {
            form: kind.clone(),
            filed: filed.get(i).cloned().unwrap_or_default(),
            report_date: report.get(i).cloned().unwrap_or_default(),
            url: format!(
                "https://www.sec.gov/Archives/edgar/data/{}/{}/{}",
                cik.trim_start_matches('0'),
                a.replace('-', ""),
                doc.get(i).cloned().unwrap_or_default()
            ),
            accession: a,
        });
        if out.len() >= limit {
            break;
        }
    }
    out
}

#[derive(Deserialize)]
struct FilingsIn {
    company: String,
    #[serde(default)]
    forms: Vec<String>,
    #[serde(default)]
    limit: Option<usize>,
}

tool!(egress EdgarFilings, "edgar_filings",
    "List a company's recent SEC filings (optionally only some forms: 10-K, 10-Q, 8-K, DEF 14A, S-1, 13F-HR ...) with document URLs for edgar_fetch_filing.",
    obj(json!({
        "company": {"type": "string"},
        "forms": {"type": "array", "items": {"type": "string"}},
        "limit": {"type": "integer", "minimum": 1, "maximum": 100}
    }), &["company"]),
    |cx, input| {
        let i: FilingsIn = parse(input)?;
        let (cik, name, _) = company(cx, &i.company).await?;
        let v = get_json(cx, &format!("https://data.sec.gov/submissions/CIK{}.json", cik10(&cik))).await?;
        let filings = parse_submissions(&v, &cik, &i.forms, i.limit.unwrap_or(20).min(100));
        if filings.is_empty() {
            return Ok(ToolOutput::ok(format!("No matching filings for {name}.")));
        }
        let lines: Vec<String> = filings.iter().map(|f| format!(
            "- {} filed {} (period {}) {}", f.form, f.filed, if f.report_date.is_empty() { "-" } else { &f.report_date }, f.url
        )).collect();
        Ok(ToolOutput::ok(format!("{name} (CIK {cik})\n{}", lines.join("\n"))).with_label(Classification::Public))
    }
);

/// Readable text from filing HTML: scripts, styles and tags removed, block
/// elements turned into line breaks, entities decoded, whitespace collapsed.
pub fn html_to_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len() / 3);
    let bytes = html.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let rest = &lower[i..];
            for skip in ["<script", "<style", "<head"] {
                if rest.starts_with(skip) {
                    let close = format!("</{}", &skip[1..]);
                    if let Some(end) = rest.find(&close) {
                        i += end;
                    }
                }
            }
            let end = lower[i..]
                .find('>')
                .map(|e| i + e + 1)
                .unwrap_or(bytes.len());
            let tag = &lower[i..end];
            let block = [
                "<br", "<p", "</p", "<div", "</div", "<tr", "</tr", "<li", "<h1", "<h2", "<h3",
                "<h4", "</h", "<table", "</table",
            ]
            .iter()
            .any(|b| tag.starts_with(b));
            if tag.starts_with("<td") || tag.starts_with("<th") {
                out.push_str(" | ");
            } else {
                out.push(if block { '\n' } else { ' ' });
            }
            i = end;
        } else {
            let next = html[i..].find('<').map(|n| i + n).unwrap_or(html.len());
            out.push_str(&decode_entities(&html[i..next]));
            i = next;
        }
    }
    let mut cleaned = String::with_capacity(out.len());
    for line in out.lines() {
        let l = line.split_whitespace().collect::<Vec<_>>().join(" ");
        let l = l.trim_matches(|c: char| c == '|' || c.is_whitespace());
        if !l.is_empty() {
            cleaned.push_str(l);
            cleaned.push('\n');
        }
    }
    cleaned
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find('&') {
        out.push_str(&rest[..a]);
        let after = &rest[a..];
        let Some(semi) = after[..after.len().min(12)].find(';') else {
            out.push('&');
            rest = &after[1..];
            continue;
        };
        let ent = &after[1..semi];
        let decoded = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "rsquo" | "lsquo" => Some('\''),
            "rdquo" | "ldquo" => Some('"'),
            "mdash" | "ndash" => Some('-'),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(if c == '\u{a0}' { ' ' } else { c });
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(Deserialize)]
struct FetchFilingIn {
    url: String,
    #[serde(default)]
    company: Option<String>,
    #[serde(default)]
    filed: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    form: Option<String>,
}

tool!(egress EdgarFetchFiling, "edgar_fetch_filing",
    "Download a filing document from sec.gov (a URL from edgar_filings), store its text as a firm-wide source, and return the source id and opening text. Then use search_sources/read_source and quote it in claims.",
    obj(json!({
        "url": {"type": "string"},
        "company": {"type": "string"},
        "filed": {"type": "string", "description": "filing date YYYY-MM-DD"},
        "title": {"type": "string"},
        "form": {"type": "string", "description": "the filing's form (10-K, 10-Q, 8-K ...); enables automatic redlining against the previous filing of that form"}
    }), &["url"]),
    |cx, input| {
        let i: FetchFilingIn = parse(input)?;
        let parsed = url::Url::parse(&i.url).map_err(|e| anyhow!("invalid URL: {e}"))?;
        if parsed.scheme() != "https" || parsed.host_str() != Some("www.sec.gov") || !parsed.path().starts_with("/Archives/edgar/") {
            bail!("edgar_fetch_filing only fetches https://www.sec.gov/Archives/edgar/ documents");
        }
        let resp = client(cx)?.get(i.url.as_str()).send().await?;
        if !resp.status().is_success() {
            bail!("SEC returned HTTP {}", resp.status());
        }
        let raw = resp.text().await?;
        let doc = if raw.trim_start().starts_with('<') {
            crate::ingest::RawDoc::Html(raw)
        } else {
            crate::ingest::RawDoc::LayoutText(raw)
        };
        let entity_id = match &i.company {
            Some(c) => Some(company(cx, c).await?.2),
            None => None,
        };
        let published = match i.filed.as_deref() {
            Some(d) => NaiveDate::parse_from_str(d, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0)).map(|t| t.and_utc()),
            None => None,
        };
        let title = match (&i.title, &i.form) {
            (Some(t), _) => t.clone(),
            (None, Some(f)) => format!("{f} {}", i.filed.clone().unwrap_or_default()).trim().to_string(),
            (None, None) => parsed.path().rsplit('/').next().unwrap_or("filing").to_string(),
        };
        let (id, new, parsed_doc) = crate::ingest::store_document(cx.store, cx.config.embedder.as_ref(), NewSource {
            project_id: None,
            kind: "filing".into(),
            title: title.clone(),
            url: Some(i.url.clone()),
            publisher: Some("SEC EDGAR".into()),
            entity_id,
            published_at: published,
            content: String::new(),
            classification: Classification::Public,
            tainted: !cx.config.edgar_trusted,
            license: Some("public".into()),
            added_by: cx.agent.actor(),
        }, &doc).await?;
        let text = parsed_doc.text;
        // A new periodic filing is redlined against the previous one of the same form.
        let mut redline_note = String::new();
        if new && i.form.is_some() {
            if let Ok(Some(prev)) = cx.store.previous_filing(id).await {
                if let Ok((rid, signal, r)) = cx.store.redline_sources(prev, id, 0.35, &cx.agent.actor()).await {
                    redline_note = format!(
                        "\nRedlined against the previous {} (redline {rid}): material sections {}{}.\n",
                        i.form.as_deref().unwrap_or("filing"),
                        if r.material.is_empty() { "none".to_string() } else { r.material.join(", ") },
                        signal.map(|s| format!(", signal {s} raised")).unwrap_or_default()
                    );
                }
            }
        }
        let head: String = text.chars().take(3000).collect();
        let mut out = ToolOutput::ok(format!(
            "{} source {id}: {title} ({} characters, {} pages, {} tables).{redline_note}\n\n{head}",
            if new { "Stored" } else { "Already stored as" }, text.chars().count(), parsed_doc.pages,
            parsed_doc.segments.iter().filter_map(|s| s.cell.map(|c| c.table)).max().unwrap_or(0)
        )).with_label(Classification::Public);
        if !cx.config.edgar_trusted {
            out = out.untrusted(i.url);
        }
        Ok(out)
    }
);

/// One XBRL fact, mapped to a cadre metric.
#[derive(Debug, Clone, PartialEq)]
pub struct XbrlPoint {
    pub concept: String,
    pub metric: String,
    pub unit: String,
    pub value: f64,
    pub period_end: NaiveDate,
    pub period: String,
    pub form: String,
    pub filed: NaiveDate,
    pub accession: String,
}

/// cadre's metric name for a us-gaap concept.
pub fn metric_name(concept: &str) -> String {
    match concept {
        "Revenues" | "RevenueFromContractWithCustomerExcludingAssessedTax" | "SalesRevenueNet" => {
            "revenue".into()
        }
        "CostOfRevenue" | "CostOfGoodsAndServicesSold" => "cost_of_revenue".into(),
        "GrossProfit" => "gross_profit".into(),
        "OperatingIncomeLoss" => "operating_income".into(),
        "NetIncomeLoss" => "net_income".into(),
        "EarningsPerShareDiluted" => "eps_diluted".into(),
        "EarningsPerShareBasic" => "eps_basic".into(),
        "ResearchAndDevelopmentExpense" => "rnd_expense".into(),
        "PaymentsToAcquirePropertyPlantAndEquipment" => "capex".into(),
        "NetCashProvidedByUsedInOperatingActivities" => "operating_cash_flow".into(),
        "CashAndCashEquivalentsAtCarryingValue" => "cash".into(),
        "InventoryNet" => "inventory".into(),
        "LongTermDebt" | "LongTermDebtNoncurrent" => "long_term_debt".into(),
        "StockholdersEquity" => "equity".into(),
        "Assets" => "total_assets".into(),
        "PropertyPlantAndEquipmentNet" => "ppe_net".into(),
        "WeightedAverageNumberOfDilutedSharesOutstanding" => "diluted_shares".into(),
        other => {
            let mut s = String::new();
            for (i, c) in other.chars().enumerate() {
                if c.is_uppercase() && i > 0 {
                    s.push('_');
                }
                s.extend(c.to_lowercase());
            }
            s
        }
    }
}

/// Pull facts for some concepts out of a companyfacts document. Duration facts
/// are kept only when they cover a quarter (metric name as is) or a fiscal year
/// (metric name + `_annual`); year-to-date cumulative values are dropped so a
/// series never mixes period lengths. Instant (balance-sheet) facts are kept.
pub fn parse_companyfacts(v: &Value, concepts: &[String], forms: &[String]) -> Vec<XbrlPoint> {
    let mut out = vec![];
    let date = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
    for taxonomy in ["us-gaap", "dei", "ifrs-full"] {
        let Some(facts) = v["facts"][taxonomy].as_object() else {
            continue;
        };
        for (concept, body) in facts {
            if !concepts.is_empty() && !concepts.iter().any(|c| c == concept) {
                continue;
            }
            let Some(units) = body["units"].as_object() else {
                continue;
            };
            for (unit, rows) in units {
                for r in rows.as_array().into_iter().flatten() {
                    let form = r["form"].as_str().unwrap_or("");
                    if !forms.is_empty() && !forms.iter().any(|f| f.eq_ignore_ascii_case(form)) {
                        continue;
                    }
                    let (Some(end), Some(filed), Some(val)) = (
                        r["end"].as_str().and_then(date),
                        r["filed"].as_str().and_then(date),
                        r["val"].as_f64(),
                    ) else {
                        continue;
                    };
                    let base = metric_name(concept);
                    let fy = r["fy"].as_i64().map(|y| y.to_string()).unwrap_or_default();
                    let fp = r["fp"].as_str().unwrap_or("");
                    let (metric, period) = match r["start"].as_str().and_then(date) {
                        None => (base, format!("{fp} FY{fy}").trim().to_string()),
                        Some(start) => {
                            let days = (end - start).num_days();
                            if (80..=100).contains(&days) {
                                (base, format!("quarter ending {end}"))
                            } else if (350..=380).contains(&days) {
                                (
                                    format!("{base}_annual"),
                                    format!("fiscal year ending {end}"),
                                )
                            } else {
                                continue;
                            }
                        }
                    };
                    out.push(XbrlPoint {
                        concept: concept.clone(),
                        metric,
                        unit: unit.clone(),
                        value: val,
                        period_end: end,
                        period,
                        form: form.to_string(),
                        filed,
                        accession: r["accn"].as_str().unwrap_or("").to_string(),
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| (&a.metric, a.period_end, a.filed).cmp(&(&b.metric, b.period_end, b.filed)));
    out.dedup_by(|a, b| {
        a.metric == b.metric
            && a.period_end == b.period_end
            && a.value == b.value
            && a.filed == b.filed
    });
    out
}

pub const DEFAULT_CONCEPTS: &[&str] = &[
    "Revenues",
    "RevenueFromContractWithCustomerExcludingAssessedTax",
    "GrossProfit",
    "OperatingIncomeLoss",
    "NetIncomeLoss",
    "EarningsPerShareDiluted",
    "ResearchAndDevelopmentExpense",
    "PaymentsToAcquirePropertyPlantAndEquipment",
    "InventoryNet",
    "CashAndCashEquivalentsAtCarryingValue",
];

#[derive(Deserialize)]
struct FactsIn {
    company: String,
    #[serde(default)]
    concepts: Vec<String>,
    #[serde(default)]
    forms: Vec<String>,
    #[serde(default)]
    show: Option<usize>,
}

tool!(egress EdgarXbrlFacts, "edgar_xbrl_facts",
    "Load a company's XBRL financial facts from the SEC into the metric store (point-in-time: each value is dated by its filing, restatements included) and store them as a citable source. concepts are us-gaap names (default: revenue, gross profit, operating and net income, diluted EPS, R&D, capex, inventory, cash). Quarterly values keep the metric name (revenue); annual ones get _annual.",
    obj(json!({
        "company": {"type": "string"},
        "concepts": {"type": "array", "items": {"type": "string"}},
        "forms": {"type": "array", "items": {"type": "string"}, "description": "default 10-K and 10-Q"},
        "show": {"type": "integer", "description": "latest values to show per metric (default 6)"}
    }), &["company"]),
    |cx, input| {
        let i: FactsIn = parse(input)?;
        let (cik, name, entity_id) = company(cx, &i.company).await?;
        let v = get_json(cx, &format!("https://data.sec.gov/api/xbrl/companyfacts/CIK{}.json", cik10(&cik))).await?;
        let concepts: Vec<String> = if i.concepts.is_empty() { DEFAULT_CONCEPTS.iter().map(|s| s.to_string()).collect() } else { i.concepts };
        let forms: Vec<String> = if i.forms.is_empty() { vec!["10-K".into(), "10-Q".into(), "20-F".into(), "40-F".into()] } else { i.forms };
        let points = parse_companyfacts(&v, &concepts, &forms);
        if points.is_empty() {
            return Ok(ToolOutput::ok(format!("No XBRL facts for {name} with those concepts and forms.")));
        }
        // A citable text rendering: one line per fact.
        let mut lines = vec![format!("XBRL financial facts for {name} (CIK {cik}) from SEC companyfacts.")];
        for p in &points {
            lines.push(format!("{} {} {}: {} {} (form {} filed {} accession {})",
                name, p.metric, p.period, p.value, p.unit, p.form, p.filed, p.accession));
        }
        let content = lines.join("\n");
        let (source_id, _) = cx.store.add_source(&NewSource {
            project_id: None,
            kind: "xbrl".into(),
            title: format!("{name} XBRL facts"),
            url: Some(format!("https://data.sec.gov/api/xbrl/companyfacts/CIK{}.json", cik10(&cik))),
            publisher: Some("SEC EDGAR".into()),
            entity_id: Some(entity_id),
            published_at: points.iter().map(|p| p.filed).max().and_then(|d| d.and_hms_opt(0, 0, 0)).map(|t| t.and_utc()),
            content,
            classification: Classification::Public,
            tainted: false,
            license: Some("public".into()),
            added_by: cx.agent.actor(),
        }).await?;
        let mut added = 0;
        for p in &points {
            let filed = Utc.from_utc_datetime(&p.filed.and_hms_opt(0, 0, 0).unwrap_or_default());
            if cx.store.add_metric_point(&NewMetricPoint {
                entity_id: Some(entity_id),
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
            }).await? {
                added += 1;
            }
        }
        let show = i.show.unwrap_or(6);
        let mut by_metric: std::collections::BTreeMap<&str, Vec<&XbrlPoint>> = Default::default();
        for p in &points {
            by_metric.entry(&p.metric).or_default().push(p);
        }
        let mut s = format!("{name}: {} facts ({added} new) stored in the metric store; citable source {source_id}.\n", points.len());
        for (m, ps) in by_metric {
            s.push_str(&format!("{m}:\n"));
            for p in ps.iter().rev().take(show) {
                s.push_str(&format!("  {} {} {} (filed {})\n", p.period_end, p.value, p.unit, p.filed));
            }
        }
        Ok(ToolOutput::ok(s).with_label(Classification::Public))
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_becomes_readable_text() {
        let html = "<html><head><title>x</title><style>p{}</style></head><body><p>Revenue was&nbsp;$35,082&#160;million</p><table><tr><td>Q3</td><td>1,234</td></tr></table><script>evil()</script>AT&amp;T</body></html>";
        let t = html_to_text(html);
        assert!(t.contains("Revenue was $35,082 million"), "{t}");
        assert!(t.contains("Q3 | 1,234"), "{t}");
        assert!(t.contains("AT&T"));
        assert!(!t.contains("evil"));
        assert!(!t.contains("p{}"));
    }

    #[test]
    fn submissions_are_parsed_into_document_urls() {
        let v = json!({"filings": {"recent": {
            "form": ["8-K", "10-Q"], "filingDate": ["2025-05-01", "2025-05-28"],
            "reportDate": ["", "2025-04-27"], "accessionNumber": ["0001-25-1", "0001045810-25-000116"],
            "primaryDocument": ["a.htm", "nvda-20250427.htm"]}}});
        let f = parse_submissions(&v, "0001045810", &["10-Q".into()], 10);
        assert_eq!(f.len(), 1);
        assert_eq!(
            f[0].url,
            "https://www.sec.gov/Archives/edgar/data/1045810/000104581025000116/nvda-20250427.htm"
        );
    }

    #[test]
    fn companyfacts_keep_quarters_years_and_instants_but_not_ytd() {
        let v = json!({"facts": {"us-gaap": {
            "Revenues": {"units": {"USD": [
                {"start": "2025-01-27", "end": "2025-04-27", "val": 44062000000.0, "form": "10-Q", "filed": "2025-05-28", "fy": 2026, "fp": "Q1", "accn": "a"},
                {"start": "2024-01-29", "end": "2025-01-26", "val": 130497000000.0, "form": "10-K", "filed": "2025-02-26", "fy": 2025, "fp": "FY", "accn": "b"},
                {"start": "2024-01-29", "end": "2024-07-28", "val": 56084000000.0, "form": "10-Q", "filed": "2024-08-28", "fy": 2025, "fp": "Q2", "accn": "c"},
                {"start": "2025-01-27", "end": "2025-04-27", "val": 44062000000.0, "form": "8-K", "filed": "2025-05-28", "fy": 2026, "fp": "Q1", "accn": "d"}
            ]}},
            "InventoryNet": {"units": {"USD": [
                {"end": "2025-04-27", "val": 11333000000.0, "form": "10-Q", "filed": "2025-05-28", "fy": 2026, "fp": "Q1", "accn": "a"}
            ]}}
        }}});
        let pts = parse_companyfacts(
            &v,
            &["Revenues".into(), "InventoryNet".into()],
            &["10-K".into(), "10-Q".into()],
        );
        let metrics: Vec<&str> = pts.iter().map(|p| p.metric.as_str()).collect();
        assert_eq!(pts.len(), 3, "{metrics:?}");
        assert!(metrics.contains(&"revenue"));
        assert!(metrics.contains(&"revenue_annual"));
        assert!(metrics.contains(&"inventory"));
        assert_eq!(metric_name("SomeNewConcept"), "some_new_concept");
        assert_eq!(cik10("1045810"), "0001045810");
    }

    #[test]
    fn ticker_file_parses() {
        let v = json!({"0": {"cik_str": 1045810, "ticker": "NVDA", "title": "NVIDIA CORP"}});
        assert_eq!(parse_ticker_file(&v)["NVDA"].0, "1045810");
    }
}
