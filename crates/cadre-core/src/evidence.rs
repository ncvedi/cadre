//! Mechanical evidence checks: does a quote really appear in its source, does a
//! number really appear in its quote, and which numbers in a deliverable are
//! not backed by any recorded claim. Deterministic and model-free.

/// A number found in text, with the scale words or symbols written next to it.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundNumber {
    /// The number as written (commas removed, sign applied).
    pub value: f64,
    /// Multiplier implied by a following word or suffix (million, bn, k ...).
    pub scale: f64,
    pub percent: bool,
    pub currency: bool,
    /// The raw text of the number.
    pub raw: String,
}

impl FoundNumber {
    pub fn scaled(&self) -> f64 {
        self.value * self.scale
    }
}

fn scale_word(w: &str) -> Option<f64> {
    Some(match w {
        "thousand" | "k" => 1e3,
        "million" | "millions" | "mn" | "mm" | "m" => 1e6,
        "billion" | "billions" | "bn" | "b" => 1e9,
        "trillion" | "trillions" | "tn" | "t" => 1e12,
        _ => return None,
    })
}

/// Every number in `text`: `1,234.5`, `$2.1 billion`, `57.3%`, `(12.0)` as
/// negative (accounting style), `-4.2`, `3.5bn`, `400k`.
pub fn numbers(text: &str) -> Vec<FoundNumber> {
    let cs: Vec<char> = text.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        let starts =
            c.is_ascii_digit() || (c == '.' && i + 1 < cs.len() && cs[i + 1].is_ascii_digit());
        // Skip digits glued to letters on the left (part of an identifier like "H100" or "Q3").
        if !starts {
            i += 1;
            continue;
        }
        // Also digits inside a path, URL or hash ("deliverables/1234abcd.md", "#42").
        if i > 0 && (cs[i - 1].is_alphabetic() || matches!(cs[i - 1], '_' | '/' | '\\' | '#' | '='))
        {
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '.') {
                i += 1;
            }
            continue;
        }
        let start = i;
        while i < cs.len()
            && (cs[i].is_ascii_digit()
                || (cs[i] == ','
                    && i + 3 < cs.len() + 1
                    && i + 1 < cs.len()
                    && cs[i + 1].is_ascii_digit())
                || (cs[i] == '.' && i + 1 < cs.len() && cs[i + 1].is_ascii_digit()))
        {
            i += 1;
        }
        let raw: String = cs[start..i].iter().collect();
        let digits: String = raw.chars().filter(|c| *c != ',').collect();
        let Ok(mut value) = digits.parse::<f64>() else {
            continue;
        };
        // Sign and accounting parentheses.
        let mut j = start;
        let mut currency = false;
        while j > 0
            && (cs[j - 1] == '$' || cs[j - 1] == '€' || cs[j - 1] == '£' || cs[j - 1] == '¥')
        {
            currency = true;
            j -= 1;
        }
        let minus = j > 0
            && (cs[j - 1] == '-' || cs[j - 1] == '−')
            && (j < 2 || !cs[j - 2].is_alphanumeric());
        // Accounting style: (12.0) is negative.
        let parens = j > 0 && cs[j - 1] == '(' && i < cs.len() && cs[i] == ')';
        if minus || parens {
            value = -value;
        }
        // Suffixes: %, scale letters glued on (3.5bn, 400k), or a following scale word.
        let mut k = i;
        let mut percent = false;
        let mut scale = 1.0;
        if k < cs.len() && cs[k] == '%' {
            percent = true;
        } else {
            let glued_start = k;
            while k < cs.len() && cs[k].is_alphabetic() {
                k += 1;
            }
            let glued: String = cs[glued_start..k].iter().collect::<String>().to_lowercase();
            // A scale letter followed by more of the same token ("52b0c9de", a
            // hex id) is an identifier, not a figure.
            if !glued.is_empty() && k < cs.len() && (cs[k].is_ascii_digit() || cs[k] == '_') {
                while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                    i += 1;
                }
                continue;
            }
            if !glued.is_empty() {
                match scale_word(&glued) {
                    Some(s) => scale = s,
                    None => {
                        // Digits glued to letters on the right ("10nm", "3Q"): not a figure.
                        i = k;
                        continue;
                    }
                }
            } else {
                let mut w = k;
                while w < cs.len() && cs[w] == ' ' {
                    w += 1;
                }
                let ws = w;
                while w < cs.len() && cs[w].is_alphabetic() {
                    w += 1;
                }
                let word: String = cs[ws..w].iter().collect::<String>().to_lowercase();
                if word.len() > 1 {
                    if let Some(s) = scale_word(&word) {
                        scale = s;
                    } else if word == "percent" {
                        percent = true;
                    }
                }
            }
        }
        out.push(FoundNumber {
            value,
            scale,
            percent,
            currency,
            raw,
        });
        i = i.max(start + 1);
    }
    out
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    if a == b {
        return true;
    }
    let scale = a.abs().max(b.abs());
    (a - b).abs() <= rel * scale || (a - b).abs() < 1e-9
}

/// Whether `value` appears in `text`, allowing for how figures are written:
/// in units, thousands, millions or billions (tables "in millions"), with
/// scale words, as a percent or as a fraction, and rounded to the precision
/// written (a quote of "57.3%" supports 0.5731).
pub fn value_in_text(value: f64, text: &str) -> bool {
    let multipliers = [1.0, 1e3, 1e6, 1e9, 1e12, 1e-3, 1e-6, 1e-9, 1e-12];
    numbers(text).iter().any(|n| {
        let decimals = n.raw.split('.').nth(1).map(|d| d.len()).unwrap_or(0) as i32;
        // Half a unit in the last written digit, relative to the number written.
        let rounding = if n.value != 0.0 {
            (0.5 * 10f64.powi(-decimals) / n.value.abs()).min(0.05)
        } else {
            0.0
        };
        let tol = rounding.max(0.0005);
        let written = n.scaled();
        multipliers.iter().any(|m| close(written * m, value, tol))
            || (n.percent && (close(n.value / 100.0, value, tol) || close(n.value, value, tol)))
    })
}

/// Lower-case and collapse whitespace and typographic punctuation, so a quote
/// copied from a PDF still matches the stored text.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        let c = match c {
            '\u{2018}' | '\u{2019}' | '\u{201B}' => '\'',
            '\u{201C}' | '\u{201D}' => '"',
            '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
            '\u{00A0}' => ' ',
            c => c,
        };
        if c.is_whitespace() {
            if !space && !out.is_empty() {
                out.push(' ');
            }
            space = true;
        } else {
            out.extend(c.to_lowercase());
            space = false;
        }
    }
    out.trim_end().to_string()
}

/// Find a quote in a source. Returns the character span in the *normalized*
/// source text, or None.
pub fn locate_quote(source: &str, quote: &str) -> Option<(usize, usize)> {
    let q = normalize(quote);
    if q.chars().count() < 8 {
        return None;
    }
    let s = normalize(source);
    s.find(&q).map(|b| {
        let start = s[..b].chars().count();
        (start, start + q.chars().count())
    })
}

/// Find a quote in a source and return its character span in the *original*
/// source text (for highlighting), using the same normalisation as
/// [`locate_quote`].
pub fn locate_quote_raw(source: &str, quote: &str) -> Option<(usize, usize)> {
    let q = normalize(quote);
    if q.chars().count() < 8 {
        return None;
    }
    // Normalise the source while remembering, for each output char, the
    // original char index it came from.
    let mut out = String::with_capacity(source.len());
    let mut map: Vec<usize> = Vec::with_capacity(source.len());
    let mut space = false;
    for (i, c) in source.chars().enumerate() {
        let c = match c {
            '\u{2018}' | '\u{2019}' | '\u{201B}' => '\'',
            '\u{201C}' | '\u{201D}' => '"',
            '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
            '\u{00A0}' => ' ',
            c => c,
        };
        if c.is_whitespace() {
            if !space && !out.is_empty() {
                out.push(' ');
                map.push(i);
            }
            space = true;
        } else {
            for l in c.to_lowercase() {
                out.push(l);
                map.push(i);
            }
            space = false;
        }
    }
    let b = out.find(&q)?;
    let start = out[..b].chars().count();
    let len = q.chars().count();
    let first = *map.get(start)?;
    let last = *map.get(start + len - 1)?;
    Some((first, last + 1))
}

/// Numbers in a deliverable's text that no claim value supports. Years,
/// ordinals and small counts (below 10, without a unit) are ignored, as are
/// numbers that only identify things (H100, Q3, 10-K).
pub fn uncited_numbers(text: &str, claim_values: &[f64]) -> Vec<String> {
    numbers(text)
        .into_iter()
        .filter(|n| {
            let v = n.value.abs();
            let is_year = n.scale == 1.0
                && !n.percent
                && !n.currency
                && n.value.fract() == 0.0
                && (1900.0..=2100.0).contains(&v)
                && !n.raw.contains(',');
            let small_count =
                n.scale == 1.0 && !n.percent && !n.currency && v < 10.0 && n.value.fract() == 0.0;
            !is_year && !small_count
        })
        .filter(|n| {
            !claim_values.iter().any(|cv| {
                let probe = if n.percent {
                    format!("{}%", n.raw)
                } else if n.scale != 1.0 {
                    format!("{} {}", n.raw, scale_name(n.scale))
                } else {
                    n.raw.clone()
                };
                value_in_text(*cv, &probe)
            })
        })
        .map(|n| {
            if n.percent {
                format!("{}%", n.raw)
            } else if n.scale != 1.0 {
                format!("{} {}", n.raw, scale_name(n.scale))
            } else {
                n.raw
            }
        })
        .collect()
}

fn scale_name(s: f64) -> &'static str {
    if s == 1e3 {
        "thousand"
    } else if s == 1e6 {
        "million"
    } else if s == 1e9 {
        "billion"
    } else {
        "trillion"
    }
}

/// Verify a non-numeric clause/rule-span claim (Track C/D/E/F/H):
/// checks that the exact clause quote exists in the source text and that an
/// optional expected keyword/condition appears within the quote.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ClauseVerification {
    pub verified: bool,
    pub span: Option<(usize, usize)>,
    pub note: String,
}

pub fn verify_clause_claim(
    source_text: &str,
    quote: &str,
    required_term: Option<&str>,
) -> ClauseVerification {
    let Some(span) = locate_quote_raw(source_text, quote) else {
        return ClauseVerification {
            verified: false,
            span: None,
            note: "Clause quote not found in stored source".into(),
        };
    };
    if let Some(term) = required_term {
        if !quote.to_lowercase().contains(&term.to_lowercase()) {
            return ClauseVerification {
                verified: false,
                span: Some(span),
                note: format!("Clause found, but required term '{term}' missing from quote"),
            };
        }
    }
    ClauseVerification {
        verified: true,
        span: Some(span),
        note: format!("Clause span verified at chars {}..{}", span.0, span.1),
    }
}

/// Verify a structured API / feed / on-chain JSON claim against an expected
/// JSON Pointer (e.g. `"/data/cpi_yoy"`) and optional numeric value within tolerance.
pub fn verify_structured_feed_claim(
    payload_json: &str,
    pointer: &str,
    expected_value: Option<f64>,
    tol: f64,
) -> Result<serde_json::Value, String> {
    let doc: serde_json::Value =
        serde_json::from_str(payload_json).map_err(|e| format!("invalid JSON snapshot: {e}"))?;
    let got = doc
        .pointer(pointer)
        .cloned()
        .ok_or_else(|| format!("JSON pointer '{pointer}' not found in snapshot"))?;
    if let Some(exp) = expected_value {
        let actual = got
            .as_f64()
            .ok_or_else(|| format!("value at '{pointer}' is not numeric"))?;
        if (actual - exp).abs() > tol.max(exp.abs() * 0.005) {
            return Err(format!(
                "snapshot value {actual} at '{pointer}' does not match claimed {exp}"
            ));
        }
    }
    Ok(got)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clause_and_structured_feed_verifiers_work() {
        let rule = "Settlement occurs via BLS.gov initial CPI release before 13:30 UTC.";
        let ok = verify_clause_claim(
            rule,
            "BLS.gov initial CPI release before 13:30 UTC",
            Some("13:30 UTC"),
        );
        assert!(ok.verified);
        let bad = verify_clause_claim(rule, "BLS.gov initial CPI release", Some("EST"));
        assert!(!bad.verified);

        let snap = r#"{"block": 21004500, "pool": {"tvl_usd": 42500000.0}}"#;
        assert!(
            verify_structured_feed_claim(snap, "/pool/tvl_usd", Some(42_500_000.0), 1.0).is_ok()
        );
        assert!(
            verify_structured_feed_claim(snap, "/pool/tvl_usd", Some(50_000_000.0), 1.0).is_err()
        );
    }

    #[test]
    fn identifiers_are_not_figures() {
        for t in [
            "Wrote deliverables/52b0c9de.md",
            "Wrote deliverables/12345678.md",
            "see #42 and id=7731",
            "hash 9m3k2q1z",
        ] {
            assert!(
                uncited_numbers(t, &[]).is_empty(),
                "{t}: {:?}",
                uncited_numbers(t, &[])
            );
        }
        assert_eq!(
            uncited_numbers("Revenue was $3.5bn and margin 52%.", &[]).len(),
            2
        );
    }

    #[test]
    fn raw_quote_span_maps_to_original_text() {
        let src = "Header\n\nRevenue   was  $1,250\u{a0}MILLION for the year.";
        let (a, b) = locate_quote_raw(src, "revenue was $1,250 million").unwrap();
        let got: String = src.chars().skip(a).take(b - a).collect();
        assert_eq!(got, "Revenue   was  $1,250\u{a0}MILLION");
        assert!(locate_quote_raw(src, "not in there at all").is_none());
    }

    #[test]
    fn extracts_numbers_with_scales_and_signs() {
        let ns = numbers("Revenue was $1,234.5 million, up 57.3% while capex fell (12.0) and debt was 3.5bn; 400k units");
        let vals: Vec<f64> = ns.iter().map(|n| n.scaled()).collect();
        assert!(vals.contains(&1_234.5e6));
        assert!(vals.contains(&57.3));
        assert!(vals.contains(&-12.0));
        assert!(vals.contains(&3.5e9));
        assert!(vals.contains(&400e3));
        assert!(ns.iter().any(|n| n.percent));
        // Identifiers are not figures.
        assert!(numbers("H100 shipments in Q3 on 10nm").is_empty());
    }

    #[test]
    fn values_match_across_units_and_rounding() {
        let q = "Total revenue of $35,082 million, gross margin of 74.6%";
        assert!(value_in_text(35_082.0, q));
        assert!(value_in_text(35.082e9, q));
        assert!(value_in_text(0.746, q));
        assert!(value_in_text(74.6, q));
        assert!(value_in_text(0.7461, q), "rounded to the written precision");
        assert!(!value_in_text(36_000.0, q));
        assert!(!value_in_text(0.80, q));
    }

    #[test]
    fn quotes_are_located_despite_formatting() {
        let src = "Data Center revenue was\n$30.8   billion, up 112% \u{2014} a record.";
        assert!(locate_quote(src, "data center revenue was $30.8 billion").is_some());
        assert!(locate_quote(src, "up 112% - a record").is_some());
        assert!(locate_quote(src, "revenue was $31.8 billion").is_none());
        assert!(locate_quote(src, "short").is_none());
    }

    #[test]
    fn uncited_numbers_are_found() {
        let text = "In 2025 revenue reached $35,082 million and gross margin was 74.6%. We cover 3 segments. Opex was $4.1 billion.";
        let missing = uncited_numbers(text, &[35_082e6, 0.746]);
        assert_eq!(missing, vec!["4.1 billion".to_string()]);
        assert!(uncited_numbers(text, &[35_082e6, 0.746, 4.1e9]).is_empty());
    }
}
