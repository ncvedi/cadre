//! Always-on coverage: signals and triggers, theses with KPIs and kill
//! criteria, the "what changed" digest, and outbox delivery bookkeeping.

use anyhow::{anyhow, bail, Result};
use cadre_core::coverage::{evaluate, filter_matches, render, CriterionState};
use cadre_core::{usd_to_micros, Classification, NewTask, TaskKind};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

// ---------------------------------------------------------------------------
// Triggers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskTemplate {
    pub title: String,
    pub goal: String,
    #[serde(default)]
    pub acceptance: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub budget_usd: Option<f64>,
    #[serde(default)]
    pub classification: Option<Classification>,
    #[serde(default)]
    pub priority: Option<i32>,
    #[serde(default)]
    pub high_stakes: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewTrigger {
    pub name: String,
    #[serde(default)]
    pub signal_kind: Option<String>,
    #[serde(default)]
    pub filter: Value,
    pub template: TaskTemplate,
    #[serde(default)]
    pub cooldown_secs: f64,
    #[serde(default)]
    pub schedule_secs: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Trigger {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub signal_kind: Option<String>,
    pub filter: Value,
    pub template: Value,
    pub cooldown_secs: f64,
    pub schedule_secs: Option<f64>,
    pub enabled: bool,
    pub last_fired_at: Option<DateTime<Utc>>,
    pub fired_count: i32,
    pub created_at: DateTime<Utc>,
}

fn trigger(r: &PgRow) -> Result<Trigger> {
    Ok(Trigger {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        name: r.try_get("name")?,
        signal_kind: r.try_get("signal_kind")?,
        filter: r.try_get("filter")?,
        template: r.try_get("template")?,
        cooldown_secs: r.try_get("cooldown_secs")?,
        schedule_secs: r.try_get("schedule_secs")?,
        enabled: r.try_get("enabled")?,
        last_fired_at: r.try_get("last_fired_at")?,
        fired_count: r.try_get("fired_count")?,
        created_at: r.try_get("created_at")?,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct SignalResult {
    pub signal_id: i64,
    pub tasks: Vec<Uuid>,
}

// ---------------------------------------------------------------------------
// Theses
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct NewCriterion {
    /// kill | kpi
    #[serde(default = "kill")]
    pub kind: String,
    pub description: String,
    #[serde(default)]
    pub entity_id: Option<Uuid>,
    /// Entity reference (id, ticker, name), resolved when entity_id is absent.
    #[serde(default)]
    pub entity: Option<String>,
    pub metric: String,
    pub op: String,
    pub threshold: f64,
    #[serde(default)]
    pub warn_margin: Option<f64>,
}

fn kill() -> String {
    "kill".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewThesis {
    pub title: String,
    pub statement: String,
    #[serde(default)]
    pub mechanism: String,
    #[serde(default)]
    pub positions: Vec<String>,
    #[serde(default)]
    pub premortem: String,
    #[serde(default)]
    pub confidence: Option<f32>,
    #[serde(default)]
    pub classification: Option<Classification>,
    #[serde(default)]
    pub criteria: Vec<NewCriterion>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Criterion {
    pub id: Uuid,
    pub thesis_id: Uuid,
    pub kind: String,
    pub description: String,
    pub entity_id: Option<Uuid>,
    pub metric: String,
    pub op: String,
    pub threshold: f64,
    pub warn_margin: f64,
    pub state: String,
    pub last_value: Option<f64>,
    pub last_period: Option<NaiveDate>,
    pub checked_at: Option<DateTime<Utc>>,
}

fn criterion(r: &PgRow) -> Result<Criterion> {
    Ok(Criterion {
        id: r.try_get("id")?,
        thesis_id: r.try_get("thesis_id")?,
        kind: r.try_get("kind")?,
        description: r.try_get("description")?,
        entity_id: r.try_get("entity_id")?,
        metric: r.try_get("metric")?,
        op: r.try_get("op")?,
        threshold: r.try_get("threshold")?,
        warn_margin: r.try_get("warn_margin")?,
        state: r.try_get("state")?,
        last_value: r.try_get("last_value")?,
        last_period: r.try_get("last_period")?,
        checked_at: r.try_get("checked_at")?,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Evidence {
    pub id: Uuid,
    pub claim_id: Option<Uuid>,
    pub direction: String,
    pub weight: f32,
    pub note: String,
    pub author: String,
    pub tainted: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Thesis {
    pub id: Uuid,
    pub project_id: Uuid,
    pub title: String,
    pub statement: String,
    pub mechanism: String,
    pub positions: Vec<String>,
    pub premortem: String,
    pub status: String,
    pub confidence: f32,
    pub classification: Classification,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub criteria: Vec<Criterion>,
    pub evidence: Vec<Evidence>,
}

fn thesis_row(r: &PgRow) -> Result<Thesis> {
    Ok(Thesis {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        title: r.try_get("title")?,
        statement: r.try_get("statement")?,
        mechanism: r.try_get("mechanism")?,
        positions: r.try_get("positions")?,
        premortem: r.try_get("premortem")?,
        status: r.try_get("status")?,
        confidence: r.try_get("confidence")?,
        classification: Classification::from_i16(r.try_get("classification")?),
        created_by: r.try_get("created_by")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
        criteria: vec![],
        evidence: vec![],
    })
}

/// A criterion whose state changed on evaluation.
#[derive(Debug, Clone, Serialize)]
pub struct CriterionChange {
    pub criterion_id: Uuid,
    pub thesis_id: Uuid,
    pub thesis: String,
    pub kind: String,
    pub description: String,
    pub from: String,
    pub to: String,
    pub value: f64,
    pub review_task: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingDelivery {
    pub id: i64,
    pub project_id: Uuid,
    pub destination: String,
    pub body: String,
    pub attempts: i32,
    pub classification: Classification,
}

impl Store {
    // ----- triggers ------------------------------------------------------

    pub async fn create_trigger(
        &self,
        project_id: Uuid,
        t: &NewTrigger,
        actor: &str,
    ) -> Result<Trigger> {
        if t.signal_kind.is_none() && t.schedule_secs.is_none() {
            bail!("a trigger needs a signal_kind, a schedule_secs, or both");
        }
        if let Some(s) = t.schedule_secs {
            if s < 60.0 {
                bail!("schedule_secs must be at least 60");
            }
        }
        if let Some(k) = &t.template.kind {
            TaskKind::parse(k).ok_or_else(|| anyhow!("unknown task kind {k}"))?;
        }
        let r = sqlx::query(
            "INSERT INTO triggers (id, project_id, name, signal_kind, filter, template, cooldown_secs, schedule_secs, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(project_id)
        .bind(&t.name)
        .bind(&t.signal_kind)
        .bind(if t.filter.is_null() { json!({}) } else { t.filter.clone() })
        .bind(json!(t.template))
        .bind(t.cooldown_secs.max(0.0))
        .bind(t.schedule_secs)
        .bind(actor)
        .fetch_one(&self.pool)
        .await?;
        let tr = trigger(&r)?;
        self.log(
            NewEvent::new("trigger_created", actor)
                .project(project_id)
                .payload(json!({"trigger": tr.id, "name": tr.name, "signal_kind": tr.signal_kind, "schedule_secs": tr.schedule_secs})),
        )
        .await?;
        Ok(tr)
    }

    pub async fn list_triggers(&self, project_id: Uuid) -> Result<Vec<Trigger>> {
        let rs = sqlx::query("SELECT * FROM triggers WHERE project_id = $1 ORDER BY created_at")
            .bind(project_id)
            .fetch_all(&self.pool)
            .await?;
        rs.iter().map(trigger).collect()
    }

    pub async fn set_trigger_enabled(&self, id: Uuid, enabled: bool, actor: &str) -> Result<()> {
        let pid: Uuid = sqlx::query_scalar(
            "UPDATE triggers SET enabled = $2 WHERE id = $1 RETURNING project_id",
        )
        .bind(id)
        .bind(enabled)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| anyhow!("trigger {id} not found"))?;
        self.log(
            NewEvent::new("trigger_updated", actor)
                .project(pid)
                .payload(json!({"trigger": id, "enabled": enabled})),
        )
        .await?;
        Ok(())
    }

    fn task_from(&self, tr: &Trigger, ctx: &Value) -> Result<NewTask> {
        let t: TaskTemplate = serde_json::from_value(tr.template.clone())?;
        let mut nt = NewTask::new(tr.project_id, render(&t.title, ctx), render(&t.goal, ctx));
        nt.acceptance = render(&t.acceptance, ctx);
        nt.kind = t
            .kind
            .as_deref()
            .and_then(TaskKind::parse)
            .unwrap_or(TaskKind::Analysis);
        nt.budget_micros = usd_to_micros(t.budget_usd.unwrap_or(5.0));
        nt.classification = t.classification.unwrap_or(Classification::Internal);
        nt.priority = t.priority.unwrap_or(10);
        nt.high_stakes = t.high_stakes;
        nt.created_by = format!("trigger:{}", tr.id);
        Ok(nt)
    }

    /// Record an inbound signal and fire every matching trigger (respecting
    /// cooldowns and project status). Returns the tasks created.
    pub async fn ingest_signal(
        &self,
        kind: &str,
        entity_id: Option<Uuid>,
        payload: &Value,
        source: &str,
    ) -> Result<SignalResult> {
        let signal_id: i64 = sqlx::query_scalar(
            "INSERT INTO signals (kind, entity_id, payload, source) VALUES ($1, $2, $3, $4) RETURNING id",
        )
        .bind(kind)
        .bind(entity_id)
        .bind(payload)
        .bind(source)
        .fetch_one(&self.pool)
        .await?;
        let (ticker, entity_name) = match entity_id {
            Some(id) => {
                let e = self.get_entity(id).await?;
                (e.ticker.clone(), Some(e.name.clone()))
            }
            None => (None, None),
        };
        let triggers = sqlx::query(
            "SELECT t.* FROM triggers t JOIN projects p ON p.id = t.project_id
             WHERE t.enabled AND t.signal_kind = $1 AND p.status = 'active'
               AND (t.last_fired_at IS NULL OR t.last_fired_at + make_interval(secs => t.cooldown_secs) <= now())",
        )
        .bind(kind)
        .fetch_all(&self.pool)
        .await?;
        let ctx = json!({
            "kind": kind,
            "entity": entity_name,
            "ticker": ticker,
            "payload": payload,
            "signal_id": signal_id,
            "source": source,
        });
        let mut created = vec![];
        for r in &triggers {
            let tr = trigger(r)?;
            if !filter_matches(&tr.filter, payload, ticker.as_deref()) {
                continue;
            }
            // Claim the firing atomically so concurrent signals respect the cooldown.
            let won = sqlx::query(
                "UPDATE triggers SET last_fired_at = now(), fired_count = fired_count + 1
                 WHERE id = $1 AND (last_fired_at IS NULL OR last_fired_at + make_interval(secs => cooldown_secs) <= now())",
            )
            .bind(tr.id)
            .execute(&self.pool)
            .await?
            .rows_affected()
                > 0;
            if !won {
                continue;
            }
            let task = self.create_task(&self.task_from(&tr, &ctx)?).await?;
            self.log(
                NewEvent::new("trigger_fired", format!("trigger:{}", tr.id))
                    .project(tr.project_id)
                    .task(task.id)
                    .payload(json!({"trigger": tr.name, "signal": signal_id, "kind": kind, "entity": entity_name})),
            )
            .await?;
            created.push(task.id);
        }
        if !created.is_empty() {
            sqlx::query("UPDATE signals SET fired_tasks = $2 WHERE id = $1")
                .bind(signal_id)
                .bind(&created)
                .execute(&self.pool)
                .await?;
        }
        Ok(SignalResult {
            signal_id,
            tasks: created,
        })
    }

    /// Fire scheduled triggers that are due. Each due trigger fires at most
    /// once per call, however long the process was down.
    pub async fn fire_due_schedules(&self) -> Result<Vec<Uuid>> {
        let due = sqlx::query(
            "UPDATE triggers t SET last_fired_at = now(), fired_count = fired_count + 1
             FROM projects p
             WHERE p.id = t.project_id AND p.status = 'active' AND t.enabled AND t.schedule_secs IS NOT NULL
               AND (t.last_fired_at IS NULL OR t.last_fired_at + make_interval(secs => t.schedule_secs) <= now())
             RETURNING t.*",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut created = vec![];
        for r in &due {
            let tr = trigger(r)?;
            let ctx = json!({"kind": "schedule", "now": Utc::now().to_rfc3339(), "date": Utc::now().date_naive().to_string()});
            let task = self.create_task(&self.task_from(&tr, &ctx)?).await?;
            self.log(
                NewEvent::new("trigger_fired", format!("trigger:{}", tr.id))
                    .project(tr.project_id)
                    .task(task.id)
                    .payload(json!({"trigger": tr.name, "kind": "schedule"})),
            )
            .await?;
            created.push(task.id);
        }
        Ok(created)
    }

    // ----- theses --------------------------------------------------------

    pub async fn create_thesis(
        &self,
        project_id: Uuid,
        t: &NewThesis,
        actor: &str,
    ) -> Result<Thesis> {
        let id = Uuid::new_v4();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO theses (id, project_id, title, statement, mechanism, positions, premortem, confidence, classification, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(id)
        .bind(project_id)
        .bind(&t.title)
        .bind(&t.statement)
        .bind(&t.mechanism)
        .bind(&t.positions)
        .bind(&t.premortem)
        .bind(t.confidence.unwrap_or(0.5).clamp(0.0, 1.0))
        .bind(t.classification.unwrap_or(Classification::Confidential).as_i16())
        .bind(actor)
        .execute(&mut *tx)
        .await?;
        for c in &t.criteria {
            evaluate(&c.op, c.threshold, 0.1, c.threshold).map_err(|e| anyhow!(e))?;
            if c.kind != "kill" && c.kind != "kpi" {
                bail!("criterion kind must be kill or kpi");
            }
            let entity_id = match (c.entity_id, c.entity.as_deref()) {
                (Some(e), _) => Some(e),
                (None, Some(r)) => Some(
                    self.resolve_entity(r)
                        .await?
                        .ok_or_else(|| anyhow!("no entity matches {r:?}"))?
                        .id,
                ),
                (None, None) => None,
            };
            sqlx::query(
                "INSERT INTO thesis_criteria (id, thesis_id, kind, description, entity_id, metric, op, threshold, warn_margin)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(Uuid::new_v4())
            .bind(id)
            .bind(&c.kind)
            .bind(&c.description)
            .bind(entity_id)
            .bind(&c.metric)
            .bind(&c.op)
            .bind(c.threshold)
            .bind(c.warn_margin.unwrap_or(0.1))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.log(
            NewEvent::new("thesis_created", actor)
                .project(project_id)
                .label(t.classification.unwrap_or(Classification::Confidential))
                .payload(json!({"thesis": id, "title": t.title, "criteria": t.criteria.len()})),
        )
        .await?;
        self.evaluate_criteria(Some(id), None, None).await?;
        self.get_thesis(id).await
    }

    pub async fn get_thesis(&self, id: Uuid) -> Result<Thesis> {
        let r = sqlx::query("SELECT * FROM theses WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("thesis {id} not found"))?;
        let mut t = thesis_row(&r)?;
        t.criteria = sqlx::query(
            "SELECT * FROM thesis_criteria WHERE thesis_id = $1 ORDER BY kind, description",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(criterion)
        .collect::<Result<_>>()?;
        t.evidence = sqlx::query(
            "SELECT * FROM thesis_evidence WHERE thesis_id = $1 ORDER BY created_at DESC LIMIT 100",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| {
            Ok(Evidence {
                id: r.try_get("id")?,
                claim_id: r.try_get("claim_id")?,
                direction: r.try_get("direction")?,
                weight: r.try_get("weight")?,
                note: r.try_get("note")?,
                author: r.try_get("author")?,
                tainted: r.try_get("tainted")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<_>>()?;
        Ok(t)
    }

    pub async fn list_theses(
        &self,
        project_id: Uuid,
        max_label: Classification,
    ) -> Result<Vec<Thesis>> {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM theses WHERE project_id = $1 AND classification <= $2 ORDER BY status, updated_at DESC",
        )
        .bind(project_id)
        .bind(max_label.as_i16())
        .fetch_all(&self.pool)
        .await?;
        let mut out = vec![];
        for id in ids {
            out.push(self.get_thesis(id).await?);
        }
        Ok(out)
    }

    pub async fn update_thesis(
        &self,
        id: Uuid,
        confidence: Option<f32>,
        status: Option<&str>,
        note: &str,
        actor: &str,
    ) -> Result<Thesis> {
        if let Some(s) = status {
            if !["active", "at_risk", "killed", "closed"].contains(&s) {
                bail!("status must be active, at_risk, killed or closed");
            }
        }
        let before = self.get_thesis(id).await?;
        sqlx::query(
            "UPDATE theses SET confidence = coalesce($2, confidence), status = coalesce($3, status), updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(confidence.map(|c| c.clamp(0.0, 1.0)))
        .bind(status)
        .execute(&self.pool)
        .await?;
        let after = self.get_thesis(id).await?;
        self.log(
            NewEvent::new("thesis_updated", actor)
                .project(after.project_id)
                .label(after.classification)
                .payload(
                    json!({"thesis": id, "confidence": [before.confidence, after.confidence],
                                "status": [before.status, after.status], "note": note}),
                ),
        )
        .await?;
        Ok(after)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn add_thesis_evidence(
        &self,
        thesis_id: Uuid,
        claim_id: Option<Uuid>,
        direction: &str,
        weight: f32,
        note: &str,
        author: &str,
        tainted: bool,
    ) -> Result<Uuid> {
        if direction != "for" && direction != "against" {
            bail!("direction must be for or against");
        }
        if let Some(c) = claim_id {
            let claim = self.get_claim(c).await?;
            if claim.status != "verified" {
                bail!(
                    "claim {c} is {}; only verified claims can be evidence",
                    claim.status
                );
            }
        }
        let t = self.get_thesis(thesis_id).await?;
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO thesis_evidence (id, thesis_id, claim_id, direction, weight, note, author, tainted)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(id)
        .bind(thesis_id)
        .bind(claim_id)
        .bind(direction)
        .bind(weight.clamp(0.0, 10.0))
        .bind(note)
        .bind(author)
        .bind(tainted)
        .execute(&self.pool)
        .await?;
        sqlx::query("UPDATE theses SET updated_at = now() WHERE id = $1")
            .bind(thesis_id)
            .execute(&self.pool)
            .await?;
        self.log(
            NewEvent::new("thesis_evidence", author)
                .project(t.project_id)
                .label(t.classification)
                .payload(json!({"thesis": thesis_id, "direction": direction, "claim": claim_id, "note": note})),
        )
        .await?;
        Ok(id)
    }

    /// Re-check criteria against the metric store (all, one thesis's, or those
    /// watching an entity/metric). State changes are logged; a breached kill
    /// criterion puts the thesis at risk, opens a high-stakes review task at
    /// the top of the board, alerts the managers' channel and queues an alert
    /// in the outbox.
    pub async fn evaluate_criteria(
        &self,
        thesis_id: Option<Uuid>,
        entity_id: Option<Uuid>,
        metric: Option<&str>,
    ) -> Result<Vec<CriterionChange>> {
        let rows = sqlx::query(
            "SELECT c.*, t.title AS thesis_title, t.project_id, t.status AS thesis_status, t.classification AS thesis_label
             FROM thesis_criteria c JOIN theses t ON t.id = c.thesis_id
             WHERE t.status IN ('active', 'at_risk')
               AND ($1::uuid IS NULL OR c.thesis_id = $1)
               AND ($2::uuid IS NULL OR c.entity_id = $2)
               AND ($3::text IS NULL OR c.metric = $3)",
        )
        .bind(thesis_id)
        .bind(entity_id)
        .bind(metric)
        .fetch_all(&self.pool)
        .await?;
        let mut changes = vec![];
        for r in &rows {
            let c = criterion(r)?;
            let title: String = r.try_get("thesis_title")?;
            let project_id: Uuid = r.try_get("project_id")?;
            let label = Classification::from_i16(r.try_get("thesis_label")?);
            let Some(point) = self.latest_metric(c.entity_id, &c.metric, None).await? else {
                continue;
            };
            let state =
                evaluate(&c.op, c.threshold, c.warn_margin, point.value).map_err(|e| anyhow!(e))?;
            sqlx::query("UPDATE thesis_criteria SET state = $2, last_value = $3, last_period = $4, checked_at = now() WHERE id = $1")
                .bind(c.id)
                .bind(state.as_str())
                .bind(point.value)
                .bind(point.period_end)
                .execute(&self.pool)
                .await?;
            if state.as_str() == c.state {
                continue;
            }
            let mut review_task = None;
            self.log(
                NewEvent::new(&format!("criterion_{}", state.as_str()), "orchestrator")
                    .project(project_id)
                    .label(label)
                    .payload(
                        json!({"thesis": c.thesis_id, "criterion": c.id, "kind": c.kind,
                                    "description": c.description, "value": point.value,
                                    "threshold": c.threshold, "op": c.op, "from": c.state}),
                    ),
            )
            .await?;
            if c.kind == "kill" && state != CriterionState::Ok {
                let msg = format!(
                    "Thesis \"{title}\": kill criterion {} — {} is {} ({} {} {}, period {}).",
                    if state == CriterionState::Breached {
                        "BREACHED"
                    } else {
                        "close to breaching"
                    },
                    c.description,
                    point.value,
                    c.metric,
                    c.op,
                    c.threshold,
                    point.period_end
                );
                self.post_message(
                    project_id,
                    "managers",
                    "orchestrator",
                    None,
                    None,
                    &msg,
                    label,
                    false,
                )
                .await?;
                if state == CriterionState::Breached {
                    sqlx::query("UPDATE theses SET status = 'at_risk', updated_at = now() WHERE id = $1 AND status = 'active'")
                        .bind(c.thesis_id)
                        .execute(&self.pool)
                        .await?;
                    let mut nt = NewTask::new(
                        project_id,
                        format!("Kill criterion breached: {title}"),
                        format!(
                            "{msg}\n\nRe-examine the thesis with the latest evidence. State whether the breach is real \
                             (check the data and any restatement), what it implies for each position ({}), and recommend \
                             hold, reduce or exit with reasons. Record every figure as a claim.",
                            "see thesis"
                        ),
                    );
                    nt.kind = TaskKind::Analysis;
                    nt.priority = 100;
                    nt.high_stakes = true;
                    nt.classification = label;
                    nt.budget_micros = usd_to_micros(10.0);
                    nt.created_by = format!("thesis:{}", c.thesis_id);
                    review_task = Some(self.create_task(&nt).await?.id);
                    let oid = self
                        .add_outbox(project_id, review_task, "alerts", &msg)
                        .await?;
                    sqlx::query("UPDATE outbox SET classification = $2 WHERE id = $1")
                        .bind(oid)
                        .bind(label.as_i16())
                        .execute(&self.pool)
                        .await?;
                }
            }
            changes.push(CriterionChange {
                criterion_id: c.id,
                thesis_id: c.thesis_id,
                thesis: title,
                kind: c.kind.clone(),
                description: c.description.clone(),
                from: c.state.clone(),
                to: state.as_str().into(),
                value: point.value,
                review_task,
            });
        }
        Ok(changes)
    }

    // ----- digest --------------------------------------------------------

    /// What changed in a project since a time: verified claims, new metric
    /// points for entities the project touches, thesis movements, criteria
    /// state changes, finished and escalated tasks, and what waits on people.
    pub async fn changes_since(
        &self,
        project_id: Uuid,
        since: DateTime<Utc>,
        max_label: Classification,
    ) -> Result<Value> {
        let claims: Vec<Value> = sqlx::query(
            "SELECT c.id, c.statement, c.value, c.unit, c.period, c.tainted, c.metric, e.name AS entity
             FROM claims c LEFT JOIN entities e ON e.id = c.entity_id
             WHERE c.project_id = $1 AND c.status = 'verified' AND c.created_at >= $2 AND c.classification <= $3
             ORDER BY c.created_at DESC LIMIT 200",
        )
        .bind(project_id)
        .bind(since)
        .bind(max_label.as_i16())
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| {
            let tainted: bool = r.try_get("tainted").unwrap_or(false);
            json!({
                "id": r.try_get::<Uuid, _>("id").ok(),
                "statement": if tainted { Value::Null } else { json!(r.try_get::<String, _>("statement").ok()) },
                "entity": r.try_get::<Option<String>, _>("entity").ok().flatten(),
                "metric": r.try_get::<Option<String>, _>("metric").ok().flatten(),
                "value": r.try_get::<Option<f64>, _>("value").ok().flatten(),
                "unit": r.try_get::<Option<String>, _>("unit").ok().flatten(),
                "period": r.try_get::<Option<String>, _>("period").ok().flatten(),
            })
        })
        .collect();
        let events: Vec<Value> = sqlx::query(
            "SELECT kind, actor, payload, created_at, task_id FROM events
             WHERE project_id = $1 AND created_at >= $2 AND classification <= $3
               AND kind IN ('thesis_updated', 'thesis_evidence', 'thesis_created', 'criterion_warning',
                            'criterion_breached', 'criterion_ok', 'trigger_fired', 'mnpi_flagged',
                            'restricted_blocked', 'forecast_resolved', 'risk_breach')
             ORDER BY id DESC LIMIT 300",
        )
        .bind(project_id)
        .bind(since)
        .bind(max_label.as_i16())
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| {
            json!({
                "kind": r.try_get::<String, _>("kind").ok(),
                "actor": r.try_get::<String, _>("actor").ok(),
                "payload": r.try_get::<Value, _>("payload").ok(),
                "at": r.try_get::<DateTime<Utc>, _>("created_at").ok(),
                "task": r.try_get::<Option<Uuid>, _>("task_id").ok().flatten(),
            })
        })
        .collect();
        let tasks: Vec<Value> = sqlx::query(
            "SELECT id, title, state, kind, progress_note, high_stakes FROM tasks
             WHERE project_id = $1 AND updated_at >= $2 AND classification <= $3
               AND state IN ('done', 'escalated', 'awaiting_human', 'awaiting_approval')
             ORDER BY updated_at DESC LIMIT 200",
        )
        .bind(project_id)
        .bind(since)
        .bind(max_label.as_i16())
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| {
            json!({
                "id": r.try_get::<Uuid, _>("id").ok(),
                "title": r.try_get::<String, _>("title").ok(),
                "state": r.try_get::<String, _>("state").ok(),
                "kind": r.try_get::<String, _>("kind").ok(),
                "high_stakes": r.try_get::<bool, _>("high_stakes").ok(),
                "summary": r.try_get::<String, _>("progress_note").ok(),
            })
        })
        .collect();
        let metrics: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM metric_points m WHERE m.known_at >= $2 AND m.entity_id IN
                (SELECT entity_id FROM claims WHERE project_id = $1 AND entity_id IS NOT NULL
                 UNION SELECT c.entity_id FROM thesis_criteria c JOIN theses t ON t.id = c.thesis_id WHERE t.project_id = $1)",
        )
        .bind(project_id)
        .bind(since)
        .fetch_one(&self.pool)
        .await?;
        let theses: Vec<Value> = self
            .list_theses(project_id, max_label)
            .await?
            .into_iter()
            .map(|t| {
                json!({
                    "id": t.id, "title": t.title, "status": t.status, "confidence": t.confidence,
                    "criteria": t.criteria.iter().map(|c| json!({"description": c.description, "kind": c.kind, "state": c.state, "value": c.last_value, "threshold": c.threshold, "op": c.op})).collect::<Vec<_>>(),
                    "evidence_for": t.evidence.iter().filter(|e| e.direction == "for" && e.created_at >= since).count(),
                    "evidence_against": t.evidence.iter().filter(|e| e.direction == "against" && e.created_at >= since).count(),
                })
            })
            .collect();
        let approvals = self.pending_approvals(Some(project_id)).await?.len();
        Ok(json!({
            "project_id": project_id,
            "since": since,
            "generated_at": Utc::now(),
            "verified_claims": claims,
            "new_metric_points": metrics,
            "theses": theses,
            "events": events,
            "tasks": tasks,
            "pending_approvals": approvals,
        }))
    }

    // ----- outbox delivery -----------------------------------------------

    pub async fn pending_deliveries(
        &self,
        max_attempts: i32,
        limit: i64,
    ) -> Result<Vec<PendingDelivery>> {
        let rs = sqlx::query(
            "SELECT id, project_id, destination, body, attempts, classification FROM outbox
             WHERE delivered_at IS NULL AND attempts < $1
               AND (attempts = 0 OR created_at + make_interval(secs => 30 * power(2, attempts)) <= now())
             ORDER BY id LIMIT $2",
        )
        .bind(max_attempts)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(PendingDelivery {
                    id: r.try_get("id")?,
                    project_id: r.try_get("project_id")?,
                    destination: r.try_get("destination")?,
                    body: r.try_get("body")?,
                    attempts: r.try_get("attempts")?,
                    classification: Classification::from_i16(r.try_get("classification")?),
                })
            })
            .collect()
    }

    pub async fn mark_delivery(&self, id: i64, error: Option<&str>) -> Result<()> {
        match error {
            None => {
                let pid: Uuid = sqlx::query_scalar(
                    "UPDATE outbox SET delivered_at = now(), attempts = attempts + 1, last_error = NULL WHERE id = $1 RETURNING project_id",
                )
                .bind(id)
                .fetch_one(&self.pool)
                .await?;
                self.log(
                    NewEvent::new("outbox_delivered", "delivery")
                        .project(pid)
                        .payload(json!({"outbox": id})),
                )
                .await?;
            }
            Some(e) => {
                sqlx::query(
                    "UPDATE outbox SET attempts = attempts + 1, last_error = $2 WHERE id = $1",
                )
                .bind(id)
                .bind(e)
                .execute(&self.pool)
                .await?;
            }
        }
        Ok(())
    }
}
