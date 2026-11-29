//! PDF text extraction with positions.
//!
//! Walks each page's content stream, tracking the text and graphics state
//! (Tf, Tm, Td, TD, T*, TL, cm, q/Q, Tc, Tw, Tz) and emitting a
//! [`Fragment`] (x, y, width, font size, text) for every text-showing
//! operator (Tj, TJ, ', "). Text is decoded with each font's encoding
//! (including ToUnicode maps) and widths come from the font's /Widths array
//! when present. The fragments go to [`cadre_core::layout::from_fragments`],
//! which rebuilds lines, columns, tables and footnotes.
//!
//! Limits: rotated text is placed by its origin only; Type3 glyph procedures
//! are not interpreted; scanned (image-only) PDFs yield no text and are
//! reported as such rather than OCR'd.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use cadre_core::layout::{self, Fragment};
use lopdf::{Dictionary, Document, Object};

type M = [f32; 6];

fn mul(a: &M, b: &M) -> M {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

const ID: M = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn num(o: &Object) -> f32 {
    match o {
        Object::Integer(i) => *i as f32,
        Object::Real(r) => *r,
        _ => 0.0,
    }
}

struct FontInfo<'a> {
    encoding: Option<lopdf::Encoding<'a>>,
    first_char: i64,
    widths: Vec<f32>,
    /// Two-byte (CID) font: each glyph code is two bytes.
    two_byte: bool,
}

fn deref<'a>(doc: &'a Document, o: &'a Object) -> &'a Object {
    doc.dereference(o).map(|(_, o)| o).unwrap_or(o)
}

fn font_info<'a>(doc: &'a Document, d: &'a Dictionary) -> FontInfo<'a> {
    let first_char = d
        .get(b"FirstChar")
        .map(|o| num(deref(doc, o)) as i64)
        .unwrap_or(0);
    let widths = match d.get(b"Widths").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.iter().map(|w| num(deref(doc, w))).collect(),
        _ => vec![],
    };
    let two_byte = matches!(d.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Type0");
    FontInfo {
        encoding: d.get_font_encoding(doc).ok(),
        first_char,
        widths,
        two_byte,
    }
}

impl FontInfo<'_> {
    fn decode(&self, bytes: &[u8]) -> String {
        if let Some(e) = &self.encoding {
            if let Ok(s) = Document::decode_text(e, bytes) {
                return s;
            }
        }
        if self.two_byte {
            return bytes
                .chunks(2)
                .filter_map(|c| {
                    char::from_u32(((c[0] as u32) << 8) | *c.get(1).unwrap_or(&0) as u32)
                })
                .collect();
        }
        bytes.iter().map(|b| *b as char).collect()
    }

    /// Advance width of a string in text space units (before font size).
    fn width(&self, bytes: &[u8], text: &str) -> f32 {
        if !self.widths.is_empty() && !self.two_byte {
            return bytes
                .iter()
                .map(|b| {
                    let i = *b as i64 - self.first_char;
                    if i >= 0 && (i as usize) < self.widths.len() {
                        self.widths[i as usize] / 1000.0
                    } else {
                        0.5
                    }
                })
                .sum();
        }
        text.chars().count() as f32 * 0.5
    }
}

#[derive(Clone)]
struct State {
    ctm: M,
    font: Vec<u8>,
    size: f32,
    leading: f32,
    char_space: f32,
    word_space: f32,
    hscale: f32,
}

/// Extract positioned fragments from every page, plus the width of the first
/// page's media box (used to look for a two-column gutter).
pub fn extract_fragments(bytes: &[u8]) -> Result<(Vec<Vec<Fragment>>, f32)> {
    let doc = Document::load_mem(bytes).map_err(|e| anyhow::anyhow!("not a readable PDF: {e}"))?;
    if doc.is_encrypted() {
        bail!("the PDF is encrypted");
    }
    let mut pages_out = vec![];
    let mut page_width = 612.0;
    for (n, (_, page_id)) in doc.get_pages().into_iter().enumerate() {
        if n == 0 {
            if let Ok(page) = doc.get_dictionary(page_id) {
                if let Ok(Object::Array(mb)) = page.get(b"MediaBox").map(|o| deref(&doc, o)) {
                    if mb.len() == 4 {
                        page_width = num(deref(&doc, &mb[2])) - num(deref(&doc, &mb[0]));
                    }
                }
            }
        }
        let fonts: BTreeMap<Vec<u8>, FontInfo> = doc
            .get_page_fonts(page_id)
            .unwrap_or_default()
            .into_iter()
            .map(|(k, d)| (k, font_info(&doc, d)))
            .collect();
        let content = match doc.get_and_decode_page_content(page_id) {
            Ok(c) => c,
            Err(_) => {
                pages_out.push(vec![]);
                continue;
            }
        };
        let mut frags = vec![];
        let mut st = State {
            ctm: ID,
            font: vec![],
            size: 10.0,
            leading: 0.0,
            char_space: 0.0,
            word_space: 0.0,
            hscale: 1.0,
        };
        let mut stack: Vec<State> = vec![];
        let mut tm = ID;
        let mut tlm = ID;
        for op in &content.operations {
            let o = &op.operands;
            match op.operator.as_str() {
                "q" => stack.push(st.clone()),
                "Q" => {
                    if let Some(s) = stack.pop() {
                        st = s;
                    }
                }
                "cm" if o.len() == 6 => {
                    let m: M = [
                        num(&o[0]),
                        num(&o[1]),
                        num(&o[2]),
                        num(&o[3]),
                        num(&o[4]),
                        num(&o[5]),
                    ];
                    st.ctm = mul(&m, &st.ctm);
                }
                "BT" => {
                    tm = ID;
                    tlm = ID;
                }
                "Tf" if o.len() == 2 => {
                    if let Object::Name(n) = &o[0] {
                        st.font = n.clone();
                    }
                    st.size = num(&o[1]);
                }
                "TL" if !o.is_empty() => st.leading = num(&o[0]),
                "Tc" if !o.is_empty() => st.char_space = num(&o[0]),
                "Tw" if !o.is_empty() => st.word_space = num(&o[0]),
                "Tz" if !o.is_empty() => st.hscale = num(&o[0]) / 100.0,
                "Td" | "TD" if o.len() == 2 => {
                    let (tx, ty) = (num(&o[0]), num(&o[1]));
                    if op.operator == "TD" {
                        st.leading = -ty;
                    }
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, tx, ty], &tlm);
                    tm = tlm;
                }
                "Tm" if o.len() == 6 => {
                    tlm = [
                        num(&o[0]),
                        num(&o[1]),
                        num(&o[2]),
                        num(&o[3]),
                        num(&o[4]),
                        num(&o[5]),
                    ];
                    tm = tlm;
                }
                "T*" => {
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -st.leading], &tlm);
                    tm = tlm;
                }
                "Tj" | "'" | "\"" | "TJ" => {
                    if op.operator == "'" || op.operator == "\"" {
                        if op.operator == "\"" && o.len() == 3 {
                            st.word_space = num(&o[0]);
                            st.char_space = num(&o[1]);
                        }
                        tlm = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -st.leading], &tlm);
                        tm = tlm;
                    }
                    let Some(font) = fonts.get(&st.font) else {
                        continue;
                    };
                    let items: Vec<&Object> = match (op.operator.as_str(), o.last()) {
                        ("TJ", Some(Object::Array(a))) => a.iter().collect(),
                        (_, Some(x)) => vec![x],
                        _ => vec![],
                    };
                    for item in items {
                        match item {
                            Object::String(bytes, _) => {
                                let text = font.decode(bytes);
                                let spaces = text.chars().filter(|c| *c == ' ').count() as f32;
                                let adv = (font.width(bytes, &text) * st.size
                                    + st.char_space * text.chars().count() as f32
                                    + st.word_space * spaces)
                                    * st.hscale;
                                let trm = mul(&tm, &st.ctm);
                                let scale = (trm[2] * trm[2] + trm[3] * trm[3]).sqrt().max(1e-3);
                                let xscale = (trm[0] * trm[0] + trm[1] * trm[1]).sqrt().max(1e-3);
                                if !text.trim().is_empty() {
                                    frags.push(Fragment {
                                        x: trm[4],
                                        y: trm[5],
                                        width: adv * xscale,
                                        size: st.size * scale,
                                        text,
                                    });
                                }
                                tm = mul(&[1.0, 0.0, 0.0, 1.0, adv, 0.0], &tm);
                            }
                            other => {
                                // TJ adjustment in thousandths of an em (positive moves left).
                                let adj = -num(other) / 1000.0 * st.size * st.hscale;
                                tm = mul(&[1.0, 0.0, 0.0, 1.0, adj, 0.0], &tm);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        pages_out.push(frags);
    }
    Ok((pages_out, page_width))
}

/// Parse a PDF into the layout model. Fails on image-only PDFs.
pub fn parse_pdf(bytes: &[u8]) -> Result<layout::Document> {
    let (pages, width) = extract_fragments(bytes)?;
    if pages.iter().all(|p| p.is_empty()) {
        bail!("the PDF has no extractable text (it may be scanned images; OCR it first)");
    }
    Ok(layout::from_fragments(pages, width))
}

/// A small two-page sample PDF (a heading and paragraph, then a segment
/// table), used by tests and the demo.
pub fn sample_pdf() -> Vec<u8> {
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Stream};
    {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let resources_id =
            doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
        let text = |x: i64, y: i64, size: i64, s: &str| {
            vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), size.into()]),
                Operation::new("Td", vec![x.into(), y.into()]),
                Operation::new("Tj", vec![Object::string_literal(s)]),
                Operation::new("ET", vec![]),
            ]
        };
        let mut p1 = vec![];
        p1.extend(text(72, 720, 18, "Acme Robotics Annual Report"));
        p1.extend(text(
            72,
            690,
            10,
            "Data center robotics demand remained strong through the year.",
        ));
        p1.extend(text(72, 676, 10, "Management expects continued growth."));
        let mut p2 = vec![];
        for (i, (l, a, b)) in [
            ("Segment", "FY2026", "FY2025"),
            ("Data center", "1,250", "890"),
            ("Industrial", "410", "395"),
        ]
        .iter()
        .enumerate()
        {
            let y = 700 - i as i64 * 16;
            p2.extend(text(72, y, 10, l));
            p2.extend(text(300, y, 10, a));
            p2.extend(text(400, y, 10, b));
        }
        // A TJ array with kerning in the middle of a word.
        p2.extend(vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 10.into()]),
            Operation::new("Td", vec![72.into(), 600.into()]),
            Operation::new(
                "TJ",
                vec![Object::Array(vec![
                    Object::string_literal("Backlog "),
                    Object::Integer(-20),
                    Object::string_literal("rose."),
                ])],
            ),
            Operation::new("ET", vec![]),
        ]);
        let mut kids = vec![];
        for ops in [p1, p2] {
            let content = Content { operations: ops };
            let cid = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
            let pid = doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => pages_id, "Contents" => cid,
            });
            kids.push(pid.into());
        }
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages", "Kids" => kids, "Count" => 2,
                "Resources" => resources_id, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        let mut out = vec![];
        doc.save_to(&mut out).expect("write sample pdf");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_positions_pages_and_tables() {
        let pdf = sample_pdf();
        let (pages, width) = extract_fragments(&pdf).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(width, 612.0);
        let h = &pages[0][0];
        assert_eq!(h.text, "Acme Robotics Annual Report");
        assert_eq!((h.x, h.y, h.size), (72.0, 720.0, 18.0));
        assert!(
            h.width > 100.0,
            "Helvetica widths come from the font fallback: {}",
            h.width
        );

        let d = parse_pdf(&pdf).unwrap();
        assert_eq!(d.pages, 2);
        assert!(d.text.contains("Data center robotics demand"));
        assert!(d.text.contains("Data center | 1,250 | 890"), "{}", d.text);
        let at = d.text.find("1,250").unwrap();
        let start = d.text[..at].chars().count();
        let seg = layout::locate(&d.segments, start, start + 5).unwrap();
        assert_eq!(seg.page, 2);
        assert_eq!(seg.cell.map(|c| (c.row, c.col)), Some((1, 1)));
        assert!(d.text.contains("Backlog rose."), "{}", d.text);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_pdf(b"not a pdf").is_err());
    }
}
