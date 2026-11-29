//! Embeddings and hybrid retrieval primitives.
//!
//! [`Embedder`] is the interface; this crate ships [`HashingEmbedder`], a
//! deterministic, offline embedder (signed feature hashing over normalised
//! word stems and character n-grams, with a finance-vocabulary canonicaliser
//! so "net sales", "turnover" and "revenue" land on the same features). It
//! needs no network and no key, so retrieval works in tests and air-gapped
//! installs. It is lexical-semantic, not neural; the gateway adds a neural
//! provider (Voyage) behind the same trait when a key is configured.
//!
//! [`chunk`] splits documents on paragraph boundaries with overlap, and
//! [`rrf`] fuses ranked lists (full-text and vector) by Reciprocal Rank Fusion.

use std::collections::HashMap;

use async_trait::async_trait;

#[async_trait]
pub trait Embedder: Send + Sync {
    /// A stable model name stored next to each vector; vectors from different
    /// models are never compared.
    fn model(&self) -> &str;
    fn dims(&self) -> usize;
    async fn embed(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>>;
}

/// Phrases that mean the same thing in filings, mapped to one canonical token.
/// Longest phrases first so "cost of revenue" is not read as "revenue".
const CANON: &[(&str, &str)] = &[
    ("purchases of property and equipment", "capex"),
    ("purchases of property, plant and equipment", "capex"),
    ("capital expenditures", "capex"),
    ("capital expenditure", "capex"),
    ("cost of goods sold", "cogs"),
    ("cost of revenue", "cogs"),
    ("cost of revenues", "cogs"),
    ("cost of sales", "cogs"),
    ("research and development", "rnd"),
    ("r&d", "rnd"),
    ("selling, general and administrative", "sga"),
    ("sg&a", "sga"),
    ("earnings per share", "eps"),
    ("diluted eps", "eps"),
    ("free cash flow", "fcf"),
    ("operating income", "ebit"),
    ("income from operations", "ebit"),
    ("operating profit", "ebit"),
    ("net sales", "revenue"),
    ("total revenues", "revenue"),
    ("total revenue", "revenue"),
    ("turnover", "revenue"),
    ("top line", "revenue"),
    ("revenues", "revenue"),
    ("revenue", "revenue"),
    ("sales", "revenue"),
    ("headcount", "employees"),
    ("full-time employees", "employees"),
    ("workforce", "employees"),
    ("outlook", "guidance"),
    ("forecast", "guidance"),
    ("backlog", "orders"),
    ("bookings", "orders"),
    ("remaining performance obligations", "orders"),
    ("inventories", "inventory"),
    ("data centre", "datacenter"),
    ("data center", "datacenter"),
    ("high bandwidth memory", "hbm"),
    ("graphics processing unit", "gpu"),
    ("accelerators", "gpu"),
    ("megawatts", "mw"),
    ("megawatt", "mw"),
    ("gigawatts", "gw"),
    ("gigawatt", "gw"),
    ("interconnection queue", "interconnect"),
    ("grid connection", "interconnect"),
    ("material weakness", "weakness_ic"),
    ("going concern", "going_concern"),
];

const STOP: &[&str] = &[
    "the", "a", "an", "and", "or", "of", "to", "in", "for", "on", "by", "with", "as", "at", "is",
    "are", "was", "were", "be", "been", "it", "its", "that", "this", "these", "those", "from",
    "we", "our", "us", "which", "have", "has", "had", "not", "but", "will", "would", "may",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '&' || c == '_'))
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// Canonical tokens for the finance phrases in a text. A phrase inside a
/// longer matched phrase is not matched again ("cost of sales" yields cogs,
/// not revenue).
pub fn canonical_terms(text: &str) -> Vec<&'static str> {
    let ws = words(text);
    let mut phrases: Vec<(Vec<String>, &'static str)> =
        CANON.iter().map(|(p, c)| (words(p), *c)).collect();
    phrases.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
    let mut covered = vec![false; ws.len()];
    let mut out = vec![];
    for (pw, canon) in &phrases {
        if pw.is_empty() || pw.len() > ws.len() {
            continue;
        }
        for i in 0..=ws.len() - pw.len() {
            if covered[i..i + pw.len()].iter().any(|c| *c) {
                continue;
            }
            if ws[i..i + pw.len()] == pw[..] {
                out.push(*canon);
                for c in &mut covered[i..i + pw.len()] {
                    *c = true;
                }
            }
        }
    }
    out
}

/// A light English stemmer: enough to join "shipments"/"shipped"/"shipping".
pub fn stem(w: &str) -> String {
    let mut w = w.to_string();
    for suf in [
        "ational", "ization", "ations", "ation", "ments", "ment", "ness", "ings", "ing", "edly",
        "ies", "ied", "ed", "es", "ly", "s",
    ] {
        if w.len() > suf.len() + 3 && w.ends_with(suf) {
            w.truncate(w.len() - suf.len());
            if suf == "ies" || suf == "ied" {
                w.push('y');
            }
            break;
        }
    }
    w
}

/// Stemmed content words plus canonical finance terms.
pub fn tokens(text: &str) -> Vec<String> {
    let mut out: Vec<String> = words(text)
        .iter()
        .filter(|w| !STOP.contains(&w.as_str()))
        .map(|w| stem(w))
        .collect();
    out.extend(canonical_terms(text).into_iter().map(String::from));
    out
}

fn fnv(s: &str, seed: u64) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325 ^ seed;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub struct HashingEmbedder {
    pub dims: usize,
}

impl Default for HashingEmbedder {
    fn default() -> Self {
        HashingEmbedder { dims: 1024 }
    }
}

impl HashingEmbedder {
    pub fn embed_one(&self, text: &str) -> Vec<f32> {
        let mut v = vec![0f32; self.dims];
        let toks = tokens(text);
        let mut add = |feat: &str, w: f32| {
            let h = fnv(feat, 0);
            let i = (h % self.dims as u64) as usize;
            let sign = if (h >> 63) & 1 == 1 { 1.0 } else { -1.0 };
            v[i] += sign * w;
        };
        let mut tf: HashMap<&str, f32> = HashMap::new();
        for t in &toks {
            *tf.entry(t.as_str()).or_default() += 1.0;
        }
        for (t, n) in &tf {
            // Sublinear term frequency: repeated words should not dominate.
            let w = 1.0 + n.ln();
            // Canonical terms weigh most: they carry the meaning across wordings.
            let canon = CANON.iter().any(|(_, c)| c == t);
            add(&format!("w:{t}"), if canon { w * 3.0 } else { w * 2.0 });
            let cs: Vec<char> = format!("#{t}#").chars().collect();
            if cs.len() > 4 {
                for g in cs.windows(4) {
                    add(&format!("g:{}", g.iter().collect::<String>()), w * 0.35);
                }
            }
        }
        for pair in toks.windows(2) {
            add(&format!("b:{} {}", pair[0], pair[1]), 1.0);
        }
        normalize(&mut v);
        v
    }
}

#[async_trait]
impl Embedder for HashingEmbedder {
    fn model(&self) -> &str {
        "cadre-hash-v2"
    }
    fn dims(&self) -> usize {
        self.dims
    }
    async fn embed(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|t| self.embed_one(t)).collect())
    }
}

pub fn normalize(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        for x in v.iter_mut() {
            *x /= n;
        }
    }
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    pub seq: usize,
    /// Character offsets into the document.
    pub char_start: usize,
    pub char_end: usize,
    pub text: String,
}

/// Split text into chunks of about `target` characters on paragraph (then
/// sentence) boundaries, each overlapping the previous by about `overlap`.
pub fn chunk(text: &str, target: usize, overlap: usize) -> Vec<Chunk> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = vec![];
    if n == 0 {
        return out;
    }
    let target = target.max(200);
    let mut start = 0;
    while start < n {
        let hard_end = (start + target).min(n);
        let mut end = hard_end;
        if hard_end < n {
            // Prefer a paragraph break in the last 40% of the window, then a sentence end.
            let floor = start + target * 6 / 10;
            let find = |pred: &dyn Fn(usize) -> bool| (floor..hard_end).rev().find(|&i| pred(i));
            if let Some(i) = find(&|i| chars[i] == '\n') {
                end = i + 1;
            } else if let Some(i) = find(&|i| {
                matches!(chars[i], '.' | '?' | '!')
                    && chars.get(i + 1).is_some_and(|c| c.is_whitespace())
            }) {
                end = i + 1;
            } else if let Some(i) = find(&|i| chars[i].is_whitespace()) {
                end = i + 1;
            }
        }
        let t: String = chars[start..end].iter().collect();
        if !t.trim().is_empty() {
            out.push(Chunk {
                seq: out.len(),
                char_start: start,
                char_end: end,
                text: t,
            });
        }
        if end >= n {
            break;
        }
        let mut next = end.saturating_sub(overlap).max(start + 1);
        // Start the overlap on a word boundary.
        while next < end && !chars[next - 1].is_whitespace() {
            next += 1;
        }
        start = next;
    }
    out
}

/// Reciprocal Rank Fusion: score(d) = sum over lists of 1 / (k + rank), rank
/// from 1. Returns ids with fused scores, best first. Ties keep first-seen order.
pub fn rrf<T: Clone + Eq + std::hash::Hash>(lists: &[Vec<T>], k: f64) -> Vec<(T, f64)> {
    let mut score: HashMap<T, f64> = HashMap::new();
    let mut order: Vec<T> = vec![];
    for list in lists {
        for (i, id) in list.iter().enumerate() {
            let e = score.entry(id.clone()).or_insert_with(|| {
                order.push(id.clone());
                0.0
            });
            *e += 1.0 / (k + (i + 1) as f64);
        }
    }
    let mut out: Vec<(T, f64)> = order
        .into_iter()
        .map(|id| {
            let s = score[&id];
            (id, s)
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synonyms_embed_close_and_unrelated_far() {
        let e = HashingEmbedder::default();
        let a = e.embed_one("Net sales increased in the data center segment");
        let b = e.embed_one("Revenue grew for datacenter products");
        let c = e.embed_one("The board appointed a new general counsel");
        assert!(
            cosine(&a, &b) > cosine(&a, &c) + 0.15,
            "{} vs {}",
            cosine(&a, &b),
            cosine(&a, &c)
        );
        let capex = e.embed_one("Purchases of property and equipment were $3.1 billion");
        let q = e.embed_one("capital expenditures");
        assert!(cosine(&capex, &q) > 0.2);
        assert!((cosine(&a, &a) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn cost_of_revenue_is_not_revenue() {
        assert_eq!(
            canonical_terms("cost of revenue rose while revenue fell"),
            vec!["cogs", "revenue"]
        );
        assert_eq!(canonical_terms("Cost of sales"), vec!["cogs"]);
        assert_eq!(
            canonical_terms("Industry note\nCapital expenditures rose"),
            vec!["capex"]
        );
    }

    #[test]
    fn chunks_cover_text_with_overlap() {
        let para = "Sentence one is here. Sentence two follows on. ".repeat(40);
        let text = format!("{para}\n{para}");
        let cs = chunk(&text, 600, 100);
        assert!(cs.len() > 3);
        assert_eq!(cs[0].char_start, 0);
        assert_eq!(cs.last().unwrap().char_end, text.chars().count());
        for w in cs.windows(2) {
            assert!(w[1].char_start < w[0].char_end, "overlap");
            assert!(w[1].char_start > w[0].char_start);
        }
    }

    #[test]
    fn rrf_rewards_agreement() {
        let fts = vec!["a", "b", "c"];
        let vec = vec!["c", "a", "d"];
        let fused = rrf(&[fts, vec], 60.0);
        assert_eq!(fused[0].0, "a");
        assert_eq!(fused[1].0, "c");
        assert_eq!(fused.len(), 4);
    }
}
