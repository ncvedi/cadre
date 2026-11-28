//! A small, deterministic arithmetic evaluator for derived claims.
//!
//! Derived numbers in a deliverable (margins, growth rates, bridges) are
//! recomputed from their cited inputs with this evaluator instead of trusting
//! the model's arithmetic. Grammar:
//!
//! ```text
//! expr   := term (('+' | '-') term)*
//! term   := unary (('*' | '/') unary)*
//! unary  := '-' unary | power
//! power  := atom ('^' unary)?
//! atom   := number | ident | ident '(' expr (',' expr)* ')' | '(' expr ')'
//! ```
//!
//! Functions: `abs`, `min`, `max`, `sqrt`, `ln`, `log10`, `exp`, `round`.
//! Identifiers are bound by the caller (each names an input claim).

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(char),
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let mut out = vec![];
    let cs: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '.' || cs[i] == '_') {
                i += 1;
            }
            if i < cs.len() && (cs[i] == 'e' || cs[i] == 'E') {
                let save = i;
                i += 1;
                if i < cs.len() && (cs[i] == '+' || cs[i] == '-') {
                    i += 1;
                }
                if i < cs.len() && cs[i].is_ascii_digit() {
                    while i < cs.len() && cs[i].is_ascii_digit() {
                        i += 1;
                    }
                } else {
                    i = save;
                }
            }
            let s: String = cs[start..i].iter().filter(|c| **c != '_').collect();
            out.push(Tok::Num(
                s.parse().map_err(|_| format!("bad number {s:?}"))?,
            ));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(cs[start..i].iter().collect()));
        } else if "+-*/^(),".contains(c) {
            out.push(Tok::Op(c));
            i += 1;
        } else {
            return Err(format!("unexpected character {c:?}"));
        }
    }
    Ok(out)
}

struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    vars: &'a HashMap<String, f64>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn eat(&mut self, op: char) -> bool {
        if self.peek() == Some(&Tok::Op(op)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expr(&mut self) -> Result<f64, String> {
        let mut v = self.term()?;
        loop {
            if self.eat('+') {
                v += self.term()?;
            } else if self.eat('-') {
                v -= self.term()?;
            } else {
                return Ok(v);
            }
        }
    }
    fn term(&mut self) -> Result<f64, String> {
        let mut v = self.unary()?;
        loop {
            if self.eat('*') {
                v *= self.unary()?;
            } else if self.eat('/') {
                let d = self.unary()?;
                if d == 0.0 {
                    return Err("division by zero".into());
                }
                v /= d;
            } else {
                return Ok(v);
            }
        }
    }
    fn unary(&mut self) -> Result<f64, String> {
        if self.eat('-') {
            return Ok(-self.unary()?);
        }
        if self.eat('+') {
            return self.unary();
        }
        self.power()
    }
    fn power(&mut self) -> Result<f64, String> {
        let base = self.atom()?;
        if self.eat('^') {
            let e = self.unary()?;
            return Ok(base.powf(e));
        }
        Ok(base)
    }
    fn atom(&mut self) -> Result<f64, String> {
        match self.toks.get(self.pos).cloned() {
            Some(Tok::Num(n)) => {
                self.pos += 1;
                Ok(n)
            }
            Some(Tok::Ident(name)) => {
                self.pos += 1;
                if self.eat('(') {
                    let mut args = vec![self.expr()?];
                    while self.eat(',') {
                        args.push(self.expr()?);
                    }
                    if !self.eat(')') {
                        return Err(format!("missing ) after arguments to {name}"));
                    }
                    call(&name, &args)
                } else {
                    self.vars
                        .get(&name)
                        .copied()
                        .ok_or_else(|| format!("unknown input {name:?}"))
                }
            }
            Some(Tok::Op('(')) => {
                self.pos += 1;
                let v = self.expr()?;
                if !self.eat(')') {
                    return Err("missing )".into());
                }
                Ok(v)
            }
            Some(t) => Err(format!("unexpected {t:?}")),
            None => Err("unexpected end of formula".into()),
        }
    }
}

fn call(name: &str, a: &[f64]) -> Result<f64, String> {
    let one = || {
        if a.len() == 1 {
            Ok(a[0])
        } else {
            Err(format!("{name} takes one argument"))
        }
    };
    Ok(match name {
        "abs" => one()?.abs(),
        "sqrt" => one()?.sqrt(),
        "ln" => one()?.ln(),
        "log10" => one()?.log10(),
        "exp" => one()?.exp(),
        "round" => one()?.round(),
        "min" => a.iter().cloned().fold(f64::INFINITY, f64::min),
        "max" => a.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        _ => return Err(format!("unknown function {name}")),
    })
}

/// Evaluate `src` with the given variable bindings.
pub fn eval(src: &str, vars: &HashMap<String, f64>) -> Result<f64, String> {
    let toks = lex(src)?;
    if toks.is_empty() {
        return Err("empty formula".into());
    }
    let mut p = Parser { toks, pos: 0, vars };
    let v = p.expr()?;
    if p.pos != p.toks.len() {
        return Err(format!(
            "unexpected {:?} after the expression",
            p.toks[p.pos]
        ));
    }
    if !v.is_finite() {
        return Err("result is not a finite number".into());
    }
    Ok(v)
}

/// The identifiers a formula refers to (excluding function names).
pub fn variables(src: &str) -> Result<Vec<String>, String> {
    let toks = lex(src)?;
    let mut out = vec![];
    for (i, t) in toks.iter().enumerate() {
        if let Tok::Ident(n) = t {
            let is_call = toks.get(i + 1) == Some(&Tok::Op('('));
            if !is_call && !out.contains(n) {
                out.push(n.clone());
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(pairs: &[(&str, f64)]) -> HashMap<String, f64> {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    #[test]
    fn arithmetic_and_precedence() {
        let e = HashMap::new();
        assert_eq!(eval("1 + 2 * 3", &e).unwrap(), 7.0);
        assert_eq!(eval("(1 + 2) * 3", &e).unwrap(), 9.0);
        assert_eq!(eval("-2 ^ 2", &e).unwrap(), -4.0);
        assert_eq!(eval("2 ^ -1", &e).unwrap(), 0.5);
        assert_eq!(eval("1e3 + 1_000", &e).unwrap(), 2000.0);
        assert_eq!(eval("max(1, 5, 3) - min(4, 2)", &e).unwrap(), 3.0);
    }

    #[test]
    fn margins_and_growth_from_inputs() {
        let vars = v(&[
            ("gross_profit", 573.0),
            ("revenue", 1000.0),
            ("prior", 800.0),
        ]);
        assert!((eval("gross_profit / revenue", &vars).unwrap() - 0.573).abs() < 1e-12);
        assert!((eval("(revenue - prior) / prior * 100", &vars).unwrap() - 25.0).abs() < 1e-12);
        assert_eq!(
            variables("(revenue - prior) / abs(prior)").unwrap(),
            vec!["revenue".to_string(), "prior".to_string()]
        );
    }

    #[test]
    fn errors_are_reported() {
        let e = HashMap::new();
        assert!(eval("1 / 0", &e).is_err());
        assert!(eval("x + 1", &e).is_err());
        assert!(eval("1 +", &e).is_err());
        assert!(eval("1 2", &e).is_err());
        assert!(eval("foo(1)", &e).is_err());
        assert!(eval("", &e).is_err());
    }
}
