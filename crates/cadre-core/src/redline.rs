//! Deterministic redlining of consecutive filings.
//!
//! A filing is split into its items (Risk Factors, MD&A, Controls, Legal
//! Proceedings, footnotes ...), each item into sentences, and consecutive
//! filings are aligned item by item with a longest-common-subsequence diff over
//! normalised sentences. Removed/added pairs that are mostly the same words
//! become "changed" sentences with a word-level redline. Each item gets a
//! change ratio and a materiality score from what changed (new risk factors,
//! "material weakness", "going concern", impairments, covenants, customer
//! concentration, guidance withdrawn), and items above a threshold become
//! signals. Nothing here is a model call: the same two filings always give the
//! same redline.

use serde::Serialize;

/// Canonical items, with the header patterns that open them (lowercase).
const ITEMS: &[(&str, &[&str])] = &[
    (
        "business",
        &["item 1. business", "item 1 business", "item 1.business"],
    ),
    ("risk_factors", &["item 1a", "risk factors"]),
    ("unresolved_staff_comments", &["item 1b"]),
    ("cybersecurity", &["item 1c"]),
    ("properties", &["item 2. properties", "item 2 properties"]),
    (
        "legal_proceedings",
        &["item 3. legal", "item 3 legal", "legal proceedings"],
    ),
    ("market", &["item 5. market", "item 5 market"]),
    (
        "mdna",
        &[
            "item 7. management",
            "item 7 management",
            "management's discussion",
            "management’s discussion",
            "item 2. management",
        ],
    ),
    (
        "market_risk",
        &["item 7a", "quantitative and qualitative disclosures"],
    ),
    (
        "financial_statements",
        &[
            "item 8. financial",
            "item 8 financial",
            "item 1. financial statements",
        ],
    ),
    (
        "controls",
        &["item 9a", "controls and procedures", "item 4. controls"],
    ),
    (
        "notes",
        &[
            "notes to consolidated financial statements",
            "notes to condensed consolidated",
        ],
    ),
    (
        "accounting_policies",
        &[
            "summary of significant accounting policies",
            "critical accounting",
        ],
    ),
];

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Section {
    pub key: String,
    pub title: String,
    pub text: String,
}

/// Split filing text into canonical sections. Text before the first header is
/// "preamble". A header is a short line that starts with one of the patterns.
pub fn sections(text: &str) -> Vec<Section> {
    let mut out: Vec<Section> = vec![];
    let mut cur = Section {
        key: "preamble".into(),
        title: "Preamble".into(),
        text: String::new(),
    };
    for line in text.lines() {
        let l = line.trim();
        let low = l.to_lowercase().replace('\u{a0}', " ");
        let hit = if l.len() <= 160 {
            ITEMS
                .iter()
                .find(|(_, pats)| pats.iter().any(|p| low.starts_with(p)))
        } else {
            None
        };
        // A table of contents repeats headers; a header followed by no body
        // before the next header is replaced by the later occurrence.
        if let Some((key, _)) = hit {
            if !cur.text.trim().is_empty() || cur.key == "preamble" {
                out.push(std::mem::replace(
                    &mut cur,
                    Section {
                        key: key.to_string(),
                        title: l.to_string(),
                        text: String::new(),
                    },
                ));
            } else {
                cur = Section {
                    key: key.to_string(),
                    title: l.to_string(),
                    text: String::new(),
                };
            }
            continue;
        }
        cur.text.push_str(l);
        cur.text.push('\n');
    }
    out.push(cur);
    // Merge repeated keys (TOC entry + real section): keep the longest body.
    let mut merged: Vec<Section> = vec![];
    for s in out {
        if s.text.trim().is_empty() {
            continue;
        }
        match merged.iter_mut().find(|m| m.key == s.key) {
            Some(m) if s.text.len() > m.text.len() => *m = s,
            Some(_) => {}
            None => merged.push(s),
        }
    }
    merged
}

/// Split into sentences on terminal punctuation followed by space and a
/// capital/digit, or on line breaks; abbreviations like "Inc." and "U.S." stay.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = vec![];
    for para in text.split('\n') {
        let cs: Vec<char> = para.chars().collect();
        let mut start = 0;
        let mut i = 0;
        while i < cs.len() {
            if matches!(cs[i], '.' | '?' | '!' | ';') {
                let next_cap = cs.get(i + 1).is_some_and(|c| c.is_whitespace())
                    && cs.get(i + 2).is_some_and(|c| {
                        c.is_uppercase() || c.is_ascii_digit() || *c == '(' || *c == '"'
                    });
                let prev: String = cs[start..i]
                    .iter()
                    .rev()
                    .take_while(|c| !c.is_whitespace())
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                let abbrev = [
                    "inc", "corp", "co", "ltd", "u.s", "no", "mr", "ms", "dr", "vs", "approx",
                    "e.g", "i.e", "jan", "feb", "aug", "sept", "oct", "nov", "dec",
                ]
                .contains(&prev.to_lowercase().as_str())
                    || (prev.len() == 1 && prev.chars().all(|c| c.is_uppercase()));
                if next_cap && !abbrev {
                    let s: String = cs[start..=i].iter().collect();
                    if !s.trim().is_empty() {
                        out.push(s.trim().to_string());
                    }
                    start = i + 1;
                }
            }
            i += 1;
        }
        let s: String = cs[start..].iter().collect();
        if !s.trim().is_empty() {
            out.push(s.trim().to_string());
        }
    }
    out
}

/// Normalise for comparison: lowercase, collapse whitespace, unify quotes and
/// dashes, and replace dates/years with a placeholder so a roll-forward of
/// "fiscal 2025" to "fiscal 2026" is not a change.
pub fn norm(s: &str) -> String {
    let s = s
        .to_lowercase()
        .replace(['’', '‘'], "'")
        .replace(['“', '”'], "\"")
        .replace(['—', '–'], "-");
    let words: Vec<String> = s
        .split_whitespace()
        .map(|w| {
            let core = w.trim_matches(|c: char| !c.is_alphanumeric());
            if core.len() == 4 && core.starts_with("20") && core.chars().all(|c| c.is_ascii_digit())
            {
                w.replace(core, "<year>")
            } else {
                w.to_string()
            }
        })
        .collect();
    words.join(" ")
}

fn word_set(s: &str) -> std::collections::HashSet<String> {
    norm(s)
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Jaccard similarity of normalised word sets.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (x, y) = (word_set(a), word_set(b));
    if x.is_empty() && y.is_empty() {
        return 1.0;
    }
    let inter = x.intersection(&y).count() as f64;
    inter / (x.len() + y.len()) as f64 * 2.0
}

#[derive(Debug, Clone, PartialEq)]
enum Op {
    Same(usize, usize),
    Del(usize),
    Add(usize),
}

/// LCS alignment of two sequences of normalised strings.
fn lcs_ops(a: &[String], b: &[String]) -> Vec<Op> {
    let (n, m) = (a.len(), b.len());
    // Very long sections: align greedily by exact match to bound memory.
    if n.saturating_mul(m) > 16_000_000 {
        let mut ops = vec![];
        let set: std::collections::HashSet<&String> = b.iter().collect();
        let aset: std::collections::HashSet<&String> = a.iter().collect();
        let mut j = 0;
        for (i, x) in a.iter().enumerate() {
            if set.contains(x) {
                while j < m && &b[j] != x {
                    if !aset.contains(&b[j]) {
                        ops.push(Op::Add(j));
                    }
                    j += 1;
                }
                if j < m {
                    ops.push(Op::Same(i, j));
                    j += 1;
                }
            } else {
                ops.push(Op::Del(i));
            }
        }
        while j < m {
            ops.push(Op::Add(j));
            j += 1;
        }
        return ops;
    }
    let mut dp = vec![0u32; (n + 1) * (m + 1)];
    let idx = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[idx(i, j)] = if a[i] == b[j] {
                dp[idx(i + 1, j + 1)] + 1
            } else {
                dp[idx(i + 1, j)].max(dp[idx(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut ops = vec![];
    while i < n && j < m {
        if a[i] == b[j] {
            ops.push(Op::Same(i, j));
            i += 1;
            j += 1;
        } else if dp[idx(i + 1, j)] >= dp[idx(i, j + 1)] {
            ops.push(Op::Del(i));
            i += 1;
        } else {
            ops.push(Op::Add(j));
            j += 1;
        }
    }
    ops.extend((i..n).map(Op::Del));
    ops.extend((j..m).map(Op::Add));
    ops
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Change {
    Added {
        text: String,
    },
    Removed {
        text: String,
    },
    Changed {
        before: String,
        after: String,
        redline: String,
        similarity: f64,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct SectionDiff {
    pub key: String,
    pub title: String,
    pub sentences_before: usize,
    pub sentences_after: usize,
    pub unchanged: usize,
    pub changes: Vec<Change>,
    /// Share of sentences (of the larger side) that changed in any way.
    pub change_ratio: f64,
    /// 0..1, from the size of the change and the language involved.
    pub materiality: f64,
    pub flags: Vec<String>,
    pub new_section: bool,
    pub removed_section: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Redline {
    pub sections: Vec<SectionDiff>,
    /// Sections whose materiality crossed the threshold, most material first.
    pub material: Vec<String>,
    pub max_materiality: f64,
}

/// Word-level redline: removed words in [-...-], added words in {+...+}.
pub fn word_redline(before: &str, after: &str) -> String {
    let a: Vec<String> = before.split_whitespace().map(String::from).collect();
    let b: Vec<String> = after.split_whitespace().map(String::from).collect();
    let an: Vec<String> = a.iter().map(|w| norm(w)).collect();
    let bn: Vec<String> = b.iter().map(|w| norm(w)).collect();
    let mut out: Vec<String> = vec![];
    let mut dels: Vec<String> = vec![];
    let mut adds: Vec<String> = vec![];
    let flush = |out: &mut Vec<String>, dels: &mut Vec<String>, adds: &mut Vec<String>| {
        if !dels.is_empty() {
            out.push(format!("[-{}-]", dels.join(" ")));
            dels.clear();
        }
        if !adds.is_empty() {
            out.push(format!("{{+{}+}}", adds.join(" ")));
            adds.clear();
        }
    };
    for op in lcs_ops(&an, &bn) {
        match op {
            Op::Same(_, j) => {
                flush(&mut out, &mut dels, &mut adds);
                out.push(b[j].clone());
            }
            Op::Del(i) => dels.push(a[i].clone()),
            Op::Add(j) => adds.push(b[j].clone()),
        }
    }
    flush(&mut out, &mut dels, &mut adds);
    out.join(" ")
}

/// Language whose appearance (or disappearance) matters, with a weight.
const RED_FLAGS: &[(&str, f64, &str)] = &[
    ("material weakness", 1.0, "material weakness"),
    ("going concern", 1.0, "going concern"),
    ("substantial doubt", 1.0, "going concern"),
    ("restatement", 0.9, "restatement"),
    ("restate", 0.9, "restatement"),
    ("impairment", 0.6, "impairment"),
    ("covenant", 0.6, "debt covenant"),
    ("default", 0.5, "default"),
    ("subpoena", 0.8, "regulatory inquiry"),
    ("investigation", 0.6, "regulatory inquiry"),
    ("wells notice", 0.9, "regulatory inquiry"),
    ("export control", 0.6, "export controls"),
    ("entity list", 0.7, "export controls"),
    ("sole source", 0.5, "supplier concentration"),
    ("single source", 0.5, "supplier concentration"),
    ("one customer", 0.5, "customer concentration"),
    ("largest customer", 0.5, "customer concentration"),
    ("% of revenue", 0.3, "customer concentration"),
    ("% of total revenue", 0.3, "customer concentration"),
    ("withdraw", 0.5, "guidance withdrawn"),
    ("no longer expect", 0.6, "outlook change"),
    ("delay", 0.3, "delays"),
    ("shortage", 0.4, "supply shortage"),
    ("capacity constraint", 0.4, "capacity constraints"),
    ("change in accounting", 0.5, "accounting change"),
    ("auditor", 0.4, "auditor"),
    ("cybersecurity incident", 0.6, "cyber incident"),
];

/// Section weights: risk factors, controls and legal changes matter more than
/// a reworded business description.
fn section_weight(key: &str) -> f64 {
    match key {
        "risk_factors" | "controls" | "legal_proceedings" => 1.0,
        "mdna" | "accounting_policies" | "notes" | "market_risk" => 0.8,
        "preamble" => 0.3,
        _ => 0.5,
    }
}

fn diff_section(key: &str, title: &str, before: &str, after: &str) -> SectionDiff {
    let a = sentences(before);
    let b = sentences(after);
    let an: Vec<String> = a.iter().map(|s| norm(s)).collect();
    let bn: Vec<String> = b.iter().map(|s| norm(s)).collect();
    let ops = lcs_ops(&an, &bn);
    let mut unchanged = 0;
    let mut changes = vec![];
    // Group consecutive del/add runs and pair similar sentences within a run.
    let mut dels: Vec<usize> = vec![];
    let mut adds: Vec<usize> = vec![];
    let flush = |dels: &mut Vec<usize>, adds: &mut Vec<usize>, changes: &mut Vec<Change>| {
        let mut used = vec![false; adds.len()];
        for &d in dels.iter() {
            let best = adds
                .iter()
                .enumerate()
                .filter(|(k, _)| !used[*k])
                .map(|(k, &ad)| (k, similarity(&a[d], &b[ad])))
                .max_by(|x, y| x.1.total_cmp(&y.1));
            match best {
                Some((k, sim)) if sim >= 0.6 => {
                    used[k] = true;
                    let ad = adds[k];
                    changes.push(Change::Changed {
                        before: a[d].clone(),
                        after: b[ad].clone(),
                        redline: word_redline(&a[d], &b[ad]),
                        similarity: (sim * 1000.0).round() / 1000.0,
                    });
                }
                _ => changes.push(Change::Removed { text: a[d].clone() }),
            }
        }
        for (k, &ad) in adds.iter().enumerate() {
            if !used[k] {
                changes.push(Change::Added {
                    text: b[ad].clone(),
                });
            }
        }
        dels.clear();
        adds.clear();
    };
    for op in ops {
        match op {
            Op::Same(..) => {
                flush(&mut dels, &mut adds, &mut changes);
                unchanged += 1;
            }
            Op::Del(i) => dels.push(i),
            Op::Add(j) => adds.push(j),
        }
    }
    flush(&mut dels, &mut adds, &mut changes);

    let larger = a.len().max(b.len()).max(1);
    let changed_units = changes.len();
    let change_ratio = (changed_units as f64 / larger as f64).min(1.0);

    // Flags: red-flag language that is new (in added/changed text but not in
    // the matching removed/before text).
    let mut flags: Vec<String> = vec![];
    let mut flag_score: f64 = 0.0;
    for c in &changes {
        let (new_text, old_text) = match c {
            Change::Added { text } => (text.to_lowercase(), String::new()),
            Change::Changed { before, after, .. } => (after.to_lowercase(), before.to_lowercase()),
            Change::Removed { text } => {
                // Removing reassuring language ("we do not expect") also matters,
                // but less; removing a red flag is good news, flagged for review.
                let t = text.to_lowercase();
                for (pat, w, label) in RED_FLAGS {
                    if t.contains(pat) {
                        let f = format!("removed: {label}");
                        if !flags.contains(&f) {
                            flags.push(f);
                            flag_score += w * 0.3;
                        }
                    }
                }
                continue;
            }
        };
        for (pat, w, label) in RED_FLAGS {
            if new_text.contains(pat) && !old_text.contains(pat) {
                let f = format!("new: {label}");
                if !flags.contains(&f) {
                    flags.push(f);
                    flag_score += w;
                }
            }
        }
        // Numbers that changed inside a changed sentence (e.g. a customer's
        // share of revenue going from 10% to 19%).
        if let Change::Changed { before, after, .. } = c {
            let nb: Vec<f64> = crate::evidence::numbers(before)
                .iter()
                .map(|n| n.scaled())
                .collect();
            let na: Vec<f64> = crate::evidence::numbers(after)
                .iter()
                .map(|n| n.scaled())
                .collect();
            if !nb.is_empty()
                && !na.is_empty()
                && nb != na
                && (after.contains('%') || after.to_lowercase().contains("percent"))
            {
                let f = "changed figure".to_string();
                if !flags.contains(&f) {
                    flags.push(f);
                    flag_score += 0.25;
                }
            }
        }
    }
    let added_count = changes
        .iter()
        .filter(|c| matches!(c, Change::Added { .. }))
        .count();
    let new_risk = key == "risk_factors" && added_count > 0;
    if new_risk {
        flags.push(format!("{added_count} new risk-factor sentence(s)"));
    }
    let size = (change_ratio * 2.0).min(1.0);
    let materiality = (section_weight(key)
        * (0.45 * size + 0.55 * flag_score.min(1.5) / 1.5 + if new_risk { 0.15 } else { 0.0 }))
    .min(1.0);
    SectionDiff {
        key: key.to_string(),
        title: title.to_string(),
        sentences_before: a.len(),
        sentences_after: b.len(),
        unchanged,
        changes,
        change_ratio: (change_ratio * 1000.0).round() / 1000.0,
        materiality: (materiality * 1000.0).round() / 1000.0,
        flags,
        new_section: a.is_empty() && !b.is_empty(),
        removed_section: !a.is_empty() && b.is_empty(),
    }
}

/// Redline two filings (previous, current). Sections present in only one are
/// reported as new or removed. `threshold` (0..1) decides what is material.
pub fn redline(previous: &str, current: &str, threshold: f64) -> Redline {
    let a = sections(previous);
    let b = sections(current);
    let mut keys: Vec<(String, String)> = vec![];
    for s in a.iter().chain(b.iter()) {
        if !keys.iter().any(|(k, _)| k == &s.key) {
            keys.push((s.key.clone(), s.title.clone()));
        }
    }
    let mut out = vec![];
    for (key, title) in keys {
        let before = a
            .iter()
            .find(|s| s.key == key)
            .map(|s| s.text.as_str())
            .unwrap_or("");
        let after = b
            .iter()
            .find(|s| s.key == key)
            .map(|s| s.text.as_str())
            .unwrap_or("");
        let title = b
            .iter()
            .find(|s| s.key == key)
            .map(|s| s.title.clone())
            .unwrap_or(title);
        out.push(diff_section(&key, &title, before, after));
    }
    let mut material: Vec<&SectionDiff> = out
        .iter()
        .filter(|s| s.materiality >= threshold && !s.changes.is_empty())
        .collect();
    material.sort_by(|x, y| y.materiality.total_cmp(&x.materiality));
    let max = out.iter().map(|s| s.materiality).fold(0.0, f64::max);
    Redline {
        material: material.iter().map(|s| s.key.clone()).collect(),
        sections: out,
        max_materiality: max,
    }
}

/// Multi-asset document redlining profiles (Tracks B, C, D, E, F, H).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RedlineProfile {
    SecFiling,
    PredictionRule,
    CreditIndenture,
    IsdaTariff,
    CentralBankStatement,
    LeaseAgreement,
    DaoGovernance,
    SmartContract,
    ClinicalProtocol,
    CourtBrief,
    ExchangeSpec,
    FeeSchedule,
}

impl RedlineProfile {
    pub fn from_name(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "prediction_rule" => Self::PredictionRule,
            "credit_indenture" => Self::CreditIndenture,
            "isda_tariff" => Self::IsdaTariff,
            "central_bank_statement" => Self::CentralBankStatement,
            "lease_agreement" => Self::LeaseAgreement,
            "dao_governance" => Self::DaoGovernance,
            "smart_contract" => Self::SmartContract,
            "clinical_protocol" => Self::ClinicalProtocol,
            "court_brief" => Self::CourtBrief,
            "exchange_spec" => Self::ExchangeSpec,
            "fee_schedule" => Self::FeeSchedule,
            _ => Self::SecFiling,
        }
    }

    pub fn signal_kind(&self) -> &'static str {
        match self {
            Self::SecFiling => "filing_redline",
            Self::PredictionRule => "rule_redline",
            Self::CreditIndenture => "covenant_redline",
            Self::IsdaTariff => "tariff_contract_redline",
            Self::CentralBankStatement => "policy_statement_redline",
            Self::LeaseAgreement => "lease_redline",
            Self::DaoGovernance => "governance_redline",
            Self::SmartContract => "contract_upgrade_redline",
            Self::ClinicalProtocol => "clinical_protocol_redline",
            Self::CourtBrief => "docket_redline",
            Self::ExchangeSpec => "exchange_spec_redline",
            Self::FeeSchedule => "fee_schedule_redline",
        }
    }

    fn domain_phrases(&self) -> &'static [(&'static str, &'static str, f64)] {
        match self {
            Self::SecFiling => &[],
            Self::PredictionRule => &[
                ("clarification", "rule clarification", 0.35),
                ("sole discretion", "discretionary override", 0.45),
                ("void", "void/cancel rule change", 0.45),
                ("50-50", "split settlement rule", 0.40),
                ("fallback", "fallback source change", 0.30),
                ("cutoff", "settlement cutoff shift", 0.35),
                ("revised", "revision rule change", 0.30),
            ],
            Self::CreditIndenture => &[
                ("unrestricted subsidiary", "J.Crew UnSub basket", 0.50),
                ("open market purchase", "Serta uptier carveout", 0.50),
                ("release of guarantee", "Chewy guarantee release", 0.45),
                ("sacred right", "sacred right modification", 0.50),
                ("subordinat", "lien/payment subordination", 0.45),
                ("priming", "priming debt permission", 0.45),
                ("covenant", "covenant modification", 0.30),
            ],
            Self::IsdaTariff => &[
                ("force majeure", "force majeure change", 0.45),
                ("take-or-pay", "take-or-pay minimum change", 0.35),
                ("tariff", "tariff rate shift", 0.35),
                ("sanction", "sanctions clause change", 0.45),
                ("delivery point", "delivery hub change", 0.35),
                ("demurrage", "demurrage/laycan shift", 0.30),
            ],
            Self::CentralBankStatement => &[
                ("elevated", "inflation language (hawkish)", 0.25),
                ("patient", "patience language (dovish)", 0.25),
                ("further tightening", "tightening bias (hawkish)", 0.45),
                ("cuts", "easing signal (dovish)", 0.40),
                ("balance sheet", "QT/QE balance-sheet shift", 0.35),
                ("labor market", "labor-market reassessment", 0.30),
                (
                    "risks are roughly in balance",
                    "dual-mandate balance shift",
                    0.35,
                ),
            ],
            Self::LeaseAgreement => &[
                ("co-tenancy", "co-tenancy trigger", 0.40),
                ("termination option", "early termination right", 0.45),
                ("escalat", "rent escalator change", 0.30),
                ("pass-through", "CAM/NNN pass-through shift", 0.30),
            ],
            Self::DaoGovernance | Self::SmartContract => &[
                ("upgrade", "proxy/contract upgrade", 0.45),
                ("timelock", "timelock parameter change", 0.45),
                ("fee switch", "protocol fee switch", 0.40),
                ("mint", "token mint/emission change", 0.50),
                ("oracle", "oracle feed modification", 0.45),
                ("multisig", "admin multisig change", 0.40),
            ],
            Self::ClinicalProtocol => &[
                ("primary endpoint", "primary endpoint change", 0.55),
                ("enrollment", "trial enrollment modification", 0.35),
                ("adverse event", "safety/adverse-event change", 0.45),
                ("futility", "futility/interim-analysis change", 0.45),
            ],
            Self::CourtBrief => &[
                ("summary judgment", "summary judgment shift", 0.45),
                ("injunction", "injunctive relief change", 0.45),
                ("damages", "damages calculation change", 0.35),
                ("dismiss", "dismissal/standing shift", 0.45),
            ],
            Self::ExchangeSpec | Self::FeeSchedule => &[
                ("rebate", "maker rebate tier change", 0.40),
                ("taker fee", "taker fee tier change", 0.40),
                ("message type", "wire message schema change", 0.45),
                ("deprecated", "field/endpoint deprecation", 0.40),
                ("add-on", "volume tier add-on change", 0.35),
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfiledRedline {
    pub profile: RedlineProfile,
    pub signal_kind: String,
    pub base: Redline,
    pub domain_flags: Vec<String>,
    pub policy_tone_delta: Option<f64>, // +hawkish / -dovish for CentralBankStatement
}

/// Profile-aware multi-asset redline combining deterministic sentence diffing with
/// domain-specific materiality signals (prediction rules, indentures, FOMC, exchange specs, etc.).
pub fn compare_with_profile(
    profile: RedlineProfile,
    old_text: &str,
    new_text: &str,
    threshold: f64,
) -> ProfiledRedline {
    let mut base = redline(old_text, new_text, threshold);
    let mut domain_flags = vec![];
    let mut extra_mat = 0.0_f64;

    let mut changed_text = String::new();
    for sec in &base.sections {
        for ch in &sec.changes {
            match ch {
                Change::Added { text } => {
                    changed_text.push_str(text);
                    changed_text.push('\n');
                }
                Change::Changed { after, .. } => {
                    changed_text.push_str(after);
                    changed_text.push('\n');
                }
                Change::Removed { .. } => {}
            }
        }
    }
    let low_added = changed_text.to_lowercase();
    for (pat, label, boost) in profile.domain_phrases() {
        if low_added.contains(pat) {
            domain_flags.push((*label).to_string());
            extra_mat = (extra_mat + boost).min(1.0);
        }
    }
    if extra_mat > 0.0 {
        base.max_materiality = (base.max_materiality + extra_mat).min(1.0);
        if base.material.is_empty() && base.max_materiality >= threshold {
            if let Some(first_changed) = base.sections.iter().find(|s| !s.changes.is_empty()) {
                base.material.push(first_changed.key.clone());
            }
        }
    }

    let policy_tone_delta = if profile == RedlineProfile::CentralBankStatement {
        let hawkish = [
            "elevated",
            "tightening",
            "restrictive",
            "higher for longer",
            "inflation risks",
        ];
        let dovish = [
            "patient",
            "cuts",
            "easing",
            "accommodative",
            "cooling",
            "downside risks to employment",
        ];
        let score = |txt: &str| -> f64 {
            let l = txt.to_lowercase();
            let h = hawkish.iter().filter(|p| l.contains(**p)).count() as f64;
            let d = dovish.iter().filter(|p| l.contains(**p)).count() as f64;
            h - d
        };
        Some(score(new_text) - score(old_text))
    } else {
        None
    };

    ProfiledRedline {
        profile,
        signal_kind: profile.signal_kind().into(),
        base,
        domain_flags,
        policy_tone_delta,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiled_redlines_detect_credit_prediction_and_central_bank_shifts() {
        let cb = compare_with_profile(
            RedlineProfile::CentralBankStatement,
            "Inflation remains elevated and further tightening may be appropriate.",
            "Inflation is cooling and the committee is patient as downside risks to employment rise.",
            0.2,
        );
        assert_eq!(cb.signal_kind, "policy_statement_redline");
        assert!(cb.policy_tone_delta.unwrap() < 0.0);

        let pm = compare_with_profile(
            RedlineProfile::PredictionRule,
            "Resolves YES based on official BLS release.",
            "Clarification: resolves YES based on official BLS release or at the sole discretion of the oracle.",
            0.2,
        );
        assert_eq!(pm.signal_kind, "rule_redline");
        assert!(pm.domain_flags.iter().any(|f| f.contains("discretionary")));
    }

    const Q2: &str = "PART I\nItem 1A. Risk Factors\nWe depend on TSMC for wafer supply. Demand for our products may fluctuate. \
Our largest customer accounted for 12% of revenue in fiscal 2025.\n\
Item 2. Management's Discussion and Analysis\nRevenue grew 20% in fiscal 2025. Gross margin was stable.\n\
Item 4. Controls and Procedures\nOur disclosure controls were effective.\n";
    const Q3: &str = "PART I\nItem 1A. Risk Factors\nWe depend on TSMC for wafer supply. Demand for our products may fluctuate. \
Our largest customer accounted for 19% of revenue in fiscal 2026. New export control rules could restrict shipments to China.\n\
Item 2. Management's Discussion and Analysis\nRevenue grew 20% in fiscal 2026. Gross margin was stable.\n\
Item 4. Controls and Procedures\nWe identified a material weakness in internal control over financial reporting.\n";

    #[test]
    fn sections_and_sentences() {
        let s = sections(Q2);
        let keys: Vec<&str> = s.iter().map(|x| x.key.as_str()).collect();
        assert_eq!(keys, vec!["preamble", "risk_factors", "mdna", "controls"]);
        let sents = sentences("Apple Inc. sells phones. Revenue rose 5%. U.S. sales fell.");
        assert_eq!(sents.len(), 3, "{sents:?}");
    }

    #[test]
    fn year_roll_forward_is_not_a_change() {
        let r = redline(Q2, Q3, 0.3);
        let mdna = r.sections.iter().find(|s| s.key == "mdna").unwrap();
        assert!(mdna.changes.is_empty(), "{:?}", mdna.changes);
        assert_eq!(mdna.materiality, 0.0);
    }

    #[test]
    fn material_changes_are_flagged() {
        let r = redline(Q2, Q3, 0.3);
        let risk = r.sections.iter().find(|s| s.key == "risk_factors").unwrap();
        assert!(
            risk.flags.iter().any(|f| f.contains("export controls")),
            "{:?}",
            risk.flags
        );
        assert!(
            risk.flags.iter().any(|f| f == "changed figure"),
            "{:?}",
            risk.flags
        );
        assert!(risk.changes.iter().any(|c| matches!(c, Change::Changed { redline, .. } if redline.contains("[-12%-] {+19%+}"))), "{:?}", risk.changes);
        let ctl = r.sections.iter().find(|s| s.key == "controls").unwrap();
        assert!(ctl.flags.iter().any(|f| f.contains("material weakness")));
        assert!(
            r.material.contains(&"controls".to_string()),
            "{:?}",
            r.sections
                .iter()
                .map(|s| (&s.key, s.materiality))
                .collect::<Vec<_>>()
        );
        assert!(r.material.contains(&"risk_factors".to_string()));
        assert!(!r.material.contains(&"mdna".to_string()));
    }

    #[test]
    fn identical_filings_have_no_changes() {
        let r = redline(Q3, Q3, 0.1);
        assert!(r.material.is_empty());
        assert!(r.sections.iter().all(|s| s.changes.is_empty()));
    }
}
