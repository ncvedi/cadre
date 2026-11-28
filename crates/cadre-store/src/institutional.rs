//! Operators (per-person tokens, roles, clearances), wall crossings, and the
//! hash-chained audit seal with a write-once export sink.

use std::io::Write;
use std::path::Path;

use anyhow::{anyhow, bail, Result};
use cadre_core::Classification;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

pub const OPERATOR_ROLES: &[&str] = &["viewer", "analyst", "pm", "compliance", "admin"];
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, Serialize)]
pub struct Operator {
    pub id: Uuid,
    pub name: String,
    pub role: String,
    pub clearance: Classification,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: Option<DateTime<Utc>>,
}

fn operator(r: &PgRow) -> Result<Operator> {
    Ok(Operator {
        id: r.try_get("id")?,
        name: r.try_get("name")?,
        role: r.try_get("role")?,
        clearance: Classification::from_i16(r.try_get("clearance")?),
        active: r.try_get("active")?,
        created_at: r.try_get("created_at")?,
        last_seen_at: r.try_get("last_seen_at")?,
    })
}

pub fn sha256_hex(data: &[u8]) -> String {
    let d = Sha256::digest(data);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// The canonical text of an event for hashing: every column, JSON with sorted
/// keys, timestamps at microsecond precision in UTC.
pub fn canonical_event(e: &crate::Event) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}",
        e.id,
        e.project_id.map(|u| u.to_string()).unwrap_or_default(),
        e.task_id.map(|u| u.to_string()).unwrap_or_default(),
        e.agent_id.map(|u| u.to_string()).unwrap_or_default(),
        e.actor,
        e.kind,
        e.classification.as_i16(),
        serde_json::to_string(&e.payload).unwrap_or_default(),
        e.created_at.to_rfc3339_opts(SecondsFormat::Micros, true),
    )
}

pub fn chain_hash(prev: &str, e: &crate::Event) -> String {
    sha256_hex(format!("{prev}|{}", canonical_event(e)).as_bytes())
}

#[derive(Debug, Clone, Serialize)]
pub struct ChainReport {
    pub sealed: i64,
    pub verified: i64,
    pub ok: bool,
    pub first_problem: Option<String>,
    pub head: String,
}

impl Store {
    // ----- operators -----------------------------------------------------

    /// Create an operator and return it with its bearer token. The token is
    /// shown once; only its SHA-256 is stored.
    pub async fn create_operator(
        &self,
        name: &str,
        role: &str,
        clearance: Classification,
        by: &str,
    ) -> Result<(Operator, String)> {
        if !OPERATOR_ROLES.contains(&role) {
            bail!("role must be one of {}", OPERATOR_ROLES.join(", "));
        }
        let token = format!(
            "cadre_{}{}",
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple()
        );
        let r = sqlx::query(
            "INSERT INTO operators (id, name, role, clearance, token_sha256, created_by)
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(name)
        .bind(role)
        .bind(clearance.as_i16())
        .bind(sha256_hex(token.as_bytes()))
        .bind(by)
        .fetch_one(&self.pool)
        .await?;
        let op = operator(&r)?;
        self.log(NewEvent::new("operator_created", by).payload(
            json!({"operator": op.id, "name": name, "role": role, "clearance": clearance}),
        ))
        .await?;
        Ok((op, token))
    }

    pub async fn operators_exist(&self) -> Result<bool> {
        Ok(
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM operators WHERE active)")
                .fetch_one(&self.pool)
                .await?,
        )
    }

    pub async fn authenticate(&self, token: &str) -> Result<Option<Operator>> {
        let r = sqlx::query(
            "UPDATE operators SET last_seen_at = now()
             WHERE token_sha256 = $1 AND active RETURNING *",
        )
        .bind(sha256_hex(token.as_bytes()))
        .fetch_optional(&self.pool)
        .await?;
        r.as_ref().map(operator).transpose()
    }

    pub async fn list_operators(&self) -> Result<Vec<Operator>> {
        let rs = sqlx::query("SELECT * FROM operators ORDER BY name")
            .fetch_all(&self.pool)
            .await?;
        rs.iter().map(operator).collect()
    }

    pub async fn set_operator_active(&self, name: &str, active: bool, by: &str) -> Result<()> {
        let n = sqlx::query("UPDATE operators SET active = $2 WHERE name = $1")
            .bind(name)
            .bind(active)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if n == 0 {
            bail!("operator {name} not found");
        }
        self.log(
            NewEvent::new("operator_updated", by).payload(json!({"name": name, "active": active})),
        )
        .await?;
        Ok(())
    }

    // ----- wall crossings ------------------------------------------------

    pub async fn wall_cross(
        &self,
        operator_name: &str,
        project_id: Uuid,
        reason: &str,
        by: &str,
    ) -> Result<Uuid> {
        let op_id: Uuid = sqlx::query_scalar("SELECT id FROM operators WHERE name = $1")
            .bind(operator_name)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("operator {operator_name} not found"))?;
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO wall_crossings (id, operator_id, project_id, reason, approved_by) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id)
        .bind(op_id)
        .bind(project_id)
        .bind(reason)
        .bind(by)
        .execute(&self.pool)
        .await?;
        self.log(
            NewEvent::new("wall_crossed", by)
                .project(project_id)
                .label(Classification::Restricted)
                .payload(json!({"crossing": id, "operator": operator_name, "reason": reason})),
        )
        .await?;
        Ok(id)
    }

    pub async fn end_wall_crossing(&self, id: Uuid, by: &str) -> Result<()> {
        let pid: Uuid = sqlx::query_scalar(
            "UPDATE wall_crossings SET ended_at = now(), ended_by = $2 WHERE id = $1 AND ended_at IS NULL RETURNING project_id",
        )
        .bind(id)
        .bind(by)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| anyhow!("no active wall crossing {id}"))?;
        self.log(
            NewEvent::new("wall_crossing_ended", by)
                .project(pid)
                .label(Classification::Restricted)
                .payload(json!({"crossing": id})),
        )
        .await?;
        Ok(())
    }

    pub async fn list_wall_crossings(&self, project_id: Option<Uuid>) -> Result<Vec<Value>> {
        let rs = sqlx::query(
            "SELECT w.*, o.name AS operator FROM wall_crossings w JOIN operators o ON o.id = w.operator_id
             WHERE ($1::uuid IS NULL OR w.project_id = $1) ORDER BY w.created_at DESC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(json!({
                    "id": r.try_get::<Uuid, _>("id")?, "operator": r.try_get::<String, _>("operator")?,
                    "project_id": r.try_get::<Uuid, _>("project_id")?, "reason": r.try_get::<String, _>("reason")?,
                    "approved_by": r.try_get::<String, _>("approved_by")?,
                    "created_at": r.try_get::<DateTime<Utc>, _>("created_at")?,
                    "ended_at": r.try_get::<Option<DateTime<Utc>>, _>("ended_at")?,
                }))
            })
            .collect()
    }

    /// The clearance an operator has for one project: their own, raised to
    /// restricted while they are wall-crossed onto it.
    pub async fn effective_clearance(
        &self,
        operator_id: Uuid,
        base: Classification,
        project_id: Uuid,
    ) -> Result<Classification> {
        let crossed: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM wall_crossings WHERE operator_id = $1 AND project_id = $2 AND ended_at IS NULL)",
        )
        .bind(operator_id)
        .bind(project_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(if crossed {
            Classification::Restricted
        } else {
            base
        })
    }

    // ----- audit chain ---------------------------------------------------

    async fn chain_head(&self) -> Result<String> {
        Ok(sqlx::query_scalar::<_, String>(
            "SELECT hash FROM event_seals ORDER BY seq DESC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?
        .unwrap_or_else(|| GENESIS.to_string()))
    }

    /// Append unsealed events (older than `settle_secs`, so transactions that
    /// took ids earlier have committed) to the hash chain, in id order. If
    /// `sink` is set, each sealed event is also appended as one JSON line to a
    /// per-day file there (point the directory at write-once storage, such as
    /// an S3 Object Lock bucket via a sync agent). Returns the number sealed.
    /// Run from one process at a time (an advisory lock enforces it).
    pub async fn seal_events(
        &self,
        settle_secs: f64,
        limit: i64,
        sink: Option<&Path>,
    ) -> Result<usize> {
        let mut tx = self.pool.begin().await?;
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(7311)")
            .fetch_one(&mut *tx)
            .await?;
        if !locked {
            return Ok(0);
        }
        let rows = sqlx::query(
            "SELECT e.* FROM events e LEFT JOIN event_seals s ON s.event_id = e.id
             WHERE s.event_id IS NULL AND e.created_at < now() - make_interval(secs => $1)
             ORDER BY e.id LIMIT $2",
        )
        .bind(settle_secs)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await?;
        if rows.is_empty() {
            return Ok(0);
        }
        let mut prev: String = sqlx::query_scalar::<_, String>(
            "SELECT hash FROM event_seals ORDER BY seq DESC LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or_else(|| GENESIS.to_string());
        let mut lines = vec![];
        let mut ids = vec![];
        let mut prevs = vec![];
        let mut hashes = vec![];
        for r in &rows {
            let e = crate::events::event_row(r)?;
            let h = chain_hash(&prev, &e);
            if sink.is_some() {
                lines.push((
                    e.created_at,
                    json!({"event": e, "prev_hash": prev, "hash": h}).to_string(),
                ));
            }
            ids.push(e.id);
            prevs.push(prev.clone());
            hashes.push(h.clone());
            prev = h;
        }
        sqlx::query(
            "INSERT INTO event_seals (event_id, prev_hash, hash)
             SELECT e, p, h FROM UNNEST($1::bigint[], $2::text[], $3::text[]) WITH ORDINALITY AS x(e, p, h, n) ORDER BY n",
        )
        .bind(&ids)
        .bind(&prevs)
        .bind(&hashes)
        .execute(&mut *tx)
        .await?;
        if let Some(dir) = sink {
            std::fs::create_dir_all(dir)?;
            for (at, line) in lines {
                let path = dir.join(format!("events-{}.jsonl", at.date_naive()));
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)?;
                writeln!(f, "{line}")?;
            }
        }
        tx.commit().await?;
        Ok(ids.len())
    }

    /// Recompute the whole chain from the events and compare with the seals.
    pub async fn verify_audit_chain(&self) -> Result<ChainReport> {
        let sealed: i64 = sqlx::query_scalar("SELECT count(*) FROM event_seals")
            .fetch_one(&self.pool)
            .await?;
        let mut prev = GENESIS.to_string();
        let mut verified = 0;
        let mut after = 0i64;
        loop {
            let rows = sqlx::query(
                "SELECT s.seq, s.event_id, s.prev_hash, s.hash, e.id AS eid, e.project_id, e.task_id, e.agent_id,
                        e.actor, e.kind, e.classification, e.payload, e.created_at
                 FROM event_seals s LEFT JOIN events e ON e.id = s.event_id
                 WHERE s.seq > $1 ORDER BY s.seq LIMIT 5000",
            )
            .bind(after)
            .fetch_all(&self.pool)
            .await?;
            if rows.is_empty() {
                break;
            }
            for r in &rows {
                let seq: i64 = r.try_get("seq")?;
                let event_id: i64 = r.try_get("event_id")?;
                let stored_prev: String = r.try_get("prev_hash")?;
                let stored: String = r.try_get("hash")?;
                after = seq;
                let problem = |what: String| ChainReport {
                    sealed,
                    verified,
                    ok: false,
                    first_problem: Some(format!("seal {seq} (event {event_id}): {what}")),
                    head: stored.clone(),
                };
                if r.try_get::<Option<i64>, _>("eid")?.is_none() {
                    return Ok(problem("the event is missing".into()));
                }
                if stored_prev != prev {
                    return Ok(problem(
                        "the chain link does not match the previous seal".into(),
                    ));
                }
                let e = crate::Event {
                    id: event_id,
                    project_id: r.try_get("project_id")?,
                    task_id: r.try_get("task_id")?,
                    agent_id: r.try_get("agent_id")?,
                    actor: r.try_get("actor")?,
                    kind: r.try_get("kind")?,
                    classification: Classification::from_i16(r.try_get("classification")?),
                    payload: r.try_get("payload")?,
                    created_at: r.try_get("created_at")?,
                };
                if chain_hash(&prev, &e) != stored {
                    return Ok(problem(
                        "the event's content does not match its seal (edited?)".into(),
                    ));
                }
                prev = stored;
                verified += 1;
            }
        }
        Ok(ChainReport {
            sealed,
            verified,
            ok: true,
            first_problem: None,
            head: self.chain_head().await?,
        })
    }
}
