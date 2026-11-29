'use strict';

/* Sticky nav scrim on scroll */
const nav = document.getElementById('nav');
window.addEventListener('scroll', () => {
  nav.classList.toggle('scrolled', window.scrollY > 24);
}, { passive: true });

/* Subtle cycling institutional directive in hero */
const PROMPTS = [
  'Verify Q3 HBM gross margin from EDGAR 10-Q filings and evaluate Arcadia kill criteria.',
  'Run delta-gamma-vega stress pack on the AI power book and compute margin-call drawdown.',
  'Screen Halvorsen Devices across tickers and subsidiaries; quarantine tainted web reads.',
];
let pIdx = 0;
const pEl = document.getElementById('heroPrompt');
setInterval(() => {
  pIdx = (pIdx + 1) % PROMPTS.length;
  pEl.style.opacity = '0';
  setTimeout(() => {
    pEl.textContent = PROMPTS[pIdx];
    pEl.style.opacity = '1';
  }, 280);
}, 5200);

/* Control Room screenshot switcher */
const SHOTS = {
  overview: {
    route: '127.0.0.1:7878/#/overview',
    caption: 'Real-time spend vs. budget cap, reviewer precision, and emergency kill switch.',
  },
  board: {
    route: '127.0.0.1:7878/#/board',
    caption: 'Goal → Workstream → Subtask hierarchy with classification badges and nested spend.',
  },
  compliance: {
    route: '127.0.0.1:7878/#/compliance',
    caption: 'Restricted-entity list, approved outbox ledger, and monotonic clearance/taint matrix.',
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
    document.getElementById('shotCaption').textContent = SHOTS[k].caption;
  });
});

/* Mechanical Claim Verification Interactive Card */
const VCASES = {
  verified: {
    leftLabel: 'EDGAR 10-Q + Derived Claim',
    code: `"Data center revenue rose to <span class="q">$2,140 million</span> in Q3; cost of revenue was <span class="q">$684.8 million</span>."

metric:  dc_gross_margin
formula: (rev - cogs) / rev * 100
value:   68.0%`,
    checks: [
      { ok: true, title: 'Quote matched in stored source', detail: 'src_9f21 · $2.14B == $2,140M' },
      { ok: true, title: 'Formula recomputed in Rust', detail: '(2140 - 684.8) / 2140 = 68.00%' },
    ],
    ok: true,
    verdict: 'PASS · Dispatched to Opus Reviewer · SHA-256 #4192',
  },
  uncited: {
    leftLabel: 'Deliverable Scan · submit_for_review',
    code: `Data center revenue reached $2.14B (clm_a1) with gross margin of 68.0% (clm_a3).

Management guided HBM4 wafer starts up <span class="bad">42% YoY</span> next quarter.`,
    checks: [
      { ok: true, title: 'Verified claims valid (2/2)', detail: 'clm_a1 and clm_a3 verified' },
      { ok: false, title: 'Uncited figure detected', detail: 'uncited_numbers() flagged "42%"' },
    ],
    ok: false,
    verdict: 'BLOCKED · Returned to worker · 0 reviewer tokens spent',
  },
  restricted: {
    leftLabel: 'Gateway Intercept · post_external_message',
    code: `session: Worker 19ab · tainted=true
screen:  ["Halvorsen Devices", "HLVR", "Halvorsen Photonics"]

body: "Channel check summary on <span class="bad">HLVR</span>..."`,
    checks: [
      { ok: false, title: 'Restricted ticker matched', detail: 'screen.rs: HLVR → Halvorsen Devices' },
      { ok: false, title: 'Tainted egress lockout', detail: 'External send hard-denied in code' },
    ],
    ok: false,
    verdict: 'DENIED · Audited at RESTRICTED label · 0 egress',
  },
};

function renderVerif(key) {
  const c = VCASES[key];
  document.getElementById('verifBox').innerHTML = `
    <div>
      <div class="v-label">${c.leftLabel}</div>
      <div class="v-code">${c.code}</div>
    </div>
    <div>
      <div class="v-label">Rust Gateway Trace · 0 LLM Calls</div>
      <div class="v-checks">
        ${c.checks.map(ch => `
          <div class="v-item">
            <strong><span class="${ch.ok ? 'mark-ok' : 'mark-no'}">${ch.ok ? '✓' : '×'}</span>${ch.title}</strong>
            <span>${ch.detail}</span>
          </div>
        `).join('')}
        <div class="v-verdict ${c.ok ? '' : 'fail'}">${c.verdict}</div>
      </div>
    </div>
  `;
}

document.querySelectorAll('[data-vcase]').forEach(btn => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('[data-vcase]').forEach(b => b.classList.toggle('active', b === btn));
    renderVerif(btn.dataset.vcase);
  });
});
renderVerif('verified');

/* Architecture Explorer */
const LAYERS = {
  control: {
    k: '01 · Control Plane',
    title: 'Control Room, API & CLI',
    desc: 'One Rust binary serves the embedded Control Room UI, JSON API, Prometheus metrics, operator RBAC, morning change digest (cadre brief), eval runner, and load tester.',
    pts: [
      'Per-person SHA-256 tokens with viewer, analyst, pm, compliance, and admin roles',
      'Command Deck, Hierarchy Board, Research, Risk, Compliance, and Durable Step Replay views',
      'Instant project kill switch and audited budget/cap updates',
    ],
    files: ['crates/cadre/src/server.rs', 'crates/cadre/src/api.rs', 'crates/cadre/src/ops.rs', 'crates/cadre/src/ui.html'],
  },
  board: {
    k: '02 · Durable State',
    title: 'Task Board, World Model & Audit Chain',
    desc: 'Postgres holds every task, claim lease, nested budget, bitemporal metric, entity graph edge, thesis, forecast, and cryptographically sealed audit event.',
    pts: [
      'Atomic FOR UPDATE SKIP LOCKED claims with LISTEN/NOTIFY fast dispatch',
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
      'Structured context handoffs at ~150k tokens from spec + handoff note + memory',
      'Serialized rebase-and-test merge queue onto base branch for code tasks',
    ],
    files: ['crates/cadre-agent/src/orchestrator.rs', 'crates/cadre-agent/src/runtime.rs', 'crates/cadre-agent/src/verify.rs', 'crates/cadre-agent/src/delivery.rs'],
  },
  gateway: {
    k: '04 · Security Perimeter',
    title: 'Model, Tool & Sandbox Gateways',
    desc: 'Every model call, tool invocation, EDGAR fetch, MCP request, and sandboxed script passes through typed Rust gateways that enforce policy and micro-dollar metering.',
    pts: [
      'Anthropic Messages API, Amazon Bedrock, and Google Vertex AI behind ModelProvider',
      'Native SEC EDGAR filings + XBRL loader, sandboxed run_python, and stdio MCP client',
      'Strict URL/redirect SSRF defense, symlink write guards, Docker --network=none',
    ],
    files: ['crates/cadre-gateway/src/model/platforms.rs', 'crates/cadre-gateway/src/tools/edgar.rs', 'crates/cadre-gateway/src/tools/research.rs', 'crates/cadre-gateway/src/sandbox.rs'],
  },
  core: {
    k: '05 · Deterministic Core',
    title: 'Verification, Screening & Risk Core',
    desc: 'Pure, model-free Rust logic verifying quotes and formulas, screening restricted entities and MNPI, scoring forecasts, and computing portfolio stress packs.',
    pts: [
      'Scale- and unit-aware quote matcher plus deterministic formula expression evaluator',
      'Token-boundary restricted screener (tickers, CUSIP/ISIN, subsidiaries) and MNPI flags',
      'Leverage, ADV liquidity, margin-call drawdown, and delta-gamma-vega options scenarios',
    ],
    files: ['crates/cadre-core/src/evidence.rs', 'crates/cadre-core/src/formula.rs', 'crates/cadre-core/src/screen.rs', 'crates/cadre-core/src/risk.rs'],
  },
};

function renderLayer(key) {
  const l = LAYERS[key];
  document.getElementById('archPanel').innerHTML = `
    <div class="arch-panel-k">${l.k}</div>
    <h3>${l.title}</h3>
    <p>${l.desc}</p>
    <ul class="arch-pts">${l.pts.map(p => `<li><span>${p}</span></li>`).join('')}</ul>
    <div class="arch-links">
      ${l.files.map(f => `<a class="src-link" href="https://github.com/ncvedi/cadre/blob/main/${f}" target="_blank" rel="noopener">${f}</a>`).join('')}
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

/* Quickstart snippets */
const SNIPPETS = {
  local: {
    raw: `git clone https://github.com/ncvedi/cadre && cd cadre
docker compose up -d
cargo build --release

# Run end-to-end verified swarm with mock model (0 tokens)
./target/release/cadre demo

# Start Control Room and seed theses, supply graph, metrics, and a book
./target/release/cadre serve &
./examples/research-showcase.sh http://127.0.0.1:7878`,
    html: `<span class="c"># Start Postgres 16 and build the single Rust binary</span>
git clone https://github.com/ncvedi/cadre && cd cadre
docker compose up -d
cargo build --release

<span class="c"># Run end-to-end verified swarm with mock model (0 tokens)</span>
./target/release/cadre demo

<span class="c"># Start Control Room and seed theses, supply graph, metrics, and a book</span>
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
  document.getElementById('qsPre').innerHTML = SNIPPETS[k].html;
}
document.querySelectorAll('[data-term]').forEach(btn => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('[data-term]').forEach(b => b.classList.toggle('active', b === btn));
    renderTerm(btn.dataset.term);
  });
});
renderTerm('local');

document.getElementById('qsCopy').addEventListener('click', async e => {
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
    btn.textContent = 'Copied';
    btn.classList.add('copied');
    clearTimeout(btn._t);
    btn._t = setTimeout(() => { btn.textContent = 'Copy'; btn.classList.remove('copied'); }, 1800);
  }
});
