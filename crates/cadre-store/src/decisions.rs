//! Forecast ledger and calibration, the book of positions and stress
//! scenarios, and model routes.

use anyhow::{anyhow, bail, Result};
use cadre_core::forecast::{score_binary, score_numeric};
use cadre_core::risk::{BookSettings, Position, Scenario, Shocks};
use cadre_core::Classification;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewForecast {
    #[serde(skip)]
    pub project_id: Uuid,
    #[serde(skip)]
    pub task_id: Option<Uuid>,
    #[serde(skip)]
    pub author: String,
    #[serde(skip)]
    pub role: String,
    #[serde(skip)]
    pub model: String,
    pub question: String,
    #[serde(skip)]
    pub entity_id: Option<Uuid>,
    pub metric: String,
    pub period_end: NaiveDate,
    #[serde(default)]
    pub point: Option<f64>,
    #[serde(default)]
    pub p10: Option<f64>,
    #[serde(default)]
    pub p90: Option<f64>,
    #[serde(default)]
    pub op: Option<String>,
    #[serde(default)]
    pub threshold: Option<f64>,
    #[serde(default)]
    pub probability: Option<f64>,
    #[serde(default)]
    pub rationale: String,
    #[serde(skip)]
    pub classification: Classification,
}

#[derive(Debug, Clone, Serialize)]
pub struct Forecast {
    pub id: Uuid,
    pub project_id: Uuid,
    pub task_id: Option<Uuid>,
    pub author: String,
    pub role: String,
    pub model: String,
    pub question: String,
    pub entity_id: Option<Uuid>,
    pub metric: String,
    pub period_end: NaiveDate,
    pub kind: String,
    pub point: Option<f64>,
    pub p10: Option<f64>,
    pub p90: Option<f64>,
    pub op: Option<String>,
    pub threshold: Option<f64>,
    pub probability: Option<f64>,
    pub rationale: String,
    pub status: String,
    pub actual: Option<f64>,
    pub outcome: Option<bool>,
    pub brier: Option<f64>,
    pub log_score: Option<f64>,
    pub abs_pct_error: Option<f64>,
    pub in_interval: Option<bool>,
    pub created_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
}

fn forecast(r: &PgRow) -> Result<Forecast> {
    Ok(Forecast {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        task_id: r.try_get("task_id")?,
        author: r.try_get("author")?,
        role: r.try_get("role")?,
        model: r.try_get("model")?,
        question: r.try_get("question")?,
        entity_id: r.try_get("entity_id")?,
        metric: r.try_get("metric")?,
        period_end: r.try_get("period_end")?,
        kind: r.try_get("kind")?,
        point: r.try_get("point")?,
        p10: r.try_get("p10")?,
        p90: r.try_get("p90")?,
        op: r.try_get("op")?,
        threshold: r.try_get("threshold")?,
        probability: r.try_get("probability")?,
        rationale: r.try_get("rationale")?,
        status: r.try_get("status")?,
        actual: r.try_get("actual")?,
        outcome: r.try_get("outcome")?,
        brier: r.try_get("brier")?,
        log_score: r.try_get("log_score")?,
        abs_pct_error: r.try_get("abs_pct_error")?,
        in_interval: r.try_get("in_interval")?,
        created_at: r.try_get("created_at")?,
        resolved_at: r.try_get("resolved_at")?,
    })
}

/// Calibration for one (role, model) pair over resolved forecasts.
#[derive(Debug, Clone, Serialize)]
pub struct Calibration {
    pub role: String,
    pub model: String,
    pub resolved: i64,
    pub binary: i64,
    pub mean_brier: Option<f64>,
    pub mean_log_score: Option<f64>,
    pub numeric: i64,
    pub median_abs_pct_error: Option<f64>,
    /// Share of realized values inside the stated 80% interval (well
    /// calibrated: about 0.8; much lower means overconfident).
    pub interval_coverage: Option<f64>,
    /// Reliability buckets for binary forecasts: (stated probability bucket,
    /// count, observed frequency).
    pub reliability: Vec<(f64, i64, f64)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Book {
    pub name: String,
    pub nav: f64,
    pub settings: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PositionIn {
    #[serde(default)]
    pub entity: Option<String>,
    #[serde(flatten)]
    pub position: Position,
}

impl Store {
    // ----- forecasts -----------------------------------------------------

    pub async fn make_forecast(&self, f: &NewForecast) -> Result<Forecast> {
        let kind = match (f.point, f.probability) {
            (Some(_), None) => {
                if let (Some(lo), Some(hi)) = (f.p10, f.p90) {
                    if lo > hi {
                        bail!("p10 must not exceed p90");
                    }
                }
                "numeric"
            }
            (None, Some(p)) => {
                if !(0.0..=1.0).contains(&p) {
                    bail!("probability must be between 0 and 1");
                }
                let (Some(op), Some(_)) = (f.op.as_deref(), f.threshold) else {
                    bail!("a binary forecast needs op and threshold (the condition whose probability you give)");
                };
                if cadre_core::forecast::holds(op, 0.0, 0.0).is_none() {
                    bail!("op must be <, <=, > or >=");
                }
                "binary"
            }
            _ => bail!("give either point (with p10/p90) for a numeric forecast or probability with op/threshold for a binary one"),
        };
        let r = sqlx::query(
            "INSERT INTO forecasts (id, project_id, task_id, author, role, model, question, entity_id, metric, period_end,
                                    kind, point, p10, p90, op, threshold, probability, rationale, classification)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(f.project_id)
        .bind(f.task_id)
        .bind(&f.author)
        .bind(&f.role)
        .bind(&f.model)
        .bind(&f.question)
        .bind(f.entity_id)
        .bind(&f.metric)
        .bind(f.period_end)
        .bind(kind)
        .bind(f.point)
        .bind(f.p10)
        .bind(f.p90)
        .bind(&f.op)
        .bind(f.threshold)
        .bind(f.probability)
        .bind(&f.rationale)
        .bind(f.classification.as_i16())
        .fetch_one(&self.pool)
        .await?;
        let fc = forecast(&r)?;
        self.log(
            NewEvent::new("forecast_made", f.author.clone())
                .project(f.project_id)
                .label(f.classification)
                .payload(json!({"forecast": fc.id, "question": fc.question, "kind": kind, "metric": fc.metric, "period_end": fc.period_end})),
        )
        .await?;
        Ok(fc)
    }

    pub async fn list_forecasts(
        &self,
        project_id: Uuid,
        status: Option<&str>,
        limit: i64,
    ) -> Result<Vec<Forecast>> {
        let rs = sqlx::query(
            "SELECT * FROM forecasts WHERE project_id = $1 AND ($2::text IS NULL OR status = $2)
             ORDER BY created_at DESC LIMIT $3",
        )
        .bind(project_id)
        .bind(status)
        .bind(if limit <= 0 { 200 } else { limit })
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(forecast).collect()
    }

    /// Score every open forecast whose period now has a value in the metric
    /// store. The value used is the first one published for that period, so a
    /// later restatement does not rewrite history.
    pub async fn resolve_forecasts(&self) -> Result<Vec<Forecast>> {
        let open = sqlx::query(
            "SELECT f.*, m.value AS actual_value FROM forecasts f
             JOIN LATERAL (
                SELECT value FROM metric_points m
                WHERE m.entity_id IS NOT DISTINCT FROM f.entity_id AND m.metric = f.metric AND m.period_end = f.period_end
                ORDER BY valid_at, known_at LIMIT 1) m ON true
             WHERE f.status = 'open'
             LIMIT 500",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = vec![];
        for r in &open {
            let f = forecast(r)?;
            let actual: f64 = r.try_get("actual_value")?;
            let score = match f.kind.as_str() {
                "binary" => match (f.probability, f.op.as_deref(), f.threshold) {
                    (Some(p), Some(op), Some(t)) => {
                        score_binary(p, op, t, actual).unwrap_or_default()
                    }
                    _ => continue,
                },
                _ => score_numeric(f.point.unwrap_or(f64::NAN), f.p10, f.p90, actual),
            };
            let row = sqlx::query(
                "UPDATE forecasts SET status = 'resolved', actual = $2, outcome = $3, brier = $4, log_score = $5,
                     abs_pct_error = $6, in_interval = $7, resolved_at = now()
                 WHERE id = $1 AND status = 'open' RETURNING *",
            )
            .bind(f.id)
            .bind(actual)
            .bind(score.outcome)
            .bind(score.brier)
            .bind(score.log_score)
            .bind(score.abs_pct_error)
            .bind(score.in_interval)
            .fetch_optional(&self.pool)
            .await?;
            if let Some(row) = row {
                let done = forecast(&row)?;
                self.log(
                    NewEvent::new("forecast_resolved", "orchestrator")
                        .project(done.project_id)
                        .payload(json!({"forecast": done.id, "question": done.question, "actual": actual,
                                        "brier": done.brier, "abs_pct_error": done.abs_pct_error, "in_interval": done.in_interval,
                                        "role": done.role, "model": done.model})),
                )
                .await?;
                out.push(done);
            }
        }
        Ok(out)
    }

    /// Calibration by role and model over resolved forecasts (optionally one project).
    pub async fn calibration(&self, project_id: Option<Uuid>) -> Result<Vec<Calibration>> {
        let rs = sqlx::query(
            "SELECT role, model, count(*) AS n,
                    count(*) FILTER (WHERE kind = 'binary') AS nb,
                    avg(brier) AS brier, avg(log_score) AS logs,
                    count(*) FILTER (WHERE kind = 'numeric') AS nn,
                    percentile_cont(0.5) WITHIN GROUP (ORDER BY abs_pct_error) AS mape,
                    avg(CASE WHEN in_interval THEN 1.0 WHEN NOT in_interval THEN 0.0 END)::float8 AS coverage
             FROM forecasts WHERE status = 'resolved' AND ($1::uuid IS NULL OR project_id = $1)
             GROUP BY role, model ORDER BY role, model",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        let mut out = vec![];
        for r in &rs {
            let role: String = r.try_get("role")?;
            let model: String = r.try_get("model")?;
            let buckets = sqlx::query(
                "SELECT round((floor(probability * 10) / 10)::numeric, 1)::float8 AS bucket, count(*) AS n,
                        avg(CASE WHEN outcome THEN 1.0 ELSE 0.0 END)::float8 AS freq
                 FROM forecasts WHERE status = 'resolved' AND kind = 'binary' AND role = $1 AND model = $2
                   AND ($3::uuid IS NULL OR project_id = $3)
                 GROUP BY 1 ORDER BY 1",
            )
            .bind(&role)
            .bind(&model)
            .bind(project_id)
            .fetch_all(&self.pool)
            .await?;
            out.push(Calibration {
                resolved: r.try_get("n")?,
                binary: r.try_get("nb")?,
                mean_brier: r.try_get("brier")?,
                mean_log_score: r.try_get("logs")?,
                numeric: r.try_get("nn")?,
                median_abs_pct_error: r.try_get("mape")?,
                interval_coverage: r.try_get("coverage")?,
                reliability: buckets
                    .iter()
                    .map(|b| Ok((b.try_get("bucket")?, b.try_get("n")?, b.try_get("freq")?)))
                    .collect::<Result<_>>()?,
                role,
                model,
            });
        }
        Ok(out)
    }

    // ----- model routes --------------------------------------------------

    pub async fn set_model_route(
        &self,
        role: &str,
        kind: &str,
        model: &str,
        reason: &str,
        by: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO model_routes (role, task_kind, model, reason, set_by) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (role, task_kind) DO UPDATE SET model = $3, reason = $4, set_by = $5, set_at = now()",
        )
        .bind(role)
        .bind(kind)
        .bind(model)
        .bind(reason)
        .bind(by)
        .execute(&self.pool)
        .await?;
        self.log(
            NewEvent::new("model_route_set", by)
                .payload(json!({"role": role, "kind": kind, "model": model, "reason": reason})),
        )
        .await?;
        Ok(())
    }

    pub async fn model_route(&self, role: &str, kind: &str) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT model FROM model_routes WHERE role = $1 AND task_kind = $2")
                .bind(role)
                .bind(kind)
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    pub async fn list_model_routes(&self) -> Result<Vec<Value>> {
        let rs = sqlx::query("SELECT * FROM model_routes ORDER BY role, task_kind")
            .fetch_all(&self.pool)
            .await?;
        rs.iter()
            .map(|r| {
                Ok(json!({
                    "role": r.try_get::<String, _>("role")?, "task_kind": r.try_get::<String, _>("task_kind")?,
                    "model": r.try_get::<String, _>("model")?, "reason": r.try_get::<String, _>("reason")?,
                    "set_by": r.try_get::<String, _>("set_by")?, "set_at": r.try_get::<DateTime<Utc>, _>("set_at")?,
                }))
            })
            .collect()
    }

    // ----- books, positions, scenarios ----------------------------------

    pub async fn upsert_book(
        &self,
        name: &str,
        nav: f64,
        settings: &Value,
        by: &str,
    ) -> Result<()> {
        if nav <= 0.0 {
            bail!("NAV must be positive");
        }
        let _: BookSettings = serde_json::from_value(if settings.is_null() {
            json!({})
        } else {
            settings.clone()
        })
        .map_err(|e| anyhow!("invalid book settings: {e}"))?;
        sqlx::query(
            "INSERT INTO books (name, nav, settings, updated_by) VALUES ($1, $2, $3, $4)
             ON CONFLICT (name) DO UPDATE SET nav = $2, settings = $3, updated_by = $4, updated_at = now()",
        )
        .bind(name)
        .bind(nav)
        .bind(if settings.is_null() { json!({}) } else { settings.clone() })
        .bind(by)
        .execute(&self.pool)
        .await?;
        self.log(
            NewEvent::new("book_updated", by)
                .label(Classification::Confidential)
                .payload(json!({"book": name, "nav": nav})),
        )
        .await?;
        Ok(())
    }

    pub async fn get_book(&self, name: &str) -> Result<(Book, BookSettings, Vec<Position>)> {
        let r = sqlx::query("SELECT * FROM books WHERE name = $1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("book {name} not found"))?;
        let book = Book {
            name: r.try_get("name")?,
            nav: r.try_get("nav")?,
            settings: r.try_get("settings")?,
        };
        let settings: BookSettings =
            serde_json::from_value(book.settings.clone()).unwrap_or_default();
        let rs = sqlx::query("SELECT * FROM positions WHERE book = $1 ORDER BY instrument")
            .bind(name)
            .fetch_all(&self.pool)
            .await?;
        let positions = rs
            .iter()
            .map(|r| {
                Ok(Position {
                    instrument: r.try_get("instrument")?,
                    quantity: r.try_get("quantity")?,
                    price: r.try_get("price")?,
                    multiplier: r.try_get("multiplier")?,
                    beta: r.try_get("beta")?,
                    adv: r.try_get("adv")?,
                    themes: r.try_get("themes")?,
                    option_type: r.try_get("option_type")?,
                    underlying_price: r.try_get("underlying_price")?,
                    delta: r.try_get("delta")?,
                    gamma: r.try_get("gamma")?,
                    vega: r.try_get("vega")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((book, settings, positions))
    }

    pub async fn list_books(&self) -> Result<Vec<Book>> {
        let rs = sqlx::query("SELECT * FROM books ORDER BY name")
            .fetch_all(&self.pool)
            .await?;
        rs.iter()
            .map(|r| {
                Ok(Book {
                    name: r.try_get("name")?,
                    nav: r.try_get("nav")?,
                    settings: r.try_get("settings")?,
                })
            })
            .collect()
    }

    /// Replace a book's positions in one transaction (a fresh load from the
    /// prime broker or OMS file).
    pub async fn replace_positions(
        &self,
        book: &str,
        positions: &[PositionIn],
        by: &str,
    ) -> Result<usize> {
        let mut resolved = vec![];
        for p in positions {
            let entity = match &p.entity {
                Some(r) => self.resolve_entity(r).await?.map(|e| e.id),
                None => self
                    .resolve_entity(&p.position.instrument)
                    .await
                    .ok()
                    .flatten()
                    .map(|e| e.id),
            };
            resolved.push(entity);
        }
        let mut tx = self.pool.begin().await?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM books WHERE name = $1)")
                .bind(book)
                .fetch_one(&mut *tx)
                .await?;
        if !exists {
            bail!("book {book} not found; create it with a NAV first");
        }
        sqlx::query("DELETE FROM positions WHERE book = $1")
            .bind(book)
            .execute(&mut *tx)
            .await?;
        for (p, entity) in positions.iter().zip(resolved) {
            let q = &p.position;
            sqlx::query(
                "INSERT INTO positions (id, book, instrument, entity_id, quantity, price, multiplier, beta, adv, themes,
                                        option_type, underlying_price, delta, gamma, vega, updated_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
            )
            .bind(Uuid::new_v4())
            .bind(book)
            .bind(&q.instrument)
            .bind(entity)
            .bind(q.quantity)
            .bind(q.price)
            .bind(q.multiplier)
            .bind(q.beta)
            .bind(q.adv)
            .bind(&q.themes)
            .bind(&q.option_type)
            .bind(q.underlying_price)
            .bind(q.delta)
            .bind(q.gamma)
            .bind(q.vega)
            .bind(by)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.log(
            NewEvent::new("positions_loaded", by)
                .label(Classification::Confidential)
                .payload(json!({"book": book, "positions": positions.len()})),
        )
        .await?;
        Ok(positions.len())
    }

    pub async fn upsert_scenario(
        &self,
        name: &str,
        description: &str,
        shocks: &Shocks,
        by: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO scenarios (id, name, description, shocks, created_by) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (name) DO UPDATE SET description = $3, shocks = $4",
        )
        .bind(Uuid::new_v4())
        .bind(name)
        .bind(description)
        .bind(json!(shocks))
        .bind(by)
        .execute(&self.pool)
        .await?;
        self.log(
            NewEvent::new("scenario_saved", by).payload(json!({"name": name, "shocks": shocks})),
        )
        .await?;
        Ok(())
    }

    /// Stored scenarios, or the built-in AI-infrastructure set when none exist.
    pub async fn scenarios(&self) -> Result<Vec<Scenario>> {
        let rs = sqlx::query("SELECT * FROM scenarios ORDER BY name")
            .fetch_all(&self.pool)
            .await?;
        if rs.is_empty() {
            return Ok(cadre_core::risk::default_scenarios());
        }
        rs.iter()
            .map(|r| {
                Ok(Scenario {
                    name: r.try_get("name")?,
                    description: r.try_get("description")?,
                    shocks: serde_json::from_value(r.try_get("shocks")?)?,
                })
            })
            .collect()
    }

    /// The latest known shares outstanding for an entity (for ownership
    /// threshold checks), from the metric store.
    pub async fn shares_outstanding(&self, entity_id: Uuid) -> Result<Option<f64>> {
        for m in [
            "shares_outstanding",
            "dei_entity_common_stock_shares_outstanding",
            "diluted_shares",
        ] {
            if let Some(p) = self.latest_metric(Some(entity_id), m, None).await? {
                return Ok(Some(p.value));
            }
        }
        Ok(None)
    }
}
