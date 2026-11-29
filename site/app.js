'use strict';

/* 1. Control Room Plate Switcher */
const SHOTS = {
  matrix: {
    route: '127.0.0.1:7878/#/matrix',
    caption: '<strong>Plate 01 — Research Matrix &amp; Citation Reader:</strong> Parallel cross-filing extraction where every filled cell is a verified claim opening the source scrolled to its exact highlighted table cell.',
  },
  documents: {
    route: '127.0.0.1:7878/#/documents',
    caption: '<strong>Plate 02 — Documents &amp; Redlines:</strong> Hybrid pgvector + full-text Reciprocal Rank Fusion search, downloadable formula-verified Excel models, and deterministic 10-Q/10-K materiality redlines.',
  },
  risk: {
    route: '127.0.0.1:7878/#/risk',
    caption: '<strong>Plate 03 — Factor &amp; What-If Risk:</strong> Live sizing ticket recomputing leverage, margin, and 13D/13G flags as you type; Ledoit-Wolf VaR/CVaR; Reg-T vs. portfolio margin; and prime-broker reconciliation.',
  },
  overview: {
    route: '127.0.0.1:7878/#/overview',
    caption: '<strong>Plate 04 — Command Deck:</strong> Live spend vs. budget cap, reviewer spot-check precision, prompt-cache hit rate, throughput charts, and emergency kill switch.',
  },
  research: {
    route: '127.0.0.1:7878/#/research',
    caption: '<strong>Plate 05 — Theses &amp; Claims:</strong> Investment theses with live kill criteria, one-click IC memo exports (.docx/.pptx/HTML/MD), verified claims, and forecast calibration.',
  },
};

document.querySelectorAll('[data-shot]').forEach(btn => {
  btn.addEventListener('click', () => {
    const k = btn.dataset.shot;
    document.querySelectorAll('[data-shot]').forEach(b => {
      b.classList.toggle('active', b === btn);
      b.setAttribute('aria-selected', b === btn ? 'true' : 'false');
    });
    document.querySelectorAll('[data-shot-img]').forEach(img => {
      img.classList.toggle('active', img.dataset.shotImg === k);
    });
    document.getElementById('shotRoute').textContent = SHOTS[k].route;
    document.getElementById('shotCaption').innerHTML = SHOTS[k].caption;
  });
});

/* 2. Mechanical Verification Gate Simulator */
const VCASES = {
  verified: {
    leftK: 'Layout-Parsed 10-Q + Derived Claim',
    leftMeta: 'Worker 43f2 · CONFIDENTIAL',
    code: `<span class="dim">// Stored source src_9f21 (page 1 · table 1, row 1, col 1)</span>
"Data center revenue | <span class="q">$2,140 million</span>"
"Cost of revenue     | <span class="q">$684.8 million</span>"

<span class="dim">// Derived claim registered via record_claim</span>
metric:  dc_gross_margin
formula: (rev - cogs) / rev * 100
inputs:  { rev: clm_a1, cogs: clm_a2 }
value:   68.0%`,
    checks: [
      { ok: true, title: 'Quote & table cell located in stored source', detail: 'src_9f21 · page 1, table 1, row 1, column 1 · span exact match' },
      { ok: true, title: 'Unit & scale normalization matched', detail: '$2.14B == $2,140 million (Δ = 0.00% ≤ 0.5% tolerance)' },
      { ok: true, title: 'Derived formula recomputed in Rust', detail: '(2140.0 - 684.8) / 2140.0 * 100 = 68.00% == 68.0%' },
    ],
    ok: true,
    verdict: 'PASS · Cell bound in Matrix · Dispatched to Opus Reviewer · SHA-256 #4192 sealed',
  },
  uncited: {
    leftK: 'submit_for_review · Deliverable Scan',
    leftMeta: 'Worker 8c10 · CONFIDENTIAL',
    code: `<span class="dim">// Deliverable markdown submitted by worker</span>
# Arcadia Semiconductor — Q3 Flash Note

Data center revenue reached <span class="q">$2.14B</span> (clm_a1) with gross margin of <span class="q">68.0%</span> (clm_a3).
Management guided HBM4 wafer starts up <span class="bad">42% YoY</span> next quarter.

<span class="dim">// Citation gate scans every prose figure before review</span>`,
    checks: [
      { ok: true, title: 'Verified claims checked (2/2)', detail: 'clm_a1 ($2.14B) and clm_a3 (68.0%) valid' },
      { ok: false, title: 'Uncited figure detected in prose', detail: 'evidence::uncited_numbers() flagged "42%" — no claim_id' },
      { ok: false, title: 'Blocked before reviewer dispatch', detail: '0 Opus tokens spent; returned to worker to cite or retract' },
    ],
    ok: false,
    verdict: 'REJECTED (citation_gate) · Offending token "42%" returned to worker',
  },
  excel: {
    leftK: 'build_workbook · Formula & Provenance Gate',
    leftMeta: 'Worker 6e14 · CONFIDENTIAL',
    code: `<span class="dim">// Workbook spec submitted for .xlsx generation</span>
sheet:   Model
cells:
  B1: { claim: "clm_a1" }                 <span class="dim">// $2,140M verified</span>
  B2: { claim: "clm_a2" }                 <span class="dim">// $340M verified</span>
  B3: <span class="bad">0.1589</span>                              <span class="dim">// hardcoded output!</span>
  B4: { value: 0.21, input: true, note: "US statutory tax" }
outputs: ["Model!B3"]`,
    checks: [
      { ok: true, title: 'Claim-bound inputs & declared assumptions valid', detail: 'B1 (clm_a1), B2 (clm_a2), B4 (declared input) verified' },
      { ok: false, title: 'Hardcoded output cell rejected', detail: 'sheet.rs: output Model!B3 must be a live formula (e.g. =B2/B1)' },
      { ok: false, title: '.xlsx artifact withheld until formula-verified', detail: 'Rust recalc & Provenance sheet only emit on 0 formula/cycle errors' },
    ],
    ok: false,
    verdict: 'REJECTED (sheet_gate) · Replace Model!B3 with live formula =B2/B1',
  },
  restricted: {
    leftK: 'Gateway Intercept · post_external_message',
    leftMeta: 'Worker 19ab · TAINTED · OPA',
    code: `<span class="dim">// Session read untrusted web page (agent.tainted = true)</span>
<span class="dim">// Restricted entity expanded: Halvorsen Devices → HLVR, Halvorsen Photonics</span>
<span class="dim">// External policy hook: CADRE_POLICY=opa (fail-closed)</span>

tool:        post_external_message
destination: pm-digest@firm.example
body:        "Channel check summary on <span class="bad">HLVR</span> from <span class="bad">Halvorsen Photonics</span>..."`,
    checks: [
      { ok: false, title: 'Restricted ticker & subsidiary matched', detail: 'screen.rs matched "HLVR" + "Halvorsen Photonics" → Halvorsen Devices' },
      { ok: false, title: 'Quarantined-reader taint egress lockout', detail: 'agent.tainted == true → external sends denied even for approval' },
      { ok: true, title: 'OPA policy + WORM audit sealed at RESTRICTED', detail: 'policy_v14 logged · event queued for S3 Object Lock export' },
    ],
    ok: false,
    verdict: 'DENIED_RESTRICTED + DENIED_TAINTED · Zero egress · Compliance alerted',
  },
};

function renderGate(k) {
  const c = VCASES[k];
  document.getElementById('gateBody').innerHTML = `
    <div class="gate-pane">
      <div class="gk"><span>${c.leftK}</span><span>${c.leftMeta}</span></div>
      <div class="gcode">${c.code}</div>
    </div>
    <div class="gate-pane">
      <div class="gk"><span>Deterministic Rust Gateway Trace</span><span>0 LLM Calls</span></div>
      <div class="glist">
        ${c.checks.map(ch => `
          <div class="gitem">
            <strong><span class="${ch.ok ? 'mok' : 'mno'}">${ch.ok ? '✓' : '×'}</span>${ch.title}</strong>
            <span>${ch.detail}</span>
          </div>
        `).join('')}
      </div>
      <div class="gverdict ${c.ok ? '' : 'fail'}">${c.verdict}</div>
    </div>
  `;
}

document.querySelectorAll('[data-vcase]').forEach(btn => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('[data-vcase]').forEach(b => b.classList.toggle('active', b === btn));
    renderGate(btn.dataset.vcase);
  });
});
renderGate('verified');

/* 3. Architecture Explorer */
const LAYERS = {
  control: {
    k: '01 · Control Plane',
    title: 'Control Room, HTTP API, OIDC SSO & CLI',
    desc: 'A single Rust binary serves the zero-build Control Room UI (Matrix, Citation Reader, Documents, What-If/Factor Risk), JSON API, OIDC PKCE/JWKS SSO with 15-minute JWTs, Prometheus /metrics, and full CLI subcommands.',
    pts: [
      'OIDC SSO (Okta, Entra, Google, Auth0, Keycloak) + per-person SHA-256 RBAC tokens',
      'Research Matrix, side-by-side Citation Reader, hybrid search, redlines, and live What-If sizing',
      'CLI subcommands for docs, live pollers/ensembles/backtests, deliverables, pods, and WORM export',
    ],
    files: ['crates/cadre/src/server.rs', 'crates/cadre/src/sso.rs', 'crates/cadre/src/api_docs.rs', 'crates/cadre/src/api_deliver.rs', 'crates/cadre/src/ui.html'],
  },
  board: {
    k: '02 · Durable State',
    title: 'Task Board, pgvector, RLS Pods & WORM',
    desc: 'Postgres (10 migrations) holds every task, lease, nested budget, bitemporal metric, layout segment, pgvector HNSW embedding, research matrix, redline, ensemble, artifact, and sealed audit chain.',
    pts: [
      'Atomic FOR UPDATE SKIP LOCKED batched claims with LISTEN/NOTIFY instant dispatch',
      'Multi-pod isolation enforced directly by Postgres Row-Level Security (CADRE_POD)',
      'Append-only events trigger, SHA-256 hash chain, and WORM export watermarks',
    ],
    files: ['crates/cadre-store/src/board.rs', 'crates/cadre-store/src/documents.rs', 'crates/cadre-store/src/live.rs', 'crates/cadre-store/src/pods.rs', 'crates/cadre-store/src/worm.rs'],
  },
  runtime: {
    k: '03 · Execution Engine',
    title: 'Orchestrator, Pollers, Backtests & PR Queue',
    desc: 'Deterministic Rust schedules agents across 5 built-in roles (manager, worker, reviewer, judge, red_team), runs live EDGAR/price/PB pollers, batch sweeps, walk-forward backtests, multi-channel delivery, and GitHub/GitLab PR loops.',
    pts: [
      'Durable step replay and clean ~150k-token context handoffs from summary + spec + memory',
      'EDGAR/price/PB pollers, half-price Message Batches sweeps, and point-in-time backtests',
      'Slack Approve/Reject cards, SMTP, Linear, Jira, FIX 4.4 drops, and GitHub/GitLab PR merge queue',
    ],
    files: ['crates/cadre-agent/src/orchestrator.rs', 'crates/cadre-agent/src/pollers.rs', 'crates/cadre-agent/src/backtest.rs', 'crates/cadre-agent/src/codehost.rs', 'crates/cadre-agent/src/worm.rs'],
  },
  gateway: {
    k: '04 · Security Perimeter',
    title: 'Models, PDF/Office, Policy Engine & Sandboxes',
    desc: 'Every model call, batch job, document ingest, workbook/memo export, MCP server, policy decision, and sandboxed script traverses typed Rust gateways enforcing policy and exact token metering.',
    pts: [
      'Anthropic Messages & Batches, Amazon Bedrock, and Google Vertex AI behind ModelProvider',
      'Layout-preserving PDF/HTML/transcript parser + .xlsx/.docx/.pptx/Typst generators',
      'Fail-closed OPA/Cedar/local-rules hook + warm Docker sandbox pool with gVisor/Kata runtimes',
    ],
    files: ['crates/cadre-gateway/src/pdf.rs', 'crates/cadre-gateway/src/office.rs', 'crates/cadre-gateway/src/policy.rs', 'crates/cadre-gateway/src/sandbox.rs', 'crates/cadre-gateway/src/model/batch.rs'],
  },
  core: {
    k: '05 · Pure Domain Core',
    title: 'Evidence, Redlines, Excel Engine & Factor Risk',
    desc: 'Model-free Rust engines verifying quotes and formulas, diffing 10-Q/10-K filings, recalculating spreadsheets, comparing ensembles, screening restricted entities, and computing shrunk-covariance factor/margin risk.',
    pts: [
      'Cell/speaker-attributed quote matcher, deterministic 10-Q/10-K redliner, and synonym embedder',
      'Rust Excel recalculation engine rejecting hardcoded outputs + ensemble disagreement comparator',
      'Ledoit-Wolf covariance VaR/CVaR, Reg-T vs. portfolio margin, options stress, and 13D/13G checks',
    ],
    files: ['crates/cadre-core/src/evidence.rs', 'crates/cadre-core/src/redline.rs', 'crates/cadre-core/src/sheet.rs', 'crates/cadre-core/src/factor.rs', 'crates/cadre-core/src/margin.rs'],
  },
};

function renderLayer(k) {
  const l = LAYERS[k];
  document.getElementById('archCard').innerHTML = `
    <div class="arch-k">${l.k}</div>
    <h3>${l.title}</h3>
    <p>${l.desc}</p>
    <ul class="arch-ul">${l.pts.map(p => `<li><span>${p}</span></li>`).join('')}</ul>
    <div class="arch-files">
      ${l.files.map(f => `<a class="fchip" href="https://github.com/ncvedi/cadre/blob/main/${f}" target="_blank" rel="noopener">${f}</a>`).join('')}
    </div>
  `;
}

document.querySelectorAll('[data-layer]').forEach(btn => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('[data-layer]').forEach(b => b.classList.toggle('active', b === btn));
    renderLayer(btn.dataset.layer);
  });
});
renderLayer('control');

/* 4. Quickstart Snippets */
const SNIPPETS = {
  local: {
    raw: `git clone https://github.com/ncvedi/cadre && cd cadre
docker compose up -d          # Postgres 16 + pgvector
cargo build --release

# Run an end-to-end verified swarm with the mock model (0 tokens)
./target/release/cadre demo

# Launch Control Room, seed research desk, and create a Research Matrix
./target/release/cadre serve &
./examples/research-showcase.sh http://127.0.0.1:7878
./target/release/cadre docs matrix-create <project-id> examples/matrix-spec.json --run`,
    html: `<span class="c"># 1. Start Postgres 16 + pgvector and build the single Rust binary</span>
git clone https://github.com/ncvedi/cadre && cd cadre
docker compose up -d
cargo build --release

<span class="c"># 2. Run an end-to-end verified swarm with the mock model (0 tokens)</span>
./target/release/cadre demo

<span class="c"># 3. Launch Control Room, seed research desk, and run a Research Matrix</span>
./target/release/cadre serve &amp;
./examples/research-showcase.sh <span class="s">http://127.0.0.1:7878</span>
./target/release/cadre docs matrix-create &lt;project-id&gt; examples/matrix-spec.json --run`,
  },
  claude: {
    raw: `# Direct Anthropic Messages + half-price Message Batches sweeps
export ANTHROPIC_API_KEY="sk-ant-..."
./target/release/cadre demo --real
./target/release/cadre live ensemble <project-id> "Q3 Capex" "Verify capex" --model claude-opus-5-5 --model claude-sonnet-5-5

# Or Amazon Bedrock / Google Vertex AI for strict VPC data residency
export CADRE_MODEL=bedrock
export AWS_REGION=us-east-1
export AWS_BEARER_TOKEN_BEDROCK="..."
export CADRE_BEDROCK_MODELS='{"claude-sonnet-5-5":"us.anthropic.claude-sonnet-5-5-v1:0"}'
./target/release/cadre serve`,
    html: `<span class="c"># Direct Anthropic Messages + Best-of-N Ensembles</span>
export ANTHROPIC_API_KEY=<span class="s">"sk-ant-..."</span>
./target/release/cadre demo --real
./target/release/cadre live ensemble &lt;project-id&gt; <span class="s">"Q3 Capex"</span> <span class="s">"Verify capex"</span> --model claude-opus-5-5 --model claude-sonnet-5-5

<span class="c"># Or Amazon Bedrock / Google Vertex AI for strict VPC data residency</span>
export CADRE_MODEL=<span class="s">bedrock</span>
export AWS_REGION=<span class="s">us-east-1</span>
export AWS_BEARER_TOKEN_BEDROCK=<span class="s">"..."</span>
export CADRE_BEDROCK_MODELS=<span class="s">'{"claude-sonnet-5-5":"us.anthropic.claude-sonnet-5-5-v1:0"}'</span>
./target/release/cadre serve`,
  },
  k8s: {
    raw: `# Isolate investment pods with Postgres RLS + warm gVisor sandbox pool
cadre pod create alpha --max-agents 20
cadre pod assign <project-id> alpha

# Enable OIDC SSO, fail-closed OPA policy hook & S3 Object Lock WORM archive
export CADRE_POD=alpha CADRE_DB_ROLE=cadre_app
export CADRE_SANDBOX=docker-pool CADRE_SANDBOX_RUNTIME=runsc
export CADRE_POLICY=opa CADRE_OPA_URL=https://opa.internal/v1/data/cadre/allow
export CADRE_WORM=s3 CADRE_WORM_BUCKET=firm-sec-204-2-worm CADRE_TSA_URL=https://tsa.example
cadre worm export && cadre audit verify`,
    html: `<span class="c"># Isolate investment pods with Postgres RLS + warm gVisor sandbox pool</span>
cadre pod create alpha --max-agents 20
cadre pod assign &lt;project-id&gt; alpha

<span class="c"># Enable OIDC SSO, fail-closed OPA policy hook &amp; S3 Object Lock WORM archive</span>
export CADRE_POD=<span class="s">alpha</span> CADRE_DB_ROLE=<span class="s">cadre_app</span>
export CADRE_SANDBOX=<span class="s">docker-pool</span> CADRE_SANDBOX_RUNTIME=<span class="s">runsc</span>
export CADRE_POLICY=<span class="s">opa</span> CADRE_OPA_URL=<span class="s">https://opa.internal/v1/data/cadre/allow</span>
export CADRE_WORM=<span class="s">s3</span> CADRE_WORM_BUCKET=<span class="s">firm-sec-204-2-worm</span> CADRE_TSA_URL=<span class="s">https://tsa.example</span>
cadre worm export &amp;&amp; cadre audit verify`,
  },
};

let activeTerm = 'local';
function renderTerm(k) {
  activeTerm = k;
  document.getElementById('tpre').innerHTML = SNIPPETS[k].html;
}
document.querySelectorAll('[data-term]').forEach(btn => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('[data-term]').forEach(b => b.classList.toggle('active', b === btn));
    renderTerm(btn.dataset.term);
  });
});
renderTerm('local');

document.getElementById('tcopy').addEventListener('click', async e => {
  const btn = e.currentTarget;
  const text = SNIPPETS[activeTerm].raw;
  let ok = false;
  try { await navigator.clipboard.writeText(text); ok = true; }
  catch (_) {
    try {
      const ta = document.createElement('textarea');
      ta.value = text; ta.style.position = 'fixed'; ta.style.opacity = '0';
      document.body.appendChild(ta); ta.select(); ok = document.execCommand('copy'); ta.remove();
    } catch (_) {}
  }
  if (ok) {
    btn.textContent = 'Copied ✓';
    btn.classList.add('copied');
    clearTimeout(btn._t);
    btn._t = setTimeout(() => { btn.textContent = 'Copy'; btn.classList.remove('copied'); }, 1800);
  }
});
