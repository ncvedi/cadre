//! Bookkeeping for exporting sealed audit batches to write-once storage.

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::Store;

impl Store {
    /// The highest seal sequence already exported (0 if none).
    pub async fn worm_last_seq(&self) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "SELECT coalesce(max(last_seq), 0) FROM worm_exports WHERE status = 'uploaded'",
        )
        .fetch_one(&self.pool)
        .await?)
    }

    /// Sealed events after `seq`, in chain order, as (seq, JSON line) where the
    /// line carries the event, its previous hash and its hash.
    pub async fn sealed_after(&self, seq: i64, limit: i64) -> Result<Vec<(i64, String)>> {
        let rows = sqlx::query(
            "SELECT s.seq, s.prev_hash, s.hash, e.* FROM event_seals s JOIN events e ON e.id = s.event_id
             WHERE s.seq > $1 ORDER BY s.seq LIMIT $2",
        )
        .bind(seq)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let e = crate::events::event_row(r)?;
                let prev: String = r.try_get("prev_hash")?;
                let hash: String = r.try_get("hash")?;
                Ok((
                    r.try_get("seq")?,
                    json!({"event": e, "prev_hash": prev, "hash": hash}).to_string(),
                ))
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn record_worm_export(
        &self,
        first: i64,
        last: i64,
        events: usize,
        key: &str,
        sha256: &str,
        backend: &str,
        retain_until: Option<DateTime<Utc>>,
        tsa_token: Option<&[u8]>,
        tsa_url: Option<&str>,
        error: Option<&str>,
    ) -> Result<Uuid> {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO worm_exports (id, first_seq, last_seq, events, object_key, sha256, backend, retain_until, tsa_token, tsa_url, status, error, uploaded_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, CASE WHEN $12::text IS NULL THEN now() END)
             ON CONFLICT (first_seq) DO UPDATE SET last_seq = EXCLUDED.last_seq, events = EXCLUDED.events, object_key = EXCLUDED.object_key,
                 sha256 = EXCLUDED.sha256, retain_until = EXCLUDED.retain_until, tsa_token = EXCLUDED.tsa_token, status = EXCLUDED.status,
                 error = EXCLUDED.error, uploaded_at = EXCLUDED.uploaded_at",
        )
        .bind(id)
        .bind(first)
        .bind(last)
        .bind(events as i32)
        .bind(key)
        .bind(sha256)
        .bind(backend)
        .bind(retain_until)
        .bind(tsa_token)
        .bind(tsa_url)
        .bind(if error.is_some() { "failed" } else { "uploaded" })
        .bind(error)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn list_worm_exports(&self, limit: i64) -> Result<Vec<Value>> {
        let rs = sqlx::query("SELECT id, first_seq, last_seq, events, object_key, sha256, backend, retain_until, (tsa_token IS NOT NULL) AS timestamped, status, error, created_at FROM worm_exports ORDER BY first_seq DESC LIMIT $1")
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        rs.iter()
            .map(|r| {
                Ok(json!({"id": r.try_get::<Uuid, _>("id")?, "first_seq": r.try_get::<i64, _>("first_seq")?, "last_seq": r.try_get::<i64, _>("last_seq")?,
                    "events": r.try_get::<i32, _>("events")?, "object_key": r.try_get::<String, _>("object_key")?, "sha256": r.try_get::<String, _>("sha256")?,
                    "backend": r.try_get::<String, _>("backend")?, "retain_until": r.try_get::<Option<DateTime<Utc>>, _>("retain_until")?,
                    "timestamped": r.try_get::<bool, _>("timestamped")?, "status": r.try_get::<String, _>("status")?, "error": r.try_get::<Option<String>, _>("error")?,
                    "created_at": r.try_get::<DateTime<Utc>, _>("created_at")?}))
            })
            .collect()
    }
}
