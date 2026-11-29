//! `cadre pod ...` and `cadre worm ...`: multi-pod isolation and write-once audit export.

use anyhow::{anyhow, Result};
use clap::Subcommand;
use uuid::Uuid;

use crate::config;

#[derive(Subcommand)]
pub enum PodCmd {
    /// Create or update a pod with a fair-share agent cap.
    Create {
        name: String,
        #[arg(long, default_value_t = 20)]
        max_agents: i32,
        #[arg(long, default_value = "")]
        description: String,
    },
    List,
    /// Put a project in a pod (or --none for firm-wide).
    Assign {
        project: Uuid,
        pod: Option<String>,
        #[arg(long)]
        none: bool,
    },
}

#[derive(Subcommand)]
pub enum WormCmd {
    /// Export sealed audit batches now (CADRE_WORM=s3|gcs|dir and its settings).
    Export,
    /// List recent exports.
    List,
}

fn me() -> String {
    format!(
        "human:{}",
        std::env::var("USER").unwrap_or_else(|_| "cli".into())
    )
}

pub async fn pod(c: PodCmd) -> Result<()> {
    let store = config::connect(2).await?;
    match c {
        PodCmd::Create {
            name,
            max_agents,
            description,
        } => {
            store
                .create_pod(&name, max_agents, &description, &me())
                .await?;
            println!("pod {name} (max {max_agents} agents). Run a pod's orchestrator with CADRE_POD={name} and a non-superuser CADRE_DB_ROLE so row-level security binds.");
        }
        PodCmd::List => {
            for p in store.list_pods().await? {
                println!(
                    "{:<16} max {:>4}  running {:>4}  projects {:>4}  {}",
                    p["name"].as_str().unwrap_or(""),
                    p["max_agents"],
                    p["running"],
                    p["projects"],
                    p["description"].as_str().unwrap_or("")
                );
            }
        }
        PodCmd::Assign { project, pod, none } => {
            if pod.is_none() && !none {
                return Err(anyhow!("give a pod name, or --none for firm-wide"));
            }
            store
                .set_project_pod(project, pod.as_deref(), &me())
                .await?;
            println!(
                "project {project} -> {}",
                pod.unwrap_or_else(|| "firm-wide".into())
            );
        }
    }
    Ok(())
}

pub async fn worm(c: WormCmd) -> Result<()> {
    let store = config::connect(2).await?;
    match c {
        WormCmd::Export => {
            let ex = cadre_agent::worm::Exporter::from_env()
                .ok_or_else(|| anyhow!("set CADRE_WORM (s3, gcs or dir) and its settings"))?;
            store.seal_events(2.0, 50_000, None).await?;
            println!("{} batches exported", ex.export_pending(&store).await?);
        }
        WormCmd::List => {
            for e in store.list_worm_exports(20).await? {
                println!(
                    "{} {:>8}-{:<8} {:>6} events  {:<9} {}  {}",
                    e["status"].as_str().unwrap_or(""),
                    e["first_seq"],
                    e["last_seq"],
                    e["events"],
                    e["backend"].as_str().unwrap_or(""),
                    if e["timestamped"] == true {
                        "tsa"
                    } else {
                        "   "
                    },
                    e["object_key"].as_str().unwrap_or("")
                );
            }
        }
    }
    Ok(())
}
