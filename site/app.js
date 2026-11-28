'use strict';

/* 1. Control Room Screenshot Switcher */
const SHOTS = {
  overview: {
    url: '127.0.0.1:7878/#/overview',
    caption: '<strong>Command Deck:</strong> Live spend vs. cap, reviewer precision, prompt-cache hit rate, emergency kill switch, and pending human decisions.',
  },
  board: {
    url: '127.0.0.1:7878/#/board',
    caption: '<strong>Hierarchy Board:</strong> Switch between Kanban and Goal → Workstream → Subtask tree table with classification badges and nested spend rollups.',
  },
  compliance: {
    url: '127.0.0.1:7878/#/compliance',
    caption: '<strong>Information Barriers:</strong> Live restricted-entity list, approved external outbox ledger, monotonic clearance/taint posture, and spawn governance.',
  },
};

document.querySelectorAll('[data-shot]').forEach(btn => {
  btn.addEventListener('click', () => {
    const key = btn.dataset.shot;
    document.querySelectorAll('[data-shot]').forEach(b => {
      b.classList.toggle('active', b === btn);
      b.setAttribute('aria-selected', b === btn ? 'true' : 'false');
    });
    document.querySelectorAll('[data-shot-img]').forEach(img => {
      img.classList.toggle('active', img.dataset.shotImg === key);
    });
    document.getElementById('shotUrl').textContent = SHOTS[key].url;
    document.getElementById('shotCaption').innerHTML = SHOTS[key].caption;
  });
});

/* 2. Interactive Verification Gate Simulator */
const VCASES = {
  verified: {
    leftTitle: 'record_claim + submit_for_review',
    leftMeta: 'Worker 43f2 · CONFIDENTIAL',
    leftCode: `<span class="hl-dim">// Stored EDGAR 10-Q source (src_9f21)</span>
"Data center revenue rose to <span class="hl-quote">$2,140 million</span> in Q3, with cost of revenue of <span class="hl-quote">$684.8 million</span>."

<span class="hl-dim">// Derived claim submitted by worker</span>
{
  <span class="hl-key">"metric"</span>: "dc_gross_margin",
  <span class="hl-key">"value"</span>: 68.0,
  <span class="hl-key">"unit"</span>: "%",
  <span class="hl-key">"formula"</span>: "(rev - cogs) / rev * 100",
  <span class="hl-key">"inputs"</span>: { <span class="hl-key">"rev"</span>: "clm_a1", <span class="hl-key">"cogs"</span>: "clm_a2" }
}`,
    checks: [
      { ok: true, title: 'Quote substring located in stored source', detail: 'src_9f21 bytes 1482..1568 · exact match after whitespace normalization' },
      { ok: true, title: 'Unit & scale normalization matched', detail: '$2.14B == $2,140 million (Δ = 0.00% ≤ 0.5% rounding tol)' },
      { ok: true, title: 'Derived formula recomputed in Rust', detail: '(2140.0 - 684.8) / 2140.0 * 100 = 68.00% == 68.0%' },
      { ok: true, title: 'Zero uncited figures in deliverable', detail: '3 / 3 numeric figures backed by verified claim IDs' },
    ],
    verdictOk: true,
    verdictText: 'ACCEPTED → Dispatched to Opus Reviewer · SHA-256 event #4192 sealed',
  },
  uncited: {
    leftTitle: 'submit_for_review (uncited figure)',
    leftMeta: 'Worker 8c10 · CONFIDENTIAL',
    leftCode: `<span class="hl-dim">// Deliverable markdown written by worker</span>
# Arcadia Semiconductor — Q3 Flash Note

Data center revenue reached <span class="hl-ok">$2.14B</span> (clm_a1) with gross margin of <span class="hl-ok">68.0%</span> (clm_a3).
Management guided HBM4 wafer starts up <span class="hl-err">42% YoY</span> next quarter.

<span class="hl-dim">// Gate scans every numeric figure in prose before review</span>`,
    checks: [
      { ok: true, title: 'Verified claims checked (2/2)', detail: 'clm_a1 ($2.14B) and clm_a3 (68.0%) valid' },
      { ok: false, title: 'Uncited figure detected in deliverable', detail: 'evidence::uncited_numbers() flagged "42%" — no matching claim_id' },
      { ok: false, title: 'Submission rejected before reviewer dispatch', detail: '0 Opus reviewer tokens wasted; worker forced to cite or retract' },
    ],
    verdictOk: false,
    verdictText: 'REJECTED (citation_gate) → Returned to worker with exact offending token "42%"',
  },
  restricted: {
    leftTitle: 'Gateway Intercept · post_external_message',
    leftMeta: 'Worker 19ab · TAINTED · RESTRICTED',
    leftCode: `<span class="hl-dim">// Session previously read untrusted web page (agent.tainted = true)</span>
<span class="hl-dim">// Restricted list: ["Halvorsen Devices", ticker "HLVR", sub "Halvorsen Photonics"]</span>

{
  <span class="hl-key">"tool"</span>: "post_external_message",
  <span class="hl-key">"destination"</span>: "pm-digest@firm.example",
  <span class="hl-key">"body"</span>: "Summary of <span class="hl-err">HLVR</span> channel checks from Halvorsen Photonics..."
}`,
    checks: [
      { ok: false, title: 'Restricted-entity screen matched ticker & subsidiary', detail: 'screen.rs matched "HLVR" and "Halvorsen Photonics" → Halvorsen Devices' },
      { ok: false, title: 'Quarantined-reader taint egress lockout', detail: 'agent.tainted == true → external tools hard-denied (cannot queue for approval)' },
      { ok: true, title: 'Compliance alert audited at RESTRICTED label', detail: 'restricted_blocked event appended + hash-chained in Postgres' },
    ],
    verdictOk: false,
    verdictText: 'DENIED_RESTRICTED + DENIED_TAINTED → Zero egress · Compliance notified',
  },
};

function renderVerif(key) {
  const c = VCASES[key];
  document.getElementById('verifBody').innerHTML = `
    <div class="verif-pane">
      <div class="pane-k"><span>${c.leftTitle}</span><span>${c.leftMeta}</span></div>
      <div class="code-card">${c.leftCode}</div>
    </div>
    <div class="verif-pane">
      <div class="pane-k"><span>Deterministic Rust Gateway Trace</span><span>0 LLM calls</span></div>
      <div class="check-list">
        ${c.checks.map(ch => `
          <div class="check-row ${ch.ok ? 'pass' : 'fail'}">
            <div class="check-ic">${ch.ok ? '✓' : '×'}</div>
            <div><b>${ch.title}</b><span>${ch.detail}</span></div>
          </div>
        `).join('')}
      </div>
      <div class="verdict-box ${c.verdictOk ? 'pass' : 'fail'}">
        <span>${c.verdictText}</span>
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

/* 3. Interactive Architecture Explorer */
const LAYERS = {
  control: {
    eyebrow: 'Layer 01 · Control Plane',
    title: 'Control Room UI, HTTP API & CLI',
    desc: 'A single Rust binary serves the zero-build Control Room UI, JSON API, Prometheus /metrics, operator RBAC, morning change digest (cadre brief), eval runner, and multi-thousand-agent load tester.',
    bullets: [
      'Per-person SHA-256 bearer tokens with roles (viewer, analyst, pm, compliance, admin) and clearance ceilings',
      'Live Command Deck, Kanban/Tree Board, Compliance & Information Barriers, Research, Risk, and Durable Step Replay views',
      'Instant emergency kill switch and live budget/concurrency cap adjustments',
    ],
    files: ['crates/cadre/src/server.rs', 'crates/cadre/src/api.rs', 'crates/cadre/src/ops.rs', 'crates/cadre/src/ui.html'],
  },
  board: {
    eyebrow: 'Layer 02 · Durable State',
    title: 'Postgres Task Board, World Model & Hash-Chained Audit',
    desc: 'Postgres is the sole source of truth across processes: atomic task claiming, recursive nested budget rollups, bitemporal metrics, entity graphs, theses, forecasts, and immutable books-and-records.',
    bullets: [
      'FOR UPDATE SKIP LOCKED batched claims + LISTEN/NOTIFY instant dispatch wakeup',
      'Cross-process project agent caps enforced transactionally in Postgres',
      'Append-only events trigger + SHA-256 hash chain + local write-once WORM export sink',
    ],
    files: ['crates/cadre-store/src/board.rs', 'crates/cadre-store/src/research.rs', 'crates/cadre-store/src/coverage.rs', 'crates/cadre-store/src/institutional.rs'],
  },
  runtime: {
    eyebrow: 'Layer 03 · Execution Engine',
    title: 'Deterministic Orchestrator & Durable Agent Loops',
    desc: 'Ordinary Rust code—not an LLM—schedules agents within caps, reaps expired leases, runs automated tests before review, serializes git merges, evaluates kill criteria, and delivers approved webhooks.',
    bullets: [
      'Every model turn and tool result checkpoints before advancing; crash restarts replay without re-running side effects',
      'Clean context handoffs at ~150k tokens from structured summary + spec + relevant memory',
      'Serialized rebase-and-test merge queue onto base branch for code tasks',
    ],
    files: ['crates/cadre-agent/src/orchestrator.rs', 'crates/cadre-agent/src/runtime.rs', 'crates/cadre-agent/src/verify.rs', 'crates/cadre-agent/src/delivery.rs'],
  },
  gateway: {
    eyebrow: 'Layer 04 · Security Perimeter',
    title: 'Model, Tool & Sandbox Gateways',
    desc: 'Every external model completion, tool call, web fetch, MCP server request, and shell execution traverses typed Rust gateways that enforce policy, cost metering, and OS isolation.',
    bullets: [
      'Anthropic Messages API, Amazon Bedrock, and Google Vertex AI behind one ModelProvider trait',
      'Native SEC EDGAR filing + XBRL point-in-time tools, sandboxed run_python, and stdio MCP client',
      'Strict URL + redirect SSRF defense, ancestor-canonicalized symlink defense, Docker --network=none --cap-drop=ALL',
    ],
    files: ['crates/cadre-gateway/src/model/platforms.rs', 'crates/cadre-gateway/src/tools/edgar.rs', 'crates/cadre-gateway/src/tools/research.rs', 'crates/cadre-gateway/src/sandbox.rs'],
  },
  core: {
    eyebrow: 'Layer 05 · Pure Domain Logic',
    title: 'Deterministic Verification, Screening & Risk Core',
    desc: 'Model-free, unit-tested Rust algorithms that verify quotes and math, detect MNPI and restricted tickers/subsidiaries, score forecasts, and compute portfolio stress scenarios.',
    bullets: [
      'Unit- and scale-aware numeric quote matcher + deterministic formula expression evaluator',
      'Token-boundary restricted screener (tickers, CUSIP/ISIN/FIGI, aliases, subsidiaries) + MNPI language detector',
      'Portfolio risk engine: leverage, concentration, ADV exit liquidity, margin-call drawdown, delta-gamma-vega options',
    ],
    files: ['crates/cadre-core/src/evidence.rs', 'crates/cadre-core/src/formula.rs', 'crates/cadre-core/src/screen.rs', 'crates/cadre-core/src/risk.rs'],
  },
};

function renderLayer(key) {
  const l = LAYERS[key];
  document.getElementById('archDetail').innerHTML = `
    <div class="eyebrow">${l.eyebrow}</div>
    <h3>${l.title}</h3>
    <p>${l.desc}</p>
    <ul class="arch-bullets">${l.bullets.map(b => `<li><span>${b}</span></li>`).join('')}</ul>
    <div class="arch-files">
      ${l.files.map(f => `<a class="file-chip" href="https://github.com/ncvedi/cadre/blob/main/${f}" target="_blank" rel="noopener">${f}</a>`).join('')}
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

/* 4. Quickstart Terminal Tabs */
const SNIPPETS = {
  local: {
    raw: `git clone https://github.com/ncvedi/cadre && cd cadre
docker compose up -d
cargo build --release

# Run end-to-end swarm with mock model (0 tokens spent)
./target/release/cadre demo

# Start Control Room + seed research desk (theses, supply graph, book)
./target/release/cadre serve &
./examples/research-showcase.sh http://127.0.0.1:7878`,
    html: `<span class="t-c"># 1. Start Postgres 16 and build the single Rust binary</span>
git clone https://github.com/ncvedi/cadre && cd cadre
docker compose up -d
cargo build --release

<span class="t-c"># 2. Run an end-to-end verified swarm with the mock model (0 tokens)</span>
./target/release/cadre demo

<span class="t-c"># 3. Launch Control Room &amp; seed theses, supply graph, metrics, and a book</span>
./target/release/cadre serve &amp;
./examples/research-showcase.sh <span class="t-s">http://127.0.0.1:7878</span>`,
  },
  claude: {
    raw: `# Direct Anthropic Messages API
export ANTHROPIC_API_KEY="sk-ant-..."
./target/release/cadre demo --real

# Or Amazon Bedrock (data stays inside your AWS VPC/region)
export CADRE_MODEL=bedrock
export AWS_REGION=us-east-1
export AWS_BEARER_TOKEN_BEDROCK="..."
export CADRE_BEDROCK_MODELS='{"claude-sonnet-5-5":"us.anthropic.claude-sonnet-5-5-v1:0"}'
./target/release/cadre serve`,
    html: `<span class="t-c"># Direct Anthropic Messages API (prompt caching + reasoning effort)</span>
<span class="t-k">export</span> ANTHROPIC_API_KEY=<span class="t-s">"sk-ant-..."</span>
./target/release/cadre demo --real

<span class="t-c"># Or Amazon Bedrock / Google Vertex AI for strict data residency</span>
<span class="t-k">export</span> CADRE_MODEL=<span class="t-s">bedrock</span>
<span class="t-k">export</span> AWS_REGION=<span class="t-s">us-east-1</span>
<span class="t-k">export</span> AWS_BEARER_TOKEN_BEDROCK=<span class="t-s">"..."</span>
<span class="t-k">export</span> CADRE_BEDROCK_MODELS=<span class="t-s">'{"claude-sonnet-5-5":"us.anthropic.claude-sonnet-5-5-v1:0"}'</span>
./target/release/cadre serve`,
  },
  k8s: {
    raw: `# Deploy to Kubernetes with NetworkPolicy + Prometheus + WORM audit sink
kubectl apply -f deploy/k8s/namespace.yaml
kubectl apply -f deploy/k8s/config.yaml
kubectl apply -f deploy/k8s/networkpolicy.yaml
kubectl apply -f deploy/k8s/deployment.yaml

# Bootstrap per-person operator tokens & verify SHA-256 audit chain
cadre operator add --name m.wang --role pm --clearance restricted
cadre audit verify`,
    html: `<span class="t-c"># Deploy hardened pods with default-deny NetworkPolicy &amp; Prometheus /metrics</span>
kubectl apply -f deploy/k8s/namespace.yaml
kubectl apply -f deploy/k8s/config.yaml
kubectl apply -f deploy/k8s/networkpolicy.yaml
kubectl apply -f deploy/k8s/deployment.yaml

<span class="t-c"># Provision per-person RBAC token &amp; verify hash-chained WORM audit log</span>
cadre operator add --name m.wang --role pm --clearance restricted
cadre audit verify`,
  },
};

let activeTerm = 'local';
function renderTerm(key) {
  activeTerm = key;
  document.getElementById('termCode').innerHTML = SNIPPETS[key].html;
}
document.querySelectorAll('[data-term]').forEach(btn => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('[data-term]').forEach(b => b.classList.toggle('active', b === btn));
    renderTerm(btn.dataset.term);
  });
});
renderTerm('local');

/* 5. Copy Helpers */
async function copyText(text, btn) {
  let ok = false;
  try {
    await navigator.clipboard.writeText(text);
    ok = true;
  } catch (_) {
    try {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      ok = document.execCommand('copy');
      ta.remove();
    } catch (_) {}
  }
  if (ok) {
    const orig = btn.dataset.origLabel || btn.textContent;
    btn.dataset.origLabel = orig;
    btn.textContent = 'Copied ✓';
    btn.classList.add('copied');
    clearTimeout(btn._t);
    btn._t = setTimeout(() => { btn.textContent = orig; btn.classList.remove('copied'); }, 1800);
  }
}

document.querySelectorAll('[data-copy-target]').forEach(btn => {
  btn.addEventListener('click', () => {
    const el = document.getElementById(btn.dataset.copyTarget);
    if (el) copyText(el.textContent.trim(), btn);
  });
});
document.getElementById('termCopyBtn').addEventListener('click', e => {
  copyText(SNIPPETS[activeTerm].raw, e.currentTarget);
});
