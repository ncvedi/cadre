//! Layout-preserving document model.
//!
//! A stored source keeps one flat `content` string (claims quote into it and
//! full-text search indexes it). Alongside it, ingestion records *segments*:
//! typed regions of that string with the page they came from and, for tables,
//! the cell coordinates (table, row, column) and a bounding box when the
//! format has one (PDF). A verified claim's character span is then mapped to
//! the segment that contains it, so a citation can point at "page 47, table 3,
//! row 12, column 2" instead of an offset.
//!
//! Three front ends produce the same model:
//! - [`from_html`]: EDGAR-style HTML. Tables become cell segments; CSS page
//!   breaks and `<hr>` advance the page counter.
//! - [`from_text_pages`]: plain text with form feeds between pages (the shape
//!   `pdftotext -layout` emits). Aligned numeric columns are detected as tables.
//! - [`from_fragments`]: positioned text runs (x, y, font size) per page, as
//!   extracted from a PDF content stream. Lines are rebuilt from y, two-column
//!   pages are split at the gutter, tables are found from aligned x positions,
//!   and small text at the foot of a page is marked as footnotes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    Heading,
    Paragraph,
    TableCell,
    Footnote,
    /// A speaker turn in a transcript (attrs carry speaker, role, section).
    Turn,
}

impl SegmentKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            SegmentKind::Heading => "heading",
            SegmentKind::Paragraph => "paragraph",
            SegmentKind::TableCell => "table_cell",
            SegmentKind::Footnote => "footnote",
            SegmentKind::Turn => "turn",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "heading" => SegmentKind::Heading,
            "paragraph" => SegmentKind::Paragraph,
            "table_cell" => SegmentKind::TableCell,
            "footnote" => SegmentKind::Footnote,
            "turn" => SegmentKind::Turn,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellRef {
    pub table: u32,
    pub row: u32,
    pub col: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub kind: SegmentKind,
    /// 1-based page number.
    pub page: u32,
    /// Character (not byte) offsets into the document text.
    pub char_start: usize,
    pub char_end: usize,
    pub cell: Option<CellRef>,
    /// x0, y0, x1, y1 in the page's coordinate space (PDF points), when known.
    pub bbox: Option<[f32; 4]>,
    #[serde(default)]
    pub attrs: serde_json::Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Document {
    pub text: String,
    pub segments: Vec<Segment>,
    pub pages: u32,
}

/// Builds the flat text and its segments together so offsets always agree.
#[derive(Default)]
struct Builder {
    text: String,
    chars: usize,
    segments: Vec<Segment>,
    page: u32,
}

impl Builder {
    fn new() -> Self {
        Builder {
            page: 1,
            ..Default::default()
        }
    }

    fn push_raw(&mut self, s: &str) {
        self.text.push_str(s);
        self.chars += s.chars().count();
    }

    fn newline(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.push_raw("\n");
        }
    }

    fn segment(
        &mut self,
        kind: SegmentKind,
        text: &str,
        cell: Option<CellRef>,
        bbox: Option<[f32; 4]>,
    ) {
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        let start = self.chars;
        self.push_raw(t);
        self.segments.push(Segment {
            kind,
            page: self.page,
            char_start: start,
            char_end: self.chars,
            cell,
            bbox,
            attrs: serde_json::Value::Null,
        });
    }

    fn finish(self) -> Document {
        let pages = self.page.max(1);
        Document {
            text: self.text,
            segments: self.segments,
            pages,
        }
    }
}

/// Find the segment that best locates a character span: the smallest segment
/// containing the span's start, preferring table cells.
pub fn locate(segments: &[Segment], start: usize, end: usize) -> Option<&Segment> {
    segments
        .iter()
        .filter(|s| s.char_start <= start && start < s.char_end.max(s.char_start + 1))
        .min_by_key(|s| {
            let fits = if end <= s.char_end { 0 } else { 1 };
            let cell = if s.kind == SegmentKind::TableCell {
                0
            } else {
                1
            };
            (fits, cell, s.char_end - s.char_start)
        })
}

// ---------------------------------------------------------------------------
// HTML
// ---------------------------------------------------------------------------

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest[..rest.len().min(12)].find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "rsquo" | "lsquo" => Some('\''),
            "rdquo" | "ldquo" => Some('"'),
            "bull" => Some('•'),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some('\u{a0}') => out.push(' '),
            Some(c) => out.push(c),
            None => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Default)]
struct HtmlTable {
    rows: Vec<Vec<String>>,
    row: Option<Vec<String>>,
    cell: Option<String>,
}

/// Parse filing-style HTML into text plus segments. Scripts, styles and the
/// head are dropped; each table becomes cell segments rendered one row per
/// line as `a | b | c` (empty cells and spacer columns are skipped).
pub fn from_html(html: &str) -> Document {
    let lower = html.to_ascii_lowercase();
    let mut b = Builder::new();
    let mut para = String::new();
    let mut heading = false;
    let mut tables: Vec<HtmlTable> = vec![];
    let mut table_no: u32 = 0;
    let mut i = 0;
    let bytes = html.as_bytes();

    fn flush_para(b: &mut Builder, para: &mut String, heading: bool) {
        let t = collapse(para);
        if !t.is_empty() {
            b.newline();
            let kind = if heading || looks_like_heading(&t) {
                SegmentKind::Heading
            } else {
                SegmentKind::Paragraph
            };
            b.segment(kind, &t, None, None);
            b.push_raw("\n");
        }
        para.clear();
    }

    while i < bytes.len() {
        if bytes[i] == b'<' {
            let rest = &lower[i..];
            let mut skipped = false;
            for skip in ["<script", "<style", "<head"] {
                if rest.starts_with(skip) {
                    let close = format!("</{}", &skip[1..]);
                    if let Some(end) = rest.find(&close) {
                        i += end;
                        skipped = true;
                    }
                }
            }
            let end = lower[i..]
                .find('>')
                .map(|e| i + e + 1)
                .unwrap_or(bytes.len());
            if skipped {
                i = end;
                continue;
            }
            let tag = &lower[i..end];
            let name: String = tag
                .trim_start_matches('<')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '/')
                .collect();
            let page_break = tag.contains("page-break-before")
                || tag.contains("page-break-after")
                || tag.contains("break-before:page")
                || tag.contains("break-after:page")
                || name == "hr";
            if let Some(t) = tables.last_mut() {
                match name.as_str() {
                    "tr" => {
                        if let Some(c) = t.cell.take() {
                            t.row.get_or_insert_with(Vec::new).push(c);
                        }
                        if let Some(r) = t.row.take() {
                            t.rows.push(r);
                        }
                        t.row = Some(vec![]);
                    }
                    "/tr" => {
                        if let Some(c) = t.cell.take() {
                            t.row.get_or_insert_with(Vec::new).push(c);
                        }
                        if let Some(r) = t.row.take() {
                            t.rows.push(r);
                        }
                    }
                    "td" | "th" => {
                        if let Some(c) = t.cell.take() {
                            t.row.get_or_insert_with(Vec::new).push(c);
                        }
                        t.cell = Some(String::new());
                    }
                    "/td" | "/th" => {
                        if let Some(c) = t.cell.take() {
                            t.row.get_or_insert_with(Vec::new).push(c);
                        }
                    }
                    "br" | "p" | "/p" | "div" | "/div" => {
                        if let Some(c) = t.cell.as_mut() {
                            c.push(' ');
                        }
                    }
                    _ => {}
                }
            }
            match name.as_str() {
                "table" => {
                    flush_para(&mut b, &mut para, heading);
                    tables.push(HtmlTable::default());
                }
                "/table" => {
                    if let Some(mut t) = tables.pop() {
                        if let Some(c) = t.cell.take() {
                            t.row.get_or_insert_with(Vec::new).push(c);
                        }
                        if let Some(r) = t.row.take() {
                            t.rows.push(r);
                        }
                        if let Some(outer) = tables.last_mut() {
                            // Nested table: fold its text into the outer cell.
                            let txt: Vec<String> = t
                                .rows
                                .iter()
                                .map(|r| {
                                    r.iter().map(|c| collapse(c)).collect::<Vec<_>>().join(" ")
                                })
                                .collect();
                            outer
                                .cell
                                .get_or_insert_with(String::new)
                                .push_str(&txt.join(" "));
                        } else {
                            table_no += 1;
                            emit_table(&mut b, table_no, &t.rows);
                        }
                    }
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if tables.is_empty() => {
                    flush_para(&mut b, &mut para, heading);
                    heading = true;
                }
                "/h1" | "/h2" | "/h3" | "/h4" | "/h5" | "/h6" if tables.is_empty() => {
                    flush_para(&mut b, &mut para, true);
                    heading = false;
                }
                "p" | "/p" | "div" | "/div" | "br" | "li" | "/li" | "hr" if tables.is_empty() => {
                    flush_para(&mut b, &mut para, heading);
                }
                _ => {
                    if tables.is_empty() {
                        para.push(' ');
                    }
                }
            }
            if page_break {
                flush_para(&mut b, &mut para, heading);
                if b.chars > 0 {
                    b.page += 1;
                }
            }
            i = end;
        } else {
            let next = html[i..].find('<').map(|n| i + n).unwrap_or(html.len());
            let txt = decode_entities(&html[i..next]);
            match tables.last_mut() {
                Some(t) => {
                    if let Some(c) = t.cell.as_mut() {
                        c.push_str(&txt);
                    }
                }
                None => para.push_str(&txt),
            }
            i = next;
        }
    }
    flush_para(&mut b, &mut para, heading);
    b.finish()
}

fn emit_table(b: &mut Builder, table: u32, rows: &[Vec<String>]) {
    b.newline();
    let mut r_out = 0;
    for row in rows {
        let cells: Vec<(usize, String)> = row
            .iter()
            .map(|c| collapse(c))
            .enumerate()
            // EDGAR tables carry spacer cells holding only "$", ")" or "%".
            .filter(|(_, c)| !c.is_empty() && !matches!(c.as_str(), "$" | ")" | "%" | "(" | "—"))
            .collect();
        if cells.is_empty() {
            continue;
        }
        let mut first = true;
        for (col_out, (_, c)) in cells.into_iter().enumerate() {
            let col_out = col_out as u32;
            if !first {
                b.push_raw(" | ");
            }
            first = false;
            b.segment(
                SegmentKind::TableCell,
                &c,
                Some(CellRef {
                    table,
                    row: r_out,
                    col: col_out,
                }),
                None,
            );
        }
        b.push_raw("\n");
        r_out += 1;
    }
}

fn looks_like_heading(t: &str) -> bool {
    let l = t.to_ascii_lowercase();
    (l.starts_with("item ")
        && t.len() < 120
        && l.chars().nth(5).is_some_and(|c| c.is_ascii_digit()))
        || (l.starts_with("part ") && t.len() < 60)
        || (t.len() < 80
            && t.chars().filter(|c| c.is_alphabetic()).count() > 3
            && t.chars()
                .filter(|c| c.is_alphabetic())
                .all(|c| c.is_uppercase()))
}

// ---------------------------------------------------------------------------
// Plain text pages
// ---------------------------------------------------------------------------

fn is_numberish(tok: &str) -> bool {
    let t = tok.trim_matches(|c: char| "$()%,—–-".contains(c));
    !t.is_empty()
        && t.chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
        || matches!(tok, "—" | "-" | "–")
}

/// Split a layout line into columns at runs of two or more spaces. Returns
/// (char offset within the line, text) pairs.
fn split_columns(line: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i] == ' ' {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let start = i;
        while i < chars.len() {
            if chars[i] == ' ' && (i + 1 >= chars.len() || chars[i + 1] == ' ') {
                break;
            }
            i += 1;
        }
        let s: String = chars[start..i].iter().collect();
        out.push((start, s.trim().to_string()));
    }
    out
}

fn table_like(cols: &[(usize, String)]) -> bool {
    cols.len() >= 2 && cols.iter().skip(1).filter(|(_, c)| is_numberish(c)).count() >= 1
}

/// Parse form-feed separated pages of layout text (as from `pdftotext -layout`).
/// Runs of two or more consecutive lines that split into a label plus numeric
/// columns become a table; short all-caps or "Item N." lines become headings;
/// lines starting with a footnote marker at the end of a page become footnotes.
pub fn from_text_pages(text: &str) -> Document {
    let mut b = Builder::new();
    let mut table_no = 0u32;
    for (pi, page) in text.split('\u{c}').enumerate() {
        if pi > 0 {
            b.page += 1;
        }
        let lines: Vec<&str> = page.lines().collect();
        let foot_from = footnote_start(&lines);
        let mut i = 0;
        let mut para: Vec<String> = vec![];
        let flush = |b: &mut Builder, para: &mut Vec<String>| {
            if !para.is_empty() {
                let t = para.join(" ");
                b.newline();
                let kind = if looks_like_heading(&t) {
                    SegmentKind::Heading
                } else {
                    SegmentKind::Paragraph
                };
                b.segment(kind, &t, None, None);
                b.push_raw("\n");
                para.clear();
            }
        };
        while i < lines.len() {
            let line = lines[i];
            if line.trim().is_empty() {
                flush(&mut b, &mut para);
                i += 1;
                continue;
            }
            if i >= foot_from {
                flush(&mut b, &mut para);
                b.newline();
                b.segment(SegmentKind::Footnote, &collapse(line), None, None);
                b.push_raw("\n");
                i += 1;
                continue;
            }
            // A table: this line and the next are both label + numbers.
            let cols = split_columns(line);
            let next_tab = lines
                .get(i + 1)
                .map(|l| table_like(&split_columns(l)))
                .unwrap_or(false);
            if table_like(&cols) && next_tab {
                flush(&mut b, &mut para);
                table_no += 1;
                let mut rows = vec![];
                while i < lines.len() && i < foot_from {
                    let c = split_columns(lines[i]);
                    if lines[i].trim().is_empty()
                        || !(table_like(&c)
                            || (c.len() == 1
                                && rows.len() < 50
                                && lines
                                    .get(i + 1)
                                    .map(|l| table_like(&split_columns(l)))
                                    .unwrap_or(false)))
                    {
                        break;
                    }
                    rows.push(c.into_iter().map(|(_, s)| s).collect::<Vec<_>>());
                    i += 1;
                }
                emit_table(&mut b, table_no, &rows);
                continue;
            }
            para.push(collapse(line));
            i += 1;
        }
        flush(&mut b, &mut para);
    }
    b.finish()
}

fn is_foot_marker(l: &str) -> bool {
    let t = l.trim_start();
    let mut cs = t.chars();
    match cs.next() {
        Some('(') => {
            t.len() > 3
                && t[1..].chars().take_while(|c| c.is_ascii_digit()).count() > 0
                && t.contains(')')
        }
        Some('*') | Some('†') | Some('‡') => true,
        Some(c) if c.is_ascii_digit() => {
            let n: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
            n.len() <= 2
                && t[n.len()..].starts_with(' ')
                && !is_numberish(t.split_whitespace().nth(1).unwrap_or(""))
        }
        _ => false,
    }
}

/// Index of the first line of a trailing footnote block on a page, or len.
fn footnote_start(lines: &[&str]) -> usize {
    let mut i = lines.len();
    let mut found = lines.len();
    while i > 0 {
        let l = lines[i - 1];
        if l.trim().is_empty() {
            i -= 1;
            continue;
        }
        // A bare page number at the very bottom is not a footnote.
        if l.trim().chars().all(|c| c.is_ascii_digit()) && found == lines.len() && i == lines.len()
        {
            i -= 1;
            continue;
        }
        if is_foot_marker(l) {
            found = i - 1;
            i -= 1;
        } else {
            break;
        }
    }
    found
}

// ---------------------------------------------------------------------------
// Positioned fragments (PDF)
// ---------------------------------------------------------------------------

/// A run of text at a position on a page. y grows upward (PDF user space).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fragment {
    pub x: f32,
    pub y: f32,
    /// Approximate advance width; estimated from font size when unknown.
    pub width: f32,
    pub size: f32,
    pub text: String,
}

#[derive(Debug, Clone)]
struct Line {
    y: f32,
    size: f32,
    frags: Vec<Fragment>,
}

impl Line {
    fn x0(&self) -> f32 {
        self.frags.first().map(|f| f.x).unwrap_or(0.0)
    }
    fn x1(&self) -> f32 {
        self.frags.iter().map(|f| f.x + f.width).fold(0.0, f32::max)
    }
    fn text(&self) -> String {
        let mut s = String::new();
        let mut last_end: Option<f32> = None;
        for f in &self.frags {
            if let Some(e) = last_end {
                if f.x - e > f.size * 0.15 && !s.ends_with(' ') && !f.text.starts_with(' ') {
                    s.push(' ');
                }
            }
            s.push_str(&f.text);
            last_end = Some(f.x + f.width);
        }
        collapse(&s)
    }
    /// Cells: runs of fragments separated by gaps wider than ~1.5 em.
    fn cells(&self) -> Vec<(f32, f32, String)> {
        let mut out: Vec<(f32, f32, String)> = vec![];
        for f in &self.frags {
            match out.last_mut() {
                Some((_, x1, t)) if f.x - *x1 < f.size * 1.5 => {
                    if f.x - *x1 > f.size * 0.15 {
                        t.push(' ');
                    }
                    t.push_str(&f.text);
                    *x1 = f.x + f.width;
                }
                _ => out.push((f.x, f.x + f.width, f.text.clone())),
            }
        }
        out.into_iter()
            .map(|(a, b, t)| (a, b, collapse(&t)))
            .filter(|(_, _, t)| !t.is_empty())
            .collect()
    }
}

fn build_lines(mut frags: Vec<Fragment>) -> Vec<Line> {
    frags.retain(|f| !f.text.trim().is_empty());
    // Top of page first, then left to right.
    frags.sort_by(|a, b| b.y.total_cmp(&a.y).then(a.x.total_cmp(&b.x)));
    let mut lines: Vec<Line> = vec![];
    for f in frags {
        let tol = (f.size * 0.4).max(1.0);
        match lines.last_mut() {
            Some(l) if (l.y - f.y).abs() <= tol => {
                l.size = l.size.max(f.size);
                l.frags.push(f);
            }
            _ => lines.push(Line {
                y: f.y,
                size: f.size,
                frags: vec![f],
            }),
        }
    }
    for l in &mut lines {
        l.frags.sort_by(|a, b| a.x.total_cmp(&b.x));
    }
    lines
}

/// The x position of a gutter splitting a two-column page, if there is one:
/// a vertical band that most lines of body text do not cross.
fn gutter(lines: &[Line], page_width: f32) -> Option<f32> {
    if lines.len() < 8 || page_width <= 0.0 {
        return None;
    }
    let mid_lo = page_width * 0.35;
    let mid_hi = page_width * 0.65;
    let step = page_width / 100.0;
    let mut best: Option<(f32, usize)> = None;
    let mut x = mid_lo;
    while x <= mid_hi {
        let crossing = lines
            .iter()
            .filter(|l| l.frags.iter().any(|f| f.x < x && f.x + f.width > x))
            .count();
        let left = lines
            .iter()
            .filter(|l| l.frags.iter().any(|f| f.x + f.width < x))
            .count();
        let right = lines
            .iter()
            .filter(|l| l.frags.iter().any(|f| f.x > x))
            .count();
        if crossing * 10 <= lines.len()
            && left >= 3
            && right >= 3
            && best.is_none_or(|(_, c)| crossing < c)
        {
            best = Some((x, crossing));
        }
        x += step;
    }
    best.map(|(x, _)| x)
}

/// Split each line at the gutter into a left and a right part.
fn split_at_gutter(lines: Vec<Line>, g: f32) -> (Vec<Line>, Vec<Line>) {
    let mut left = vec![];
    let mut right = vec![];
    for l in lines {
        let (a, b): (Vec<Fragment>, Vec<Fragment>) = l.frags.into_iter().partition(|f| f.x < g);
        if !a.is_empty() {
            left.push(Line {
                y: l.y,
                size: l.size,
                frags: a,
            });
        }
        if !b.is_empty() {
            right.push(Line {
                y: l.y,
                size: l.size,
                frags: b,
            });
        }
    }
    (left, right)
}

/// Rebuild a document from positioned fragments, one Vec per page. `page_width`
/// is used to look for a two-column gutter (0 to skip).
pub fn from_fragments(pages: Vec<Vec<Fragment>>, page_width: f32) -> Document {
    let mut b = Builder::new();
    let mut table_no = 0u32;
    for (pi, frags) in pages.into_iter().enumerate() {
        if pi > 0 {
            b.page += 1;
        }
        let lines = build_lines(frags);
        if lines.is_empty() {
            continue;
        }
        let body = median(lines.iter().map(|l| l.size).collect());
        let bottom = lines.iter().map(|l| l.y).fold(f32::INFINITY, f32::min);
        let top = lines.iter().map(|l| l.y).fold(f32::NEG_INFINITY, f32::max);
        // Lines are tables when they have 3+ cells, or 2+ cells with a number,
        // and at least one neighbour shares that shape.
        let is_tabular = |l: &Line| {
            let c = l.cells();
            c.len() >= 3 || (c.len() == 2 && is_numberish(&c[1].2))
        };
        let has_table = lines
            .windows(2)
            .any(|w| is_tabular(&w[0]) && is_tabular(&w[1]));
        let columns: Vec<Vec<Line>> =
            match (!has_table).then(|| gutter(&lines, page_width)).flatten() {
                Some(g) => {
                    let (l, r) = split_at_gutter(lines, g);
                    vec![l, r]
                }
                None => vec![lines],
            };
        for col in columns {
            let mut i = 0;
            let mut para: Vec<&Line> = vec![];
            fn flush(b: &mut Builder, para: &mut Vec<&Line>, body: f32) {
                if para.is_empty() {
                    return;
                }
                let t = para.iter().map(|l| l.text()).collect::<Vec<_>>().join(" ");
                let size = para.iter().map(|l| l.size).fold(0.0, f32::max);
                let bbox = bbox_of(para);
                let kind = if size >= body * 1.15 || looks_like_heading(&t) {
                    SegmentKind::Heading
                } else {
                    SegmentKind::Paragraph
                };
                b.newline();
                b.segment(kind, &t, None, Some(bbox));
                b.push_raw("\n");
                para.clear();
            }
            while i < col.len() {
                let l = &col[i];
                let next_tab = col.get(i + 1).map(is_tabular).unwrap_or(false);
                let prev_tab = i > 0 && is_tabular(&col[i - 1]);
                if is_tabular(l) && (next_tab || prev_tab) {
                    flush(&mut b, &mut para, body);
                    table_no += 1;
                    b.newline();
                    let mut row = 0u32;
                    while i < col.len() && is_tabular(&col[i]) {
                        let cells = col[i].cells();
                        let y = col[i].y;
                        let sz = col[i].size;
                        for (ci, (x0, x1, t)) in cells.iter().enumerate() {
                            if ci > 0 {
                                b.push_raw(" | ");
                            }
                            b.segment(
                                SegmentKind::TableCell,
                                t,
                                Some(CellRef {
                                    table: table_no,
                                    row,
                                    col: ci as u32,
                                }),
                                Some([*x0, y, *x1, y + sz]),
                            );
                        }
                        b.push_raw("\n");
                        row += 1;
                        i += 1;
                    }
                    continue;
                }
                // Small text in the bottom eighth of the page: footnote.
                let low = top > bottom && (l.y - bottom) < (top - bottom) * 0.125;
                if low && l.size < body * 0.92 {
                    flush(&mut b, &mut para, body);
                    b.newline();
                    b.segment(SegmentKind::Footnote, &l.text(), None, Some(bbox_of(&[l])));
                    b.push_raw("\n");
                    i += 1;
                    continue;
                }
                // A paragraph break: a gap larger than ~1.6 lines or a size change.
                if let Some(prev) = para.last() {
                    let gap = prev.y - l.y;
                    if gap > prev.size.max(l.size) * 1.6 || (prev.size - l.size).abs() > 0.5 {
                        flush(&mut b, &mut para, body);
                    }
                }
                para.push(l);
                i += 1;
            }
            flush(&mut b, &mut para, body);
        }
    }
    b.finish()
}

fn bbox_of(lines: &[&Line]) -> [f32; 4] {
    let x0 = lines.iter().map(|l| l.x0()).fold(f32::INFINITY, f32::min);
    let x1 = lines.iter().map(|l| l.x1()).fold(0.0, f32::max);
    let y0 = lines.iter().map(|l| l.y).fold(f32::INFINITY, f32::min);
    let y1 = lines
        .iter()
        .map(|l| l.y + l.size)
        .fold(f32::NEG_INFINITY, f32::max);
    [x0, y0, x1, y1]
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 10.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg_text(d: &Document, s: &Segment) -> String {
        d.text
            .chars()
            .skip(s.char_start)
            .take(s.char_end - s.char_start)
            .collect()
    }

    #[test]
    fn html_tables_become_cells_with_pages() {
        let html = r#"<html><head><style>p{}</style></head><body>
            <p>ITEM 7. MANAGEMENT'S DISCUSSION</p>
            <p>Revenue grew &amp; margins expanded.</p>
            <div style="page-break-after:always"></div>
            <table><tr><td>Segment</td><td></td><td>2026</td><td>2025</td></tr>
            <tr><td>Data center</td><td>$</td><td>1,250</td><td>890</td></tr>
            <tr><td>Gaming</td><td>$</td><td>310</td><td>(12</td><td>)</td></tr></table>
            <p>Footnote text.</p></body></html>"#;
        let d = from_html(html);
        assert!(d.text.contains("Revenue grew & margins expanded."));
        assert_eq!(d.segments[0].kind, SegmentKind::Heading);
        let cell = d
            .segments
            .iter()
            .find(|s| s.kind == SegmentKind::TableCell && seg_text(&d, s) == "1,250")
            .expect("cell");
        assert_eq!(
            cell.cell,
            Some(CellRef {
                table: 1,
                row: 1,
                col: 1
            })
        );
        assert_eq!(cell.page, 2, "page break before the table");
        assert!(d.text.contains("Data center | 1,250 | 890"));
        // A quote's span maps back to the cell.
        let at = d.text.find("1,250").unwrap();
        let start = d.text[..at].chars().count();
        let found = locate(&d.segments, start, start + 5).unwrap();
        assert_eq!(found.cell.unwrap().row, 1);
    }

    #[test]
    fn text_pages_detect_tables_and_footnotes() {
        let text = "CONSOLIDATED STATEMENTS OF OPERATIONS\n\
                    \n\
                    Revenue                 1,250.0      890.4\n\
                    Cost of revenue           550.0      410.2\n\
                    Gross profit              700.0      480.2\n\
                    \n\
                    The increase reflects data center demand.\n\
                    \n\
                    (1) Includes stock-based compensation.\n\
                    12\u{c}Second page body text here.";
        let d = from_text_pages(text);
        assert_eq!(d.pages, 2);
        let cells: Vec<String> = d
            .segments
            .iter()
            .filter(|s| s.kind == SegmentKind::TableCell)
            .map(|s| seg_text(&d, s))
            .collect();
        assert!(cells.contains(&"Gross profit".to_string()));
        assert!(cells.contains(&"700.0".to_string()));
        let gp = d
            .segments
            .iter()
            .find(|s| seg_text(&d, s) == "700.0")
            .unwrap();
        assert_eq!(
            gp.cell,
            Some(CellRef {
                table: 1,
                row: 2,
                col: 1
            })
        );
        assert!(d
            .segments
            .iter()
            .any(|s| s.kind == SegmentKind::Footnote && seg_text(&d, s).starts_with("(1)")));
        assert!(d
            .segments
            .iter()
            .any(|s| s.page == 2 && seg_text(&d, s).contains("Second page")));
    }

    fn frag(x: f32, y: f32, size: f32, t: &str) -> Fragment {
        Fragment {
            x,
            y,
            width: t.chars().count() as f32 * size * 0.5,
            size,
            text: t.into(),
        }
    }

    #[test]
    fn fragments_rebuild_columns_tables_and_footnotes() {
        let mut p1 = vec![frag(72.0, 740.0, 16.0, "Quarterly Results")];
        // Body text in two columns.
        for i in 0..10 {
            let y = 700.0 - i as f32 * 12.0;
            p1.push(frag(72.0, y, 10.0, &format!("left column line {i}")));
            p1.push(frag(330.0, y, 10.0, &format!("right column line {i}")));
        }
        p1.push(frag(72.0, 60.0, 7.0, "1 Excludes one-time items."));
        let mut p2 = vec![];
        for (r, (label, a, b)) in [("Revenue", "1,250", "890"), ("Gross profit", "700", "480")]
            .iter()
            .enumerate()
        {
            let y = 600.0 - r as f32 * 14.0;
            p2.push(frag(72.0, y, 10.0, label));
            p2.push(frag(300.0, y, 10.0, a));
            p2.push(frag(400.0, y, 10.0, b));
        }
        let d = from_fragments(vec![p1, p2], 612.0);
        assert_eq!(d.segments[0].kind, SegmentKind::Heading);
        // The left column is read top to bottom before the right column.
        let l9 = d.text.find("left column line 9").unwrap();
        let r0 = d.text.find("right column line 0").unwrap();
        assert!(l9 < r0, "columns were interleaved: {}", d.text);
        assert!(d.segments.iter().any(|s| s.kind == SegmentKind::Footnote));
        let gp = d
            .segments
            .iter()
            .find(|s| seg_text(&d, s) == "700")
            .unwrap();
        assert_eq!(gp.page, 2);
        assert_eq!(
            gp.cell,
            Some(CellRef {
                table: 1,
                row: 1,
                col: 1
            })
        );
        assert!(gp.bbox.is_some());
    }
}
