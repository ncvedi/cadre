//! IC memos and tear sheets from a thesis: statement, mechanism, kill
//! criteria with their live state, evidence for and against (each figure a
//! verified claim with a clickable citation back to the Control Room), the
//! red team's findings, forecasts, and the risk impact of the linked
//! positions. Rendered as Markdown, print-ready HTML, .docx, .pptx and Typst
//! (compiled to PDF when the `typst` binary is installed).

use anyhow::{anyhow, bail, Result};
use cadre_core::Classification;
use cadre_store::Store;
use serde::Serialize;
use uuid::Uuid;

use crate::office::{self, Block, Run, Slide};

#[derive(Debug, Clone, Serialize)]
pub struct Cite {
    pub n: usize,
    pub claim_id: Uuid,
    pub statement: String,
    pub value: Option<f64>,
    pub unit: Option<String>,
    pub source: String,
    pub page: Option<i32>,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Memo {
    pub title: String,
    pub statement: String,
    pub mechanism: String,
    pub premortem: String,
    pub status: String,
    pub confidence: f32,
    pub positions: Vec<String>,
    pub classification: Classification,
    pub criteria: Vec<(String, String, String, String)>,
    pub evidence_for: Vec<(String, Option<usize>)>,
    pub evidence_against: Vec<(String, Option<usize>)>,
    pub red_team: Vec<String>,
    pub forecasts: Vec<String>,
    pub risk: Vec<(String, String)>,
    pub cites: Vec<Cite>,
    pub generated_at: String,
}

pub fn public_url() -> String {
    std::env::var("CADRE_PUBLIC_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:7878".into())
        .trim_end_matches('/')
        .to_string()
}

pub async fn build(store: &Store, thesis_id: Uuid, max_label: Classification) -> Result<Memo> {
    let t = store.get_thesis(thesis_id).await?;
    if t.classification > max_label {
        bail!("this thesis is above your clearance");
    }
    let base = public_url();
    let mut cites: Vec<Cite> = vec![];
    let cite = |c: &cadre_store::Claim, src: String, cites: &mut Vec<Cite>| -> usize {
        if let Some(x) = cites.iter().find(|x| x.claim_id == c.id) {
            return x.n;
        }
        let n = cites.len() + 1;
        cites.push(Cite {
            n,
            claim_id: c.id,
            statement: c.statement.clone(),
            value: c.value,
            unit: c.unit.clone(),
            source: src,
            page: c.page,
            url: format!("{base}/#/research?claim={}", c.id),
        });
        n
    };
    let mut evidence_for = vec![];
    let mut evidence_against = vec![];
    for e in &t.evidence {
        let mut n = None;
        if let Some(cid) = e.claim_id {
            if let Ok(c) = store.get_claim(cid).await {
                if c.status == "verified" && c.classification <= max_label {
                    let src = match c.source_id {
                        Some(s) => store
                            .get_source(s)
                            .await
                            .map(|s| s.title)
                            .unwrap_or_default(),
                        None => "derived".into(),
                    };
                    n = Some(cite(&c, src, &mut cites));
                }
            }
        }
        let note = if e.tainted {
            "(note withheld: untrusted provenance)".to_string()
        } else {
            e.note.clone()
        };
        if e.direction == "against" {
            evidence_against.push((note, n));
        } else {
            evidence_for.push((note, n));
        }
    }
    let criteria = t
        .criteria
        .iter()
        .map(|c| {
            (
                c.kind.clone(),
                c.description.clone(),
                format!("{} {} {}", c.metric, c.op, c.threshold),
                format!(
                    "{} (now {})",
                    c.state,
                    c.last_value
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "—".into())
                ),
            )
        })
        .collect();
    // Red-team findings: summaries of finished red-team tasks on this thesis.
    let mut red_team = vec![];
    for r in store.red_team_runs(t.project_id).await? {
        if r["target_id"] == serde_json::json!(thesis_id) {
            if let Some(tid) = r["task_id"].as_str().and_then(|s| Uuid::parse_str(s).ok()) {
                let task = store.get_task(tid).await?;
                red_team.push(format!(
                    "{} (score {})",
                    if task.progress_note.is_empty() {
                        task.title.clone()
                    } else {
                        task.progress_note.clone()
                    },
                    r["score"]
                ));
            }
        }
    }
    let forecasts = store
        .list_forecasts(t.project_id, None, 200)
        .await?
        .into_iter()
        .filter(|f| {
            t.criteria
                .iter()
                .any(|c| c.metric == f.metric && c.entity_id == f.entity_id)
        })
        .take(8)
        .map(|f| {
            format!(
                "{} — {}",
                f.question,
                if f.kind == "binary" {
                    format!("{:.0}%", f.probability.unwrap_or(0.0) * 100.0)
                } else {
                    format!(
                        "{} [{} – {}]",
                        f.point.unwrap_or(0.0),
                        f.p10.unwrap_or(0.0),
                        f.p90.unwrap_or(0.0)
                    )
                }
            )
        })
        .collect();
    // Risk: the book's current state for the linked positions.
    let mut risk = vec![];
    if let Ok((book, settings, positions)) = store.get_book("main").await {
        let scenarios = store.scenarios().await?;
        let r = cadre_core::risk::report(&positions, book.nav, &settings, &scenarios);
        risk.push((
            "Gross leverage".into(),
            format!("{:.2}x", r.exposures.gross_leverage),
        ));
        risk.push((
            "Margin utilisation".into(),
            format!("{:.0}%", r.margin.utilization * 100.0),
        ));
        if let Some(d) = r.margin.market_drawdown_to_call {
            risk.push(("Fall to margin call".into(), format!("{:.0}%", d * 100.0)));
        }
        for p in &t.positions {
            if let Some(x) = r
                .exposures
                .top
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(p))
            {
                risk.push((format!("{p} weight"), format!("{:.1}% of NAV", x.1 * 100.0)));
            }
        }
        if let Some(w) = r
            .scenarios
            .iter()
            .min_by(|a, b| a.pnl_pct_nav.total_cmp(&b.pnl_pct_nav))
        {
            risk.push((
                format!("Worst scenario: {}", w.name),
                format!("{:.1}% of NAV", w.pnl_pct_nav * 100.0),
            ));
        }
    }
    Ok(Memo {
        title: t.title.clone(),
        statement: t.statement.clone(),
        mechanism: t.mechanism.clone(),
        premortem: t.premortem.clone(),
        status: t.status.clone(),
        confidence: t.confidence,
        positions: t.positions.clone(),
        classification: t.classification,
        criteria,
        evidence_for,
        evidence_against,
        red_team,
        forecasts,
        risk,
        cites,
        generated_at: chrono::Utc::now().format("%Y-%m-%d %H:%M UTC").to_string(),
    })
}

pub fn markdown(m: &Memo) -> String {
    let mut s = format!(
        "# IC Memo: {}\n\n*{} · status {} · confidence {:.0}% · generated {}*\n\n",
        m.title,
        m.classification,
        m.status,
        m.confidence * 100.0,
        m.generated_at
    );
    s.push_str(&format!("## Thesis\n\n{}\n\n", m.statement));
    if !m.mechanism.is_empty() {
        s.push_str(&format!("## Mechanism\n\n{}\n\n", m.mechanism));
    }
    if !m.positions.is_empty() {
        s.push_str(&format!("**Positions:** {}\n\n", m.positions.join(", ")));
    }
    if !m.criteria.is_empty() {
        s.push_str("## Kill criteria and KPIs\n\n| Kind | Criterion | Rule | State |\n| --- | --- | --- | --- |\n");
        for (k, d, r, st) in &m.criteria {
            s.push_str(&format!("| {k} | {d} | `{r}` | {st} |\n"));
        }
        s.push('\n');
    }
    for (h, ev) in [
        ("Evidence for", &m.evidence_for),
        ("Evidence against", &m.evidence_against),
    ] {
        if !ev.is_empty() {
            s.push_str(&format!("## {h}\n\n"));
            for (note, n) in ev {
                s.push_str(&format!(
                    "- {note}{}\n",
                    n.map(|n| format!(" [[{n}]]({})", m.cites[n - 1].url))
                        .unwrap_or_default()
                ));
            }
            s.push('\n');
        }
    }
    if !m.red_team.is_empty() {
        s.push_str("## Red team\n\n");
        for r in &m.red_team {
            s.push_str(&format!("- {r}\n"));
        }
        s.push('\n');
    }
    if !m.premortem.is_empty() {
        s.push_str(&format!("## Pre-mortem\n\n{}\n\n", m.premortem));
    }
    if !m.forecasts.is_empty() {
        s.push_str("## Forecasts on record\n\n");
        for f in &m.forecasts {
            s.push_str(&format!("- {f}\n"));
        }
        s.push('\n');
    }
    if !m.risk.is_empty() {
        s.push_str("## Risk impact\n\n| Measure | Value |\n| --- | --- |\n");
        for (k, v) in &m.risk {
            s.push_str(&format!("| {k} | {v} |\n"));
        }
        s.push('\n');
    }
    if !m.cites.is_empty() {
        s.push_str("## Sources\n\nEvery figure is a mechanically verified claim; follow a link to see the quoted passage in its source.\n\n");
        for c in &m.cites {
            s.push_str(&format!(
                "{}. [{}]({}) — {}{}\n",
                c.n,
                c.statement,
                c.url,
                c.source,
                c.page.map(|p| format!(", p. {p}")).unwrap_or_default()
            ));
        }
    }
    s
}

fn h(s: &str) -> String {
    office::esc(s)
}

pub fn html(m: &Memo) -> String {
    let link = |n: Option<usize>| {
        n.map(|n| {
            format!(
                " <a class=\"cite\" href=\"{}\">[{n}]</a>",
                h(&m.cites[n - 1].url)
            )
        })
        .unwrap_or_default()
    };
    let list = |v: &[(String, Option<usize>)]| {
        v.iter()
            .map(|(t, n)| format!("<li>{}{}</li>", h(t), link(*n)))
            .collect::<String>()
    };
    let mut body = format!(
        "<header><div class=\"eyebrow\">Investment Committee memo · {} · {}</div><h1>{}</h1><div class=\"meta\">Status {} · confidence {:.0}% · {}</div></header>",
        h(&m.classification.to_string()), h(&m.generated_at), h(&m.title), h(&m.status), m.confidence * 100.0,
        if m.positions.is_empty() { String::new() } else { format!("positions {}", h(&m.positions.join(", "))) }
    );
    body.push_str(&format!("<h2>Thesis</h2><p>{}</p>", h(&m.statement)));
    if !m.mechanism.is_empty() {
        body.push_str(&format!("<h2>Mechanism</h2><p>{}</p>", h(&m.mechanism)));
    }
    if !m.criteria.is_empty() {
        body.push_str("<h2>Kill criteria and KPIs</h2><table><tr><th>Kind</th><th>Criterion</th><th>Rule</th><th>State</th></tr>");
        for (k, d, r, s) in &m.criteria {
            body.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td><code>{}</code></td><td>{}</td></tr>",
                h(k),
                h(d),
                h(r),
                h(s)
            ));
        }
        body.push_str("</table>");
    }
    if !m.evidence_for.is_empty() {
        body.push_str(&format!(
            "<h2>Evidence for</h2><ul>{}</ul>",
            list(&m.evidence_for)
        ));
    }
    if !m.evidence_against.is_empty() {
        body.push_str(&format!(
            "<h2>Evidence against</h2><ul>{}</ul>",
            list(&m.evidence_against)
        ));
    }
    if !m.red_team.is_empty() {
        body.push_str(&format!(
            "<h2>Red team</h2><ul>{}</ul>",
            m.red_team
                .iter()
                .map(|r| format!("<li>{}</li>", h(r)))
                .collect::<String>()
        ));
    }
    if !m.premortem.is_empty() {
        body.push_str(&format!("<h2>Pre-mortem</h2><p>{}</p>", h(&m.premortem)));
    }
    if !m.forecasts.is_empty() {
        body.push_str(&format!(
            "<h2>Forecasts on record</h2><ul>{}</ul>",
            m.forecasts
                .iter()
                .map(|r| format!("<li>{}</li>", h(r)))
                .collect::<String>()
        ));
    }
    if !m.risk.is_empty() {
        body.push_str("<h2>Risk impact</h2><table>");
        for (k, v) in &m.risk {
            body.push_str(&format!(
                "<tr><td>{}</td><td class=\"num\">{}</td></tr>",
                h(k),
                h(v)
            ));
        }
        body.push_str("</table>");
    }
    if !m.cites.is_empty() {
        body.push_str("<h2>Sources</h2><ol class=\"sources\">");
        for c in &m.cites {
            body.push_str(&format!(
                "<li id=\"c{}\"><a href=\"{}\">{}</a> — {}{}</li>",
                c.n,
                h(&c.url),
                h(&c.statement),
                h(&c.source),
                c.page.map(|p| format!(", p. {p}")).unwrap_or_default()
            ));
        }
        body.push_str("</ol>");
    }
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>IC Memo: {}</title><style>\
@page {{ size: Letter; margin: 0.8in; }} body {{ font: 11pt/1.55 Georgia, serif; color: #141414; max-width: 7in; margin: 0 auto; }}\
header {{ border-bottom: 2px solid #141414; margin-bottom: 1.2em; padding-bottom: .6em; }} .eyebrow {{ font: 600 8pt/1 Helvetica, sans-serif; letter-spacing: .14em; text-transform: uppercase; color: #8a6d2f; }}\
h1 {{ font-size: 22pt; margin: .3em 0 .2em; }} h2 {{ font: 700 10pt/1.2 Helvetica, sans-serif; letter-spacing: .08em; text-transform: uppercase; border-top: 1px solid #ccc; padding-top: .8em; margin-top: 1.4em; }}\
.meta {{ font: 9pt Helvetica, sans-serif; color: #555; }} table {{ border-collapse: collapse; width: 100%; font-size: 10pt; }} td, th {{ border-bottom: 1px solid #ddd; padding: 4px 6px; text-align: left; vertical-align: top; }}\
.num {{ text-align: right; font-variant-numeric: tabular-nums; }} a.cite {{ color: #1f4e9e; text-decoration: none; font-size: 8.5pt; vertical-align: super; }} .sources {{ font-size: 9pt; }} code {{ font-size: 9pt; }}\
</style></head><body>{body}</body></html>",
        h(&m.title)
    )
}

pub fn docx(m: &Memo) -> Result<Vec<u8>> {
    let mut b = vec![
        Block::Title(format!("IC Memo: {}", m.title)),
        Block::Para(vec![Run::Text(format!(
            "{} · status {} · confidence {:.0}% · generated {}",
            m.classification,
            m.status,
            m.confidence * 100.0,
            m.generated_at
        ))]),
        Block::Heading(1, "Thesis".into()),
        Block::Para(vec![Run::Text(m.statement.clone())]),
    ];
    if !m.mechanism.is_empty() {
        b.push(Block::Heading(1, "Mechanism".into()));
        b.push(Block::Para(vec![Run::Text(m.mechanism.clone())]));
    }
    if !m.criteria.is_empty() {
        b.push(Block::Heading(1, "Kill criteria and KPIs".into()));
        let mut rows = vec![vec![
            "Kind".into(),
            "Criterion".into(),
            "Rule".into(),
            "State".into(),
        ]];
        rows.extend(
            m.criteria
                .iter()
                .map(|(a, b, c, d)| vec![a.clone(), b.clone(), c.clone(), d.clone()]),
        );
        b.push(Block::Table(rows));
    }
    for (h, ev) in [
        ("Evidence for", &m.evidence_for),
        ("Evidence against", &m.evidence_against),
    ] {
        if !ev.is_empty() {
            b.push(Block::Heading(1, h.into()));
            for (note, n) in ev {
                let mut runs = vec![Run::Text(note.clone())];
                if let Some(n) = n {
                    runs.push(Run::Text(" ".into()));
                    runs.push(Run::Link(format!("[{n}]"), m.cites[n - 1].url.clone()));
                }
                b.push(Block::Bullet(runs));
            }
        }
    }
    if !m.red_team.is_empty() {
        b.push(Block::Heading(1, "Red team".into()));
        b.extend(
            m.red_team
                .iter()
                .map(|r| Block::Bullet(vec![Run::Text(r.clone())])),
        );
    }
    if !m.premortem.is_empty() {
        b.push(Block::Heading(1, "Pre-mortem".into()));
        b.push(Block::Para(vec![Run::Text(m.premortem.clone())]));
    }
    if !m.risk.is_empty() {
        b.push(Block::Heading(1, "Risk impact".into()));
        let mut rows = vec![vec!["Measure".into(), "Value".into()]];
        rows.extend(m.risk.iter().map(|(k, v)| vec![k.clone(), v.clone()]));
        b.push(Block::Table(rows));
    }
    if !m.cites.is_empty() {
        b.push(Block::Heading(1, "Sources".into()));
        for c in &m.cites {
            b.push(Block::Para(vec![
                Run::Bold(format!("[{}] ", c.n)),
                Run::Link(c.statement.clone(), c.url.clone()),
                Run::Text(format!(
                    " — {}{}",
                    c.source,
                    c.page.map(|p| format!(", p. {p}")).unwrap_or_default()
                )),
            ]));
        }
    }
    office::docx(&b)
}

pub fn pptx(m: &Memo) -> Result<Vec<u8>> {
    let cite_txt = |n: &Option<usize>| n.map(|n| format!(" [{n}]")).unwrap_or_default();
    let mut slides = vec![Slide {
        title: m.title.clone(),
        bullets: vec![
            m.statement.clone(),
            format!(
                "Status {} · confidence {:.0}%",
                m.status,
                m.confidence * 100.0
            ),
            format!(
                "Positions: {}",
                if m.positions.is_empty() {
                    "—".into()
                } else {
                    m.positions.join(", ")
                }
            ),
        ],
    }];
    if !m.criteria.is_empty() {
        slides.push(Slide {
            title: "Kill criteria and KPIs".into(),
            bullets: m
                .criteria
                .iter()
                .map(|(k, d, r, s)| format!("{k}: {d} ({r}) — {s}"))
                .collect(),
        });
    }
    slides.push(Slide {
        title: "Evidence for".into(),
        bullets: m
            .evidence_for
            .iter()
            .map(|(t, n)| format!("{t}{}", cite_txt(n)))
            .collect(),
    });
    slides.push(Slide {
        title: "Evidence against and red team".into(),
        bullets: m
            .evidence_against
            .iter()
            .map(|(t, n)| format!("{t}{}", cite_txt(n)))
            .chain(m.red_team.iter().cloned())
            .collect(),
    });
    if !m.risk.is_empty() {
        slides.push(Slide {
            title: "Risk impact".into(),
            bullets: m.risk.iter().map(|(k, v)| format!("{k}: {v}")).collect(),
        });
    }
    if !m.cites.is_empty() {
        slides.push(Slide {
            title: "Sources (verified claims)".into(),
            bullets: m
                .cites
                .iter()
                .map(|c| format!("[{}] {} — {}", c.n, c.statement, c.source))
                .collect(),
        });
    }
    office::pptx(&slides)
}

fn typ_esc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if "#*_`$@<>[]\\~".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

pub fn typst(m: &Memo) -> String {
    let mut s = String::from("#set page(paper: \"us-letter\", margin: 0.8in)\n#set text(font: \"Georgia\", size: 10.5pt)\n#show heading: set text(font: \"Helvetica\", size: 10pt, weight: \"bold\")\n\n");
    s.push_str(&format!("#text(size: 8pt, fill: rgb(\"#8a6d2f\"))[INVESTMENT COMMITTEE MEMO · {}]\n\n#text(size: 20pt, weight: \"bold\")[{}]\n\nStatus {} · confidence {:.0}% · {}\n\n", typ_esc(&m.classification.to_string().to_uppercase()), typ_esc(&m.title), typ_esc(&m.status), m.confidence * 100.0, typ_esc(&m.generated_at)));
    s.push_str(&format!("= Thesis\n{}\n\n", typ_esc(&m.statement)));
    if !m.mechanism.is_empty() {
        s.push_str(&format!("= Mechanism\n{}\n\n", typ_esc(&m.mechanism)));
    }
    for (hd, ev) in [
        ("Evidence for", &m.evidence_for),
        ("Evidence against", &m.evidence_against),
    ] {
        if !ev.is_empty() {
            s.push_str(&format!("= {hd}\n"));
            for (t, n) in ev {
                s.push_str(&format!(
                    "- {}{}\n",
                    typ_esc(t),
                    n.map(|n| format!(" #link(\"{}\")[\\[{n}\\]]", m.cites[n - 1].url))
                        .unwrap_or_default()
                ));
            }
            s.push('\n');
        }
    }
    if !m.risk.is_empty() {
        s.push_str("= Risk impact\n#table(columns: 2, ");
        for (k, v) in &m.risk {
            s.push_str(&format!("[{}], [{}], ", typ_esc(k), typ_esc(v)));
        }
        s.push_str(")\n\n");
    }
    if !m.cites.is_empty() {
        s.push_str("= Sources\n");
        for c in &m.cites {
            s.push_str(&format!(
                "+ #link(\"{}\")[{}] — {}\n",
                c.url,
                typ_esc(&c.statement),
                typ_esc(&c.source)
            ));
        }
    }
    s
}

/// Compile Typst to PDF if the `typst` binary is available.
pub async fn pdf(m: &Memo) -> Result<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("cadre-memo-{}", Uuid::new_v4().simple()));
    tokio::fs::create_dir_all(&dir).await?;
    let src = dir.join("memo.typ");
    let out = dir.join("memo.pdf");
    tokio::fs::write(&src, typst(m)).await?;
    let bin = std::env::var("CADRE_TYPST_BIN").unwrap_or_else(|_| "typst".into());
    let st = tokio::process::Command::new(&bin).arg("compile").arg(&src).arg(&out).output().await.map_err(|_| anyhow!("PDF export needs the typst binary (set CADRE_TYPST_BIN); use format=html and print to PDF instead"))?;
    if !st.status.success() {
        bail!("typst failed: {}", String::from_utf8_lossy(&st.stderr));
    }
    let bytes = tokio::fs::read(&out).await?;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    Ok(bytes)
}

/// Render to (bytes, content type, file extension).
pub async fn render(m: &Memo, format: &str) -> Result<(Vec<u8>, &'static str, &'static str)> {
    Ok(match format {
        "md" | "markdown" => (
            markdown(m).into_bytes(),
            "text/markdown; charset=utf-8",
            "md",
        ),
        "html" => (html(m).into_bytes(), "text/html; charset=utf-8", "html"),
        "docx" => (
            docx(m)?,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "docx",
        ),
        "pptx" => (
            pptx(m)?,
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "pptx",
        ),
        "typ" | "typst" => (typst(m).into_bytes(), "text/plain; charset=utf-8", "typ"),
        "pdf" => (pdf(m).await?, "application/pdf", "pdf"),
        other => bail!("unknown format {other} (md, html, docx, pptx, typ, pdf)"),
    })
}
