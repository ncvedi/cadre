//! Persistence for multi-asset vertical packs, tensor bitemporal metrics,
//! global trial registry & holdout vault, prompt canary versions, execution
//! envelopes, catalyst calendar, and interactive mid-flight agent steering.

use anyhow::{anyhow, Result};
use cadre_core::multi_asset::{
    evaluate_execution_envelope, EnvelopeCheckInput, EnvelopeDecision, ExecutionEnvelope,
};
use cadre_core::quant_guard::{deflated_sharpe_report, MultipleTestingReport};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::Row;
use uuid::Uuid;

use crate::Store;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnabledPackRow {
    pub project_id: Uuid,
    pub pack_id: String,
    pub config: Value,
    pub enabled_by: String,
    pub enabled_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewTrial {
    pub project_id: Uuid,
    pub hypothesis: String,
    pub author: String,
    pub git_sha: Option<String>,
    pub data_snapshot_id: Option<String>,
    pub observed_sharpe: f64,
    pub n_obs: i32,
    pub skewness: f64,
    pub kurtosis: f64,
    pub p_value: Option<f64>,
    pub lookahead_clean: bool,
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrialRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub hypothesis: String,
    pub author: String,
    pub observed_sharpe: f64,
    pub n_obs: i32,
    pub lookahead_clean: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HoldoutVaultRow {
    pub project_id: Uuid,
    pub partition_hash: String,
    pub max_queries: i32,
    pub queries_used: i32,
    pub remaining: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptVersionRow {
    pub id: Uuid,
    pub role_name: String,
    pub version: i32,
    pub prompt_text: String,
    pub canary_weight: f64,
    pub active: bool,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalystRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub asset_class: String,
    pub entity_ref: String,
    pub title: String,
    pub event_kind: String,
    pub scheduled_at: DateTime<Utc>,
    pub pre_days: i32,
    pub status: String,
    pub metadata: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteeringCmd {
    pub id: i64,
    pub agent_id: Uuid,
    pub kind: String,
    pub message: String,
    pub issued_by: String,
    pub created_at: DateTime<Utc>,
}

impl Store {
    // ── Vertical Packs ──────────────────────────────────────────────────────

    pub async fn enable_pack(
        &self,
        project_id: Uuid,
        pack_id: &str,
        config: Value,
        enabled_by: &str,
    ) -> Result<EnabledPackRow> {
        let row = sqlx::query(
            "INSERT INTO enabled_packs (project_id, pack_id, config, enabled_by)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (project_id, pack_id) DO UPDATE
               SET config = EXCLUDED.config, enabled_by = EXCLUDED.enabled_by, enabled_at = now()
             RETURNING project_id, pack_id, config, enabled_by, enabled_at",
        )
        .bind(project_id)
        .bind(pack_id)
        .bind(config)
        .bind(enabled_by)
        .fetch_one(&self.pool)
        .await?;
        Ok(EnabledPackRow {
            project_id: row.get("project_id"),
            pack_id: row.get("pack_id"),
            config: row.get("config"),
            enabled_by: row.get("enabled_by"),
            enabled_at: row.get("enabled_at"),
        })
    }

    pub async fn list_enabled_packs(&self, project_id: Uuid) -> Result<Vec<EnabledPackRow>> {
        let rows = sqlx::query(
            "SELECT project_id, pack_id, config, enabled_by, enabled_at
             FROM enabled_packs WHERE project_id = $1 ORDER BY pack_id",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| EnabledPackRow {
                project_id: r.get("project_id"),
                pack_id: r.get("pack_id"),
                config: r.get("config"),
                enabled_by: r.get("enabled_by"),
                enabled_at: r.get("enabled_at"),
            })
            .collect())
    }

    // ── Multi-Dimensional Tensor Metrics & Series Kinds ─────────────────────

    #[allow(clippy::too_many_arguments)]
    pub async fn record_tensor_metric(
        &self,
        entity_id: Option<Uuid>,
        metric: &str,
        period_end: chrono::NaiveDate,
        value: f64,
        unit: Option<&str>,
        series_kind: &str,
        dims: Value,
        valid_at: DateTime<Utc>,
        author: &str,
    ) -> Result<i64> {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO metric_points
                (entity_id, metric, period_end, value, unit, valid_at, series_kind, dims, author)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (coalesce(entity_id, '00000000-0000-0000-0000-000000000000'::uuid), metric, period_end, value, valid_at)
             DO UPDATE SET dims = EXCLUDED.dims, series_kind = EXCLUDED.series_kind
             RETURNING id",
        )
        .bind(entity_id)
        .bind(metric)
        .bind(period_end)
        .bind(value)
        .bind(unit)
        .bind(valid_at)
        .bind(series_kind)
        .bind(dims)
        .bind(author)
        .fetch_one(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn query_tensor_metrics(
        &self,
        entity_id: Option<Uuid>,
        metric: &str,
        series_kind: Option<&str>,
        dims_filter: Option<Value>,
        as_of: Option<DateTime<Utc>>,
    ) -> Result<Vec<Value>> {
        let cutoff = as_of.unwrap_or_else(Utc::now);
        let rows = sqlx::query(
            "SELECT id, metric, period_end, value, unit, series_kind, dims, valid_at, known_at
             FROM metric_points
             WHERE ($1::uuid IS NULL OR entity_id = $1)
               AND metric = $2
               AND ($3::text IS NULL OR series_kind = $3)
               AND ($4::jsonb IS NULL OR dims @> $4)
               AND valid_at <= $5 AND known_at <= $5
             ORDER BY period_end ASC, known_at DESC",
        )
        .bind(entity_id)
        .bind(metric)
        .bind(series_kind)
        .bind(dims_filter)
        .bind(cutoff)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                serde_json::json!({
                    "id": r.get::<i64, _>("id"),
                    "metric": r.get::<String, _>("metric"),
                    "period_end": r.get::<chrono::NaiveDate, _>("period_end"),
                    "value": r.get::<f64, _>("value"),
                    "unit": r.get::<Option<String>, _>("unit"),
                    "series_kind": r.get::<String, _>("series_kind"),
                    "dims": r.get::<Value, _>("dims"),
                    "valid_at": r.get::<DateTime<Utc>, _>("valid_at"),
                })
            })
            .collect())
    }

    // ── Global Trial Registry & Holdout Data Vault (Track B1) ───────────────

    pub async fn record_trial(&self, t: NewTrial) -> Result<(TrialRow, MultipleTestingReport)> {
        let id = Uuid::new_v4();
        let row = sqlx::query(
            "INSERT INTO trial_registry
                (id, project_id, hypothesis, author, git_sha, data_snapshot_id,
                 observed_sharpe, n_obs, skewness, kurtosis, p_value, lookahead_clean, params)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)
             RETURNING id, project_id, hypothesis, author, observed_sharpe, n_obs, lookahead_clean, created_at",
        )
        .bind(id)
        .bind(t.project_id)
        .bind(&t.hypothesis)
        .bind(&t.author)
        .bind(&t.git_sha)
        .bind(&t.data_snapshot_id)
        .bind(t.observed_sharpe)
        .bind(t.n_obs)
        .bind(t.skewness)
        .bind(t.kurtosis)
        .bind(t.p_value)
        .bind(t.lookahead_clean)
        .bind(&t.params)
        .fetch_one(&self.pool)
        .await?;

        let sharpes: Vec<f64> =
            sqlx::query_scalar("SELECT observed_sharpe FROM trial_registry WHERE project_id = $1")
                .bind(t.project_id)
                .fetch_all(&self.pool)
                .await?;
        let count = sharpes.len().max(1);
        let mean = sharpes.iter().sum::<f64>() / count as f64;
        let var = sharpes.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / count as f64;
        let std_sr = var.sqrt().max(0.15);
        let report = deflated_sharpe_report(
            t.observed_sharpe,
            t.n_obs.max(2) as usize,
            count,
            std_sr,
            t.skewness,
            t.kurtosis,
            &[],
        );

        Ok((
            TrialRow {
                id: row.get("id"),
                project_id: row.get("project_id"),
                hypothesis: row.get("hypothesis"),
                author: row.get("author"),
                observed_sharpe: row.get("observed_sharpe"),
                n_obs: row.get("n_obs"),
                lookahead_clean: row.get("lookahead_clean"),
                created_at: row.get("created_at"),
            },
            report,
        ))
    }

    pub async fn configure_holdout_vault(
        &self,
        project_id: Uuid,
        partition_hash: &str,
        max_queries: i32,
    ) -> Result<HoldoutVaultRow> {
        let r = sqlx::query(
            "INSERT INTO holdout_vaults (project_id, partition_hash, max_queries, queries_used)
             VALUES ($1, $2, $3, 0)
             ON CONFLICT (project_id) DO UPDATE
               SET partition_hash = EXCLUDED.partition_hash, max_queries = EXCLUDED.max_queries, updated_at = now()
             RETURNING project_id, partition_hash, max_queries, queries_used",
        )
        .bind(project_id)
        .bind(partition_hash)
        .bind(max_queries.max(1))
        .fetch_one(&self.pool)
        .await?;
        let max_q: i32 = r.get("max_queries");
        let used: i32 = r.get("queries_used");
        Ok(HoldoutVaultRow {
            project_id: r.get("project_id"),
            partition_hash: r.get("partition_hash"),
            max_queries: max_q,
            queries_used: used,
            remaining: (max_q - used).max(0),
        })
    }

    /// Atomically consume one holdout evaluation query; fails closed when budget is exhausted.
    pub async fn consume_holdout_query(&self, project_id: Uuid) -> Result<HoldoutVaultRow> {
        let r = sqlx::query(
            "UPDATE holdout_vaults
             SET queries_used = queries_used + 1, updated_at = now()
             WHERE project_id = $1 AND queries_used < max_queries
             RETURNING project_id, partition_hash, max_queries, queries_used",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(r) = r else {
            return Err(anyhow!(
                "holdout vault query budget exhausted or vault not configured for project {project_id}"
            ));
        };
        let max_q: i32 = r.get("max_queries");
        let used: i32 = r.get("queries_used");
        Ok(HoldoutVaultRow {
            project_id: r.get("project_id"),
            partition_hash: r.get("partition_hash"),
            max_queries: max_q,
            queries_used: used,
            remaining: (max_q - used).max(0),
        })
    }

    // ── Execution Envelopes (Track C/D) ─────────────────────────────────────

    pub async fn upsert_execution_envelope(
        &self,
        project_id: Uuid,
        env: &ExecutionEnvelope,
        updated_by: &str,
    ) -> Result<Uuid> {
        let id = Uuid::new_v4();
        let saved: Uuid = sqlx::query_scalar(
            "INSERT INTO execution_envelopes
                (id, project_id, name, asset_class, max_order_usd, max_daily_usd,
                 min_edge_bps, max_ambiguity_score, enabled, kill_switch, updated_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
             ON CONFLICT (project_id, name) DO UPDATE
               SET asset_class = EXCLUDED.asset_class,
                   max_order_usd = EXCLUDED.max_order_usd,
                   max_daily_usd = EXCLUDED.max_daily_usd,
                   min_edge_bps = EXCLUDED.min_edge_bps,
                   max_ambiguity_score = EXCLUDED.max_ambiguity_score,
                   enabled = EXCLUDED.enabled,
                   kill_switch = EXCLUDED.kill_switch,
                   updated_by = EXCLUDED.updated_by,
                   updated_at = now()
             RETURNING id",
        )
        .bind(id)
        .bind(project_id)
        .bind(&env.name)
        .bind(&env.asset_class)
        .bind(env.max_order_usd)
        .bind(env.max_daily_usd)
        .bind(env.min_edge_bps)
        .bind(env.max_ambiguity_score as i32)
        .bind(env.enabled)
        .bind(env.kill_switch)
        .bind(updated_by)
        .fetch_one(&self.pool)
        .await?;
        Ok(saved)
    }

    /// Evaluate and, if auto-approved, atomically charge daily envelope capacity.
    pub async fn check_and_charge_envelope(
        &self,
        project_id: Uuid,
        name: &str,
        notional_usd: f64,
        expected_edge_bps: f64,
        ambiguity_score: u32,
        session_tainted: bool,
    ) -> Result<EnvelopeDecision> {
        let mut tx = self.pool.begin().await?;
        let r = sqlx::query(
            "SELECT id, name, asset_class, max_order_usd, max_daily_usd, daily_used_usd,
                    min_edge_bps, max_ambiguity_score, enabled, kill_switch
             FROM execution_envelopes
             WHERE project_id = $1 AND name = $2
             FOR UPDATE",
        )
        .bind(project_id)
        .bind(name)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(r) = r else {
            return Ok(EnvelopeDecision {
                auto_execute: false,
                route: "awaiting_approval".into(),
                reasons: vec![format!("No execution envelope named '{name}' configured")],
            });
        };
        let env = ExecutionEnvelope {
            name: r.get("name"),
            asset_class: r.get("asset_class"),
            max_order_usd: r.get("max_order_usd"),
            max_daily_usd: r.get("max_daily_usd"),
            min_edge_bps: r.get("min_edge_bps"),
            max_ambiguity_score: r.get::<i32, _>("max_ambiguity_score").max(0) as u32,
            enabled: r.get("enabled"),
            kill_switch: r.get("kill_switch"),
        };
        let daily_used: f64 = r.get("daily_used_usd");
        let decision = evaluate_execution_envelope(
            &env,
            &EnvelopeCheckInput {
                notional_usd,
                daily_used_usd: daily_used,
                expected_edge_bps,
                ambiguity_score,
                session_tainted,
            },
        );
        if decision.auto_execute {
            let id: Uuid = r.get("id");
            sqlx::query(
                "UPDATE execution_envelopes SET daily_used_usd = daily_used_usd + $1, updated_at = now() WHERE id = $2",
            )
            .bind(notional_usd)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(decision)
    }

    // ── Prompt Versioning & Canary Rollout (Track X3) ───────────────────────

    pub async fn publish_prompt_version(
        &self,
        role_name: &str,
        prompt_text: &str,
        canary_weight: f64,
        active: bool,
        created_by: &str,
    ) -> Result<PromptVersionRow> {
        let next_v: i32 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM prompt_versions WHERE role_name = $1",
        )
        .bind(role_name)
        .fetch_one(&self.pool)
        .await?;
        let id = Uuid::new_v4();
        let r = sqlx::query(
            "INSERT INTO prompt_versions (id, role_name, version, prompt_text, canary_weight, active, created_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7)
             RETURNING id, role_name, version, prompt_text, canary_weight, active, created_by, created_at",
        )
        .bind(id)
        .bind(role_name)
        .bind(next_v)
        .bind(prompt_text)
        .bind(canary_weight.clamp(0.0, 1.0))
        .bind(active)
        .bind(created_by)
        .fetch_one(&self.pool)
        .await?;
        Ok(PromptVersionRow {
            id: r.get("id"),
            role_name: r.get("role_name"),
            version: r.get("version"),
            prompt_text: r.get("prompt_text"),
            canary_weight: r.get("canary_weight"),
            active: r.get("active"),
            created_by: r.get("created_by"),
            created_at: r.get("created_at"),
        })
    }

    pub async fn list_prompt_versions(
        &self,
        role_name: Option<&str>,
    ) -> Result<Vec<PromptVersionRow>> {
        let rows = sqlx::query(
            "SELECT id, role_name, version, prompt_text, canary_weight, active, created_by, created_at
             FROM prompt_versions
             WHERE ($1::text IS NULL OR role_name = $1)
             ORDER BY role_name, version DESC",
        )
        .bind(role_name)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| PromptVersionRow {
                id: r.get("id"),
                role_name: r.get("role_name"),
                version: r.get("version"),
                prompt_text: r.get("prompt_text"),
                canary_weight: r.get("canary_weight"),
                active: r.get("active"),
                created_by: r.get("created_by"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    // ── Catalyst Calendar (Tracks A3, D3, E2, F1) ───────────────────────────

    #[allow(clippy::too_many_arguments)]
    pub async fn add_catalyst(
        &self,
        project_id: Uuid,
        asset_class: &str,
        entity_ref: &str,
        title: &str,
        event_kind: &str,
        scheduled_at: DateTime<Utc>,
        pre_days: i32,
        metadata: Value,
        created_by: &str,
    ) -> Result<CatalystRow> {
        let id = Uuid::new_v4();
        let r = sqlx::query(
            "INSERT INTO catalyst_events
                (id, project_id, asset_class, entity_ref, title, event_kind, scheduled_at, pre_days, metadata, created_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
             RETURNING id, project_id, asset_class, entity_ref, title, event_kind, scheduled_at, pre_days, status, metadata",
        )
        .bind(id)
        .bind(project_id)
        .bind(asset_class)
        .bind(entity_ref)
        .bind(title)
        .bind(event_kind)
        .bind(scheduled_at)
        .bind(pre_days)
        .bind(metadata)
        .bind(created_by)
        .fetch_one(&self.pool)
        .await?;
        Ok(CatalystRow {
            id: r.get("id"),
            project_id: r.get("project_id"),
            asset_class: r.get("asset_class"),
            entity_ref: r.get("entity_ref"),
            title: r.get("title"),
            event_kind: r.get("event_kind"),
            scheduled_at: r.get("scheduled_at"),
            pre_days: r.get("pre_days"),
            status: r.get("status"),
            metadata: r.get("metadata"),
        })
    }

    pub async fn list_catalysts(&self, project_id: Uuid) -> Result<Vec<CatalystRow>> {
        let rows = sqlx::query(
            "SELECT id, project_id, asset_class, entity_ref, title, event_kind, scheduled_at, pre_days, status, metadata
             FROM catalyst_events WHERE project_id = $1 ORDER BY scheduled_at ASC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| CatalystRow {
                id: r.get("id"),
                project_id: r.get("project_id"),
                asset_class: r.get("asset_class"),
                entity_ref: r.get("entity_ref"),
                title: r.get("title"),
                event_kind: r.get("event_kind"),
                scheduled_at: r.get("scheduled_at"),
                pre_days: r.get("pre_days"),
                status: r.get("status"),
                metadata: r.get("metadata"),
            })
            .collect())
    }

    // ── Interactive Mid-Flight Steering (Track X2) ──────────────────────────

    pub async fn push_agent_steering(
        &self,
        agent_id: Uuid,
        kind: &str,
        message: &str,
        issued_by: &str,
    ) -> Result<i64> {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO agent_steering (agent_id, kind, message, issued_by)
             VALUES ($1, $2, $3, $4) RETURNING id",
        )
        .bind(agent_id)
        .bind(kind)
        .bind(message)
        .bind(issued_by)
        .fetch_one(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn pop_agent_steering(&self, agent_id: Uuid) -> Result<Vec<SteeringCmd>> {
        let rows = sqlx::query(
            "UPDATE agent_steering SET consumed = true
             WHERE agent_id = $1 AND consumed = false
             RETURNING id, agent_id, kind, message, issued_by, created_at",
        )
        .bind(agent_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| SteeringCmd {
                id: r.get("id"),
                agent_id: r.get("agent_id"),
                kind: r.get("kind"),
                message: r.get("message"),
                issued_by: r.get("issued_by"),
                created_at: r.get("created_at"),
            })
            .collect())
    }
}
