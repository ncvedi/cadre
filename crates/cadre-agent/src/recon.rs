//! Daily position reconciliation against prime-broker drop files.

use anyhow::Result;
use cadre_core::margin::{parse_pb_csv, reconcile, Break};
use cadre_store::Store;
use uuid::Uuid;

/// Reconcile a book against PB positions CSV text. Returns (run id, breaks).
pub async fn reconcile_book(
    store: &Store,
    book: &str,
    csv: &str,
    source: &str,
    account: Option<&str>,
    actor: &str,
) -> Result<(Uuid, Vec<Break>)> {
    let (_, _, positions) = store.get_book(book).await?;
    let theirs = parse_pb_csv(csv, account).map_err(anyhow::Error::msg)?;
    let breaks = reconcile(&positions, &theirs, 1e-6, 0.01);
    let as_of = source
        .split(|c: char| !c.is_ascii_digit())
        .find(|s| s.len() == 8)
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y%m%d").ok());
    let id = store
        .save_recon(book, source, as_of, theirs.len(), &breaks, actor)
        .await?;
    if !breaks.is_empty() {
        // Breaks are operational alerts: route them to the alerts channel.
        if let Some(p) = store.list_projects().await?.first() {
            let msg = format!(
                "Reconciliation breaks for book {book} ({source}): {}",
                breaks
                    .iter()
                    .map(|b| format!("{} {}", b.instrument, b.kind))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            store.add_outbox(p.id, None, "alerts", &msg).await?;
        }
    }
    Ok((id, breaks))
}

/// Reconcile the newest `positions_*.csv` in a drop directory if not done yet.
pub async fn reconcile_drop(
    store: &Store,
    dir: &std::path::Path,
    book: &str,
    account: Option<&str>,
) -> Result<Option<(Uuid, usize)>> {
    let mut files: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("positions_") && n.ends_with(".csv"))
        })
        .collect();
    files.sort();
    let Some(newest) = files.pop() else {
        return Ok(None);
    };
    let name = newest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    if store.recon_seen(book, &name).await? {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&newest)?;
    let (id, breaks) = reconcile_book(store, book, &text, &name, account, "poller:pb").await?;
    Ok(Some((id, breaks.len())))
}
