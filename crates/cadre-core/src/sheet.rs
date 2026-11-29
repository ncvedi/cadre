//! Formula-verified workbooks.
//!
//! A workbook spec names sheets and cells. A cell is text, a number, a formula
//! (a string starting with `=`), a claim binding `{"claim": "<id>"}` (its
//! value comes from a verified claim), or a declared assumption
//! `{"value": n, "input": true, "note": "..."}`. Verification:
//!
//! - every cell listed in `outputs` must be a formula: hardcoded outputs are
//!   rejected;
//! - every number a formula depends on must be claim-bound or a declared
//!   assumption, so no figure enters the model unexplained;
//! - formulas are recalculated here (A1 references, `Sheet!A1`, ranges,
//!   SUM/AVERAGE/MIN/MAX/COUNT/IF/ROUND/ABS/AND/OR/NOT/IFERROR, comparison and
//!   arithmetic operators), with cycle and error detection, and the computed
//!   values are written into the file as the formulas' cached results.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Cell {
    Empty,
    Text(String),
    Number(f64),
    Formula(String),
    Claim { claim: String, value: Option<f64> },
    Input { value: f64, note: String },
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SheetSpec {
    pub name: String,
    pub cells: BTreeMap<String, Value>,
    /// Optional column widths, e.g. {"A": 32}.
    #[serde(default)]
    pub widths: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkbookSpec {
    pub name: String,
    pub sheets: Vec<SheetSpec>,
    #[serde(default)]
    pub outputs: Vec<String>,
}

/// A parsed cell address: sheet index, column (0-based), row (0-based).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Addr {
    pub sheet: usize,
    pub col: u32,
    pub row: u32,
}

pub fn col_name(mut c: u32) -> String {
    let mut s = vec![];
    loop {
        s.push((b'A' + (c % 26) as u8) as char);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    s.iter().rev().collect()
}

/// Parse "B12" into (col, row), 0-based.
pub fn parse_a1(s: &str) -> Option<(u32, u32)> {
    let s = s.trim().trim_start_matches('$');
    let letters: String = s.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let rest = s[letters.len()..].trim_start_matches('$');
    let row: u32 = rest.parse().ok()?;
    if row == 0 {
        return None;
    }
    let mut col: u32 = 0;
    for ch in letters.to_ascii_uppercase().chars() {
        col = col * 26 + (ch as u32 - 'A' as u32 + 1);
    }
    Some((col - 1, row - 1))
}

pub fn a1(col: u32, row: u32) -> String {
    format!("{}{}", col_name(col), row + 1)
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ref(Option<String>, String),
    Range(Option<String>, String, String),
    Ident(String),
    Op(String),
    LParen,
    RParen,
    Comma,
}

fn tokenize(f: &str) -> Result<Vec<Tok>, String> {
    let cs: Vec<char> = f.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit()
            || (c == '.' && cs.get(i + 1).is_some_and(|d| d.is_ascii_digit()))
        {
            let st = i;
            while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '.') {
                i += 1;
            }
            if i < cs.len()
                && (cs[i] == 'e' || cs[i] == 'E')
                && cs
                    .get(i + 1)
                    .is_some_and(|d| d.is_ascii_digit() || *d == '-' || *d == '+')
            {
                i += 2;
                while i < cs.len() && cs[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let s: String = cs[st..i].iter().collect();
            let mut v: f64 = s.parse().map_err(|_| format!("bad number {s}"))?;
            if i < cs.len() && cs[i] == '%' {
                v /= 100.0;
                i += 1;
            }
            out.push(Tok::Num(v));
        } else if c == '"' {
            let st = i + 1;
            i += 1;
            while i < cs.len() && cs[i] != '"' {
                i += 1;
            }
            out.push(Tok::Str(cs[st..i.min(cs.len())].iter().collect()));
            i += 1;
        } else if c.is_ascii_alphabetic() || c == '$' || c == '\'' || c == '_' {
            // Identifier, reference, sheet-qualified reference or range.
            let mut sheet: Option<String> = None;
            let st = i;
            let word: String;
            if c == '\'' {
                let s2 = i + 1;
                i += 1;
                while i < cs.len() && cs[i] != '\'' {
                    i += 1;
                }
                sheet = Some(cs[s2..i].iter().collect());
                i += 1;
                if cs.get(i) != Some(&'!') {
                    return Err("quoted name must be a sheet reference".into());
                }
                i += 1;
                let s3 = i;
                while i < cs.len() && (cs[i].is_ascii_alphanumeric() || cs[i] == '$') {
                    i += 1;
                }
                word = cs[s3..i].iter().collect();
            } else {
                while i < cs.len()
                    && (cs[i].is_ascii_alphanumeric()
                        || cs[i] == '$'
                        || cs[i] == '_'
                        || cs[i] == '.')
                {
                    i += 1;
                }
                let w: String = cs[st..i].iter().collect();
                if cs.get(i) == Some(&'!') {
                    sheet = Some(w);
                    i += 1;
                    let s3 = i;
                    while i < cs.len() && (cs[i].is_ascii_alphanumeric() || cs[i] == '$') {
                        i += 1;
                    }
                    word = cs[s3..i].iter().collect();
                } else {
                    word = w;
                }
            }
            if cs.get(i) == Some(&':') && parse_a1(&word).is_some() {
                i += 1;
                let s4 = i;
                while i < cs.len() && (cs[i].is_ascii_alphanumeric() || cs[i] == '$') {
                    i += 1;
                }
                let end: String = cs[s4..i].iter().collect();
                if parse_a1(&end).is_none() {
                    return Err(format!("bad range end {end}"));
                }
                out.push(Tok::Range(sheet, word, end));
            } else if parse_a1(&word).is_some() && cs.get(i) != Some(&'(') {
                out.push(Tok::Ref(sheet, word));
            } else if sheet.is_some() {
                return Err(format!("bad reference {word}"));
            } else {
                out.push(Tok::Ident(word.to_ascii_uppercase()));
            }
        } else if c == '(' {
            out.push(Tok::LParen);
            i += 1;
        } else if c == ')' {
            out.push(Tok::RParen);
            i += 1;
        } else if c == ',' || c == ';' {
            out.push(Tok::Comma);
            i += 1;
        } else {
            let two: String = cs[i..(i + 2).min(cs.len())].iter().collect();
            if ["<=", ">=", "<>"].contains(&two.as_str()) {
                out.push(Tok::Op(two));
                i += 2;
            } else if "+-*/^=<>&".contains(c) {
                out.push(Tok::Op(c.to_string()));
                i += 1;
            } else {
                return Err(format!("unexpected character {c:?}"));
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
enum Expr {
    Num(f64),
    Str(String),
    Ref(Addr),
    Range(Addr, Addr),
    Neg(Box<Expr>),
    Bin(String, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

struct Parser<'a> {
    toks: Vec<Tok>,
    i: usize,
    sheet: usize,
    sheets: &'a HashMap<String, usize>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.i).cloned();
        self.i += 1;
        t
    }
    fn sheet_of(&self, s: &Option<String>) -> Result<usize, String> {
        match s {
            None => Ok(self.sheet),
            Some(n) => self
                .sheets
                .get(n)
                .copied()
                .ok_or_else(|| format!("unknown sheet {n}")),
        }
    }
    fn addr(&self, s: &Option<String>, r: &str) -> Result<Addr, String> {
        let (col, row) = parse_a1(r).ok_or_else(|| format!("bad reference {r}"))?;
        Ok(Addr {
            sheet: self.sheet_of(s)?,
            col,
            row,
        })
    }
    fn expr(&mut self) -> Result<Expr, String> {
        self.cmp()
    }
    fn cmp(&mut self) -> Result<Expr, String> {
        let mut l = self.concat()?;
        while let Some(Tok::Op(o)) = self.peek() {
            if ["=", "<", ">", "<=", ">=", "<>"].contains(&o.as_str()) {
                let o = o.clone();
                self.i += 1;
                l = Expr::Bin(o, Box::new(l), Box::new(self.concat()?));
            } else {
                break;
            }
        }
        Ok(l)
    }
    fn concat(&mut self) -> Result<Expr, String> {
        let mut l = self.add()?;
        while let Some(Tok::Op(o)) = self.peek() {
            if o == "&" {
                self.i += 1;
                l = Expr::Bin("&".into(), Box::new(l), Box::new(self.add()?));
            } else {
                break;
            }
        }
        Ok(l)
    }
    fn add(&mut self) -> Result<Expr, String> {
        let mut l = self.mul()?;
        while let Some(Tok::Op(o)) = self.peek() {
            if o == "+" || o == "-" {
                let o = o.clone();
                self.i += 1;
                l = Expr::Bin(o, Box::new(l), Box::new(self.mul()?));
            } else {
                break;
            }
        }
        Ok(l)
    }
    fn mul(&mut self) -> Result<Expr, String> {
        let mut l = self.pow()?;
        while let Some(Tok::Op(o)) = self.peek() {
            if o == "*" || o == "/" {
                let o = o.clone();
                self.i += 1;
                l = Expr::Bin(o, Box::new(l), Box::new(self.pow()?));
            } else {
                break;
            }
        }
        Ok(l)
    }
    fn pow(&mut self) -> Result<Expr, String> {
        let l = self.unary()?;
        if let Some(Tok::Op(o)) = self.peek() {
            if o == "^" {
                self.i += 1;
                return Ok(Expr::Bin("^".into(), Box::new(l), Box::new(self.pow()?)));
            }
        }
        Ok(l)
    }
    fn unary(&mut self) -> Result<Expr, String> {
        if let Some(Tok::Op(o)) = self.peek() {
            if o == "-" {
                self.i += 1;
                return Ok(Expr::Neg(Box::new(self.unary()?)));
            }
            if o == "+" {
                self.i += 1;
                return self.unary();
            }
        }
        self.atom()
    }
    fn atom(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Tok::Num(n)) => Ok(Expr::Num(n)),
            Some(Tok::Str(s)) => Ok(Expr::Str(s)),
            Some(Tok::Ref(s, r)) => Ok(Expr::Ref(self.addr(&s, &r)?)),
            Some(Tok::Range(s, a, b)) => {
                let x = self.addr(&s, &a)?;
                let y = self.addr(&s, &b)?;
                Ok(Expr::Range(x, y))
            }
            Some(Tok::Ident(name)) => {
                if name == "TRUE" {
                    return Ok(Expr::Num(1.0));
                }
                if name == "FALSE" {
                    return Ok(Expr::Num(0.0));
                }
                if self.next() != Some(Tok::LParen) {
                    return Err(format!("unknown name {name}"));
                }
                let mut args = vec![];
                if self.peek() != Some(&Tok::RParen) {
                    loop {
                        args.push(self.expr()?);
                        match self.next() {
                            Some(Tok::Comma) => continue,
                            Some(Tok::RParen) => break,
                            _ => return Err(format!("expected , or ) in {name}(...)")),
                        }
                    }
                } else {
                    self.i += 1;
                }
                Ok(Expr::Call(name, args))
            }
            Some(Tok::LParen) => {
                let e = self.expr()?;
                if self.next() != Some(Tok::RParen) {
                    return Err("missing )".into());
                }
                Ok(e)
            }
            other => Err(format!("unexpected {other:?}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum V {
    N(f64),
    S(String),
    List(Vec<V>),
}

impl V {
    fn num(&self) -> Result<f64, String> {
        match self {
            V::N(n) => Ok(*n),
            V::S(s) if s.is_empty() => Ok(0.0),
            V::S(s) => s
                .trim()
                .parse()
                .map_err(|_| format!("text {s:?} used as a number")),
            V::List(l) if l.len() == 1 => l[0].num(),
            V::List(_) => Err("a range used where one value is needed".into()),
        }
    }
    fn flat(&self, out: &mut Vec<f64>) {
        match self {
            V::N(n) => out.push(*n),
            V::List(l) => l.iter().for_each(|x| x.flat(out)),
            V::S(_) => {}
        }
    }
}

pub struct Workbook {
    pub name: String,
    pub sheet_names: Vec<String>,
    pub cells: BTreeMap<Addr, Cell>,
    pub outputs: Vec<Addr>,
    pub widths: Vec<BTreeMap<String, f64>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CellResult {
    pub sheet: String,
    pub cell: String,
    pub kind: String,
    pub formula: Option<String>,
    pub value: Option<f64>,
    pub text: Option<String>,
    pub claim: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Verification {
    pub ok: bool,
    pub problems: Vec<String>,
    pub outputs: Vec<CellResult>,
    pub claims_bound: Vec<String>,
    pub assumptions: Vec<CellResult>,
    pub values: BTreeMap<String, f64>,
}

impl Workbook {
    /// Build from a spec. `claim_value` resolves a claim id to its verified value
    /// (None when the claim is missing or not verified).
    pub fn from_spec(
        spec: &WorkbookSpec,
        claim_value: &dyn Fn(&str) -> Option<f64>,
    ) -> Result<Self, String> {
        if spec.sheets.is_empty() {
            return Err("a workbook needs at least one sheet".into());
        }
        let mut names: HashMap<String, usize> = HashMap::new();
        for (i, s) in spec.sheets.iter().enumerate() {
            if s.name.is_empty()
                || s.name.len() > 31
                || s.name.contains(['[', ']', ':', '*', '?', '/', '\\'])
            {
                return Err(format!("invalid sheet name {:?}", s.name));
            }
            if names.insert(s.name.clone(), i).is_some() {
                return Err(format!("duplicate sheet {}", s.name));
            }
        }
        let mut cells = BTreeMap::new();
        for (si, s) in spec.sheets.iter().enumerate() {
            for (k, v) in &s.cells {
                let (col, row) =
                    parse_a1(k).ok_or_else(|| format!("{}!{k} is not a cell address", s.name))?;
                let cell = match v {
                    Value::Null => Cell::Empty,
                    Value::Number(n) => Cell::Number(n.as_f64().unwrap_or(0.0)),
                    Value::Bool(b) => Cell::Number(if *b { 1.0 } else { 0.0 }),
                    Value::String(t) if t.starts_with('=') => Cell::Formula(t[1..].to_string()),
                    Value::String(t) => Cell::Text(t.clone()),
                    Value::Object(o) => {
                        if let Some(c) = o.get("claim").and_then(Value::as_str) {
                            Cell::Claim {
                                claim: c.to_string(),
                                value: claim_value(c),
                            }
                        } else if let Some(v) = o.get("value").and_then(Value::as_f64) {
                            Cell::Input {
                                value: v,
                                note: o
                                    .get("note")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                            }
                        } else {
                            return Err(format!(
                                "{}!{k}: an object cell needs \"claim\" or \"value\"",
                                s.name
                            ));
                        }
                    }
                    Value::Array(_) => return Err(format!("{}!{k}: arrays are not cells", s.name)),
                };
                cells.insert(
                    Addr {
                        sheet: si,
                        col,
                        row,
                    },
                    cell,
                );
            }
        }
        let mut outputs = vec![];
        for o in &spec.outputs {
            let (sheet, cell) = match o.split_once('!') {
                Some((s, c)) => (
                    *names
                        .get(s.trim_matches('\''))
                        .ok_or_else(|| format!("output {o}: unknown sheet"))?,
                    c,
                ),
                None => (0, o.as_str()),
            };
            let (col, row) = parse_a1(cell).ok_or_else(|| format!("output {o} is not a cell"))?;
            outputs.push(Addr { sheet, col, row });
        }
        Ok(Workbook {
            name: spec.name.clone(),
            sheet_names: spec.sheets.iter().map(|s| s.name.clone()).collect(),
            cells,
            outputs,
            widths: spec.sheets.iter().map(|s| s.widths.clone()).collect(),
        })
    }

    fn label(&self, a: Addr) -> String {
        format!("{}!{}", self.sheet_names[a.sheet], a1(a.col, a.row))
    }

    fn parse(&self, a: Addr, f: &str) -> Result<Expr, String> {
        let names: HashMap<String, usize> = self
            .sheet_names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i))
            .collect();
        let mut p = Parser {
            toks: tokenize(f)?,
            i: 0,
            sheet: a.sheet,
            sheets: &names,
        };
        let e = p.expr()?;
        if p.i != p.toks.len() {
            return Err(format!(
                "unexpected text after the formula in {}",
                self.label(a)
            ));
        }
        Ok(e)
    }

    /// Every cell a formula reads (ranges expanded).
    fn deps(e: &Expr, out: &mut Vec<Addr>) {
        match e {
            Expr::Ref(a) => out.push(*a),
            Expr::Range(x, y) => {
                for c in x.col.min(y.col)..=x.col.max(y.col) {
                    for r in x.row.min(y.row)..=x.row.max(y.row) {
                        out.push(Addr {
                            sheet: x.sheet,
                            col: c,
                            row: r,
                        });
                    }
                }
            }
            Expr::Neg(x) => Self::deps(x, out),
            Expr::Bin(_, a, b) => {
                Self::deps(a, out);
                Self::deps(b, out);
            }
            Expr::Call(_, args) => args.iter().for_each(|x| Self::deps(x, out)),
            _ => {}
        }
    }

    /// Recalculate every formula and check the rules.
    pub fn verify(&self) -> Verification {
        let mut problems = vec![];
        let mut values: HashMap<Addr, V> = HashMap::new();
        let mut state: HashMap<Addr, u8> = HashMap::new(); // 1 = visiting, 2 = done
        let mut parsed: HashMap<Addr, Expr> = HashMap::new();
        for (a, c) in &self.cells {
            if let Cell::Formula(f) = c {
                match self.parse(*a, f) {
                    Ok(e) => {
                        parsed.insert(*a, e);
                    }
                    Err(e) => problems.push(format!("{}: {e}", self.label(*a))),
                }
            }
        }
        // Inputs referenced by formulas must be claim-bound or declared assumptions.
        let mut referenced: HashSet<Addr> = HashSet::new();
        for e in parsed.values() {
            let mut d = vec![];
            Self::deps(e, &mut d);
            referenced.extend(d);
        }
        for a in &referenced {
            match self.cells.get(a) {
                Some(Cell::Number(_)) => problems.push(format!(
                    "{} is a hardcoded number used by a formula: bind it to a verified claim {{\"claim\": id}} or declare it as an assumption {{\"value\": n, \"input\": true, \"note\": why}}",
                    self.label(*a)
                )),
                Some(Cell::Claim { claim, value: None }) => problems.push(format!("{}: claim {claim} is missing or not verified", self.label(*a))),
                _ => {}
            }
        }
        for o in &self.outputs {
            match self.cells.get(o) {
                Some(Cell::Formula(_)) => {}
                Some(_) => problems.push(format!(
                    "output {} is hardcoded: outputs must be formulas",
                    self.label(*o)
                )),
                None => problems.push(format!("output {} is empty", self.label(*o))),
            }
        }
        let keys: Vec<Addr> = parsed.keys().copied().collect();
        for a in keys {
            if let Err(e) = self.eval_cell(a, &parsed, &mut values, &mut state) {
                problems.push(e);
            }
        }
        let mut uniq = vec![];
        for p in problems {
            if !uniq.contains(&p) {
                uniq.push(p);
            }
        }
        let problems = uniq;
        let num_of = |a: &Addr| -> Option<f64> {
            match self.cells.get(a) {
                Some(Cell::Formula(_)) => values.get(a).and_then(|v| v.num().ok()),
                Some(Cell::Number(n)) => Some(*n),
                Some(Cell::Claim { value, .. }) => *value,
                Some(Cell::Input { value, .. }) => Some(*value),
                _ => None,
            }
        };
        let result = |a: &Addr| -> CellResult {
            let c = self.cells.get(a).cloned().unwrap_or(Cell::Empty);
            CellResult {
                sheet: self.sheet_names[a.sheet].clone(),
                cell: a1(a.col, a.row),
                kind: match &c {
                    Cell::Empty => "empty",
                    Cell::Text(_) => "text",
                    Cell::Number(_) => "number",
                    Cell::Formula(_) => "formula",
                    Cell::Claim { .. } => "claim",
                    Cell::Input { .. } => "assumption",
                }
                .into(),
                formula: if let Cell::Formula(f) = &c {
                    Some(format!("={f}"))
                } else {
                    None
                },
                value: num_of(a),
                text: match (&c, values.get(a)) {
                    (Cell::Text(t), _) => Some(t.clone()),
                    (Cell::Formula(_), Some(V::S(s))) => Some(s.clone()),
                    _ => None,
                },
                claim: if let Cell::Claim { claim, .. } = &c {
                    Some(claim.clone())
                } else {
                    None
                },
                note: if let Cell::Input { note, .. } = &c {
                    Some(note.clone())
                } else {
                    None
                },
            }
        };
        let mut claims_bound: Vec<String> = self
            .cells
            .values()
            .filter_map(|c| {
                if let Cell::Claim { claim, .. } = c {
                    Some(claim.clone())
                } else {
                    None
                }
            })
            .collect();
        claims_bound.sort();
        claims_bound.dedup();
        Verification {
            ok: problems.is_empty(),
            outputs: self.outputs.iter().map(result).collect(),
            assumptions: self
                .cells
                .iter()
                .filter(|(_, c)| matches!(c, Cell::Input { .. }))
                .map(|(a, _)| result(a))
                .collect(),
            claims_bound,
            values: self
                .cells
                .keys()
                .filter_map(|a| num_of(a).map(|v| (self.label(*a), v)))
                .collect(),
            problems,
        }
    }

    fn eval_cell(
        &self,
        a: Addr,
        parsed: &HashMap<Addr, Expr>,
        values: &mut HashMap<Addr, V>,
        state: &mut HashMap<Addr, u8>,
    ) -> Result<V, String> {
        if let Some(v) = values.get(&a) {
            return Ok(v.clone());
        }
        let v = match self.cells.get(&a) {
            None | Some(Cell::Empty) => V::N(0.0),
            Some(Cell::Text(t)) => V::S(t.clone()),
            Some(Cell::Number(n)) => V::N(*n),
            Some(Cell::Claim { value, claim }) => V::N(value.ok_or_else(|| {
                format!(
                    "{}: claim {claim} is missing or not verified",
                    self.label(a)
                )
            })?),
            Some(Cell::Input { value, .. }) => V::N(*value),
            Some(Cell::Formula(_)) => {
                if state.get(&a) == Some(&1) {
                    return Err(format!("{} is part of a circular reference", self.label(a)));
                }
                let e = parsed
                    .get(&a)
                    .ok_or_else(|| format!("{} has an invalid formula", self.label(a)))?;
                state.insert(a, 1);
                let r = self.eval(e, parsed, values, state);
                state.insert(a, 2);
                r.map_err(|err| {
                    if err.contains('!') {
                        err
                    } else {
                        format!("{}: {err}", self.label(a))
                    }
                })?
            }
        };
        values.insert(a, v.clone());
        Ok(v)
    }

    fn eval(
        &self,
        e: &Expr,
        parsed: &HashMap<Addr, Expr>,
        values: &mut HashMap<Addr, V>,
        state: &mut HashMap<Addr, u8>,
    ) -> Result<V, String> {
        Ok(match e {
            Expr::Num(n) => V::N(*n),
            Expr::Str(s) => V::S(s.clone()),
            Expr::Ref(a) => {
                if !self.cells.contains_key(a) {
                    return Err(format!("references empty cell {}", self.label(*a)));
                }
                self.eval_cell(*a, parsed, values, state)?
            }
            Expr::Range(x, y) => {
                let mut l = vec![];
                for c in x.col.min(y.col)..=x.col.max(y.col) {
                    for r in x.row.min(y.row)..=x.row.max(y.row) {
                        let a = Addr {
                            sheet: x.sheet,
                            col: c,
                            row: r,
                        };
                        if self.cells.contains_key(&a) {
                            l.push(self.eval_cell(a, parsed, values, state)?);
                        }
                    }
                }
                V::List(l)
            }
            Expr::Neg(x) => V::N(-self.eval(x, parsed, values, state)?.num()?),
            Expr::Bin(op, l, r) => {
                let a = self.eval(l, parsed, values, state)?;
                let b = self.eval(r, parsed, values, state)?;
                if op == "&" {
                    let s = |v: &V| match v {
                        V::S(s) => s.clone(),
                        other => other.num().map(|n| n.to_string()).unwrap_or_default(),
                    };
                    return Ok(V::S(s(&a) + &s(&b)));
                }
                let (x, y) = (a.num()?, b.num()?);
                let bool = |t: bool| V::N(if t { 1.0 } else { 0.0 });
                match op.as_str() {
                    "+" => V::N(x + y),
                    "-" => V::N(x - y),
                    "*" => V::N(x * y),
                    "/" => {
                        if y == 0.0 {
                            return Err("division by zero".into());
                        }
                        V::N(x / y)
                    }
                    "^" => V::N(x.powf(y)),
                    "=" => bool((x - y).abs() < 1e-12),
                    "<>" => bool((x - y).abs() >= 1e-12),
                    "<" => bool(x < y),
                    ">" => bool(x > y),
                    "<=" => bool(x <= y),
                    ">=" => bool(x >= y),
                    o => return Err(format!("unknown operator {o}")),
                }
            }
            Expr::Call(name, args) => {
                let mut nums = || -> Result<Vec<f64>, String> {
                    let mut out = vec![];
                    for a in args {
                        self.eval(a, parsed, values, state)?.flat(&mut out);
                    }
                    Ok(out)
                };
                match name.as_str() {
                    "SUM" => V::N(nums()?.iter().sum()),
                    "AVERAGE" => {
                        let v = nums()?;
                        if v.is_empty() {
                            return Err("AVERAGE of nothing".into());
                        }
                        V::N(v.iter().sum::<f64>() / v.len() as f64)
                    }
                    "MIN" => V::N(nums()?.into_iter().fold(f64::INFINITY, f64::min)),
                    "MAX" => V::N(nums()?.into_iter().fold(f64::NEG_INFINITY, f64::max)),
                    "COUNT" => V::N(nums()?.len() as f64),
                    "PRODUCT" => V::N(nums()?.iter().product()),
                    "ABS" | "ROUND" | "SQRT" | "LN" | "EXP" => {
                        let v = nums()?;
                        let x = *v.first().ok_or(format!("{name} needs an argument"))?;
                        match name.as_str() {
                            "ABS" => V::N(x.abs()),
                            "SQRT" => V::N(x.sqrt()),
                            "LN" => V::N(x.ln()),
                            "EXP" => V::N(x.exp()),
                            _ => {
                                let d = v.get(1).copied().unwrap_or(0.0);
                                let m = 10f64.powi(d as i32);
                                V::N((x * m).round() / m)
                            }
                        }
                    }
                    "IF" => {
                        if args.len() < 2 {
                            return Err("IF needs a condition and a value".into());
                        }
                        let c = self.eval(&args[0], parsed, values, state)?.num()?;
                        if c != 0.0 {
                            self.eval(&args[1], parsed, values, state)?
                        } else if let Some(e) = args.get(2) {
                            self.eval(e, parsed, values, state)?
                        } else {
                            V::N(0.0)
                        }
                    }
                    "IFERROR" => match self.eval(
                        args.first().ok_or("IFERROR needs arguments")?,
                        parsed,
                        values,
                        state,
                    ) {
                        Ok(v) => v,
                        Err(_) => self.eval(
                            args.get(1).ok_or("IFERROR needs a fallback")?,
                            parsed,
                            values,
                            state,
                        )?,
                    },
                    "AND" => V::N(if nums()?.iter().all(|x| *x != 0.0) {
                        1.0
                    } else {
                        0.0
                    }),
                    "OR" => V::N(if nums()?.iter().any(|x| *x != 0.0) {
                        1.0
                    } else {
                        0.0
                    }),
                    "NOT" => V::N(if nums()?.first().copied().unwrap_or(0.0) == 0.0 {
                        1.0
                    } else {
                        0.0
                    }),
                    other => return Err(format!("unsupported function {other}")),
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(cells: Value, outputs: &[&str]) -> WorkbookSpec {
        serde_json::from_value(
            json!({"name": "m", "sheets": [{"name": "Model", "cells": cells}], "outputs": outputs}),
        )
        .unwrap()
    }

    #[test]
    fn addresses_round_trip() {
        assert_eq!(parse_a1("A1"), Some((0, 0)));
        assert_eq!(parse_a1("$AB$12"), Some((27, 11)));
        assert_eq!(a1(27, 11), "AB12");
        assert_eq!(col_name(701), "ZZ");
        assert!(parse_a1("A0").is_none());
    }

    #[test]
    fn recalculates_with_claims_and_assumptions() {
        let s = spec(
            json!({"A1": "Revenue", "B1": {"claim": "c-rev"}, "A2": "Gross profit", "B2": {"claim": "c-gp"},
                   "A3": "Gross margin", "B3": "=B2/B1", "B4": {"value": 0.25, "input": true, "note": "tax rate"},
                   "B5": "=ROUND(B2*(1-B4), 1)", "B6": "=IF(B3>50%, \"high\", \"low\")", "B7": "=SUM(B1:B2)"}),
            &["Model!B3", "B5"],
        );
        let claims = |id: &str| match id {
            "c-rev" => Some(1250.0),
            "c-gp" => Some(700.0),
            _ => None,
        };
        let v = Workbook::from_spec(&s, &claims).unwrap().verify();
        assert!(v.ok, "{:?}", v.problems);
        assert!((v.outputs[0].value.unwrap() - 0.56).abs() < 1e-9);
        assert_eq!(v.outputs[1].value, Some(525.0));
        assert_eq!(v.values["Model!B7"], 1950.0);
        assert_eq!(v.claims_bound, vec!["c-gp", "c-rev"]);
        assert_eq!(v.assumptions.len(), 1);
    }

    #[test]
    fn rejects_hardcoded_outputs_and_unexplained_inputs() {
        let s = spec(
            json!({"B1": 1250, "B2": "=B1*0.56", "B3": 700}),
            &["B2", "B3"],
        );
        let v = Workbook::from_spec(&s, &|_| None).unwrap().verify();
        assert!(!v.ok);
        assert!(
            v.problems
                .iter()
                .any(|p| p.contains("Model!B1 is a hardcoded number")),
            "{:?}",
            v.problems
        );
        assert!(
            v.problems
                .iter()
                .any(|p| p.contains("output Model!B3 is hardcoded")),
            "{:?}",
            v.problems
        );
    }

    #[test]
    fn errors_cycles_and_unverified_claims() {
        let s = spec(
            json!({"A1": "=A2+1", "A2": "=A1", "B1": {"claim": "missing"}, "B2": "=B1*2", "C1": "=1/0", "D1": "=Z9"}),
            &[],
        );
        let v = Workbook::from_spec(&s, &|_| None).unwrap().verify();
        let all = v.problems.join("\n");
        assert!(all.contains("circular"), "{all}");
        assert!(
            all.contains("claim missing is missing or not verified"),
            "{all}"
        );
        assert!(all.contains("division by zero"), "{all}");
        assert!(all.contains("references empty cell Model!Z9"), "{all}");
    }

    #[test]
    fn cross_sheet_references() {
        let s: WorkbookSpec = serde_json::from_value(json!({"name": "m", "sheets": [
            {"name": "Inputs", "cells": {"B1": {"value": 100, "input": true}}},
            {"name": "Model", "cells": {"B1": "=Inputs!B1*2", "B2": "='Inputs'!B1+Model!B1"}}], "outputs": ["Model!B2"]})).unwrap();
        let v = Workbook::from_spec(&s, &|_| None).unwrap().verify();
        assert!(v.ok, "{:?}", v.problems);
        assert_eq!(v.outputs[0].value, Some(300.0));
    }
}
