//! Always-on data pollers that turn outside events into signals.
//!
//! - **EDGAR**: for every tracked entity with a CIK (held, under a live
//!   thesis, named by a trigger, or `attrs.track = true`) fetch its submissions
//!   index and raise a `filing` signal for each new 8-K, 10-Q, 10-K,
//!   SC 13D/13G and Form 4 (Form 4 also as `insider_trade`). The first sight
//!   of an entity records its history without signalling, so turning a poller
//!   on never floods the board. With `CADRE_EDGAR_AUTOFETCH=1`, new 10-Q/10-K
//!   documents are downloaded, parsed with layout and redlined against the
//!   previous filing of the same form (which raises `filing_redline`).
//! - **Prices**: `CADRE_PRICE_FEED_URL` returns `[{"ticker", "price",
//!   "volume"?, "as_of"?}]` (or `{"TICKER": {...}}`). Each print is stored as
//!   `close_price` / `volume` metric points; a move of at least
//!   `CADRE_PRICE_MOVE_PCT` (default 5) since the last print raises
//!   `price_move`, and volume at least 3x the trailing mean raises
//!   `volume_spike`.
//!
//! Requests are spaced to stay under the SEC's 10 requests per second.

use std::time::Duration;

use anyhow::{anyhow, Result};
use cadre_core::embed::Embedder;
use cadre_core::Classification;
use cadre_gateway::tools::edgar::{cik10, parse_submissions};
use cadre_store::{NewMetricPoint, NewSource, Store};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{json, Value};

pub const WATCHED_FORMS: &[&str] = &[
    "8-K", "10-Q", "10-K", "SC 13D", "SC 13G", "SC 13D/A", "SC 13G/A", "4", "6-K", "20-F",
];

#[derive(Clone)]
pub struct Pollers {
    pub sec: Option<reqwest::Client>,
    pub sec_data_base: String,
    pub sec_archive_base: String,
    pub autofetch: bool,
    pub price_feed: Option<String>,
    pub price_move_pct: f64,
    pub http: reqwest::Client,
    pub every: Duration,
    /// Prime-broker drop directory reconciled against `pb_book` each poll.
    pub pb_drop: Option<std::path::PathBuf>,
    pub pb_book: String,
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct PollReport {
    pub entities: usize,
    pub new_filings: usize,
    pub signals: usize,
    pub fetched: usize,
    pub prices: usize,
    pub price_signals: usize,
    pub recon_breaks: Option<usize>,
    pub errors: Vec<String>,
}

impl Pollers {
    pub fn from_env() -> Option<Self> {
        let sec = std::env::var("CADRE_SEC_USER_AGENT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .and_then(|ua| {
                reqwest::Client::builder()
                    .user_agent(ua)
                    .timeout(Duration::from_secs(30))
                    .build()
                    .ok()
            });
        let price_feed = std::env::var("CADRE_PRICE_FEED_URL")
            .ok()
            .filter(|s| !s.is_empty());
        let pb_drop = std::env::var("CADRE_PB_DROP_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from);
        if sec.is_none() && price_feed.is_none() && pb_drop.is_none() {
            return None;
        }
        Some(Pollers {
            sec,
            sec_data_base: std::env::var("CADRE_SEC_DATA_BASE")
                .unwrap_or_else(|_| "https://data.sec.gov".into()),
            sec_archive_base: std::env::var("CADRE_SEC_ARCHIVE_BASE")
                .unwrap_or_else(|_| "https://www.sec.gov".into()),
            autofetch: std::env::var("CADRE_EDGAR_AUTOFETCH")
                .map(|v| v == "1")
                .unwrap_or(false),
            price_feed,
            price_move_pct: std::env::var("CADRE_PRICE_MOVE_PCT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(5.0),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
                .expect("http client"),
            every: Duration::from_secs(
                std::env::var("CADRE_POLL_SECS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(60),
            ),
            pb_drop,
            pb_book: std::env::var("CADRE_PB_BOOK").unwrap_or_else(|_| "main".into()),
        })
    }

    pub async fn run_once(&self, store: &Store, embedder: &dyn Embedder) -> PollReport {
        let mut r = PollReport::default();
        if self.sec.is_some() {
            let res = self.poll_edgar(store, embedder, &mut r).await;
            let _ = store
                .poller_record(
                    "edgar",
                    res.as_ref().err().map(|e| e.to_string()).as_deref(),
                    &json!(r),
                )
                .await;
            if let Err(e) = res {
                r.errors.push(format!("edgar: {e}"));
            }
        }
        if let Some(dir) = &self.pb_drop {
            match crate::recon::reconcile_drop(store, dir, &self.pb_book, None).await {
                Ok(Some((_, n))) => r.recon_breaks = Some(n),
                Ok(None) => {}
                Err(e) => r.errors.push(format!("pb recon: {e}")),
            }
        }
        if self.price_feed.is_some() {
            let res = self.poll_prices(store, &mut r).await;
            let _ = store
                .poller_record(
                    "prices",
                    res.as_ref().err().map(|e| e.to_string()).as_deref(),
                    &json!(r),
                )
                .await;
            if let Err(e) = res {
                r.errors.push(format!("prices: {e}"));
            }
        }
        r
    }

    async fn poll_edgar(
        &self,
        store: &Store,
        embedder: &dyn Embedder,
        r: &mut PollReport,
    ) -> Result<()> {
        let client = self.sec.as_ref().ok_or_else(|| anyhow!("no SEC client"))?;
        let forms: Vec<String> = WATCHED_FORMS.iter().map(|s| s.to_string()).collect();
        for (entity_id, cik, ticker) in store.tracked_ciks().await? {
            r.entities += 1;
            let url = format!("{}/submissions/CIK{}.json", self.sec_data_base, cik10(&cik));
            let resp = client.get(&url).send().await;
            tokio::time::sleep(Duration::from_millis(120)).await;
            let v: Value = match resp {
                Ok(x) if x.status().is_success() => x.json().await?,
                Ok(x) => {
                    r.errors.push(format!("{cik}: HTTP {}", x.status()));
                    continue;
                }
                Err(e) => {
                    r.errors.push(format!("{cik}: {e}"));
                    continue;
                }
            };
            let mut filings = parse_submissions(&v, &cik, &forms, 40);
            for f in &mut filings {
                f.url = f.url.replace("https://www.sec.gov", &self.sec_archive_base);
            }
            let prefix = format!("{}:", cik10(&cik));
            let baseline = !store.poller_has_seen_any("edgar", &prefix).await?;
            let keys: Vec<String> = filings
                .iter()
                .map(|f| format!("{prefix}{}", f.accession))
                .collect();
            let new = store.poller_mark_seen("edgar", &keys).await?;
            if baseline {
                continue;
            }
            // Oldest first so redlines chain in order.
            for f in filings
                .iter()
                .rev()
                .filter(|f| new.contains(&format!("{prefix}{}", f.accession)))
            {
                r.new_filings += 1;
                let payload = json!({"form": f.form, "accession": f.accession, "filed": f.filed, "report_date": f.report_date,
                                     "url": f.url, "cik": cik, "ticker": ticker});
                store
                    .ingest_signal("filing", Some(entity_id), &payload, "poller:edgar")
                    .await?;
                r.signals += 1;
                if f.form == "4" {
                    store
                        .ingest_signal("insider_trade", Some(entity_id), &payload, "poller:edgar")
                        .await?;
                    r.signals += 1;
                }
                if self.autofetch && (f.form == "10-Q" || f.form == "10-K") {
                    match self
                        .fetch_and_redline(store, embedder, client, entity_id, f)
                        .await
                    {
                        Ok(()) => r.fetched += 1,
                        Err(e) => r.errors.push(format!("{}: {e}", f.accession)),
                    }
                }
            }
        }
        Ok(())
    }

    async fn fetch_and_redline(
        &self,
        store: &Store,
        embedder: &dyn Embedder,
        client: &reqwest::Client,
        entity_id: uuid::Uuid,
        f: &cadre_gateway::tools::edgar::Filing,
    ) -> Result<()> {
        let resp = client.get(&f.url).send().await?;
        tokio::time::sleep(Duration::from_millis(120)).await;
        if !resp.status().is_success() {
            anyhow::bail!("HTTP {}", resp.status());
        }
        let body = resp.text().await?;
        let raw = if body.trim_start().starts_with('<') {
            cadre_gateway::ingest::RawDoc::Html(body)
        } else {
            cadre_gateway::ingest::RawDoc::LayoutText(body)
        };
        let published = NaiveDate::parse_from_str(&f.filed, "%Y-%m-%d")
            .ok()
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .map(|t| t.and_utc());
        let (id, new, _) = cadre_gateway::ingest::store_document(
            store,
            embedder,
            NewSource {
                project_id: None,
                kind: "filing".into(),
                title: format!("{} {}", f.form, f.filed),
                url: Some(f.url.clone()),
                publisher: Some("SEC EDGAR".into()),
                entity_id: Some(entity_id),
                published_at: published,
                content: String::new(),
                classification: Classification::Public,
                tainted: false,
                license: Some("public".into()),
                added_by: "poller:edgar".into(),
            },
            &raw,
        )
        .await?;
        if new {
            if let Some(prev) = store.previous_filing(id).await? {
                store
                    .redline_sources(prev, id, 0.35, "poller:edgar")
                    .await?;
            }
        }
        Ok(())
    }

    async fn poll_prices(&self, store: &Store, r: &mut PollReport) -> Result<()> {
        let url = self
            .price_feed
            .as_ref()
            .ok_or_else(|| anyhow!("no price feed"))?;
        let v: Value = self
            .http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let rows: Vec<Value> = match v {
            Value::Array(a) => a,
            Value::Object(o) => o
                .into_iter()
                .map(|(k, mut x)| {
                    if let Some(m) = x.as_object_mut() {
                        m.entry("ticker").or_insert(json!(k));
                    }
                    x
                })
                .collect(),
            _ => return Err(anyhow!("price feed must return an array or object")),
        };
        for row in rows {
            let Some(ticker) = row["ticker"].as_str() else {
                continue;
            };
            let Some(price) = row["price"].as_f64() else {
                continue;
            };
            let Some(entity) = store.resolve_entity(ticker).await? else {
                continue;
            };
            let as_of: DateTime<Utc> = row["as_of"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|t| t.with_timezone(&Utc))
                .unwrap_or_else(Utc::now);
            let key = format!("{}@{}", ticker.to_uppercase(), as_of.timestamp());
            if store.poller_mark_seen("prices", &[key]).await?.is_empty() {
                continue;
            }
            let prev = store
                .last_two_points(entity.id, "close_price")
                .await?
                .first()
                .cloned();
            let point = |metric: &str, value: f64| NewMetricPoint {
                entity_id: Some(entity.id),
                metric: metric.into(),
                period_end: as_of.date_naive(),
                period: Some("daily".into()),
                value,
                unit: Some(if metric == "volume" {
                    "shares".into()
                } else {
                    "USD".into()
                }),
                valid_at: as_of,
                known_at: None,
                claim_id: None,
                source_id: None,
                classification: Classification::Public,
                author: "poller:prices".into(),
            };
            store.add_metric_point(&point("close_price", price)).await?;
            r.prices += 1;
            if let Some((p0, _)) = prev {
                if p0 > 0.0 {
                    let mv = (price - p0) / p0 * 100.0;
                    if mv.abs() >= self.price_move_pct {
                        store
                            .ingest_signal("price_move", Some(entity.id), &json!({"ticker": ticker, "price": price, "previous": p0, "move_pct": (mv * 100.0).round() / 100.0}), "poller:prices")
                            .await?;
                        r.price_signals += 1;
                    }
                }
            }
            if let Some(vol) = row["volume"].as_f64() {
                store.add_metric_point(&point("volume", vol)).await?;
                if let Some(mean) = store.trailing_mean(entity.id, "volume", 20).await? {
                    if mean > 0.0 && vol >= 3.0 * mean {
                        store
                            .ingest_signal("volume_spike", Some(entity.id), &json!({"ticker": ticker, "volume": vol, "trailing_mean": mean, "ratio": vol / mean}), "poller:prices")
                            .await?;
                        r.price_signals += 1;
                    }
                }
            }
        }
        Ok(())
    }
}
