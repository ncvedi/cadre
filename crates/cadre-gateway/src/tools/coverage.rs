//! Coverage tools: theses with kill criteria, evidence for and against, and
//! fan-out of one task template over many items.

use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use cadre_core::coverage::render;
use cadre_core::{micros_to_usd, usd_to_micros, NewTask, TaskKind, ToolSpec};
use cadre_store::NewThesis;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::builtin::{obj, parse};
use super::{Tool, ToolCx, ToolOutput};

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(CreateThesis),
        Arc::new(UpdateThesis),
        Arc::new(AddThesisEvidence),
        Arc::new(CreateSubtasks),
    ]
}

tool!(screened CreateThesis, "create_thesis",
    "Record an investment thesis as a first-class object: statement, mechanism, positions it supports, a pre-mortem (how it most likely fails), a confidence (0-1), and criteria tied to metrics in the metric store. Kill criteria are written as the condition that kills the thesis (metric op threshold, e.g. hbm_price_yoy < 0); they are re-checked whenever the metric updates, and a breach pages the team.",
    obj(json!({
        "title": {"type": "string"},
        "statement": {"type": "string"},
        "mechanism": {"type": "string"},
        "positions": {"type": "array", "items": {"type": "string"}},
        "premortem": {"type": "string"},
        "confidence": {"type": "number", "minimum": 0, "maximum": 1},
        "criteria": {"type": "array", "items": {"type": "object", "properties": {
            "kind": {"type": "string", "enum": ["kill", "kpi"]},
            "description": {"type": "string"},
            "entity": {"type": "string"},
            "metric": {"type": "string"},
            "op": {"type": "string", "enum": ["<", "<=", ">", ">="]},
            "threshold": {"type": "number"},
            "warn_margin": {"type": "number"}
        }, "required": ["description", "metric", "op", "threshold"]}}
    }), &["title", "statement"]),
    |cx, input| {
        let mut t: NewThesis = parse(input)?;
        let row = cx.store.get_agent(cx.agent.agent_id).await?;
        t.classification = Some(row.max_label.max(cx.agent.task.classification));
        let saved = cx.store.create_thesis(cx.agent.project.id, &t, &cx.agent.actor()).await?;
        let states: Vec<String> = saved.criteria.iter().map(|c| format!("{} [{}]: {}", c.kind, c.state, c.description)).collect();
        Ok(ToolOutput::ok(format!("Thesis {} created.\n{}", saved.id, states.join("\n"))))
    }
);

#[derive(Deserialize)]
struct UpdateIn {
    thesis_id: Uuid,
    #[serde(default)]
    confidence: Option<f32>,
    #[serde(default)]
    status: Option<String>,
    note: String,
}

tool!(screened UpdateThesis, "update_thesis",
    "Change a thesis's confidence or status (active, at_risk, killed, closed) with a note explaining why, citing the evidence. Every change is kept in the audit log.",
    obj(json!({
        "thesis_id": {"type": "string"},
        "confidence": {"type": "number", "minimum": 0, "maximum": 1},
        "status": {"type": "string", "enum": ["active", "at_risk", "killed", "closed"]},
        "note": {"type": "string"}
    }), &["thesis_id", "note"]),
    |cx, input| {
        let i: UpdateIn = parse(input)?;
        let t = cx.store.get_thesis(i.thesis_id).await?;
        if t.project_id != cx.agent.project.id {
            bail!("thesis {} belongs to another project", i.thesis_id);
        }
        let t = cx.store.update_thesis(i.thesis_id, i.confidence, i.status.as_deref(), &i.note, &cx.agent.actor()).await?;
        Ok(ToolOutput::ok(format!("Thesis {} is {} at confidence {:.2}.", t.title, t.status, t.confidence)).with_label(t.classification))
    }
);

#[derive(Deserialize)]
struct EvidenceIn {
    thesis_id: Uuid,
    direction: String,
    note: String,
    #[serde(default)]
    claim_id: Option<Uuid>,
    #[serde(default)]
    weight: Option<f32>,
}

tool!(screened AddThesisEvidence, "add_thesis_evidence",
    "Attach evidence for or against a thesis, ideally a verified claim (claim_id) with a note on why it matters. Disconfirming evidence is as valuable as confirming evidence: record it.",
    obj(json!({
        "thesis_id": {"type": "string"},
        "direction": {"type": "string", "enum": ["for", "against"]},
        "note": {"type": "string"},
        "claim_id": {"type": "string"},
        "weight": {"type": "number", "minimum": 0, "maximum": 10}
    }), &["thesis_id", "direction", "note"]),
    |cx, input| {
        let i: EvidenceIn = parse(input)?;
        let t = cx.store.get_thesis(i.thesis_id).await?;
        if t.project_id != cx.agent.project.id {
            bail!("thesis {} belongs to another project", i.thesis_id);
        }
        let row = cx.store.get_agent(cx.agent.agent_id).await?;
        let id = cx.store.add_thesis_evidence(i.thesis_id, i.claim_id, &i.direction, i.weight.unwrap_or(1.0), &i.note, &cx.agent.actor(), row.tainted).await?;
        Ok(ToolOutput::ok(format!("Evidence {id} recorded {} \"{}\".", i.direction, t.title)).with_label(t.classification))
    }
);

#[derive(Deserialize)]
struct Template {
    title: String,
    goal: String,
    #[serde(default)]
    acceptance: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    budget_usd: Option<f64>,
    #[serde(default)]
    high_stakes: bool,
}

#[derive(Deserialize)]
struct FanOutIn {
    template: Template,
    items: Vec<Value>,
}

tool!(screened CreateSubtasks, "create_subtasks",
    "Fan one task template out over many items in a single call (up to 200), e.g. the same earnings-delta analysis for every covered issuer. Placeholders: {{item}} for a string item, or {{item.field}} for object items. Use wait_for_subtasks afterwards.",
    obj(json!({
        "template": {"type": "object", "properties": {
            "title": {"type": "string"}, "goal": {"type": "string"}, "acceptance": {"type": "string"},
            "kind": {"type": "string", "enum": ["code", "analysis", "document", "action", "workstream"]},
            "budget_usd": {"type": "number"}, "high_stakes": {"type": "boolean"}
        }, "required": ["title", "goal"]},
        "items": {"type": "array", "items": {}, "maxItems": 200}
    }), &["template", "items"]),
    |cx, input| {
        let i: FanOutIn = parse(input)?;
        if i.items.is_empty() || i.items.len() > 200 {
            bail!("give between 1 and 200 items");
        }
        let kind = match i.template.kind.as_deref() {
            Some(k) => TaskKind::parse(k).ok_or_else(|| anyhow!("unknown kind {k}"))?,
            None => TaskKind::Analysis,
        };
        if kind == TaskKind::Goal {
            bail!("subtasks cannot be goals; use workstream");
        }
        let parent = &cx.agent.task;
        let budget = usd_to_micros(i.template.budget_usd.unwrap_or(1.0));
        let total = budget.saturating_mul(i.items.len() as i64);
        let room = parent.budget_micros - parent.spent_micros;
        if total > room {
            bail!("{} subtasks at ${:.2} need ${:.2}, but this task has ${:.2} left; lower budget_usd or split the list",
                i.items.len(), micros_to_usd(budget), micros_to_usd(total), micros_to_usd(room));
        }
        let mut ids = vec![];
        for item in &i.items {
            let ctx = json!({"item": item});
            let t = cx.store.create_task(&NewTask {
                project_id: parent.project_id,
                parent_id: Some(parent.id),
                title: render(&i.template.title, &ctx),
                goal: render(&i.template.goal, &ctx),
                acceptance: render(&i.template.acceptance, &ctx),
                kind,
                priority: parent.priority,
                classification: parent.classification,
                high_stakes: i.template.high_stakes,
                budget_micros: budget,
                depends_on: vec![],
                created_by: cx.agent.actor(),
            }).await?;
            ids.push(t.id.to_string());
        }
        Ok(ToolOutput::ok(format!("Created {} subtasks: {}", ids.len(), ids.join(", "))))
    }
);
