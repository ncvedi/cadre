//! Document-intelligence tools: tables with cell coordinates, filing redlines
//! and research-matrix cells.

use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use cadre_core::redline::Change;
use cadre_core::ToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::builtin::{obj, parse};
use super::{Tool, ToolCx, ToolOutput};

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(ReadTable),
        Arc::new(CompareFilings),
        Arc::new(FillMatrixCell),
    ]
}

async fn visible_source(cx: &ToolCx<'_>, id: Uuid) -> Result<cadre_store::Source> {
    let s = cx.store.get_source(id).await?;
    if s.classification > cx.agent.role.clearance {
        bail!("source {id} is above your clearance");
    }
    if let Some(p) = s.project_id {
        if p != cx.agent.project.id {
            bail!("source {id} belongs to another project");
        }
    }
    Ok(s)
}

#[derive(Deserialize)]
struct ReadTableIn {
    source_id: Uuid,
    #[serde(default)]
    table: Option<i32>,
}

tool!(ReadTable, "read_table",
    "Read the tables parsed from a stored document with their page and cell coordinates (table, row, column). Without table, lists every table with its page and first row. Quote a cell's exact text in record_claim and the claim will cite that cell.",
    obj(json!({"source_id": {"type": "string"}, "table": {"type": "integer", "minimum": 1}}), &["source_id"]),
    |cx, input| {
        let i: ReadTableIn = parse(input)?;
        let src = visible_source(cx, i.source_id).await?;
        let segs = cx.store.source_segments(src.id, None).await?;
        let chars: Vec<char> = src.content.chars().collect();
        let text_of = |a: i32, b: i32| -> String { chars[(a.max(0) as usize).min(chars.len())..(b.max(0) as usize).min(chars.len())].iter().collect() };
        let cells: Vec<_> = segs.iter().filter(|s| s.kind == "table_cell").collect();
        if cells.is_empty() {
            return Ok(ToolOutput::ok("This document has no parsed tables.").with_label(src.classification));
        }
        let mut out = String::new();
        match i.table {
            None => {
                let mut tables: Vec<i32> = cells.iter().filter_map(|c| c.table_no).collect();
                tables.dedup();
                for t in tables {
                    let first: Vec<String> = cells.iter().filter(|c| c.table_no == Some(t) && c.row_no == Some(0)).map(|c| text_of(c.char_start, c.char_end)).collect();
                    let rows = cells.iter().filter(|c| c.table_no == Some(t)).filter_map(|c| c.row_no).max().unwrap_or(0) + 1;
                    let page = cells.iter().find(|c| c.table_no == Some(t)).map(|c| c.page).unwrap_or(1);
                    out.push_str(&format!("table {t} (page {page}, {rows} rows): {}\n", first.join(" | ")));
                }
            }
            Some(t) => {
                let mine: Vec<_> = cells.iter().filter(|c| c.table_no == Some(t)).collect();
                if mine.is_empty() {
                    bail!("no table {t} in this document");
                }
                out.push_str(&format!("table {t}, page {}\n", mine[0].page));
                let mut row = -1;
                for c in mine {
                    if c.row_no != Some(row) {
                        if row >= 0 {
                            out.push('\n');
                        }
                        row = c.row_no.unwrap_or(0);
                        out.push_str(&format!("r{row}: "));
                    } else {
                        out.push_str(" | ");
                    }
                    out.push_str(&format!("[c{}] {}", c.col_no.unwrap_or(0), text_of(c.char_start, c.char_end)));
                }
                out.push('\n');
            }
        }
        let mut o = ToolOutput::ok(out).with_label(src.classification);
        if src.tainted {
            o = o.untrusted(format!("source {}", src.id));
        }
        Ok(o)
    }
);

#[derive(Deserialize)]
struct CompareIn {
    #[serde(default)]
    previous: Option<Uuid>,
    current: Uuid,
    #[serde(default)]
    threshold: Option<f64>,
}

/// Render a redline for an agent: material sections first, each change on a line.
pub fn render_redline(r: &cadre_core::redline::Redline, max_changes: usize) -> String {
    let mut out = format!(
        "Material sections: {}\nmax materiality {:.2}\n",
        if r.material.is_empty() {
            "none".to_string()
        } else {
            r.material.join(", ")
        },
        r.max_materiality
    );
    let mut secs: Vec<_> = r
        .sections
        .iter()
        .filter(|s| !s.changes.is_empty())
        .collect();
    secs.sort_by(|a, b| b.materiality.total_cmp(&a.materiality));
    for s in secs {
        out.push_str(&format!(
            "\n## {} ({}) materiality {:.2}, {:.0}% of sentences changed{}\n",
            s.title,
            s.key,
            s.materiality,
            s.change_ratio * 100.0,
            if s.flags.is_empty() {
                String::new()
            } else {
                format!("; flags: {}", s.flags.join(", "))
            }
        ));
        for c in s.changes.iter().take(max_changes) {
            match c {
                Change::Added { text } => out.push_str(&format!("+ {text}\n")),
                Change::Removed { text } => out.push_str(&format!("- {text}\n")),
                Change::Changed { redline, .. } => out.push_str(&format!("~ {redline}\n")),
            }
        }
        if s.changes.len() > max_changes {
            out.push_str(&format!(
                "… {} more changes\n",
                s.changes.len() - max_changes
            ));
        }
    }
    out
}

tool!(CompareFilings, "compare_filings",
    "Redline two stored filings section by section (Risk Factors, MD&A, Controls, Legal, notes ...): sentence-level adds, removals and word-level changes, with a materiality score per section from what changed (new risk factors, material weakness, going concern, impairments, covenants, changed concentration figures). Without previous, uses the entity's prior filing of the same form. Material changes are saved and raise a filing_redline signal.",
    obj(json!({"previous": {"type": "string"}, "current": {"type": "string"}, "threshold": {"type": "number", "minimum": 0, "maximum": 1}}), &["current"]),
    |cx, input| {
        let i: CompareIn = parse(input)?;
        let cur = visible_source(cx, i.current).await?;
        let prev = match i.previous {
            Some(p) => p,
            None => cx.store.previous_filing(cur.id).await?.ok_or_else(|| anyhow!("no earlier filing of the same form for this entity; pass previous"))?,
        };
        let prev_src = visible_source(cx, prev).await?;
        let (id, signal, r) = cx.store.redline_sources(prev, cur.id, i.threshold.unwrap_or(0.35), &cx.agent.actor()).await?;
        let mut text = format!("Redline {id}: {} → {}\n", prev_src.title, cur.title);
        if let Some(s) = signal {
            text.push_str(&format!("Signal {s} raised for the material sections.\n"));
        }
        text.push_str(&render_redline(&r, 12));
        let label = prev_src.classification.max(cur.classification);
        let mut o = ToolOutput::ok(text).with_label(label);
        if prev_src.tainted || cur.tainted {
            o = o.untrusted("filing text from an untrusted origin");
        }
        Ok(o)
    }
);

#[derive(Deserialize)]
struct FillIn {
    cell: Uuid,
    #[serde(default)]
    claim_id: Option<Uuid>,
    #[serde(default)]
    not_found: Option<String>,
}

tool!(FillMatrixCell, "fill_matrix_cell",
    "Bind your research-matrix cell (the Matrix cell id in your task) to the verified claim that answers it, or mark it not_found with the reason. Only claims you recorded in this task, and only verified ones, are accepted.",
    obj(json!({"cell": {"type": "string"}, "claim_id": {"type": "string"}, "not_found": {"type": "string"}}), &["cell"]),
    |cx, input| {
        let i: FillIn = parse(input)?;
        let m = cx.store.fill_matrix_cell(i.cell, cx.agent.task.id, i.claim_id, i.not_found.as_deref()).await?;
        cx.store.log(cadre_store::NewEvent::new("matrix_cell_filled", cx.agent.actor())
            .project(cx.agent.project.id).task(cx.agent.task.id).agent(cx.agent.agent_id)
            .payload(json!({"matrix": m, "cell": i.cell, "claim": i.claim_id, "not_found": i.not_found}))).await?;
        Ok(ToolOutput::ok(match i.claim_id {
            Some(c) => format!("Cell {} filled with claim {c}. Submit for review when done.", i.cell),
            None => format!("Cell {} marked not found. Submit for review with your reasoning.", i.cell),
        }))
    }
);
