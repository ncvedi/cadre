//! `cadre deliver ...`: verified workbooks, IC memos, what-if sizing, factor
//! risk, margin profiles, reconciliation and pull-request settings.

use std::path::PathBuf;

use anyhow::{anyhow, Result};
use cadre_core::margin::Change;
use cadre_core::Classification;
use cadre_store::PrSettings;
use clap::Subcommand;
use uuid::Uuid;

use crate::config;

#[derive(Subcommand)]
pub enum DeliverCmd {
    /// Verify a workbook spec (JSON) and write the .xlsx.
    Workbook {
        project: Uuid,
        spec: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Export an IC memo for a thesis (md, html, docx, pptx, typ, pdf).
    Memo {
        thesis: Uuid,
        #[arg(long, default_value = "docx")]
        format: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Simulate trades against a book: --change NVDA=2000 (new total) or NVDA+=500 (delta).
    Whatif {
        book: String,
        #[arg(long, required = true)]
        change: Vec<String>,
    },
    /// Factor and covariance risk from close_price history.
    Factor {
        #[arg(default_value = "main")]
        book: String,
    },
    /// Margin under Reg-T and portfolio margin with house haircuts.
    Margin {
        #[arg(default_value = "main")]
        book: String,
    },
    /// Reconcile a book against a prime-broker positions CSV.
    Recon {
        book: String,
        file: PathBuf,
        #[arg(long)]
        account: Option<String>,
    },
    /// Route a project's merge queue through GitHub or GitLab pull requests.
    PrSettings {
        project: Uuid,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        repo: Option<String>,
        #[arg(long)]
        remote: Option<String>,
        #[arg(long)]
        auto_merge: bool,
    },
}

fn parse_change(s: &str) -> Result<Change> {
    let (inst, rest, delta, sign) = if let Some((a, b)) = s.split_once("+=") {
        (a, b, true, 1.0)
    } else if let Some((a, b)) = s.split_once("-=") {
        (a, b, true, -1.0)
    } else if let Some((a, b)) = s.split_once('=') {
        (a, b, false, 1.0)
    } else {
        return Err(anyhow!(
            "use INSTRUMENT=QTY, INSTRUMENT+=QTY or INSTRUMENT-=QTY (optionally @PRICE)"
        ));
    };
    let (q, px) = match rest.split_once('@') {
        Some((q, p)) => (q, Some(p.trim().parse::<f64>()?)),
        None => (rest, None),
    };
    Ok(Change {
        instrument: inst.trim().to_uppercase(),
        quantity: sign * q.trim().parse::<f64>()?,
        delta,
        price: px,
        beta: None,
        adv: None,
        themes: vec![],
    })
}

pub async fn run(c: DeliverCmd) -> Result<()> {
    let store = config::connect(4).await?;
    let me = format!(
        "human:{}",
        std::env::var("USER").unwrap_or_else(|_| "cli".into())
    );
    match c {
        DeliverCmd::Workbook { project, spec, out } => {
            let spec: cadre_core::sheet::WorkbookSpec =
                serde_json::from_str(&std::fs::read_to_string(spec)?)?;
            let (v, bytes, _) = cadre_gateway::tools::deliverables::verify_and_write(
                &store,
                project,
                Classification::Restricted,
                &spec,
            )
            .await?;
            match bytes {
                Some(b) => {
                    std::fs::write(&out, b)?;
                    println!(
                        "verified: {} claims bound, {} assumptions -> {}",
                        v.claims_bound.len(),
                        v.assumptions.len(),
                        out.display()
                    );
                    for o in v.outputs {
                        println!(
                            "  {}!{} = {}",
                            o.sheet,
                            o.cell,
                            o.value
                                .map(|x| x.to_string())
                                .or(o.text)
                                .unwrap_or_default()
                        );
                    }
                }
                None => {
                    println!("not verified:");
                    for p in v.problems {
                        println!("  - {p}");
                    }
                    std::process::exit(1);
                }
            }
        }
        DeliverCmd::Memo {
            thesis,
            format,
            out,
        } => {
            let m = cadre_gateway::memo::build(&store, thesis, Classification::Restricted).await?;
            let (bytes, _, _) = cadre_gateway::memo::render(&m, &format).await?;
            std::fs::write(&out, bytes)?;
            println!("memo with {} citations -> {}", m.cites.len(), out.display());
        }
        DeliverCmd::Whatif { book, change } => {
            let changes: Vec<Change> = change
                .iter()
                .map(|c| parse_change(c))
                .collect::<Result<_>>()?;
            let (b, settings, positions) = store.get_book(&book).await?;
            let w = cadre_core::margin::what_if(
                &positions,
                b.nav,
                &settings,
                &store.scenarios().await?,
                &changes,
            );
            println!("{}", serde_json::to_string_pretty(&w.delta)?);
            for x in &w.new_breaches {
                println!("NEW BREACH: {x}");
            }
            for x in &w.cleared_breaches {
                println!("cleared: {x}");
            }
        }
        DeliverCmd::Factor { book } => {
            let r = cadre_agent::riskpack::factor_report(
                &store,
                &book,
                "close_price",
                260,
                &cadre_agent::riskpack::crowded_from_env(),
            )
            .await?;
            println!(
                "periods {} · sigma {:.0}/period ({:.0} annualised) · shrinkage {:.2}",
                r.periods, r.sigma, r.sigma_annual, r.shrinkage
            );
            println!(
                "VaR95 {:.0}  CVaR95 {:.0}  VaR99 {:.0}  CVaR99 {:.0}  hist VaR95 {}",
                r.var95,
                r.cvar95,
                r.var99,
                r.cvar99,
                r.hist_var95
                    .map(|v| format!("{v:.0}"))
                    .unwrap_or_else(|| "-".into())
            );
            println!(
                "factor share {:.0}%  idiosyncratic {:.0}%",
                r.factor_variance_share * 100.0,
                r.idio_variance_share * 100.0
            );
            for (k, v) in &r.factor_contributions {
                println!("  {k:<24} {:.1}%", v * 100.0);
            }
            for c in &r.contributions {
                println!(
                    "  {:<10} exposure {:>14.0}  risk share {:>6.1}%",
                    c.instrument,
                    c.exposure,
                    c.share * 100.0
                );
            }
            if !r.clusters.is_empty() {
                println!("correlated clusters: {:?}", r.clusters);
            }
        }
        DeliverCmd::Margin { book } => {
            for m in cadre_agent::riskpack::margin_profiles(&store, &book).await? {
                println!(
                    "{:<10} requirement {:>14.0}  excess {:>14.0}  utilisation {:.0}%",
                    m.profile,
                    m.requirement,
                    m.excess,
                    m.utilization * 100.0
                );
            }
        }
        DeliverCmd::Recon {
            book,
            file,
            account,
        } => {
            let text = std::fs::read_to_string(&file)?;
            let name = file
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (id, breaks) = cadre_agent::recon::reconcile_book(
                &store,
                &book,
                &text,
                &name,
                account.as_deref(),
                &me,
            )
            .await?;
            println!("recon {id}: {} breaks", breaks.len());
            for b in breaks {
                println!(
                    "  {:<10} {:<16} ours {:>12} theirs {:>12} {}",
                    b.instrument,
                    b.kind,
                    b.ours.map(|v| v.to_string()).unwrap_or_default(),
                    b.theirs.map(|v| v.to_string()).unwrap_or_default(),
                    b.note
                );
            }
        }
        DeliverCmd::PrSettings {
            project,
            provider,
            repo,
            remote,
            auto_merge,
        } => {
            let s = PrSettings {
                provider,
                repo,
                remote,
                auto_merge,
            };
            store.set_pr_settings(project, &s, &me).await?;
            println!("{}", serde_json::to_string_pretty(&s)?);
        }
    }
    Ok(())
}
