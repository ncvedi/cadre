//! `cadre docs ...`: ingest documents, hybrid search, redlines and matrices
//! from the command line.

use std::path::PathBuf;

use anyhow::{anyhow, Result};
use cadre_core::{usd_to_micros, Classification};
use cadre_gateway::ingest::{embed_query, embedder_from_env, store_document, RawDoc};
use cadre_store::{NewMatrixColumn, NewMatrixRow, NewSource};
use clap::Subcommand;
use serde::Deserialize;
use uuid::Uuid;

use crate::config;

#[derive(Subcommand)]
pub enum DocCmd {
    /// Ingest a file (PDF, HTML, layout text, transcript or text) as a source.
    Ingest {
        file: PathBuf,
        #[arg(long)]
        project: Option<Uuid>,
        #[arg(long, default_value = "filing")]
        kind: String,
        #[arg(long)]
        title: Option<String>,
        /// html | pdf | layout_text | transcript | text (default: sniffed)
        #[arg(long)]
        format: Option<String>,
        #[arg(long)]
        entity: Option<String>,
        #[arg(long, default_value = "public")]
        classification: String,
        /// Publication date (YYYY-MM-DD).
        #[arg(long)]
        published: Option<String>,
    },
    /// Hybrid (full-text + vector) search over a project's sources.
    Search {
        project: Uuid,
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: i64,
    },
    /// Redline a filing against the previous one of the same form (or --previous).
    Redline {
        current: Uuid,
        #[arg(long)]
        previous: Option<Uuid>,
        #[arg(long, default_value_t = 0.35)]
        threshold: f64,
    },
    /// Create a research matrix from a JSON spec: {"name", "rows": [{"label", "entity"?, "source_id"?}], "columns": [{"question", "metric"?, "unit"?}]}.
    MatrixCreate {
        project: Uuid,
        spec: PathBuf,
        #[arg(long)]
        run: bool,
    },
    /// Fan out tasks for a matrix's empty or failed cells.
    MatrixRun {
        matrix: Uuid,
        #[arg(long)]
        all: bool,
    },
    /// Print a matrix as a table.
    MatrixShow { matrix: Uuid },
    /// Embed every source that has no vectors for the configured embedder.
    Reindex,
}

#[derive(Deserialize)]
struct Spec {
    name: String,
    #[serde(default)]
    description: String,
    rows: Vec<SpecRow>,
    columns: Vec<NewMatrixColumn>,
    #[serde(default)]
    budget_usd_per_cell: Option<f64>,
}

#[derive(Deserialize)]
struct SpecRow {
    label: String,
    #[serde(default)]
    entity: Option<String>,
    #[serde(default)]
    source_id: Option<Uuid>,
}

pub async fn run(c: DocCmd) -> Result<()> {
    let store = config::connect(4).await?;
    let embedder = embedder_from_env();
    let me = format!(
        "human:{}",
        std::env::var("USER").unwrap_or_else(|_| "cli".into())
    );
    match c {
        DocCmd::Ingest {
            file,
            project,
            kind,
            title,
            format,
            entity,
            classification,
            published,
        } => {
            let bytes = std::fs::read(&file)?;
            let raw = RawDoc::from_parts(format.as_deref(), None, Some(bytes))?;
            let entity_id = match entity.as_deref() {
                Some(r) => Some(
                    store
                        .resolve_entity(r)
                        .await?
                        .ok_or_else(|| anyhow!("no entity {r:?}"))?
                        .id,
                ),
                None => None,
            };
            let published_at = published
                .as_deref()
                .map(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d"))
                .transpose()?
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .map(|t| t.and_utc());
            let (id, new, doc) = store_document(
                &store,
                embedder.as_ref(),
                NewSource {
                    project_id: project,
                    kind: kind.clone(),
                    title: title.unwrap_or_else(|| {
                        file.file_name()
                            .map(|f| f.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    }),
                    url: None,
                    publisher: None,
                    entity_id,
                    published_at,
                    content: String::new(),
                    classification: Classification::parse(&classification)
                        .ok_or_else(|| anyhow!("unknown classification"))?,
                    tainted: false,
                    license: None,
                    added_by: me.clone(),
                },
                &raw,
            )
            .await?;
            let tables = doc
                .segments
                .iter()
                .filter_map(|s| s.cell.map(|c| c.table))
                .max()
                .unwrap_or(0);
            println!(
                "{} source {id}: {} format, {} pages, {} segments, {tables} tables, {} characters",
                if new { "stored" } else { "already stored as" },
                raw.format(),
                doc.pages,
                doc.segments.len(),
                doc.text.chars().count()
            );
            if new && kind == "filing" {
                if let Some(prev) = store.previous_filing(id).await? {
                    let (rid, signal, r) = store.redline_sources(prev, id, 0.35, &me).await?;
                    println!(
                        "redline {rid} against {prev}: material {:?}{}",
                        r.material,
                        signal.map(|s| format!(", signal {s}")).unwrap_or_default()
                    );
                }
            }
        }
        DocCmd::Search {
            project,
            query,
            limit,
        } => {
            let qv = embed_query(embedder.as_ref(), &query).await?;
            let hits = store
                .hybrid_search_sources(
                    project,
                    &query,
                    embedder.model(),
                    &qv,
                    Classification::Restricted,
                    None,
                    limit,
                )
                .await?;
            println!(
                "embedder {} · pgvector {}",
                embedder.model(),
                store.has_pgvector().await?
            );
            for h in hits {
                println!(
                    "{:.4}  fts#{:<3} vec#{:<3} {}  {}\n        {}",
                    h.score,
                    h.fts_rank
                        .map(|r| r.to_string())
                        .unwrap_or_else(|| "-".into()),
                    h.vector_rank
                        .map(|r| r.to_string())
                        .unwrap_or_else(|| "-".into()),
                    h.id,
                    h.title,
                    h.snippet.chars().take(200).collect::<String>()
                );
            }
        }
        DocCmd::Redline {
            current,
            previous,
            threshold,
        } => {
            let prev = match previous {
                Some(p) => p,
                None => store.previous_filing(current).await?.ok_or_else(|| {
                    anyhow!("no earlier filing of the same form; pass --previous")
                })?,
            };
            let (id, signal, r) = store.redline_sources(prev, current, threshold, &me).await?;
            println!(
                "redline {id}{}",
                signal.map(|s| format!(" · signal {s}")).unwrap_or_default()
            );
            println!(
                "{}",
                cadre_gateway::tools::documents::render_redline(&r, 20)
            );
        }
        DocCmd::MatrixCreate { project, spec, run } => {
            let s: Spec = serde_json::from_str(&std::fs::read_to_string(spec)?)?;
            let mut rows = vec![];
            for r in s.rows {
                let entity_id = match r.entity.as_deref() {
                    Some(e) => Some(
                        store
                            .resolve_entity(e)
                            .await?
                            .ok_or_else(|| anyhow!("no entity {e:?}"))?
                            .id,
                    ),
                    None => None,
                };
                rows.push(NewMatrixRow {
                    label: r.label,
                    entity_id,
                    source_id: r.source_id,
                });
            }
            let id = store
                .create_matrix(
                    project,
                    &s.name,
                    &s.description,
                    &rows,
                    &s.columns,
                    usd_to_micros(s.budget_usd_per_cell.unwrap_or(0.5)),
                    Classification::Internal,
                    &me,
                )
                .await?;
            println!("matrix {id}");
            if run {
                println!(
                    "{} tasks created",
                    store.run_matrix(id, false, &me).await?.len()
                );
            }
        }
        DocCmd::MatrixRun { matrix, all } => {
            println!(
                "{} tasks created",
                store.run_matrix(matrix, all, &me).await?.len()
            );
        }
        DocCmd::MatrixShow { matrix } => {
            let m = store.get_matrix(matrix).await?;
            let cols = m["columns"].as_array().cloned().unwrap_or_default();
            let cells = store.matrix_cells(matrix).await?;
            print!("{:<24}", "");
            for c in &cols {
                print!(
                    "{:<22}",
                    c["question"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(20)
                        .collect::<String>()
                );
            }
            println!();
            for r in m["rows"].as_array().cloned().unwrap_or_default() {
                print!(
                    "{:<24}",
                    r["label"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(22)
                        .collect::<String>()
                );
                for c in &cols {
                    let cell = cells.iter().find(|x| {
                        x.row_id.to_string() == r["id"].as_str().unwrap_or("")
                            && x.col_id.to_string() == c["id"].as_str().unwrap_or("")
                    });
                    let txt = match cell {
                        Some(x) if x.status == "filled" => format!(
                            "{} {}",
                            x.value.map(|v| v.to_string()).unwrap_or_default(),
                            x.unit.clone().unwrap_or_default()
                        ),
                        Some(x) => x.status.clone(),
                        None => "-".into(),
                    };
                    print!("{:<22}", txt.chars().take(20).collect::<String>());
                }
                println!();
            }
        }
        DocCmd::Reindex => {
            let n = cadre_gateway::ingest::backfill(&store, embedder.as_ref(), 100_000).await?;
            println!("indexed {n} sources with {}", embedder.model());
        }
    }
    Ok(())
}
