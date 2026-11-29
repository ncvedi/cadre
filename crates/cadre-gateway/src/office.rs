//! Minimal, dependency-light writers for Office Open XML packages: .xlsx
//! (formulas with cached values, styled inputs), .docx (headings, paragraphs,
//! bullets, tables, hyperlinks) and .pptx (title and bullet slides).

use std::io::{Cursor, Write};

use anyhow::Result;
use cadre_core::sheet::{a1, parse_a1, Cell, Verification, Workbook};
use zip::write::SimpleFileOptions;

pub fn esc(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c as u32, 0..=8 | 11 | 12 | 14..=31))
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn package(files: &[(&str, String)]) -> Result<Vec<u8>> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, body) in files {
        w.start_file(*name, opt)?;
        w.write_all(body.as_bytes())?;
    }
    Ok(w.finish()?.into_inner())
}

const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

// ---------------------------------------------------------------------------
// xlsx
// ---------------------------------------------------------------------------

/// One provenance row: cell label, claim id, statement, source.
pub type Provenance = (String, String, String, String);

/// Write a verified workbook. Styles: 1 bold, 2 assumption (blue), 3 claim-bound
/// (green fill), 4 output (bold, boxed), 5 percent-looking outputs keep 4.
pub fn xlsx(wb: &Workbook, v: &Verification, provenance: &[Provenance]) -> Result<Vec<u8>> {
    let mut sheets_xml = vec![];
    let outputs: std::collections::HashSet<_> = wb.outputs.iter().collect();
    for (si, _) in wb.sheet_names.iter().enumerate() {
        let mut rows: std::collections::BTreeMap<u32, Vec<String>> = Default::default();
        for (a, c) in wb.cells.iter().filter(|(a, _)| a.sheet == si) {
            let r = a1(a.col, a.row);
            let label = format!("{}!{}", wb.sheet_names[si], r);
            let style = if outputs.contains(a) {
                4
            } else {
                match c {
                    Cell::Input { .. } => 2,
                    Cell::Claim { .. } => 3,
                    Cell::Text(_) if a.col == 0 => 1,
                    _ => 0,
                }
            };
            let s = if style > 0 {
                format!(" s=\"{style}\"")
            } else {
                String::new()
            };
            let x = match c {
                Cell::Empty => continue,
                Cell::Text(t) => format!(
                    "<c r=\"{r}\" t=\"inlineStr\"{s}><is><t xml:space=\"preserve\">{}</t></is></c>",
                    esc(t)
                ),
                Cell::Number(n) => format!("<c r=\"{r}\"{s}><v>{n}</v></c>"),
                Cell::Claim { value, .. } => {
                    format!("<c r=\"{r}\"{s}><v>{}</v></c>", value.unwrap_or(0.0))
                }
                Cell::Input { value, .. } => format!("<c r=\"{r}\"{s}><v>{value}</v></c>"),
                Cell::Formula(f) => match v.values.get(&label) {
                    Some(val) => format!("<c r=\"{r}\"{s}><f>{}</f><v>{val}</v></c>", esc(f)),
                    None => format!("<c r=\"{r}\" t=\"str\"{s}><f>{}</f><v></v></c>", esc(f)),
                },
            };
            rows.entry(a.row).or_default().push(x);
        }
        let cols = if wb.widths[si].is_empty() {
            "<cols><col min=\"1\" max=\"1\" width=\"34\" customWidth=\"1\"/><col min=\"2\" max=\"12\" width=\"16\" customWidth=\"1\"/></cols>".to_string()
        } else {
            let mut c = String::from("<cols>");
            for (k, w) in &wb.widths[si] {
                if let Some((col, _)) = parse_a1(&format!("{k}1")) {
                    c.push_str(&format!(
                        "<col min=\"{0}\" max=\"{0}\" width=\"{w}\" customWidth=\"1\"/>",
                        col + 1
                    ));
                }
            }
            c + "</cols>"
        };
        let body: String = rows
            .iter()
            .map(|(r, cs)| format!("<row r=\"{}\">{}</row>", r + 1, cs.join("")))
            .collect();
        sheets_xml.push(format!(
            "{XML}<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">{cols}<sheetData>{body}</sheetData></worksheet>"
        ));
    }
    // Provenance sheet.
    let mut prow = vec![format!(
        "<row r=\"1\">{}</row>",
        ["Cell", "Kind", "Claim", "Statement / note", "Source"]
            .iter()
            .enumerate()
            .map(|(i, h)| format!(
                "<c r=\"{}1\" t=\"inlineStr\" s=\"1\"><is><t>{h}</t></is></c>",
                cadre_core::sheet::col_name(i as u32)
            ))
            .collect::<String>()
    )];
    let mut r = 2;
    let mut push = |cells: [&str; 5]| {
        prow.push(format!(
            "<row r=\"{r}\">{}</row>",
            cells
                .iter()
                .enumerate()
                .map(|(i, t)| format!(
                    "<c r=\"{}{r}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                    cadre_core::sheet::col_name(i as u32),
                    esc(t)
                ))
                .collect::<String>()
        ));
        r += 1;
    };
    for (cell, claim, stmt, src) in provenance {
        push([cell, "verified claim", claim, stmt, src]);
    }
    for a in &v.assumptions {
        let label = format!("{}!{}", a.sheet, a.cell);
        push([
            &label,
            "assumption",
            "",
            a.note.as_deref().unwrap_or(""),
            "",
        ]);
    }
    sheets_xml.push(format!(
        "{XML}<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><cols><col min=\"1\" max=\"1\" width=\"18\" customWidth=\"1\"/><col min=\"2\" max=\"2\" width=\"16\" customWidth=\"1\"/><col min=\"3\" max=\"3\" width=\"38\" customWidth=\"1\"/><col min=\"4\" max=\"5\" width=\"60\" customWidth=\"1\"/></cols><sheetData>{}</sheetData></worksheet>",
        prow.join("")
    ));
    let mut names = wb.sheet_names.clone();
    names.push("Provenance".into());
    let n = names.len();
    let content_types = format!(
        "{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>{}</Types>",
        (1..=n).map(|i| format!("<Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>")).collect::<String>()
    );
    let rels = format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>");
    let workbook = format!(
        "{XML}<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>{}</sheets><calcPr calcId=\"191029\" fullCalcOnLoad=\"1\"/></workbook>",
        names.iter().enumerate().map(|(i, s)| format!("<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>", esc(s), i + 1, i + 1)).collect::<String>()
    );
    let wb_rels = format!(
        "{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{}<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>",
        (1..=n).map(|i| format!("<Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>")).collect::<String>(),
        n + 1
    );
    let styles = format!(
        "{XML}<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<fonts count=\"3\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font><font><sz val=\"11\"/><color rgb=\"FF1F4E9E\"/><name val=\"Calibri\"/></font></fonts>\
<fills count=\"3\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill><fill><patternFill patternType=\"solid\"><fgColor rgb=\"FFE2F0D9\"/><bgColor indexed=\"64\"/></patternFill></fill></fills>\
<borders count=\"2\"><border><left/><right/><top/><bottom/><diagonal/></border><border><left style=\"thin\"/><right style=\"thin\"/><top style=\"thin\"/><bottom style=\"thin\"/><diagonal/></border></borders>\
<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
<cellXfs count=\"5\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/><xf numFmtId=\"0\" fontId=\"2\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/><xf numFmtId=\"0\" fontId=\"0\" fillId=\"2\" borderId=\"0\" xfId=\"0\" applyFill=\"1\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"1\" xfId=\"0\" applyFont=\"1\" applyBorder=\"1\"/></cellXfs>\
<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>"
    );
    let mut files: Vec<(String, String)> = vec![
        ("[Content_Types].xml".into(), content_types),
        ("_rels/.rels".into(), rels),
        ("xl/workbook.xml".into(), workbook),
        ("xl/_rels/workbook.xml.rels".into(), wb_rels),
        ("xl/styles.xml".into(), styles),
    ];
    for (i, x) in sheets_xml.into_iter().enumerate() {
        files.push((format!("xl/worksheets/sheet{}.xml", i + 1), x));
    }
    let refs: Vec<(&str, String)> = files.iter().map(|(a, b)| (a.as_str(), b.clone())).collect();
    package(&refs)
}

// ---------------------------------------------------------------------------
// docx
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum Run {
    Text(String),
    Bold(String),
    Link(String, String),
}

#[derive(Debug, Clone)]
pub enum Block {
    Title(String),
    Heading(u8, String),
    Para(Vec<Run>),
    Bullet(Vec<Run>),
    Table(Vec<Vec<String>>),
}

pub fn docx(blocks: &[Block]) -> Result<Vec<u8>> {
    let mut links: Vec<String> = vec![];
    let runs = |rs: &[Run], links: &mut Vec<String>| -> String {
        rs.iter()
            .map(|r| match r {
                Run::Text(t) => format!("<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>", esc(t)),
                Run::Bold(t) => format!("<w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>", esc(t)),
                Run::Link(t, url) => {
                    links.push(url.clone());
                    format!(
                        "<w:hyperlink r:id=\"rIdL{}\"><w:r><w:rPr><w:color w:val=\"1F4E9E\"/><w:u w:val=\"single\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r></w:hyperlink>",
                        links.len(),
                        esc(t)
                    )
                }
            })
            .collect()
    };
    let mut body = String::new();
    for b in blocks {
        match b {
            Block::Title(t) => body.push_str(&format!("<w:p><w:pPr><w:pStyle w:val=\"Title\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", esc(t))),
            Block::Heading(l, t) => body.push_str(&format!("<w:p><w:pPr><w:pStyle w:val=\"Heading{}\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", l.clamp(&1, &3), esc(t))),
            Block::Para(rs) => body.push_str(&format!("<w:p>{}</w:p>", runs(rs, &mut links))),
            Block::Bullet(rs) => body.push_str(&format!("<w:p><w:pPr><w:pStyle w:val=\"ListBullet\"/><w:ind w:left=\"360\" w:hanging=\"360\"/></w:pPr><w:r><w:t xml:space=\"preserve\">• </w:t></w:r>{}</w:p>", runs(rs, &mut links))),
            Block::Table(rows) => {
                body.push_str("<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"0\" w:type=\"auto\"/><w:tblBorders><w:top w:val=\"single\" w:sz=\"4\"/><w:bottom w:val=\"single\" w:sz=\"4\"/><w:insideH w:val=\"single\" w:sz=\"2\"/></w:tblBorders></w:tblPr>");
                for (i, row) in rows.iter().enumerate() {
                    body.push_str("<w:tr>");
                    for c in row {
                        let t = if i == 0 { format!("<w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>", esc(c)) } else { format!("<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>", esc(c)) };
                        body.push_str(&format!("<w:tc><w:p>{t}</w:p></w:tc>"));
                    }
                    body.push_str("</w:tr>");
                }
                body.push_str("</w:tbl><w:p/>");
            }
        }
    }
    let document = format!(
        "{XML}<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><w:body>{body}<w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1200\" w:right=\"1200\" w:bottom=\"1200\" w:left=\"1200\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"
    );
    let doc_rels = format!(
        "{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdS\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>{}</Relationships>",
        links.iter().enumerate().map(|(i, u)| format!("<Relationship Id=\"rIdL{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>", i + 1, esc(u))).collect::<String>()
    );
    let style = |id: &str, name: &str, size: u32, bold: bool, color: &str| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:spacing w:before=\"240\" w:after=\"120\"/></w:pPr><w:rPr>{}<w:color w:val=\"{color}\"/><w:sz w:val=\"{size}\"/></w:rPr></w:style>",
            if bold { "<w:b/>" } else { "" }
        )
    };
    let styles = format!(
        "{XML}<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Georgia\" w:hAnsi=\"Georgia\"/><w:sz w:val=\"21\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"120\" w:line=\"276\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>{}{}{}{}{}<w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/></w:style></w:styles>",
        style("Title", "Title", 40, true, "111111"),
        style("Heading1", "heading 1", 30, true, "1A1A1A"),
        style("Heading2", "heading 2", 25, true, "333333"),
        style("Heading3", "heading 3", 22, true, "555555"),
        style("ListBullet", "List Bullet", 21, false, "000000"),
    );
    let content_types = format!("{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/></Types>");
    let rels = format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>");
    package(&[
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", rels),
        ("word/document.xml", document),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/styles.xml", styles),
    ])
}

// ---------------------------------------------------------------------------
// pptx
// ---------------------------------------------------------------------------

pub struct Slide {
    pub title: String,
    pub bullets: Vec<String>,
}

const P_NS: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";

fn sp_tree(inner: &str) -> String {
    format!("<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>{inner}</p:spTree></p:cSld>")
}

fn text_box(
    id: u32,
    name: &str,
    x: i64,
    y: i64,
    cx: i64,
    cy: i64,
    paras: &[(String, u32, bool)],
) -> String {
    let ps: String = paras
        .iter()
        .map(|(t, sz, b)| format!("<a:p><a:r><a:rPr lang=\"en-US\" sz=\"{sz}\" b=\"{}\" dirty=\"0\"/><a:t>{}</a:t></a:r></a:p>", if *b { 1 } else { 0 }, esc(t)))
        .collect();
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap=\"square\"><a:normAutofit/></a:bodyPr><a:lstStyle/>{ps}</p:txBody></p:sp>"
    )
}

const THEME: &str = "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"cadre\"><a:themeElements><a:clrScheme name=\"cadre\"><a:dk1><a:srgbClr val=\"111111\"/></a:dk1><a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1><a:dk2><a:srgbClr val=\"333333\"/></a:dk2><a:lt2><a:srgbClr val=\"F4F1EA\"/></a:lt2><a:accent1><a:srgbClr val=\"1F4E9E\"/></a:accent1><a:accent2><a:srgbClr val=\"B07D2B\"/></a:accent2><a:accent3><a:srgbClr val=\"3A7D44\"/></a:accent3><a:accent4><a:srgbClr val=\"A23B3B\"/></a:accent4><a:accent5><a:srgbClr val=\"5B5B5B\"/></a:accent5><a:accent6><a:srgbClr val=\"8C8C8C\"/></a:accent6><a:hlink><a:srgbClr val=\"1F4E9E\"/></a:hlink><a:folHlink><a:srgbClr val=\"5B3B8C\"/></a:folHlink></a:clrScheme><a:fontScheme name=\"cadre\"><a:majorFont><a:latin typeface=\"Georgia\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont><a:minorFont><a:latin typeface=\"Helvetica\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont></a:fontScheme><a:fmtScheme name=\"cadre\"><a:fillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w=\"6350\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln><a:ln w=\"12700\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln><a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>";

pub fn pptx(slides: &[Slide]) -> Result<Vec<u8>> {
    let (cx, cy) = (12_192_000i64, 6_858_000i64);
    let n = slides.len().max(1);
    let mut files: Vec<(String, String)> = vec![];
    files.push((
        "[Content_Types].xml".into(),
        format!(
            "{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/><Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/><Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/><Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>{}</Types>",
            (1..=n).map(|i| format!("<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>")).collect::<String>()
        ),
    ));
    files.push(("_rels/.rels".into(), format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"ppt/presentation.xml\"/></Relationships>")));
    files.push((
        "ppt/presentation.xml".into(),
        format!(
            "{XML}<p:presentation {P_NS}><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst><p:sldIdLst>{}</p:sldIdLst><p:sldSz cx=\"{cx}\" cy=\"{cy}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/></p:presentation>",
            (1..=n).map(|i| format!("<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 255 + i, i + 1)).collect::<String>()
        ),
    ));
    files.push((
        "ppt/_rels/presentation.xml.rels".into(),
        format!(
            "{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/>{}<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"theme/theme1.xml\"/></Relationships>",
            (1..=n).map(|i| format!("<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{i}.xml\"/>", i + 1)).collect::<String>(),
            n + 2
        ),
    ));
    files.push((
        "ppt/slideMasters/slideMaster1.xml".into(),
        format!("{XML}<p:sldMaster {P_NS}>{}<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/><p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst></p:sldMaster>", sp_tree("")),
    ));
    files.push((
        "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
        format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"../theme/theme1.xml\"/></Relationships>"),
    ));
    files.push(("ppt/slideLayouts/slideLayout1.xml".into(), format!("{XML}<p:sldLayout {P_NS} type=\"blank\" preserve=\"1\">{}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>", sp_tree(""))));
    files.push((
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
        format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/></Relationships>"),
    ));
    files.push(("ppt/theme/theme1.xml".into(), format!("{XML}{THEME}")));
    for (i, s) in slides.iter().enumerate() {
        let title = text_box(
            2,
            "Title",
            600_000,
            380_000,
            cx - 1_200_000,
            900_000,
            &[(s.title.clone(), 3000, true)],
        );
        let paras: Vec<(String, u32, bool)> = s
            .bullets
            .iter()
            .map(|b| {
                (
                    format!("• {b}"),
                    if s.bullets.len() > 7 { 1400 } else { 1700 },
                    false,
                )
            })
            .collect();
        let body = text_box(
            3,
            "Body",
            600_000,
            1_400_000,
            cx - 1_200_000,
            cy - 1_900_000,
            &paras,
        );
        files.push((
            format!("ppt/slides/slide{}.xml", i + 1),
            format!(
                "{XML}<p:sld {P_NS}>{}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
                sp_tree(&(title + &body))
            ),
        ));
        files.push((
            format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
            format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/></Relationships>"),
        ));
    }
    let refs: Vec<(&str, String)> = files.iter().map(|(a, b)| (a.as_str(), b.clone())).collect();
    package(&refs)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Read;

    /// Unzip and check every XML part is well formed (via python3's parser when available).
    pub fn check_package(bytes: &[u8], must: &[&str]) -> Vec<String> {
        let mut z = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip");
        let mut names = vec![];
        let dir =
            std::env::temp_dir().join(format!("cadre-ooxml-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..z.len() {
            let mut f = z.by_index(i).unwrap();
            let name = f.name().to_string();
            let mut s = String::new();
            f.read_to_string(&mut s).unwrap();
            let p = dir.join(name.replace('/', "__"));
            std::fs::write(&p, &s).unwrap();
            names.push(name);
        }
        for m in must {
            assert!(names.iter().any(|n| n == m), "missing {m} in {names:?}");
        }
        if std::process::Command::new("python3")
            .arg("--version")
            .output()
            .is_ok()
        {
            let out = std::process::Command::new("python3")
                .args(["-c", "import sys,glob,xml.dom.minidom as m\nfor f in glob.glob(sys.argv[1]+'/*'):\n  m.parse(f)\nprint('ok')", dir.to_str().unwrap()])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "malformed XML: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        names
    }

    #[test]
    fn xlsx_is_valid_with_formulas_and_provenance() {
        let spec: cadre_core::sheet::WorkbookSpec = serde_json::from_value(serde_json::json!({"name": "m", "sheets": [{"name": "Model", "cells": {
            "A1": "Revenue & co <x>", "B1": {"claim": "c1"}, "A2": "Tax", "B2": {"value": 0.2, "input": true, "note": "assumed"}, "B3": "=B1*(1-B2)"}}], "outputs": ["B3"]})).unwrap();
        let wb = Workbook::from_spec(&spec, &|_| Some(100.0)).unwrap();
        let v = wb.verify();
        let bytes = xlsx(
            &wb,
            &v,
            &[(
                "Model!B1".into(),
                "c1".into(),
                "Revenue was 100".into(),
                "10-K".into(),
            )],
        )
        .unwrap();
        check_package(
            &bytes,
            &[
                "xl/workbook.xml",
                "xl/worksheets/sheet1.xml",
                "xl/worksheets/sheet2.xml",
                "xl/styles.xml",
            ],
        );
        let mut z = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut s = String::new();
        z.by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut s)
            .unwrap();
        assert!(s.contains("<f>B1*(1-B2)</f><v>80</v>"), "{s}");
        assert!(s.contains("Revenue &amp; co &lt;x&gt;"));
    }

    #[test]
    fn docx_and_pptx_are_valid() {
        let d = docx(&[
            Block::Title("IC Memo".into()),
            Block::Heading(1, "Thesis".into()),
            Block::Para(vec![
                Run::Text("Revenue grew ".into()),
                Run::Link("[1]".into(), "http://x/#/research?claim=1&a=b".into()),
            ]),
            Block::Bullet(vec![Run::Bold("Risk".into()), Run::Text(": supply".into())]),
            Block::Table(vec![
                vec!["Metric".into(), "Value".into()],
                vec!["Revenue".into(), "1,250".into()],
            ]),
        ])
        .unwrap();
        check_package(
            &d,
            &[
                "word/document.xml",
                "word/styles.xml",
                "word/_rels/document.xml.rels",
            ],
        );
        let p = pptx(&[
            Slide {
                title: "Thesis".into(),
                bullets: vec!["One".into(), "Two & three".into()],
            },
            Slide {
                title: "Risks".into(),
                bullets: vec![],
            },
        ])
        .unwrap();
        let names = check_package(
            &p,
            &[
                "ppt/presentation.xml",
                "ppt/slides/slide2.xml",
                "ppt/theme/theme1.xml",
            ],
        );
        assert_eq!(
            names
                .iter()
                .filter(|n| n.starts_with("ppt/slides/slide"))
                .count(),
            2
        );
    }
}
