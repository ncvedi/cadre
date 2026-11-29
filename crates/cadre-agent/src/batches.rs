//! Running Message Batch jobs, and extraction sweeps built on them.
//!
//! A sweep sends one single-turn request per stored source ("extract these
//! metrics, quoting the exact text") through the batch API at half price.
//! When the batch ends, every returned figure is recorded as a claim against
//! its source and verified mechanically like any agent's claim: figures whose
//! quote is not in the source, or whose value is not in the quote, fail and
//! never reach the metric store.

use std::sync::Arc;

use anyhow::{anyhow, Result};
use cadre_core::{Classification, NewTask, TaskKind};
use cadre_gateway::model::batch::{BatchProvider, BATCH_DISCOUNT};
use cadre_gateway::Prices;
use cadre_store::{NewClaim, Store};
use serde_json::{json, Value};
use uuid::Uuid;

pub fn provider_from_env() -> Arc<dyn BatchProvider> {
    match std::env::var("ANTHROPIC_API_KEY") {
        Ok(k) if !k.is_empty() && std::env::var("CADRE_MODEL").as_deref() != Ok("mock") => {
            Arc::new(cadre_gateway::model::batch::AnthropicBatches::new(
                k,
                std::env::var("ANTHROPIC_BASE_URL").ok(),
            ))
        }
        _ => Arc::new(cadre_gateway::model::batch::MockBatches::default()),
    }
}

/// Build an extraction sweep over sources: one request per source.
#[allow(clippy::too_many_arguments)]
pub async fn create_sweep(
    store: &Store,
    project_id: Uuid,
    name: &str,
    model: &str,
    source_ids: &[Uuid],
    metrics: &[String],
    instructions: &str,
    actor: &str,
) -> Result<Uuid> {
    let mut reqs = vec![];
    for (i, sid) in source_ids.iter().enumerate() {
        let s = store.get_source(*sid).await?;
        let text: String = s.content.chars().take(150_000).collect();
        let prompt = format!(
            "{instructions}\nMetrics: {}\n\nReturn only a JSON array of objects {{\"metric\", \"value\", \"unit\", \"period_end\" (YYYY-MM-DD, if stated), \"quote\"}} \
             where quote is the exact text from the document that states the value. Omit metrics the document does not state.\n\n\
             <document title=\"{}\">\n{text}\n</document>",
            metrics.join(", "),
            s.title.replace('"', "'")
        );
        let params = json!({"model": model, "max_tokens": 2000, "messages": [{"role": "user", "content": prompt}]});
        reqs.push((format!("src-{i:05}"), params, Some(*sid)));
    }
    store
        .create_batch_job(
            Some(project_id),
            &format!("sweep:{name}"),
            model,
            &reqs,
            actor,
        )
        .await
}

/// Advance every active job one step. Returns the number of jobs that ended.
pub async fn advance(
    store: &Store,
    provider: &dyn BatchProvider,
    prices: &Prices,
) -> Result<usize> {
    let mut ended = 0;
    for id in store.batch_jobs_active().await? {
        let job = store.batch_job(id).await?;
        let status = job["status"].as_str().unwrap_or("");
        match status {
            "pending" => {
                let reqs: Vec<(String, Value)> = store
                    .batch_requests(id)
                    .await?
                    .into_iter()
                    .map(|r| (r.custom_id, r.params))
                    .collect();
                match provider.submit(&reqs).await {
                    Ok(pid) => {
                        store
                            .batch_set_status(id, "submitted", Some(&pid), None)
                            .await?
                    }
                    Err(e) => {
                        store
                            .batch_set_status(id, "failed", None, Some(&e.to_string()))
                            .await?
                    }
                }
            }
            "submitted" | "in_progress" => {
                let pid = job["provider_id"]
                    .as_str()
                    .ok_or_else(|| anyhow!("batch {id} has no provider id"))?
                    .to_string();
                let st = provider.status(&pid).await?;
                if !st.ended {
                    if status != "in_progress" {
                        store
                            .batch_set_status(id, "in_progress", None, None)
                            .await?;
                    }
                    continue;
                }
                let model = job["model"].as_str().unwrap_or("").to_string();
                for r in provider.results(&pid).await? {
                    let usage = r.usage();
                    let cost =
                        (prices.cost_micros(&model, &usage) as f64 * BATCH_DISCOUNT).round() as i64;
                    store
                        .batch_record_result(
                            id,
                            &r.custom_id,
                            &r.status,
                            &json!({"message": r.message, "error": r.error}),
                            r.text().as_deref(),
                            &json!(usage),
                            cost,
                        )
                        .await?;
                }
                store.batch_set_status(id, "ended", None, None).await?;
                if job["name"].as_str().unwrap_or("").starts_with("sweep:") {
                    if let Some(p) = job["project_id"]
                        .as_str()
                        .and_then(|p| Uuid::parse_str(p).ok())
                    {
                        post_process_sweep(store, id, p).await?;
                    }
                }
                ended += 1;
            }
            _ => {}
        }
    }
    Ok(ended)
}

/// Pull the first JSON array out of a model's reply.
fn json_array(text: &str) -> Option<Vec<Value>> {
    let a = text.find('[')?;
    let b = text.rfind(']')?;
    serde_json::from_str(&text[a..=b]).ok()
}

/// Record every extracted figure as a claim under a sweep task and verify it.
/// Returns (verified, failed).
pub async fn post_process_sweep(
    store: &Store,
    job_id: Uuid,
    project_id: Uuid,
) -> Result<(usize, usize)> {
    let job = store.batch_job(job_id).await?;
    let mut t = NewTask::new(
        project_id,
        format!("Batch {}", job["name"].as_str().unwrap_or("sweep")),
        "Claims extracted by a message-batch sweep, verified mechanically.",
    );
    t.kind = TaskKind::Analysis;
    t.created_by = "system:batch".into();
    t.priority = -1000;
    let task = store.create_task(&t).await?;
    // A record-keeping task: its claims belong to it, but no agent works it.
    store.cancel_task(task.id, "system:batch").await?;
    let (mut ok, mut bad) = (0, 0);
    for r in store.batch_requests(job_id).await? {
        let (Some(text), Some(sid)) = (r.output_text.as_deref(), r.source_id) else {
            continue;
        };
        let src = store.get_source(sid).await?;
        for f in json_array(text).unwrap_or_default() {
            let (Some(metric), Some(value), Some(quote)) = (
                f["metric"].as_str(),
                f["value"].as_f64(),
                f["quote"].as_str(),
            ) else {
                continue;
            };
            let c = store
                .record_claim(&NewClaim {
                    project_id,
                    task_id: Some(task.id),
                    entity_id: src.entity_id,
                    metric: Some(metric.to_string()),
                    statement: format!("{metric} = {value} per {}", src.title),
                    value: Some(value),
                    unit: f["unit"].as_str().map(String::from),
                    period: None,
                    period_end: f["period_end"]
                        .as_str()
                        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
                    source_id: Some(sid),
                    quote: Some(quote.to_string()),
                    formula: None,
                    inputs: Default::default(),
                    confidence: None,
                    classification: src.classification.max(Classification::Internal),
                    tainted: src.tainted,
                    author: format!("batch:{job_id}"),
                })
                .await;
            match c {
                Ok(c) if c.status == "verified" => ok += 1,
                _ => bad += 1,
            }
        }
    }
    store
        .log(
            cadre_store::NewEvent::new("batch_sweep_processed", "system:batch")
                .project(project_id)
                .task(task.id)
                .payload(json!({"job": job_id, "verified": ok, "failed": bad})),
        )
        .await?;
    Ok((ok, bad))
}
