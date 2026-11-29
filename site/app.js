'use strict';

/* 1. Control Room Plate Switcher */
const SHOTS = {
  overview: {
    route: '127.0.0.1:7878/#/overview',
    caption: '<strong>Plate 01 — Command Deck:</strong> Live spend vs. budget cap, reviewer spot-check precision, prompt-cache hit rate, and emergency kill switch.',
  },
  research: {
    route: '127.0.0.1:7878/#/research',
    caption: '<strong>Plate 02 — Research &amp; Claims:</strong> Investment theses with live metric kill criteria, mechanically verified claims, and forecast calibration.',
  },
  risk: {
    route: '127.0.0.1:7878/#/risk',
    caption: '<strong>Plate 03 — Portfolio Risk:</strong> Gross/net leverage, correlated fall to margin call, limit breaches, AI-infrastructure stress scenarios, and ADV liquidity.',
  },
  board: {
    route: '127.0.0.1:7878/#/board',
    caption: '<strong>Plate 04 — Hierarchy Board:</strong> Goal → Workstream → Subtask decomposition with classification labels and atomic nested spend rollups.',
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
    leftK: 'EDGAR 10-Q + Derived Claim',
    leftMeta: 'Worker 43f2 · CONFIDENTIAL',
    code: `<span class="dim">// Stored source src_9f21 (10-Q excerpt)</span>
"Data center revenue rose to <span class="q">$2,140 million</span> in Q3; cost of revenue was <span class="q">$684.8 million</span>."

<span class="dim">// Derived claim registered via record_claim</span>
metric:  dc_gross_margin
formula: (rev - cogs) / rev * 100
inputs:  { rev: clm_a1, cogs: clm_a2 }
value:   68.0%`,
    checks: [
      { ok: true, title: 'Quote substring located in stored source', detail: 'src_9f21 bytes 1482..1568 · whitespace-normalized exact match' },
      { ok: true, title: 'Unit & scale normalization matched', detail: '$2.14B == $2,140 million (Δ = 0.00% ≤ 0.5% tolerance)' },
      { ok: true, title: 'Derived formula recomputed in Rust', detail: '(2140.0 - 684.8) / 2140.0 * 100 = 68.00% == 68.0%' },
    ],
    ok: true,
    verdict: 'PASS · Dispatched to Opus Reviewer · SHA-256 event #4192 sealed',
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
  restricted: {
    leftK: 'Gateway Intercept · post_external_message',
    leftMeta: 'Worker 19ab · TAINTED',
    code: `<span class="dim">// Session read untrusted web page (agent.tainted = true)</span>
<span class="dim">// Restricted entity expanded: Halvorsen Devices → HLVR, Halvorsen Photonics</span>

tool:        post_external_message
destination: pm-digest@firm.example
body:        "Channel check summary on <span class="bad">HLVR</span> from <span class="bad">Halvorsen Photonics</span>..."`,
    checks: [
      { ok: false, title: 'Restricted ticker & subsidiary matched', detail: 'screen.rs matched "HLVR" + "Halvorsen Photonics" → Halvorsen Devices' },
      { ok: false, title: 'Quarantined-reader taint egress lockout', detail: 'agent.tainted == true → external sends denied even for approval' },
      { ok: true, title: 'Compliance alert sealed at RESTRICTED', detail: 'restricted_blocked appended to SHA-256 hash chain' },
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
    title: 'Control Room, HTTP API & CLI',
    desc: 'A single Rust binary serves the zero-build Control Room UI, JSON API, Prometheus /metrics, operator RBAC, morning change digest (cadre brief), eval runner, and multi-thousand-agent load tester.',
    pts: [
      'Per-person SHA-256 bearer tokens with viewer, analyst, pm, compliance, and admin roles',
      'Command Deck, Hierarchy Board, Research, Risk, Compliance, and Durable Step Replay views',
      'Instant emergency kill switch and audited budget/cap limit adjustments',
    ],
    files: ['crates/cadre/src/server.rs', 'crates/cadre/src/api.rs', 'crates/cadre/src/ops.rs', 'crates/cadre/src/ui.html'],
  },
  board: {
    k: '02 · Durable State',
    title: 'Task Board, World Model & Audit Chain',
    desc: 'Postgres holds every task, claim lease, recursive nested budget, bitemporal metric, entity graph edge, thesis, forecast, and cryptographically sealed audit record.',
    pts: [
      'Atomic FOR UPDATE SKIP LOCKED batched claims with LISTEN/NOTIFY instant dispatch',
      'Cross-process project agent caps enforced transactionally in SQL',
      'Append-only events trigger, SHA-256 hash chain, and local WORM export sink',
    ],
    files: ['crates/cadre-store/src/board.rs', 'crates/cadre-store/src/research.rs', 'crates/cadre-store/src/coverage.rs', 'crates/cadre-store/src/institutional.rs'],
  },
  runtime: {
    k: '03 · Execution Engine',
    title: 'Orchestrator & Durable Agent Loop',
    desc: 'Deterministic Rust schedules agents inside caps, reaps expired leases, runs pre-review test suites, serializes git merges, evaluates kill criteria, and delivers approved webhooks.',
    pts: [
      'Every model turn and tool result checkpoints before advancing for idempotent crash replay',
      'Clean context handoffs at ~150k tokens from structured summary + spec + memory',
      'Serialized rebase-and-test merge queue onto base branch for code tasks',
    ],
    files: ['crates/cadre-agent/src/orchestrator.rs', 'crates/cadre-agent/src/runtime.rs', 'crates/cadre-agent/src/verify.rs', 'crates/cadre-agent/src/delivery.rs'],
  },
  gateway: {
    k: '04 · Security Perimeter',
    title: 'Model, Tool & Sandbox Gateways',
    desc: 'Every model call, tool invocation, EDGAR fetch, MCP request, and sandboxed script traverses typed Rust gateways enforcing policy and exact token metering.',
    pts: [
      'Anthropic Messages API, Amazon Bedrock, and Google Vertex AI behind ModelProvider',
      'Native SEC EDGAR filings + XBRL loader, sandboxed run_python, and stdio MCP client',
      'Strict URL/redirect SSRF defense, symlink write guards, Docker --network=none',
    ],
    files: ['crates/cadre-gateway/src/model/platforms.rs', 'crates/cadre-gateway/src/tools/edgar.rs', 'crates/cadre-gateway/src/tools/research.rs', 'crates/cadre-gateway/src/sandbox.rs'],
  },
  core: {
    k: '05 · Pure Domain Core',
    title: 'Verification, Screening & Risk Core',
    desc: 'Model-free Rust algorithms verifying quotes and formulas, screening restricted entities and MNPI language, scoring forecasts, and computing portfolio stress packs.',
    pts: [
      'Scale- and unit-aware quote matcher plus deterministic formula expression evaluator',
      'Token-boundary restricted screener (tickers, CUSIP/ISIN, subsidiaries) and MNPI flags',
      'Leverage, ADV exit liquidity, margin-call drawdown, and delta-gamma-vega scenarios',
    ],
    files: ['crates/cadre-core/src/evidence.rs', 'crates/cadre-core/src/formula.rs', 'crates/cadre-core/src/screen.rs', 'crates/cadre-core/src/risk.rs'],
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
docker compose up -d
cargo build --release

# Run end-to-end verified swarm with mock model (0 tokens)
./target/release/cadre demo

# Launch Control Room and seed theses, supply graph, metrics, and a book
./target/release/cadre serve &
./examples/research-showcase.sh http://127.0.0.1:7878`,
    html: `<span class="c"># 1. Start Postgres 16 and build the single Rust binary</span>
git clone https://github.com/ncvedi/cadre && cd cadre
docker compose up -d
cargo build --release

<span class="c"># 2. Run an end-to-end verified swarm with the mock model (0 tokens)</span>
./target/release/cadre demo

<span class="c"># 3. Launch Control Room and seed theses, supply graph, metrics, and a book</span>
./target/release/cadre serve &amp;
./examples/research-showcase.sh <span class="s">http://127.0.0.1:7878</span>`,
  },
  claude: {
    raw: `# Direct Anthropic Messages API
export ANTHROPIC_API_KEY="sk-ant-..."
./target/release/cadre demo --real

# Or Amazon Bedrock / Google Vertex AI for strict VPC data residency
export CADRE_MODEL=bedrock
export AWS_REGION=us-east-1
export AWS_BEARER_TOKEN_BEDROCK="..."
export CADRE_BEDROCK_MODELS='{"claude-sonnet-5-5":"us.anthropic.claude-sonnet-5-5-v1:0"}'
./target/release/cadre serve`,
    html: `<span class="c"># Direct Anthropic Messages API</span>
export ANTHROPIC_API_KEY=<span class="s">"sk-ant-..."</span>
./target/release/cadre demo --real

<span class="c"># Or Amazon Bedrock / Google Vertex AI for strict VPC data residency</span>
export CADRE_MODEL=<span class="s">bedrock</span>
export AWS_REGION=<span class="s">us-east-1</span>
export AWS_BEARER_TOKEN_BEDROCK=<span class="s">"..."</span>
export CADRE_BEDROCK_MODELS=<span class="s">'{"claude-sonnet-5-5":"us.anthropic.claude-sonnet-5-5-v1:0"}'</span>
./target/release/cadre serve`,
  },
  k8s: {
    raw: `# Deploy hardened pods with default-deny NetworkPolicy & Prometheus /metrics
kubectl apply -f deploy/k8s/namespace.yaml
kubectl apply -f deploy/k8s/config.yaml
kubectl apply -f deploy/k8s/networkpolicy.yaml
kubectl apply -f deploy/k8s/deployment.yaml

# Provision per-person RBAC token & verify SHA-256 WORM audit chain
cadre operator add --name m.wang --role pm --clearance restricted
cadre audit verify`,
    html: `<span class="c"># Deploy hardened pods with default-deny NetworkPolicy &amp; Prometheus /metrics</span>
kubectl apply -f deploy/k8s/namespace.yaml
kubectl apply -f deploy/k8s/config.yaml
kubectl apply -f deploy/k8s/networkpolicy.yaml
kubectl apply -f deploy/k8s/deployment.yaml

<span class="c"># Provision per-person RBAC token &amp; verify SHA-256 WORM audit chain</span>
cadre operator add --name m.wang --role pm --clearance restricted
cadre audit verify`,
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
