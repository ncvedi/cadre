//! Document ingestion: parse a raw document (HTML, PDF, layout text, plain
//! text, transcript) into the layout model, store its text as a source with
//! its segments, and index it for hybrid retrieval.
//!
//! Embedders: [`cadre_core::embed::HashingEmbedder`] (default, offline) or
//! [`VoyageEmbedder`] (`CADRE_EMBEDDER=voyage` with `VOYAGE_API_KEY`).

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use cadre_core::embed::{chunk, Embedder, HashingEmbedder};
use cadre_core::layout;
use cadre_store::{NewSource, Store};
use serde_json::{json, Value};
use uuid::Uuid;

/// Chunk size and overlap (characters) for source embeddings.
pub const CHUNK_CHARS: usize = 1200;
pub const CHUNK_OVERLAP: usize = 200;

pub struct VoyageEmbedder {
    key: String,
    model: String,
    dims: usize,
    http: reqwest::Client,
    base: String,
}

impl VoyageEmbedder {
    pub fn new(key: String, model: String, base: Option<String>) -> Self {
        let dims = if model.contains("lite") { 512 } else { 1024 };
        VoyageEmbedder {
            key,
            model,
            dims,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()
                .expect("http client"),
            base: base.unwrap_or_else(|| "https://api.voyageai.com".into()),
        }
    }

    async fn call(&self, texts: &[String], input_type: &str) -> Result<Vec<Vec<f32>>> {
        let mut out = Vec::with_capacity(texts.len());
        for batch in texts.chunks(128) {
            let r = self
                .http
                .post(format!("{}/v1/embeddings", self.base))
                .bearer_auth(&self.key)
                .json(&json!({"input": batch, "model": self.model, "input_type": input_type}))
                .send()
                .await?;
            if !r.status().is_success() {
                bail!(
                    "Voyage embeddings returned HTTP {}: {}",
                    r.status(),
                    r.text().await.unwrap_or_default()
                );
            }
            let v: Value = r.json().await?;
            let data = v["data"]
                .as_array()
                .ok_or_else(|| anyhow!("Voyage response has no data"))?;
            for d in data {
                let e: Vec<f32> = serde_json::from_value(d["embedding"].clone())?;
                out.push(e);
            }
        }
        Ok(out)
    }
}

#[async_trait]
impl Embedder for VoyageEmbedder {
    fn model(&self) -> &str {
        &self.model
    }
    fn dims(&self) -> usize {
        self.dims
    }
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        self.call(texts, "document").await
    }
}

/// Embed a search query. Voyage distinguishes queries from documents; the
/// hashing embedder does not.
pub async fn embed_query(e: &dyn Embedder, q: &str) -> Result<Vec<f32>> {
    Ok(e.embed(&[q.to_string()]).await?.pop().unwrap_or_default())
}

pub fn embedder_from_env() -> Arc<dyn Embedder> {
    match std::env::var("CADRE_EMBEDDER").as_deref() {
        Ok("voyage") => {
            match std::env::var("VOYAGE_API_KEY") {
                Ok(k) if !k.is_empty() => Arc::new(VoyageEmbedder::new(
                    k,
                    std::env::var("CADRE_VOYAGE_MODEL").unwrap_or_else(|_| "voyage-3.5".into()),
                    std::env::var("CADRE_VOYAGE_URL").ok(),
                )),
                _ => {
                    tracing::warn!("CADRE_EMBEDDER=voyage but VOYAGE_API_KEY is unset; using the hashing embedder");
                    Arc::new(HashingEmbedder::default())
                }
            }
        }
        _ => Arc::new(HashingEmbedder::default()),
    }
}

/// A raw document as it arrives.
pub enum RawDoc {
    Text(String),
    /// Plain text with form feeds between pages and aligned table columns.
    LayoutText(String),
    Html(String),
    Pdf(Vec<u8>),
    /// An earnings call or expert call transcript.
    Transcript(String),
}

impl RawDoc {
    pub fn format(&self) -> &'static str {
        match self {
            RawDoc::Text(_) => "text",
            RawDoc::LayoutText(_) => "layout_text",
            RawDoc::Html(_) => "html",
            RawDoc::Pdf(_) => "pdf",
            RawDoc::Transcript(_) => "transcript",
        }
    }

    /// Choose a format from a declared name, falling back on sniffing.
    pub fn from_parts(
        format: Option<&str>,
        text: Option<String>,
        bytes: Option<Vec<u8>>,
    ) -> Result<RawDoc> {
        if let Some(b) = bytes {
            if format == Some("pdf") || b.starts_with(b"%PDF") {
                return Ok(RawDoc::Pdf(b));
            }
            let t =
                String::from_utf8(b).map_err(|_| anyhow!("binary content that is not a PDF"))?;
            return Self::from_parts(format, Some(t), None);
        }
        let t = text.ok_or_else(|| anyhow!("no content"))?;
        Ok(match format {
            Some("html") => RawDoc::Html(t),
            Some("layout_text") => RawDoc::LayoutText(t),
            Some("transcript") => RawDoc::Transcript(t),
            Some("text") => RawDoc::Text(t),
            Some(other) if other != "auto" => {
                bail!("unknown format {other} (html, pdf, layout_text, transcript, text)")
            }
            _ => {
                let head = t
                    .trim_start()
                    .get(..200)
                    .unwrap_or(t.trim_start())
                    .to_ascii_lowercase();
                if head.starts_with("<!doctype html")
                    || head.starts_with("<html")
                    || head.contains("<body")
                    || head.starts_with("<div")
                    || head.starts_with("<p")
                {
                    RawDoc::Html(t)
                } else if t.contains('\u{c}') {
                    RawDoc::LayoutText(t)
                } else {
                    RawDoc::Text(t)
                }
            }
        })
    }

    pub fn parse(&self) -> Result<layout::Document> {
        Ok(match self {
            RawDoc::Text(t) => {
                // Plain text still gets paragraph segments so citations have a region.
                layout::from_text_pages(t)
            }
            RawDoc::LayoutText(t) => layout::from_text_pages(t),
            RawDoc::Html(h) => layout::from_html(h),
            RawDoc::Pdf(b) => crate::pdf::parse_pdf(b)?,
            RawDoc::Transcript(t) => cadre_core::transcript::parse(t).document,
        })
    }
}

/// Store a document: parse, save its text as a source (deduplicated by
/// content), record its layout segments and index it. `meta.content` is
/// ignored and replaced by the parsed text. Returns (source id, newly stored,
/// layout document).
pub async fn store_document(
    store: &Store,
    embedder: &dyn Embedder,
    mut meta: NewSource,
    raw: &RawDoc,
) -> Result<(Uuid, bool, layout::Document)> {
    let doc = raw.parse()?;
    if doc.text.trim().is_empty() {
        bail!("the document has no text");
    }
    meta.content = doc.text.clone();
    let (id, new) = store.add_source(&meta).await?;
    if new || store.source_segments(id, None).await?.is_empty() {
        store.set_segments(id, &doc, raw.format()).await?;
    }
    if new {
        index_source(store, embedder, id).await?;
    }
    Ok((id, new, doc))
}

/// Chunk and embed one source (replacing earlier vectors for this model).
pub async fn index_source(
    store: &Store,
    embedder: &dyn Embedder,
    source_id: Uuid,
) -> Result<usize> {
    let src = store.get_source(source_id).await?;
    let chunks = chunk(&src.content, CHUNK_CHARS, CHUNK_OVERLAP);
    if chunks.is_empty() {
        return Ok(0);
    }
    // Prefix the title so short chunks keep their document's context.
    let texts: Vec<String> = chunks
        .iter()
        .map(|c| format!("{}\n{}", src.title, c.text))
        .collect();
    let vecs = embedder.embed(&texts).await?;
    let entries: Vec<cadre_store::documents::EmbeddingEntry> = chunks
        .iter()
        .zip(vecs)
        .map(|(c, v)| {
            (
                c.seq as i32,
                Some(c.char_start as i32),
                Some(c.char_end as i32),
                v,
            )
        })
        .collect();
    store
        .put_embeddings("source", source_id, embedder.model(), &entries)
        .await?;
    Ok(entries.len())
}

/// Index every source that has no vectors for the current model.
pub async fn backfill(store: &Store, embedder: &dyn Embedder, limit: i64) -> Result<usize> {
    let mut n = 0;
    for id in store.unembedded("source", embedder.model(), limit).await? {
        index_source(store, embedder, id).await?;
        n += 1;
    }
    Ok(n)
}
