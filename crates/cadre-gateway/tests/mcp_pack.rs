//! The reference MCP adapters in examples/mcp, driven through cadre's MCP client.

use std::path::PathBuf;

use cadre_core::Classification;
use cadre_gateway::mcp::{McpServer, McpServerConfig};
use serde_json::json;

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/mcp")
        .canonicalize()
        .unwrap()
}

fn have_python() -> bool {
    std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_ok()
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cadre-mcp-{tag}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn warehouse_answers_read_only_queries_and_refuses_writes() {
    if !have_python() {
        eprintln!("python3 not available; skipping");
        return;
    }
    let dir = tmp("wh");
    let db = dir.join("wh.db");
    let ok = std::process::Command::new("python3")
        .args(["-c", &format!("import sqlite3; c=sqlite3.connect('{}'); c.execute('create table revenue (ticker text, quarter text, usd_m real)'); c.executemany('insert into revenue values (?,?,?)', [('ACME','2026Q3',1250.0),('GLOBEX','2026Q3',980.0)]); c.commit()", db.display())])
        .status()
        .unwrap();
    assert!(ok.success());
    std::env::set_var("WAREHOUSE_SQLITE", &db);
    let s = McpServer::spawn(McpServerConfig {
        name: "warehouse".into(),
        command: "python3".into(),
        args: vec![examples().join("warehouse.py").display().to_string()],
        label: Classification::Confidential,
        untrusted: false,
        external: false,
    })
    .await
    .unwrap();
    let tools: Vec<String> = s
        .list_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(tools, vec!["describe", "list_tables", "query"]);
    let (out, err) = s
        .call_tool(
            "query",
            json!({"sql": "SELECT ticker, usd_m FROM revenue ORDER BY usd_m DESC"}),
        )
        .await
        .unwrap();
    assert!(!err, "{out}");
    assert!(out.contains("ACME") && out.contains("1250"), "{out}");
    let (out, err) = s
        .call_tool("query", json!({"sql": "DELETE FROM revenue"}))
        .await
        .unwrap();
    assert!(err && out.contains("only SELECT"), "{out}");
    let (out, err) = s
        .call_tool("query", json!({"sql": "SELECT 1; DROP TABLE revenue"}))
        .await
        .unwrap();
    assert!(err, "{out}");
    let (out, _) = s
        .call_tool("describe", json!({"table": "revenue"}))
        .await
        .unwrap();
    assert!(out.contains("usd_m"), "{out}");
}

#[tokio::test]
async fn prime_broker_reads_the_newest_drop() {
    if !have_python() {
        return;
    }
    let dir = tmp("pb");
    std::fs::write(
        dir.join("positions_20261127.csv"),
        "account,instrument,quantity,price,market_value,currency\nA1,NVDA,100,150,15000,USD\n",
    )
    .unwrap();
    std::fs::write(dir.join("positions_20261128.csv"), "account,instrument,quantity,price,market_value,currency\nA1,NVDA,120,151,18120,USD\nA1,MU,-50,90,-4500,USD\n").unwrap();
    std::fs::write(
        dir.join("margin_20261128.csv"),
        "account,requirement,equity,excess\nA1,5000,40000,35000\n",
    )
    .unwrap();
    std::env::set_var("PB_DROP_DIR", &dir);
    let s = McpServer::spawn(McpServerConfig {
        name: "pb".into(),
        command: "python3".into(),
        args: vec![examples().join("prime_broker.py").display().to_string()],
        label: Classification::Confidential,
        untrusted: false,
        external: false,
    })
    .await
    .unwrap();
    let (out, err) = s
        .call_tool("positions", json!({"account": "A1"}))
        .await
        .unwrap();
    assert!(!err, "{out}");
    assert!(
        out.contains("positions_20261128.csv") && out.contains("\"MU\""),
        "{out}"
    );
    let (out, _) = s
        .call_tool("positions", json!({"date": "2026-11-27"}))
        .await
        .unwrap();
    assert!(out.contains("positions_20261127.csv"), "{out}");
    let (out, err) = s.call_tool("cash", json!({})).await.unwrap();
    assert!(err && out.contains("no cash file"), "{out}");
}

#[tokio::test]
async fn market_data_fixture_backend() {
    if !have_python() {
        return;
    }
    let dir = tmp("mkt");
    let f = dir.join("fixture.json");
    std::fs::write(&f, json!({"quotes": {"NVDA": {"price": 150.5, "volume": 1000}}, "fundamentals": {"NVDA": {"shares_outstanding": 24_400_000_000_u64}}}).to_string()).unwrap();
    std::env::set_var("MARKET_FIXTURE", &f);
    let s = McpServer::spawn(McpServerConfig {
        name: "market".into(),
        command: "python3".into(),
        args: vec![examples().join("market_data.py").display().to_string()],
        label: Classification::Public,
        untrusted: false,
        external: false,
    })
    .await
    .unwrap();
    let (out, err) = s
        .call_tool("quote", json!({"ticker": "nvda"}))
        .await
        .unwrap();
    assert!(!err && out.contains("150.5"), "{out}");
    let (out, err) = s
        .call_tool("quote", json!({"ticker": "rm -rf /"}))
        .await
        .unwrap();
    assert!(err && out.contains("invalid ticker"), "{out}");
}
