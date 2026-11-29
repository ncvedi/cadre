//! Deliverable tools: formula-verified Excel models and IC memo exports.

use std::sync::Arc;

use anyhow::{bail, Result};
use async_trait::async_trait;
use cadre_core::sheet::{Workbook, WorkbookSpec};
use cadre_core::{Classification, ToolSpec};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::builtin::{obj, parse};
use super::{Tool, ToolCx, ToolOutput};

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![Arc::new(BuildWorkbook), Arc::new(ExportMemo)]
}

/// Verify a workbook spec against the store's claims and, when it passes,
/// write the .xlsx. Returns (verification, provenance, file bytes if valid, label).
pub async fn verify_and_write(
    store: &cadre_store::Store,
    project_id: Uuid,
    max_label: Classification,
    spec: &WorkbookSpec,
) -> Result<(
    cadre_core::sheet::Verification,
    Option<Vec<u8>>,
    Classification,
)> {
    // Resolve every claim the spec binds, enforcing project and clearance.
    let mut ids: Vec<String> = vec![];
    for s in &spec.sheets {
        for v in s.cells.values() {
            if let Some(c) = v.get("claim").and_then(Value::as_str) {
                ids.push(c.to_string());
            }
        }
    }
    let mut values = std::collections::HashMap::new();
    let mut prov = vec![];
    let mut label = Classification::Internal;
    for id in &ids {
        let Ok(uuid) = Uuid::parse_str(id) else {
            continue;
        };
        let Ok(c) = store.get_claim(uuid).await else {
            continue;
        };
        if c.project_id != project_id || c.classification > max_label || c.status != "verified" {
            continue;
        }
        label = label.max(c.classification);
        if let Some(v) = c.value {
            values.insert(id.clone(), v);
        }
        let src = match c.source_id {
            Some(s) => store
                .get_source(s)
                .await
                .map(|s| s.title)
                .unwrap_or_default(),
            None => format!("derived: {}", c.formula.clone().unwrap_or_default()),
        };
        prov.push((id.clone(), c.statement.clone(), src));
    }
    let wb =
        Workbook::from_spec(spec, &|id| values.get(id).copied()).map_err(anyhow::Error::msg)?;
    let v = wb.verify();
    if !v.ok {
        return Ok((v, None, label));
    }
    // Provenance rows, keyed by the cells that bind each claim.
    let mut rows = vec![];
    for (si, s) in spec.sheets.iter().enumerate() {
        for (cell, val) in &s.cells {
            if let Some(c) = val.get("claim").and_then(Value::as_str) {
                if let Some((_, st, src)) = prov.iter().find(|(id, _, _)| id == c) {
                    rows.push((
                        format!("{}!{cell}", wb.sheet_names[si]),
                        c.to_string(),
                        st.clone(),
                        src.clone(),
                    ));
                }
            }
        }
    }
    let bytes = crate::office::xlsx(&wb, &v, &rows)?;
    Ok((v, Some(bytes), label))
}

tool!(BuildWorkbook, "build_workbook",
    "Build an Excel model whose numbers are checked in code. spec = {\"name\", \"sheets\": [{\"name\", \"cells\": {\"A1\": \"Revenue\", \"B1\": {\"claim\": \"<verified claim id>\"}, \"B2\": {\"value\": 0.21, \"input\": true, \"note\": \"tax rate assumption\"}, \"B3\": \"=B1*(1-B2)\"}}], \"outputs\": [\"Sheet!B3\"]}. Outputs must be live formulas (hardcoded outputs are rejected); every number a formula uses must be bound to a verified claim or declared as an assumption. The model is recalculated here and saved as an .xlsx with a provenance sheet; you get the computed outputs back.",
    obj(json!({"spec": {"type": "object"}}), &["spec"]),
    |cx, input| {
        #[derive(Deserialize)]
        struct In { spec: WorkbookSpec }
        let i: In = parse(input)?;
        let (v, bytes, label) = verify_and_write(cx.store, cx.agent.project.id, cx.agent.role.clearance, &i.spec).await?;
        let Some(bytes) = bytes else {
            return Ok(ToolOutput::err(format!("The workbook did not verify:\n- {}\nFix these and call build_workbook again.", v.problems.join("\n- "))));
        };
        let label = label.max(cx.agent.task.classification);
        let id = cx.store.save_artifact(cx.agent.project.id, Some(cx.agent.task.id), "workbook", &format!("{}.xlsx", i.spec.name), "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", &bytes,
            &json!({"outputs": v.outputs, "claims": v.claims_bound, "assumptions": v.assumptions.len()}), label, &cx.agent.actor()).await?;
        let outs = v.outputs.iter().map(|o| format!("{}!{} = {}", o.sheet, o.cell, o.value.map(|x| x.to_string()).or(o.text.clone()).unwrap_or_default())).collect::<Vec<_>>().join("\n");
        Ok(ToolOutput::ok(format!(
            "Workbook verified and saved as artifact {id} ({} bytes). {} claims bound, {} assumptions.\nOutputs:\n{outs}\nCite the outputs in your deliverable through claims derived from the same inputs (record_claim with a formula).",
            bytes.len(), v.claims_bound.len(), v.assumptions.len()
        )).with_label(label))
    }
);

tool!(ExportMemo, "export_memo",
    "Export an IC memo or tear sheet for a thesis: thesis, kill criteria, evidence for and against with clickable citations to verified claims, red-team findings, forecasts and risk impact. format: md, html, docx, pptx, typ (pdf when the platform has typst). Saved as an artifact.",
    obj(json!({"thesis_id": {"type": "string"}, "format": {"type": "string", "enum": ["md", "html", "docx", "pptx", "typ", "pdf"]}}), &["thesis_id"]),
    |cx, input| {
        #[derive(Deserialize)]
        struct In { thesis_id: Uuid, #[serde(default)] format: Option<String> }
        let i: In = parse(input)?;
        let m = crate::memo::build(cx.store, i.thesis_id, cx.agent.role.clearance).await?;
        let t = cx.store.get_thesis(i.thesis_id).await?;
        if t.project_id != cx.agent.project.id {
            bail!("thesis {} belongs to another project", i.thesis_id);
        }
        let fmt = i.format.unwrap_or_else(|| "docx".into());
        let (bytes, ct, ext) = crate::memo::render(&m, &fmt).await?;
        let id = cx.store.save_artifact(cx.agent.project.id, Some(cx.agent.task.id), "memo", &format!("IC memo - {}.{ext}", m.title), ct, &bytes,
            &json!({"thesis": i.thesis_id, "citations": m.cites.len(), "format": ext}), m.classification, &cx.agent.actor()).await?;
        Ok(ToolOutput::ok(format!("Memo saved as artifact {id} ({ext}, {} bytes, {} citations).", bytes.len(), m.cites.len())).with_label(m.classification))
    }
);
