# Getting Started

[← Docs Index](README.md) · [Architecture →](architecture.md)

This guide walks through installing `cadre`, running your first mock and code-merge swarms, launching the institutional Control Room UI, and connecting real Claude models.

---

## Prerequisites

- **Rust 1.80+** (`rustup` / `cargo`)
- **Postgres 14+** (or Docker Compose using the bundled [`docker-compose.yml`](https://github.com/ncvedi/cadre/blob/main/docker-compose.yml))
- **git** (required for code tasks, worktrees, and the merge queue)
- **Docker** *(optional, strongly recommended for production isolation)* — if Docker is unavailable, `cadre` falls back to a local development sandbox (`sandbox-exec` on macOS).

---

## Quick Start

### 1. Start Postgres

```bash
docker compose up -d
```

This launches Postgres 16 on `localhost:5432` with user/password/database `cadre` and `max_connections=400`, matching `cadre`'s default `DATABASE_URL` (`postgres://cadre:cadre@localhost:5432/cadre`).

If you prefer an existing Postgres instance:

```bash
createdb cadre
export DATABASE_URL="postgres://<user>:<pass>@localhost:5432/cadre"
```

Schema migrations in [`crates/cadre-store/migrations/`](https://github.com/ncvedi/cadre/tree/main/crates/cadre-store/migrations) apply automatically on startup, or explicitly via `cadre migrate`.

### 2. Build

```bash
cargo build --release
```

The binary is written to `./target/release/cadre`.

### 3. Run the End-to-End Demo (Mock Model)

Run a complete multi-agent project without spending API tokens:

```bash
./target/release/cadre demo
```

What happens:
1. Creates a project with a budget cap, concurrency limit, and restricted-entity list.
2. Submits a top-level `goal` task.
3. A **manager** decomposes the goal into verifiable subtasks.
4. **Workers** claim subtasks atomically, produce deliverables, and submit for review.
5. **Reviewers** independently verify each deliverable before closing.
6. Gate checks verify audit completeness, budget rollups, and review invariants.

### 4. Run the Code & Merge Queue Demo

Exercise isolated git worktrees, pre-review test gating, and serialized rebase-and-test fast-forward merges onto `main`:

```bash
./target/release/cadre demo --code
```

### 5. Launch the Control Room

Start the orchestrator and embedded web UI:

```bash
./target/release/cadre serve
```

In a second terminal, seed three realistic projects (equity coverage with restricted names & charter spec, quant factor research, and a risk-report pipeline):

```bash
./examples/showcase.sh http://127.0.0.1:7878
```

Open [http://127.0.0.1:7878](http://127.0.0.1:7878).

> **Tip:** To watch mock agents work in real time before tasks finish, slow down mock latency:
> ```bash
> CADRE_MOCK_LATENCY_MS=2000 ./target/release/cadre serve
> ```

---

## Running with Real Claude Models

When `ANTHROPIC_API_KEY` is set, `cadre` automatically switches from the mock provider to the Anthropic Messages API (`anthropic-version: 2026-10-21`):

```bash
export ANTHROPIC_API_KEY="sk-ant-..."
./target/release/cadre demo --real
```

You can also force a provider explicitly via `CADRE_MODEL=anthropic` or `CADRE_MODEL=mock`.

Key behaviors of the Anthropic model gateway:
- **Prompt caching:** System prompts and conversation prefixes are marked for cache breakpoints so repeated agent turns read most input tokens from cache.
- **Reasoning depth:** Per-role `effort` (`output_config.effort`) is passed on each request, and thinking blocks are preserved verbatim across turns.
- **Refusal fallback:** Server-side refusal fallbacks are enabled by default (`CADRE_REFUSAL_FALLBACK=1`). A model refusal escalates the task cleanly.
- **Retry & rate limits:** Retries transient 429/5xx responses with exponential backoff honoring `retry-after`.
- **Pre-call budget enforcement:** Every call checks task, ancestor, and project budgets before hitting the wire and records cost in micro-dollars.

> **Start with a low budget cap** (e.g., `--budget-usd 5`) when validating prompts or new roles on live models.

---

## Creating Real Projects & Tasks

### Code Repository Project

```bash
./target/release/cadre project create \
  --name "Risk Pipeline" \
  --goal "Automate daily VaR reconciliation" \
  --budget-usd 50 \
  --max-agents 6 \
  --repo /path/to/repo \
  --base main \
  --test-cmd "cargo test" \
  --restricted "Halvorsen Devices" \
  --restricted "Meridian Optics"
```

Add a top-level goal (decomposed by a manager) or a direct work task:

```bash
./target/release/cadre task add \
  --project <project-id> \
  --kind goal \
  --title "Add prime-broker CSV loader" \
  --goal "Parse prime broker position CSVs, validate schemas, and reconcile against OMS." \
  --acceptance "Unit tests pass on sample fixture files and edge cases." \
  --classification confidential \
  --budget-usd 15
```

High-stakes tasks (`--high-stakes`) pass independent reviewer checks and then pause in `awaiting_human` until an operator approves or rejects them in the Control Room Inbox or via `cadre task decide`.

---

## Evals and Load Testing

### Evaluation Suites

Eval suites measure **accepted rate**, **ground-truth correct rate**, **reviewer precision**, and **cost per correct task**. Each task in the suite specifies a deterministic `check` shell command executed in its workspace after completion (exit code 0 = correct).

```bash
./target/release/cadre eval --suite examples/eval-smoke.json --model mock
# Or against Claude:
./target/release/cadre eval --suite examples/eval-smoke.json --model anthropic
```

Suite JSON schema ([`examples/eval-smoke.json`](https://github.com/ncvedi/cadre/blob/main/examples/eval-smoke.json)):

```json
{
  "name": "smoke",
  "tasks": [
    {
      "title": "Fizzbuzz script",
      "goal": "Write fizzbuzz.sh printing 1..15 with Fizz/Buzz/FizzBuzz.",
      "acceptance": "sh fizzbuzz.sh prints 15 lines and line 15 is FizzBuzz.",
      "kind": "document",
      "check": "test \"$(sh fizzbuzz.sh | sed -n 15p)\" = FizzBuzz"
    }
  ]
}
```

### Load Testing

Benchmark Postgres contention, batched claims, and orchestrator throughput using mock agents and a no-op sandbox:

```bash
./target/release/cadre loadtest --agents 1000 --tasks 3000 --latency-ms 300
```

Each load test creates an isolated project so it can safely run alongside other projects.

---

## Mock Model Steering Markers

When developing workflows or testing failure paths with `CADRE_MODEL=mock`, include these markers in a task's `goal`:

| Marker | Simulated Behavior |
| --- | --- |
| `MOCK:fail-review` | Reviewer requests changes on round 0, then approves on rework |
| `MOCK:loop` | Worker repeats the same tool call until loop detection halts and escalates |
| `MOCK:external` | Worker attempts `post_external_message`, triggering a human approval hold |
| `MOCK:stall` | Model never replies, exercising lease/stall detection |

---

## Troubleshooting

| Symptom | Cause & Fix |
| --- | --- |
| `pool timed out` or `too many clients` | Postgres `max_connections` is too low (default is often 100). Raise `max_connections = 400` in `postgresql.conf` or use the bundled `docker-compose.yml`. |
| `Docker is not answering; using the local development sandbox` | Docker daemon is stopped or terms haven't been accepted. Start Docker Desktop, or set `CADRE_SANDBOX=docker` to fail loudly instead of falling back. |
| `docker-credential-desktop: executable file not found` | Docker Desktop puts its credential helper alongside `docker`. Add `/Applications/Docker.app/Contents/Resources/bin` to `PATH` when pulling images manually (`cadre` adds it automatically for sandbox commands). |
| Merge queue refuses to merge | The repository's base branch checkout has uncommitted changes. `cadre` only fast-forwards a clean working tree. |
| Test databases left behind after a crash | Throwaway test databases (`cadre_t_<pid>_<rand>`) are automatically reaped by the next `cargo test` run once their owning PID is gone. |
