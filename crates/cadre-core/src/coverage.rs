//! Pure logic for always-on coverage: matching inbound signals against
//! trigger filters, filling task templates, and evaluating thesis criteria.

use serde_json::Value;

/// Whether a signal matches a trigger filter. A filter is a JSON object:
/// - `"tickers": ["NVDA", "TSM"]` — the signal's entity ticker is one of these;
/// - `"min": {"field": 3}` / `"max": {"field": 0}` — numeric bounds on payload
///   fields (`abs_move_sigma >= 3`); `"abs_min"` bounds the absolute value;
/// - any other key — the payload field equals the value (strings compared
///   case-insensitively); an array means any of its values.
///
/// An empty filter matches everything. Dotted keys reach into nested objects.
pub fn filter_matches(filter: &Value, payload: &Value, ticker: Option<&str>) -> bool {
    let Some(f) = filter.as_object() else {
        return true;
    };
    for (k, want) in f {
        let ok = match k.as_str() {
            "tickers" => match (want.as_array(), ticker) {
                (Some(list), Some(t)) => list
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|w| w.eq_ignore_ascii_case(t)),
                _ => false,
            },
            "min" | "max" | "abs_min" => want
                .as_object()
                .map(|bounds| {
                    bounds.iter().all(|(field, b)| {
                        match (lookup(payload, field).and_then(Value::as_f64), b.as_f64()) {
                            (Some(v), Some(b)) => match k.as_str() {
                                "min" => v >= b,
                                "max" => v <= b,
                                _ => v.abs() >= b,
                            },
                            _ => false,
                        }
                    })
                })
                .unwrap_or(false),
            _ => {
                let got = lookup(payload, k);
                match want {
                    Value::Array(options) => options.iter().any(|o| same(got, o)),
                    w => same(got, w),
                }
            }
        };
        if !ok {
            return false;
        }
    }
    true
}

fn same(got: Option<&Value>, want: &Value) -> bool {
    match (got, want) {
        (Some(Value::String(a)), Value::String(b)) => a.eq_ignore_ascii_case(b),
        (Some(a), b) => a == b,
        (None, _) => false,
    }
}

fn lookup<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for part in path.split('.') {
        cur = cur.get(part)?;
    }
    Some(cur)
}

/// Fill `{{path}}` placeholders from a JSON context. Unknown placeholders are
/// left visible (as `{{path}}`) so a bad template is obvious on the board.
pub fn render(template: &str, ctx: &Value) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(a) = rest.find("{{") {
        out.push_str(&rest[..a]);
        let after = &rest[a + 2..];
        let Some(b) = after.find("}}") else {
            out.push_str(&rest[a..]);
            return out;
        };
        let key = after[..b].trim();
        match lookup(ctx, key) {
            Some(Value::String(s)) => out.push_str(s),
            Some(Value::Null) | None => {
                out.push_str("{{");
                out.push_str(key);
                out.push_str("}}");
            }
            Some(v) => out.push_str(&v.to_string()),
        }
        rest = &after[b + 2..];
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CriterionState {
    Ok,
    Warning,
    Breached,
}

impl CriterionState {
    pub fn as_str(self) -> &'static str {
        match self {
            CriterionState::Ok => "ok",
            CriterionState::Warning => "warning",
            CriterionState::Breached => "breached",
        }
    }
}

/// Evaluate a criterion "value OP threshold", where the criterion is
/// *breached* when the comparison holds (kill criteria are written as the
/// condition that kills the thesis: `hbm_price_yoy < 0`). Within `warn_margin`
/// (a fraction of the threshold's magnitude, or absolute when the threshold is
/// zero) of breaching, it is a warning.
pub fn evaluate(
    op: &str,
    threshold: f64,
    warn_margin: f64,
    value: f64,
) -> Result<CriterionState, String> {
    let breached = match op {
        "<" => value < threshold,
        "<=" => value <= threshold,
        ">" => value > threshold,
        ">=" => value >= threshold,
        _ => return Err(format!("unknown comparison {op:?} (use <, <=, > or >=)")),
    };
    if breached {
        return Ok(CriterionState::Breached);
    }
    let band = if threshold == 0.0 {
        warn_margin.abs()
    } else {
        (threshold * warn_margin).abs()
    };
    let near = match op {
        "<" | "<=" => value - threshold <= band,
        _ => threshold - value <= band,
    };
    Ok(if near {
        CriterionState::Warning
    } else {
        CriterionState::Ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn filters_match_tickers_fields_and_bounds() {
        let p = json!({"form": "10-Q", "move": {"sigma": -3.4}, "region": "ERCOT", "mw": 450});
        assert!(filter_matches(&json!({}), &p, None));
        assert!(filter_matches(
            &json!({"tickers": ["nvda", "TSM"]}),
            &p,
            Some("NVDA")
        ));
        assert!(!filter_matches(
            &json!({"tickers": ["AMD"]}),
            &p,
            Some("NVDA")
        ));
        assert!(!filter_matches(&json!({"tickers": ["AMD"]}), &p, None));
        assert!(filter_matches(&json!({"form": ["10-K", "10-q"]}), &p, None));
        assert!(!filter_matches(&json!({"form": "8-K"}), &p, None));
        assert!(filter_matches(
            &json!({"abs_min": {"move.sigma": 3}}),
            &p,
            None
        ));
        assert!(filter_matches(
            &json!({"region": "ercot", "min": {"mw": 300}}),
            &p,
            None
        ));
        assert!(!filter_matches(&json!({"min": {"mw": 500}}), &p, None));
        assert!(!filter_matches(&json!({"min": {"missing": 1}}), &p, None));
    }

    #[test]
    fn templates_fill_placeholders() {
        let ctx =
            json!({"entity": "NVIDIA", "payload": {"form": "10-Q", "url": "https://x"}, "n": 3});
        assert_eq!(
            render(
                "Read the {{payload.form}} from {{ entity }} ({{payload.url}}) x{{n}} {{nope}}",
                &ctx
            ),
            "Read the 10-Q from NVIDIA (https://x) x3 {{nope}}"
        );
        assert_eq!(render("unclosed {{x", &ctx), "unclosed {{x");
    }

    #[test]
    fn criteria_breach_and_warn() {
        // Kill if HBM price growth turns negative.
        assert_eq!(evaluate("<", 0.0, 0.05, 0.20).unwrap(), CriterionState::Ok);
        assert_eq!(
            evaluate("<", 0.0, 0.05, 0.03).unwrap(),
            CriterionState::Warning
        );
        assert_eq!(
            evaluate("<", 0.0, 0.05, -0.01).unwrap(),
            CriterionState::Breached
        );
        // Kill if inventory days exceed 150 (warn within 10%).
        assert_eq!(
            evaluate(">", 150.0, 0.1, 120.0).unwrap(),
            CriterionState::Ok
        );
        assert_eq!(
            evaluate(">", 150.0, 0.1, 140.0).unwrap(),
            CriterionState::Warning
        );
        assert_eq!(
            evaluate(">=", 150.0, 0.1, 150.0).unwrap(),
            CriterionState::Breached
        );
        assert!(evaluate("==", 1.0, 0.1, 1.0).is_err());
    }
}
