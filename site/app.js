'use strict';

/* 1. Control Room Plate Switcher */
const SHOTS = {
  matrix: {
    route: '127.0.0.1:7878/#/matrix',
    caption: '<strong>Plate 01 — Research Matrix &amp; Citation Reader:</strong> Parallel cross-document extraction across filings, indentures, leases, or VDRs where every filled cell is a verified claim highlighting the exact source span.',
  },
  documents: {
    route: '127.0.0.1:7878/#/documents',
    caption: '<strong>Plate 02 — Documents &amp; Multi-Profile Redlines:</strong> Hybrid pgvector + full-text Reciprocal Rank Fusion search, formula-verified Excel models &amp; patches, and 12-profile semantic redlining.',
  },
  risk: {
    route: '127.0.0.1:7878/#/risk',
    caption: '<strong>Plate 03 — Multi-Asset &amp; What-If Risk:</strong> Live sizing ticket recomputing leverage, margin, factor VaR/CVaR, correlated Kelly caps, SPAN squeezes, and compliance flags as you type.',
  },
  overview: {
    route: '127.0.0.1:7878/#/overview',
    caption: '<strong>Plate 04 — Agent Workforce Command Deck:</strong> Live SSE telemetry, spend vs. nested budget caps, reviewer spot-check precision, prompt-cache hit rate, mid-flight steering, and kill switch.',
  },
  research: {
    route: '127.0.0.1:7878/#/research',
    caption: '<strong>Plate 05 — Theses, Kill Criteria &amp; Calibration:</strong> Investment theses with live kill criteria, market-relative CLV/Excess-Brier calibration, IC memo exports, and verified claims.',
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

/* 2. SaaS Use Cases by Asset Class Showcase */
const USE_CASES = [
  {
    id: 'equities',
    short: 'Equities & Multi-Manager',
    name: 'Fundamental Equities & Multi-Manager Desks',
    desks: 'Multi-manager pods · Fundamental L/S · Thematic & Forensic Short Desks',
    lead: 'Replace analyst busywork with an always-on research workforce: 4:05 PM earnings flashes, template-preserving Excel patches with cell-level provenance, supply-chain shock propagation across 6 hops, and mechanical pod drawdown ladders.',
    roles: ['manager', 'worker', 'reviewer', 'judge', 'red_team', 'librarian', 'auditor'],
    workflows: [
      'Earnings war-room flashes comparing Actual vs. House vs. Consensus inside bitemporal tensor series',
      'Formula-verified .xlsx patching (patch_workbook) + mechanical 3-statement accounting identity gate',
      'Automated forensic accounting & short screens (DSO/inventory divergence, cash conversion, auditor exits)',
      'Multi-pod Postgres RLS isolation + global 13D/13G/short-disclosure & pod drawdown-stop ladders',
    ],
    mcp: 'market_data.py · warehouse.py · prime_broker.py · SEC EDGAR XBRL',
    redline: 'sec_filing (10-Q/10-K item alignment + materiality)',
    risk: 'Ledoit-Wolf Factor VaR/CVaR · Reg-T vs Portfolio Margin · Pod Drawdown Ladder',
    compliance: '13D/13G 5% · MNPI Wall-Cross · Entity-Expanded Restricted · SEC 204-2 WORM',
    trace: `[GATE] patch_workbook + verify_three_statements + forensic_screen
  ✓ Balance sheet balances: Assets ($1,000M) == L ($600M) + E ($400M)
  ✓ Cash bridge ties: Beg + CFO + CFI + CFF == Ending BS Cash
  ✓ 14/14 formula cells verified in Rust (0 hardcodes)
  ! FORENSIC FLAG (score 75/100): AR growth +35% vs Rev +10%, CFO/NI = 0.40x
  → Routed to Red Team & Opus Reviewer · SHA-256 audit sealed`,
    cli: `cadre pack enable <project-id> equities && cadre serve`,
  },
  {
    id: 'prediction-markets',
    short: 'Prediction Markets',
    name: 'Prediction Markets & Event Contracts',
    desks: 'Event-contract funds · Superforecasting desks · Event market makers · Platform operators',
    lead: 'Turn Polymarket, Kalshi, and ForecastEx trading into an audited scientific loop: forensic rule_lawyer ambiguity audits, 5-role superforecasting ensembles scored on Excess-Brier & CLV, combinatorial LP arbitrage, and correlated fractional Kelly sizing.',
    roles: ['rule_lawyer', 'base_rate', 'inside_view', 'microstructure', 'red_team', 'judge'],
    workflows: [
      'Deterministic rule_lawyer forensics scoring UMA/Kalshi ambiguity traps (0–100) before capital is risked',
      '5-perspective superforecasting ensembles calibrated against live market odds & Closing-Line Value (CLV)',
      'Logical-implication & cross-venue combinatorial arbitrage solver flagging resolution-basis traps',
      'Correlated multi-bet fractional Kelly sizing with uncertainty shrinkage, L2 slippage & OPA fast envelopes',
    ],
    mcp: 'prediction_markets.py (Polymarket/Kalshi) · credit_macro.py · Official Gov/Court Feeds',
    redline: 'prediction_rule (clarification, void/50-50, cutoff & oracle shifts)',
    risk: 'Correlated Fractional Kelly · Cluster Collapse Scenarios · Lockup Annualized IRR',
    compliance: 'Ambiguity Gate · Quarantined News Readers · Venue/USDC Caps · OPA Envelopes',
    trace: `[GATE] audit_prediction_rule + solve_market_arb + check_execution_envelope
  ✓ Rule clean (ambiguity 8/100): Official authority BLS.gov · Cutoff 13:30 UTC
  ✓ Cross-venue spread detected: Buy PM @ 0.43, Sell Kalshi @ 0.47 (net +3.8%)
  ! BASIS NOTE: Polymarket uses UMA fallback; Kalshi uses BLS archive
  ✓ Kelly stake: $11,420 (half-Kelly, us_inflation cluster capped at 15%)
  → Envelope pm_fast: AUTO_EXECUTE ($4.5k <= $5k cap, 0 taint)`,
    cli: `cadre pack enable <project-id> prediction-markets && ./examples/prediction-showcase.sh`,
  },
  {
    id: 'commodities',
    short: 'Commodities & Physical',
    name: 'Commodities, Energy, Power & Physical Trading',
    desks: 'Physical merchants (Vitol/Trafigura/Cargill style) · Energy & power funds · Metals & ags desks',
    lead: 'Run a living physical world model: flow-conservation S&D graphs and formula-verified balance sheets, forward-curve and crack/crush/spark margin engines, physical-vs-paper CTRM reconciliation, and SPAN variation-margin squeeze simulators.',
    roles: ['sd_analyst', 'curve_strategist', 'physical_recon', 'red_team', 'reviewer'],
    workflows: [
      'Formula-verified Global S&D balance sheets with mechanical mass/energy conservation checks',
      'Forward curve M1–M36 tensor storage, cash-and-carry storage arb, 3-2-1 crack, clean spark & soy crush',
      'Physical cargo/inventory vs. paper futures hedge reconciliation & SPAN variation-margin spike stress',
      'Offtake/PPA/LNG SPA/charterparty & FERC tariff redlining plus CFTC position limits & OFAC vessel screening',
    ],
    mcp: 'commodities.py (EIA/USDA/LME/AIS/Outages/Curves) · warehouse.py',
    redline: 'isda_tariff (force majeure, take-or-pay, sanctions, delivery hub)',
    risk: 'Curve Structure · Physical-Paper Basis · SPAN Variation Squeeze · Chokepoint Shocks',
    compliance: 'CFTC/ICE/CME Position Limits · First-Notice-Day Alerts · OFAC Vessel/Owner Screen',
    trace: `[GATE] verify_sd_balance + reconcile_physical_paper_and_span
  ✓ Global Crude S&D balanced: Implied 2,748.6 == Reported 2,748.6 mb (Δ=0.00)
  ✓ Brent M1-M12 backwardation: +5.1% annualized roll yield
  ! FND WARNING: 4 days to First Notice Day on 500k bbl short hedge
  ! LIQUIDITY STRESS: +25% spike triggers $9.5M intraday variation margin call
  → Alert dispatched to Treasury & Physical Risk Committee`,
    cli: `cadre pack enable <project-id> commodities && ./examples/commodities-showcase.sh`,
  },
  {
    id: 'credit',
    short: 'Credit & Distressed',
    name: 'Credit, Distressed & Special Situations',
    desks: 'Distressed/LME credit funds · Leveraged finance · CLO & structured credit · Restructuring',
    lead: 'Deploy covenant-forensic agent swarms across 300-page credit agreements and indentures to catch J.Crew, Serta, Chewy, and double-dip LME traps, build EV recovery waterfalls, and enforce strict private-side wall crossings.',
    roles: ['covenant_counsel', 'restructuring_analyst', 'red_team', 'reviewer', 'auditor'],
    workflows: [
      'Indenture & credit-agreement Research Matrix surfacing UnSub, open-market uptier & guarantor loopholes',
      'Semantic redlining of draft RSAs, DIP facilities, exchange offers & Chapter 11 plans',
      'OpCo/HoldCo guarantor box graph + seniority-ordered EV recovery & fulcrum-tranche waterfalls',
      'Private-side lender-portal isolation with audited wall-crossing, NDA & cleansing-date barriers',
    ],
    mcp: 'credit_macro.py (Indentures/PACER/TRACE) · warehouse.py',
    redline: 'credit_indenture (UnSub leakage, Serta uptiers, sacred rights, priming)',
    risk: 'DV01 · CS01 · DTS · Jump-to-Default (JTD) · Recovery Sensitivity · Refi Wall',
    compliance: 'Private-Side RLS Pod · Audited Wall-Crossing · MNPI / Cleansing Barrier',
    trace: `[GATE] scan_covenants + compute_recovery_waterfall
  ! HIGH TRAP [j_crew_unsub_leakage]: Section 6.04 allows IP transfer to UnSub
  ! HIGH TRAP [serta_uptier_risk]: Section 9.04 open-market purchase non-pro-rata
  ✓ EV $1,150M Waterfall: 1L TLB 100.0% · 2L Notes 70.0% [FULCRUM] · Unsec 0.0%
  ✓ Private-side label RESTRICTED enforced; public equity pod isolated by RLS`,
    cli: `cadre pack enable <project-id> credit && ./examples/credit-showcase.sh`,
  },
  {
    id: 'quant',
    short: 'Quant & Market Making',
    name: 'Quant Trading, Market Making & Systematic Desks',
    desks: 'Prop market makers · HFT/stat-arb quant researchers · Trading-systems engineers',
    lead: 'Industrialize alpha discovery and low-latency C++/Rust/OCaml release safety with a cryptographically fenced Holdout Vault, Global Trial Registry (DSR/PBO/FDR), static lookahead linting, and tail-latency/PCAP replay PR gates.',
    roles: ['manager', 'worker', 'reviewer', 'auditor'],
    workflows: [
      'Atomic Holdout Data Vault query budgets + Global Trial Registry computing Deflated Sharpe & PBO',
      'Static Python & SQL lookahead/data-leakage linter blocking shift(-1), center=True, and LEAD()',
      'Square-root market-impact TCA & capacity simulation across AUM tiers before strategy promotion',
      'p99/p99.9 microbenchmark regression gates, PCAP/ITCH replay diffs & exchange spec/fee redlines',
    ],
    mcp: 'warehouse.py (ClickHouse/DuckDB/Parquet) · market_data.py',
    redline: 'exchange_spec & fee_schedule (wire messages, maker/taker tiers)',
    risk: 'DSR/PBO Overfitting Guard · TCA Capacity Decay · Tail-Latency & Replay Gates',
    compliance: 'Holdout Vault Fence · SEC Rule 15c3-5 · CAT / MiFID II RTS 25 WORM Audit',
    trace: `[GATE] lint_lookahead + record_trial (DSR) + evaluate_latency_gate
  × REJECTED [lookahead_lint]: line 14 df["close"].shift(-1) leaks future bar
  × REJECTED [latency_gate]: p99 regressed +25.0% (1,200ns -> 1,500ns), +2 allocs
  ✓ Holdout Vault budget preserved: 3/5 queries remaining (0 holdout leakage)
  → Returned to worker before human QD review`,
    cli: `cadre pack enable <project-id> quant && cadre quant lint strategy.py`,
  },
  {
    id: 'macro-fx',
    short: 'Rates, Macro & FX',
    name: 'Rates, Sovereign Debt & Global Macro / FX',
    desks: 'Global macro funds · Sovereign & rates desks · Central-bank watchers · FX carry & basis',
    lead: 'Track every central bank word-for-word, run revision-free vintage macro nowcasts scored in Cadre’s calibration ledger, and stress-test yield curves, KRDs, carry, and cross-currency basis under regime breaks.',
    roles: ['macro_strategist', 'central_bank_watcher', 'red_team', 'judge'],
    workflows: [
      'Instant FOMC/ECB/BoJ/BoE/QRA statement redlining with deterministic hawkish/dovish tone delta',
      'Real-time ALFRED vintage macro series (CPI/NFP/GDP) with strict point-in-time replay fencing',
      'Yield-curve KRD/DV01/convexity, swap spreads, FX forward points & Covered Interest Parity basis',
      'Macro-regime stress suite: bear steepener, stagflation, sovereign spread blowout & carry unwind',
    ],
    mcp: 'credit_macro.py (ALFRED/FOMC/Auctions) · market_data.py',
    redline: 'central_bank_statement (policy bias + hawkish/dovish shift scoring)',
    risk: 'Key-Rate Durations · DV01 · FX CIP Cross-Currency Basis · Regime Correlation Flips',
    compliance: 'Sovereign Sanctions Screen · FX Global Code Audit · WORM Archive',
    trace: `[GATE] compare_with_profile(central_bank_statement) + fx_cip_basis_bps
  ✓ Signal emitted: policy_statement_redline (materiality 0.85)
  ✓ Tone shift: -3.0 (dovish pivot: "further tightening" -> "patient", "cooling")
  ✓ 3M USD/JPY CIP basis: -38.4 bps (funding stress widening)
  → Macro thesis kill criteria re-evaluated across 6 rates/FX books`,
    cli: `cadre pack enable <project-id> macro-fx`,
  },
  {
    id: 'volatility',
    short: 'Volatility & Derivatives',
    name: 'Volatility, Derivatives & Structured Products',
    desks: 'Vol hedge funds · Options & dispersion desks · Convertible-arb · Exotics & structured notes',
    lead: 'Maintain bitemporal vol surfaces, enforce arbitrage-free surface gates mechanically, compute full second- and third-order Greeks, and audit convertible/autocallable term sheets with clickable clause citations.',
    roles: ['vol_quant', 'structurer', 'red_team', 'reviewer'],
    workflows: [
      'Analytic Black-Scholes & higher-order Greeks (vanna, volga, charm, speed, zomma) + strike-pin alerts',
      'Mechanical calendar-spread and butterfly arbitrage-free vol-surface verification gates',
      'Clean single-event variance extraction (earnings/FOMC/FDA) & index-vs-single-stock dispersion',
      'Convertible & autocallable term-sheet parsing (soft-call, make-whole, knock-in/knock-out barriers)',
    ],
    mcp: 'market_data.py · warehouse.py',
    redline: 'isda_tariff (ISDA exotic confirmations, make-whole & barrier clauses)',
    risk: 'Vanna/Volga/Charm/Zomma · Strike Pin · Dividend/Borrow Convexity · Cross-Gamma',
    compliance: 'No-Arb Surface Gate · OCC Corporate-Action Guard · TIMS/ISDA SIMM',
    trace: `[GATE] black_scholes_higher_greeks + verify_vol_surface_no_arb
  ✓ Call Greeks (S=100, K=100, T=0.5, σ=25%): Δ=0.583, Γ=0.022, Vanna=-0.045, Volga=1.18
  × REJECTED [calendar_arb]: Total variance fell 0.040 (3M) -> 0.030 (6M)
  ! PIN ALERT: Short $100 strike within 1.1% of spot, 3 days to expiry`,
    cli: `cadre pack enable <project-id> volatility`,
  },
  {
    id: 'private-equity',
    short: 'Private Equity & VC',
    name: 'Private Equity, Venture Capital & Growth',
    desks: 'Buyout funds · Growth equity · VC diligence · Portfolio-operations teams',
    lead: 'Ingest 500-file Virtual Data Rooms into citation-verified diligence matrices, audit LBO and liquidation-preference waterfalls in Rust, monitor portfolio-company monthly KPIs against kill criteria, and export LP letters with provenance.',
    roles: ['diligence_lead', 'qoe_modeler', 'red_team', 'reviewer'],
    workflows: [
      'Parallel VDR diligence matrices extracting QoE, customer concentration, NDR/GRR & legal red flags',
      'Formula-verified LBO debt-sweep, cap-table & participating/non-participating liquidation waterfalls',
      'Monthly board-pack & ERP KPI monitoring tied directly to investment thesis kill criteria',
      'Fund pacing analytics (unfunded commitments, DPI, RVPI, TVPI, J-curve) & citation-backed LP letters',
    ],
    mcp: 'warehouse.py (Snowflake/BigQuery/ERP) · VDR Drop Ingestion',
    redline: 'credit_indenture (SPA, debt commitment letters, shareholder agreements)',
    risk: 'Unfunded Commitment Pacing · DPI/RVPI/TVPI · Exit Multiple & Churn Sensitivity',
    compliance: 'Deal-Level RLS Confidentiality Pods · SEC Marketing Rule Provenance Check',
    trace: `[GATE] compute_fund_pacing + build_workbook (LBO Waterfall)
  ✓ Fund IV Pacing: Called 60.0% · DPI 0.50x · RVPI 1.25x · TVPI 1.75x
  ✓ 42 VDR claims bound to QoE & cohort retention tabs (0 hardcoded outputs)
  ✓ Deal room isolated under RLS pod "project-mercury-vdr"`,
    cli: `cadre pack enable <project-id> private-equity`,
  },
  {
    id: 'real-estate',
    short: 'Real Estate & Infra',
    name: 'Real Estate, Infrastructure & Project Finance',
    desks: 'REPE · REITs · Data-center & energy infrastructure funds · Real-estate credit',
    lead: 'Fan out agent swarms over hundreds of commercial or data-center leases, mechanically reconcile rent rolls, redline zoning/ESA/EPC/PPA agreements, and stress-test NOI, DSCR, LTV, and refi walls.',
    roles: ['lease_abstractor', 'infra_modeler', 'red_team', 'reviewer'],
    workflows: [
      'Parallel lease-abstract Research Matrices (escalators, TI/LC, co-tenancy, NNN pass-throughs)',
      'Rent-roll reconciliation against accounting feeds + tenant-to-parent-credit submarket graph',
      'Zoning, title, Phase I/II ESA, EPC, O&M & utility interconnection agreement redlining',
      'NOI, WALT, cap-rate expansion, DSCR, debt-yield & floating-rate maturity refi-wall stress',
    ],
    mcp: 'warehouse.py · commodities.py (Power/Grid/PPA)',
    redline: 'lease_agreement (co-tenancy, termination options, escalators, CAM)',
    risk: 'Cap-Rate Expansion · DSCR / Debt Yield · LTV Refi-Wall Shortfall · Tenant Concentration',
    compliance: 'Environmental/Title Verification Gate · Lender Covenant Monitoring',
    trace: `[GATE] compute_real_estate_stress + profiled_redline(lease_agreement)
  ✓ Asset NOI $5.0M · DSCR 1.32x · Debt Yield 7.69% · Current LTV 65.0%
  ! REFI-WALL STRESS (+150bps cap rate): Stressed LTV 84.5% -> $14.9M equity gap
  ! LEASE FLAG: Anchor tenant added co-tenancy termination trigger in Amendment 2`,
    cli: `cadre pack enable <project-id> real-estate`,
  },
  {
    id: 'crypto',
    short: 'Crypto & DeFi',
    name: 'Crypto, Digital Assets & DeFi Desks',
    desks: 'Liquid token funds · Crypto basis & MM desks · DeFi risk & protocol research',
    lead: 'Operate 24/7 with on-chain & governance MCP feeds, smart-contract upgrade redlining paired with exploit red-teaming, bitemporal token-unlock ledgers, perp-basis/liquidation monitoring, and wallet-cluster sanctions screening.',
    roles: ['protocol_auditor', 'onchain_analyst', 'red_team', 'reviewer'],
    workflows: [
      'DAO proposal & Solidity/Rust contract-upgrade redlines triggering automated exploit red-teaming',
      'Bitemporal token-supply, cliff/linear unlock & foundation treasury overhang tracking',
      'Perp-spot basis, annualized funding carry & cross-margin liquidation-cascade distance alerts',
      '24/7 venue/custodian concentration caps, stablecoin-depeg shocks & OFAC wallet-cluster screening',
    ],
    mcp: 'crypto_onchain.py (Perps/Funding/Unlocks/Governance/RPC)',
    redline: 'smart_contract & dao_governance (proxy upgrades, timelocks, mint, fee switch)',
    risk: 'Perp Basis & Funding · Liquidation Distance · Stablecoin Depeg · Bridge/Oracle Exploit',
    compliance: 'OFAC Wallet-Cluster Screening · Venue Caps · 24/7 WORM Audit Chain',
    trace: `[GATE] compute_crypto_risk + profiled_redline(dao_governance)
  ! GOV REDLINE (PIP-42): Timelock cut 7d -> 24h; mint authority added
  ! LIQUIDATION WARNING: Cross-margin distance 7.0% (< 15% floor)
  ! DEPEG STRESS (-10% stablecoin): -$960 collateral haircut on BTC-PERP book`,
    cli: `cadre pack enable <project-id> crypto`,
  },
  {
    id: 'alternatives',
    short: 'Biotech · Litigation · ILS',
    name: 'Biotech Royalties, Litigation Finance & Cat Bonds (ILS)',
    desks: 'Biotech/pharma royalty funds · Litigation-finance funds · ILS & catastrophe reinsurance',
    lead: 'Apply primary-source provenance and binary/milestone math to uncorrelated alternative assets: ClinicalTrials/FDA AdComm rNPV verification, federal/patent docket redlining, and cat-bond trigger & exceedance-probability loss modeling.',
    roles: ['trial_analyst', 'docket_counsel', 'cat_modeler', 'red_team', 'judge'],
    workflows: [
      'Biotech: ClinicalTrials/FDA briefing-book endpoint & p-value extraction + phase-adjusted PoS rNPV',
      'Litigation: PACER/PTAB/ITC docket redlines, judge/venue base-rate calibration & milestone Kelly',
      'ILS / Cat Bonds: Attachment/exhaustion trigger parsing (indemnity/parametric/PCS) + NOAA/USGS feeds',
      'Exceedance-probability (EP) tranche loss modeling & trapped-collateral liquidity planning',
    ],
    mcp: 'prediction_markets.py · credit_macro.py · Official FDA / PACER / NOAA Feeds',
    redline: 'clinical_protocol & court_brief (endpoints, safety signals, summary judgment)',
    risk: 'Phase-Adjusted rNPV · Milestone Kelly Sizing · Cat-Bond Layer Loss & Peak-Peril PML',
    compliance: 'Official Docket/FDA Source Binding · Confidentiality Pods · WORM Audit',
    trace: `[GATE] biotech_rnpv + cat_bond_tranche_loss
  ✓ Phase-3 Asset rNPV (35% PoS, 10% WACC): +$28.3M verified against trial claims
  ✓ Cat Bond Layer ($30B attach / $50B exhaust): $40B storm -> 50.0% ($5.0M) loss
  ! PROTOCOL REDLINE: Primary endpoint shifted in NCT amendment (materiality 0.90)`,
    cli: `cadre pack enable <project-id> alternatives`,
  },
];

function renderUseCase(id) {
  const u = USE_CASES.find(x => x.id === id) || USE_CASES[0];
  document.getElementById('ucStage').innerHTML = `
    <div class="uc-head">
      <div>
        <div class="uc-k">Vertical Pack · packs/${u.id}</div>
        <h3>${u.name}</h3>
        <div class="uc-desks">${u.desks}</div>
      </div>
      <span class="mono" style="font-size:11.5px;color:var(--forest)">Built into cadre-core &amp; CLI</span>
    </div>
    <div class="uc-body">
      <div class="uc-pane">
        <p class="uc-lead">${u.lead}</p>
        <div class="uc-subh">The Agent Workforce on This Desk</div>
        <div class="uc-pills">
          ${u.roles.map(r => `<span class="uc-pill role">${r}</span>`).join('')}
        </div>
        <div class="uc-subh">Core Agentic Workflows</div>
        <ul class="uc-list">
          ${u.workflows.map(w => `<li>${w}</li>`).join('')}
        </ul>
        <dl class="uc-kv">
          <dt>MCP Feeders</dt><dd>${u.mcp}</dd>
          <dt>Redline Profile</dt><dd>${u.redline}</dd>
          <dt>Risk &amp; Sizing</dt><dd>${u.risk}</dd>
          <dt>Compliance</dt><dd>${u.compliance}</dd>
        </dl>
      </div>
      <div class="uc-pane-dark">
        <div>
          <div class="uc-subh">Deterministic Rust Gate Trace (0 LLM Calls)</div>
          <div class="uc-trace">${u.trace}</div>
        </div>
        <div>
          <div class="uc-subh">Enable Pack on Any Project</div>
          <div class="uc-cli">$ ${u.cli}</div>
        </div>
      </div>
    </div>
  `;
}

const ucTabsEl = document.getElementById('ucTabs');
USE_CASES.forEach((u, idx) => {
  const btn = document.createElement('button');
  btn.className = 'uc-tab' + (idx === 0 ? ' active' : '');
  btn.setAttribute('role', 'tab');
  btn.setAttribute('aria-selected', idx === 0 ? 'true' : 'false');
  btn.innerHTML = `<span class="uc-num">${String(idx + 1).padStart(2, '0')}</span>${u.short}`;
  btn.addEventListener('click', () => {
    ucTabsEl.querySelectorAll('.uc-tab').forEach(b => {
      b.classList.toggle('active', b === btn);
      b.setAttribute('aria-selected', b === btn ? 'true' : 'false');
    });
    renderUseCase(u.id);
  });
  ucTabsEl.appendChild(btn);
});
renderUseCase(USE_CASES[0].id);

/* Cross-Asset Matrix Table */
document.getElementById('xtableBody').innerHTML = USE_CASES.map(u => `
  <tr>
    <td>${u.short}</td>
    <td><code>${u.roles.slice(0, 4).join(', ')}</code></td>
    <td>${u.redline}</td>
    <td>${u.risk}</td>
    <td>${u.compliance}</td>
  </tr>
`).join('');

/* Interactive Desk Configurator */
const cfgState = {
  packs: new Set(['equities', 'prediction-markets']),
  model: 'anthropic',
  gov: 'sec204',
};

const cfgPacksEl = document.getElementById('cfgPacks');
USE_CASES.forEach(u => {
  const b = document.createElement('button');
  b.className = 'chip' + (cfgState.packs.has(u.id) ? ' active' : '');
  b.textContent = u.short;
  b.addEventListener('click', () => {
    if (cfgState.packs.has(u.id) && cfgState.packs.size > 1) {
      cfgState.packs.delete(u.id);
      b.classList.remove('active');
    } else {
      cfgState.packs.add(u.id);
      b.classList.add('active');
    }
    renderConfigurator();
  });
  cfgPacksEl.appendChild(b);
});

document.querySelectorAll('[data-cfg-model]').forEach(btn => {
  btn.addEventListener('click', () => {
    cfgState.model = btn.dataset.cfgModel;
    document.querySelectorAll('[data-cfg-model]').forEach(b => b.classList.toggle('active', b === btn));
    renderConfigurator();
  });
});

document.querySelectorAll('[data-cfg-gov]').forEach(btn => {
  btn.addEventListener('click', () => {
    cfgState.gov = btn.dataset.cfgGov;
    document.querySelectorAll('[data-cfg-gov]').forEach(b => b.classList.toggle('active', b === btn));
    renderConfigurator();
  });
});

function renderConfigurator() {
  const selected = Array.from(cfgState.packs);
  const modelLines = {
    anthropic: `export CADRE_MODEL=anthropic\nexport ANTHROPIC_API_KEY=sk-ant-...`,
    bedrock: `export CADRE_MODEL=bedrock\nexport AWS_REGION=us-east-1\nexport AWS_BEARER_TOKEN_BEDROCK=...`,
    vertex: `export CADRE_MODEL=vertex\nexport CADRE_VERTEX_PROJECT=firm-prod-ai`,
    vllm: `export CADRE_MODEL=openai_compat\nexport CADRE_AIRGAP=1\nexport CADRE_OPENAI_BASE_URL=http://vllm.inference.svc.cluster.local:8000`,
  }[cfgState.model];

  const govLines = {
    sec204: `export CADRE_OIDC_ISSUER=https://firm.okta.com/oauth2/default\nexport CADRE_WORM_S3_BUCKET=firm-cadre-worm-audit\nexport CADRE_TSA_URL=https://freetsa.org/tsr`,
    cftc: `export CADRE_POLICY=local:examples/policy-rules.json\nexport CADRE_WORM_DIR=/var/cadre/worm-cftc`,
    private: `export CADRE_POD=private-credit-pod\nexport CADRE_DB_ROLE=cadre_pod_user\nexport CADRE_POLICY=opa:http://opa.internal:8181/v1/data/cadre/allow`,
    fast: `export CADRE_POLICY=opa:http://opa.internal:8181/v1/data/cadre/allow\n# Configure bounded execution envelopes via POST /api/projects/<id>/envelopes`,
  }[cfgState.gov];

  const packCmds = selected.map(p => `cadre pack enable $PROJECT_ID ${p}`).join('\n');
  const script = `# Cadre Agent-Native Desk Manifest (${selected.length} pack${selected.length > 1 ? 's' : ''})
${modelLines}
${govLines}

# Start control plane + Postgres 16 (pgvector + RLS)
cadre serve --bind 127.0.0.1:7878 &

# Enable selected vertical packs on your desk project
${packCmds}

# Verify deterministic guardrails
cadre pack list`;

  document.getElementById('cfgSummary').textContent =
    `${selected.length} pack${selected.length > 1 ? 's' : ''} · ${cfgState.model} · ${cfgState.gov}`;
  document.getElementById('cfgPre').textContent = script;
}
renderConfigurator();

document.getElementById('cfgCopy').addEventListener('click', async () => {
  const txt = document.getElementById('cfgPre').textContent;
  try { await navigator.clipboard.writeText(txt); } catch (_) {}
  const btn = document.getElementById('cfgCopy');
  btn.textContent = 'Copied';
  setTimeout(() => { btn.textContent = 'Copy Starter Config'; }, 1500);
});

/* 3. Mechanical Verification Gate Simulator */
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
    leftK: 'patch_workbook · Formula & Provenance Gate',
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
  prediction: {
    leftK: 'audit_prediction_rule · Rule Forensics Gate',
    leftMeta: 'rule_lawyer 2d9a · PUBLIC',
    code: `<span class="dim">// Incoming event contract rulebook</span>
market: pm-ceasefire-q4
rules:  "Resolves YES if <span class="bad">widely reported</span> by a <span class="bad">consensus of credible</span>
         media outlets <span class="bad">at the sole discretion</span> of the oracle."

<span class="dim">// Execution envelope max_ambiguity_score = 20</span>`,
    checks: [
      { ok: false, title: 'Dispute-prone subjective language flagged', detail: 'ambiguity_score = 91/100 (risk_tier = "trap")' },
      { ok: false, title: 'Missing official resolution authority & UTC cutoff', detail: 'No official gov/exchange source or explicit timezone found' },
      { ok: false, title: 'Fast execution envelope blocked', detail: '91 > max_ambiguity_score (20) · Capital protected from UMA trap' },
    ],
    ok: false,
    verdict: 'BLOCKED (rule_ambiguity_trap) · Zero capital deployed · Routed to human review',
  },
  lookahead: {
    leftK: 'lint_lookahead + Holdout Data Vault',
    leftMeta: 'Quant Worker 7f11 · CONFIDENTIAL',
    code: `<span class="dim">// Candidate alpha feature submitted for holdout eval</span>
df["fwd_sig"] = df["close"].<span class="bad">shift(-1)</span> / df["close"]
df["smooth"]  = df["vol"].rolling(10, <span class="bad">center=True</span>).mean()
sql = "SELECT <span class="bad">LEAD(px, 1)</span> OVER (ORDER BY ts) FROM bars"

<span class="dim">// Holdout Vault remaining budget: 2 / 5 queries</span>`,
    checks: [
      { ok: false, title: 'Static lookahead leakage detected (3 errors)', detail: 'negative_shift (L1), centered_rolling (L2), sql_lead_window (L3)' },
      { ok: true, title: 'Holdout Data Vault query budget preserved', detail: 'Evaluations blocked before holdout partition access (2/5 left)' },
      { ok: true, title: 'Global Trial Registry updated', detail: 'lookahead_clean = false logged · DSR/PBO unaffected' },
    ],
    ok: false,
    verdict: 'REJECTED (lookahead_gate) · Fix non-causal operations before backtest',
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

/* 4. Architecture Explorer */
const LAYERS = {
  control: {
    k: '01 · Control Plane',
    title: 'Control Room, SSE/HTTP API, OIDC SSO, SDK & CLI',
    desc: 'A single Rust binary serves the zero-build Control Room UI, JSON API, live Server-Sent Events stream, mid-flight agent steering, OIDC PKCE/JWKS SSO, Prometheus /metrics, multi-asset pack & quant CLI subcommands, and a zero-dependency Python SDK (cadre-py).',
    pts: [
      'OIDC SSO (Okta, Entra, Google, Auth0, Keycloak) + per-person SHA-256 RBAC tokens',
      'Live SSE telemetry (/api/projects/{id}/stream), mid-flight steering (/steer), and 20+ multi-asset endpoints',
      'CLI subcommands for pack, quant, docs, live pollers/ensembles/backtests, deliverables, pods, and WORM',
    ],
    files: ['crates/cadre/src/server.rs', 'crates/cadre/src/api_multi_asset.rs', 'crates/cadre/src/sso.rs', 'sdk/python/cadre_sdk/__init__.py'],
  },
  board: {
    k: '02 · Durable State',
    title: 'Task Board, Tensors, Holdout Vault, RLS Pods & WORM',
    desc: 'Postgres (11 migrations) durably stores tasks, leases, nested budgets, multi-dimensional tensor metrics (dims JSONB), market-relative forecasts, Global Trial Registry, Holdout Vault budgets, execution envelopes, catalyst calendars, prompt canaries, and sealed audit chains.',
    pts: [
      'Atomic FOR UPDATE SKIP LOCKED batched claims with LISTEN/NOTIFY instant dispatch',
      'Multi-pod isolation enforced directly by Postgres Row-Level Security (CADRE_POD)',
      'Append-only events trigger, SHA-256 hash chain, and WORM export watermarks',
    ],
    files: ['crates/cadre-store/migrations/0011_multi_asset_and_packs.sql', 'crates/cadre-store/src/multi_asset.rs', 'crates/cadre-store/src/board.rs', 'crates/cadre-store/src/pods.rs'],
  },
  runtime: {
    k: '03 · Execution Engine',
    title: 'Orchestrator, Pollers, Backtests, WORM & PR Queue',
    desc: 'Deterministic Rust schedules agents across 7 built-in roles (manager, worker, reviewer, judge, red_team, librarian, auditor), runs pollers, batch sweeps, walk-forward backtests, pure-Rust RFC 3161 CMS verification, multi-channel delivery, and GitHub/GitLab PR loops.',
    pts: [
      'Durable step replay and clean ~150k-token context handoffs from summary + spec + memory',
      'In-process pure-Rust RFC 3161 TimeStampResp (.tsr) verification without external openssl',
      'Slack Approve/Reject cards, SMTP, Linear, Jira, FIX 4.4 drops, and GitHub/GitLab PR merge queue',
    ],
    files: ['crates/cadre-agent/src/orchestrator.rs', 'crates/cadre-agent/src/worm.rs', 'crates/cadre-agent/src/backtest.rs', 'crates/cadre-agent/src/codehost.rs'],
  },
  gateway: {
    k: '04 · Security Perimeter',
    title: 'Models (Claude/Bedrock/Vertex/vLLM), Policy & Sandboxes',
    desc: 'Every model call, batch job, TOC document query, workbook patch, MCP server (7 stdlib adapters), policy decision, and sandboxed script traverses typed Rust gateways enforcing policy and exact token metering.',
    pts: [
      'Anthropic, Amazon Bedrock, Google Vertex AI, and OpenAI-compatible local vLLM/SGLang with CADRE_AIRGAP=1',
      'TOC navigation (list_sections/read_section/search_within_source) + patch_workbook + multi-asset tools',
      'Fail-closed OPA/Cedar/local-rules hook + warm Docker sandbox pool with gVisor/Kata runtimes',
    ],
    files: ['crates/cadre-gateway/src/model/openai_compat.rs', 'crates/cadre-gateway/src/tools/multi_asset.rs', 'crates/cadre-gateway/src/policy.rs', 'crates/cadre-gateway/src/sandbox.rs'],
  },
  core: {
    k: '05 · Pure Domain Core',
    title: 'Multi-Asset Engines, Quant Guard, 12-Profile Redlines & Excel',
    desc: 'Model-free Rust engines verifying quotes, clauses, formulas, and spreadsheets; running 12-profile redlines; checking DSR/PBO/FDR & lookahead bias; and pricing Kelly books, S&D balances, LME covenants, recovery waterfalls, and higher-order Greeks.',
    pts: [
      '11 built-in Vertical Packs (packs.rs) + multi-asset engines spanning every major investment class',
      'Quant guardrails: DSR, PBO, Benjamini-Hochberg FDR, Python/SQL lookahead linter, TCA & latency/replay gates',
      '3-statement accounting identity gate, forensic short screen, market-relative CLV/Excess-Brier scoring',
    ],
    files: ['crates/cadre-core/src/multi_asset.rs', 'crates/cadre-core/src/quant_guard.rs', 'crates/cadre-core/src/packs.rs', 'crates/cadre-core/src/redline.rs'],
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

/* 5. Quickstart Snippets */
const SNIPPETS = {
  local: {
    raw: `git clone https://github.com/ncvedi/cadre && cd cadre
docker compose up -d          # Postgres 16 + pgvector
cargo build --release

# Run an end-to-end verified swarm with the mock model (0 tokens)
./target/release/cadre demo

# Launch Control Room and inspect all 11 built-in vertical packs
./target/release/cadre serve &
./target/release/cadre pack list`,
  },
  packs: {
    raw: `# Seed Prediction Markets, Commodities, or Credit desks against localhost:7878
./examples/prediction-showcase.sh http://127.0.0.1:7878
./examples/commodities-showcase.sh http://127.0.0.1:7878
./examples/credit-showcase.sh http://127.0.0.1:7878

# Run deterministic quant & multi-asset checks from the CLI
./target/release/cadre quant lint strategy.py
./target/release/cadre quant dsr --sharpe 1.9 --obs 252 --trials 40
./target/release/cadre quant rule-audit "Resolves via BLS.gov initial CPI before 13:30 UTC"`,
  },
  claude: {
    raw: `# Cloud frontier models (Anthropic, Bedrock, or Vertex)
export ANTHROPIC_API_KEY=sk-ant-...
./target/release/cadre serve

# OR 100% Air-Gapped private vLLM / SGLang inference (zero internet egress)
export CADRE_MODEL=openai_compat
export CADRE_AIRGAP=1
export CADRE_OPENAI_BASE_URL=http://10.24.0.5:8000
./target/release/cadre serve`,
  },
  k8s: {
    raw: `# Deploy via Helm chart + AWS S3 Object Lock (SEC 204-2) Terraform module
cd deploy/terraform && terraform init && terraform apply -var="firm_prefix=acme"
helm upgrade --install cadre deploy/helm/cadre \\
  --set model.provider=bedrock \\
  --set worm.s3Bucket=acme-cadre-worm-audit`,
  },
};

function renderTerm(k) {
  document.getElementById('tpre').textContent = SNIPPETS[k].raw;
}
document.querySelectorAll('[data-term]').forEach(btn => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('[data-term]').forEach(b => b.classList.toggle('active', b === btn));
    renderTerm(btn.dataset.term);
  });
});
renderTerm('local');

document.getElementById('tcopy').addEventListener('click', async () => {
  const txt = document.getElementById('tpre').textContent;
  try { await navigator.clipboard.writeText(txt); } catch (_) {}
  const btn = document.getElementById('tcopy');
  btn.textContent = 'Copied';
  setTimeout(() => { btn.textContent = 'Copy'; }, 1500);
});
