//! The warm sandbox pool, driven against a fake `docker` binary that records
//! every call and runs commands in the container's mounted slot directory.

use std::path::PathBuf;
use std::time::Duration;

use cadre_gateway::{DockerSandbox, PooledDocker, SandboxProvider};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "cadre-pool-{tag}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

/// A fake docker: `run` remembers the -v mount and prints an id; `exec` runs the
/// command in that directory (never anything containing "kill"); `rm` forgets it.
fn fake_docker(dir: &std::path::Path) -> PathBuf {
    let bin = dir.join("docker");
    let script = format!(
        r#"#!/bin/sh
STATE="{state}"
echo "$*" >> "$STATE/log"
cmd="$1"; shift
case "$cmd" in
  run)
    vol=""; rt=""
    while [ $# -gt 0 ]; do
      case "$1" in -v) vol="$2"; shift;; --runtime) rt="$2"; shift;; esac
      shift
    done
    n=$(cat "$STATE/n" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$STATE/n"
    echo "${{vol%%:*}}" > "$STATE/c$n"
    echo "$rt" > "$STATE/c$n.runtime"
    echo "c$n" ;;
  exec)
    [ "$1" = "-w" ] && shift 2
    id="$1"; shift
    dir=$(cat "$STATE/$id")
    shift 2   # /bin/sh -c
    case "$1" in *kill*) exit 0;; esac
    cd "$dir" && /bin/sh -c "$1" ;;
  rm)
    [ "$1" = "-f" ] && shift
    rm -f "$STATE/$1" ;;
esac
"#,
        state = dir.display()
    );
    std::fs::write(&bin, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

#[tokio::test]
async fn pool_prewarms_syncs_both_ways_and_recycles_clean_slots() {
    let state = tmp("state");
    let docker = fake_docker(&state);
    let pool = PooledDocker::new(
        DockerSandbox {
            docker: docker.display().to_string(),
            image: "alpine:3.20".into(),
            memory: "1g".into(),
            cpus: "1".into(),
            runtime: Some("runsc".into()),
        },
        2,
        tmp("slots"),
    );
    assert_eq!(pool.fill().await.unwrap(), 2);
    assert_eq!(pool.idle_count().await, 2);
    let log = std::fs::read_to_string(state.join("log")).unwrap();
    assert_eq!(log.matches("run --user").count(), 2);
    assert!(
        log.contains("--runtime runsc")
            && log.contains("--network none")
            && log.contains("--cap-drop ALL")
    );

    // A session: the workspace is copied in, results are copied back.
    let ws = tmp("ws");
    std::fs::create_dir_all(ws.join("data")).unwrap();
    std::fs::write(ws.join("data/in.txt"), "1250\n").unwrap();
    std::fs::write(ws.join("stale.txt"), "old").unwrap();
    let sb = pool.open(&ws).await.unwrap();
    assert_eq!(
        pool.idle_count().await,
        1,
        "a warm slot was taken, none started"
    );
    let out = sb.exec("cat data/in.txt > out.txt && rm stale.txt && mkdir -p analysis && echo done > analysis/r.txt && cat out.txt", Duration::from_secs(10)).await.unwrap();
    assert!(out.success(), "{}", out.render(500));
    assert_eq!(out.stdout.trim(), "1250");
    assert_eq!(
        std::fs::read_to_string(ws.join("out.txt")).unwrap().trim(),
        "1250"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("analysis/r.txt"))
            .unwrap()
            .trim(),
        "done"
    );
    assert!(!ws.join("stale.txt").exists(), "deletions sync back");
    // A file written by the agent's file tools between commands is visible to the next command.
    std::fs::write(ws.join("note.md"), "hello").unwrap();
    let out = sb
        .exec("cat note.md", Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(out.stdout.trim(), "hello");
    sb.close().await.unwrap();
    assert_eq!(pool.idle_count().await, 2, "the slot returns to the pool");

    // The next session gets a clean slot: nothing from the previous workspace.
    let ws2 = tmp("ws2");
    let sb2 = pool.open(&ws2).await.unwrap();
    let out = sb2
        .exec("ls -A | wc -l", Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(
        out.stdout.trim(),
        "0",
        "no residue from the earlier session"
    );
    sb2.close().await.unwrap();
    let log = std::fs::read_to_string(state.join("log")).unwrap();
    assert_eq!(
        log.matches("run --user").count(),
        2,
        "no cold starts after warm-up"
    );
    assert!(
        log.contains("kill -9 -1"),
        "leftover processes are killed on close"
    );
}
