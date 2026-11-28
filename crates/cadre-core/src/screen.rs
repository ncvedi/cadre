//! Restricted-list screening.
//!
//! Replaces the old substring test over serialized JSON, which flagged "Meta"
//! inside `metadata` and missed tickers, legal-suffix variants and aliases.
//!
//! Matching works on tokens (runs of letters and digits):
//! - **Names and aliases** match as a contiguous, case-insensitive token
//!   sequence, with common legal suffixes ("Inc", "Corp", "plc" ...) dropped on
//!   both sides, so "Acme Corp" matches "ACME Corporation" and "acme's", but
//!   never "acmecorp" or "metadata".
//! - **Tickers** match only when written like a ticker: the exact upper-case
//!   token (`MU`), a cashtag (`$MU`, any case) or an exchange prefix
//!   (`NASDAQ:MU`). The word "mu" in prose does not match.
//! - **Identifiers** (CUSIP, ISIN, FIGI, CIK) match as exact tokens, any case.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermKind {
    Name,
    Ticker,
    Identifier,
}

/// One screened term and the restricted entity it stands for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Term {
    pub text: String,
    pub kind: TermKind,
    /// The display name of the restricted entity this term belongs to.
    pub entity: String,
}

impl Term {
    pub fn name(text: &str, entity: &str) -> Self {
        Term {
            text: text.into(),
            kind: TermKind::Name,
            entity: entity.into(),
        }
    }
    pub fn ticker(text: &str, entity: &str) -> Self {
        Term {
            text: text.into(),
            kind: TermKind::Ticker,
            entity: entity.into(),
        }
    }
    pub fn identifier(text: &str, entity: &str) -> Self {
        Term {
            text: text.into(),
            kind: TermKind::Identifier,
            entity: entity.into(),
        }
    }
}

const LEGAL_SUFFIXES: &[&str] = &[
    "inc",
    "incorporated",
    "corp",
    "corporation",
    "co",
    "company",
    "ltd",
    "limited",
    "plc",
    "llc",
    "lp",
    "llp",
    "ag",
    "sa",
    "nv",
    "se",
    "kk",
    "holdings",
    "holding",
    "group",
];

const EXCHANGES: &[&str] = &[
    "nasdaq", "nyse", "amex", "arca", "lse", "tse", "tyo", "hkex", "krx", "twse", "otc",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Tok {
    /// Lower-cased token text.
    lower: String,
    /// The token was written entirely in upper case (and has a letter).
    upper: bool,
    /// Preceded directly by `$`.
    cashtag: bool,
    /// Preceded by an exchange prefix such as `NASDAQ:`.
    exchange: bool,
}

fn tokenize(text: &str) -> Vec<Tok> {
    let mut out: Vec<Tok> = vec![];
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_alphanumeric() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_alphanumeric() {
            i += 1;
        }
        let word: String = chars[start..i].iter().collect();
        let cashtag = start > 0 && chars[start - 1] == '$';
        let exchange = start > 0
            && chars[start - 1] == ':'
            && out
                .last()
                .map(|t| EXCHANGES.contains(&t.lower.as_str()))
                .unwrap_or(false);
        let has_letter = word.chars().any(char::is_alphabetic);
        out.push(Tok {
            upper: has_letter && word.chars().all(|c| !c.is_lowercase()),
            lower: word.to_lowercase(),
            cashtag,
            exchange,
        });
    }
    out
}

fn name_tokens(text: &str) -> Vec<String> {
    let mut toks: Vec<String> = tokenize(text).into_iter().map(|t| t.lower).collect();
    while toks.len() > 1
        && toks
            .last()
            .map(|t| LEGAL_SUFFIXES.contains(&t.as_str()))
            .unwrap_or(false)
    {
        toks.pop();
    }
    toks
}

/// A compiled screen over a set of terms.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    names: Vec<(Vec<String>, String)>,
    tickers: Vec<(String, String)>,
    ids: Vec<(String, String)>,
}

/// A screening hit: which entity, through which term.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub entity: String,
    pub term: String,
    pub kind: TermKind,
}

impl Screen {
    pub fn new(terms: &[Term]) -> Self {
        let mut s = Screen::default();
        for t in terms {
            let text = t.text.trim();
            if text.is_empty() {
                continue;
            }
            match t.kind {
                TermKind::Name => {
                    let toks = name_tokens(text);
                    // A one-letter or two-letter name would match everywhere.
                    if toks.is_empty() || (toks.len() == 1 && toks[0].chars().count() < 3) {
                        continue;
                    }
                    s.names.push((toks, t.entity.clone()));
                }
                TermKind::Ticker => s.tickers.push((
                    text.trim_start_matches('$').to_lowercase(),
                    t.entity.clone(),
                )),
                TermKind::Identifier => s.ids.push((text.to_lowercase(), t.entity.clone())),
            }
        }
        s
    }

    /// A screen from plain restricted names (each name is its own entity).
    pub fn from_names(names: &[String]) -> Self {
        let terms: Vec<Term> = names.iter().map(|n| Term::name(n, n)).collect();
        Self::new(&terms)
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty() && self.tickers.is_empty() && self.ids.is_empty()
    }

    /// The first restricted entity mentioned in `text`, if any.
    pub fn first_hit(&self, text: &str) -> Option<Hit> {
        if self.is_empty() {
            return None;
        }
        let toks = tokenize(text);
        for (pattern, entity) in &self.names {
            let n = pattern.len();
            if n == 0 || toks.len() < n {
                continue;
            }
            for w in toks.windows(n) {
                if w.iter().zip(pattern).all(|(t, p)| {
                    t.lower == *p
                        || (t.lower.len() == p.len() + 1
                            && t.lower.starts_with(p.as_str())
                            && t.lower.ends_with('s'))
                }) {
                    return Some(Hit {
                        entity: entity.clone(),
                        term: pattern.join(" "),
                        kind: TermKind::Name,
                    });
                }
            }
        }
        for (ticker, entity) in &self.tickers {
            if toks
                .iter()
                .any(|t| t.lower == *ticker && (t.upper || t.cashtag || t.exchange))
            {
                return Some(Hit {
                    entity: entity.clone(),
                    term: ticker.to_uppercase(),
                    kind: TermKind::Ticker,
                });
            }
        }
        for (id, entity) in &self.ids {
            if toks.iter().any(|t| t.lower == *id) {
                return Some(Hit {
                    entity: entity.clone(),
                    term: id.to_uppercase(),
                    kind: TermKind::Identifier,
                });
            }
        }
        None
    }

    /// Screen every string inside a JSON value (keys are not screened, so a
    /// field called `metadata` never matches a restricted name "Meta").
    pub fn first_hit_json(&self, v: &serde_json::Value) -> Option<Hit> {
        match v {
            serde_json::Value::String(s) => self.first_hit(s),
            serde_json::Value::Array(a) => a.iter().find_map(|x| self.first_hit_json(x)),
            serde_json::Value::Object(o) => o.values().find_map(|x| self.first_hit_json(x)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn screen() -> Screen {
        Screen::new(&[
            Term::name("Meta Platforms Inc.", "Meta Platforms"),
            Term::name("Meta", "Meta Platforms"),
            Term::ticker("META", "Meta Platforms"),
            Term::name("Micron Technology, Inc.", "Micron Technology"),
            Term::ticker("MU", "Micron Technology"),
            Term::identifier("US5951121038", "Micron Technology"),
            Term::name("Acme Corp", "Acme"),
        ])
    }

    #[test]
    fn names_match_on_word_boundaries_and_suffix_variants() {
        let s = screen();
        assert!(s.first_hit("Meta's capex guide rose").is_some());
        assert!(s.first_hit("ACME CORPORATION reported").is_some());
        assert!(s.first_hit("acme corp. results").is_some());
        assert!(s.first_hit("results from Micron Technology Inc").is_some());
        assert!(s.first_hit("the metadata field").is_none());
        assert!(s.first_hit("metaverse spending").is_none());
        assert!(s.first_hit("acmecorp").is_none());
    }

    #[test]
    fn tickers_only_match_when_written_as_tickers() {
        let s = screen();
        assert_eq!(
            s.first_hit("Long MU into earnings").unwrap().entity,
            "Micron Technology"
        );
        assert!(s.first_hit("buy $mu calls").is_some());
        assert!(s.first_hit("NASDAQ:MU closed up").is_some());
        assert!(s.first_hit("the mu parameter of the model").is_none());
    }

    #[test]
    fn identifiers_match_exactly() {
        let s = screen();
        assert!(s.first_hit("isin us5951121038").is_some());
        assert!(s.first_hit("isin us5951121039").is_none());
    }

    #[test]
    fn json_values_are_screened_but_keys_are_not() {
        let s = screen();
        assert!(s
            .first_hit_json(&json!({"metadata": "nothing here"}))
            .is_none());
        assert!(s
            .first_hit_json(&json!({"body": ["fine", {"x": "Acme Corp update"}]}))
            .is_some());
    }

    #[test]
    fn tiny_names_are_ignored() {
        let s = Screen::from_names(&["AB".to_string(), " ".to_string()]);
        assert!(s.is_empty());
    }
}
