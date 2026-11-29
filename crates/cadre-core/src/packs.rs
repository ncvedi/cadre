//! First-class Vertical Packs (`packs/<domain>/`) tailoring Cadre's single Rust + Postgres
//! core to every financial asset class and desk.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerticalPack {
    pub id: String,
    pub name: String,
    pub asset_class: String,
    pub target_desks: String,
    pub summary: String,
    pub redline_profile: String,
    pub risk_model: String,
    pub margin_model: String,
    pub compliance_rules: Vec<String>,
    pub roles: Vec<String>,
    pub mcp_servers: Vec<String>,
    pub default_scenarios: Vec<String>,
    pub key_workflows: Vec<String>,
}

pub fn builtin_packs() -> Vec<VerticalPack> {
    vec![
        VerticalPack {
            id: "equities".into(),
            name: "Fundamental Equities & Multi-Manager".into(),
            asset_class: "equity".into(),
            target_desks: "Multi-manager pods, fundamental L/S, thematic & forensic research".into(),
            summary: "4:05 PM earnings war room, template-preserving Excel models, 10-Q/10-K redlines, supply-chain shock propagation, pod drawdown ladders, and 13D/13G/short-disclosure guards.".into(),
            redline_profile: "sec_filing".into(),
            risk_model: "equity_factor_var".into(),
            margin_model: "reg_t_and_portfolio_margin".into(),
            compliance_rules: vec!["13d_13g_5pct".into(), "short_locate_htb".into(), "mnpi_wall_cross".into(), "pod_drawdown_ladder".into()],
            roles: vec!["manager".into(), "worker".into(), "reviewer".into(), "judge".into(), "red_team".into(), "librarian".into(), "auditor".into()],
            mcp_servers: vec!["market_data".into(), "warehouse".into(), "prime_broker".into()],
            default_scenarios: vec!["ai_capex_pause".into(), "earnings_gap_grid".into(), "crowding_unwind".into(), "correlation_to_one".into()],
            key_workflows: vec!["4:05 PM Beat/Miss Flash".into(), "Template-Preserving .xlsx Patch".into(), "3-Statement Identity Gate".into(), "Forensic Short Screen".into()],
        },
        VerticalPack {
            id: "quant".into(),
            name: "Quant Trading, Market Making & Systematic".into(),
            asset_class: "quant_systematic".into(),
            target_desks: "Prop market makers, HFT/stat-arb quant researchers & trading-systems QDs".into(),
            summary: "Holdout data vault, Global Trial Registry (DSR/PBO/FDR), static lookahead linter, TCA/capacity simulation, tail-latency & PCAP replay PR gates, and exchange spec/fee diffing.".into(),
            redline_profile: "exchange_spec".into(),
            risk_model: "tca_capacity_and_microstructure".into(),
            margin_model: "tims_occ_span".into(),
            compliance_rules: vec!["sec_15c3_5_pretrade".into(), "cat_mifid_rts25".into(), "holdout_vault_fence".into()],
            roles: vec!["manager".into(), "worker".into(), "reviewer".into(), "auditor".into()],
            mcp_servers: vec!["warehouse".into(), "market_data".into()],
            default_scenarios: vec!["vol_shock_decile".into(), "latency_jitter_10ms".into(), "exchange_fee_change".into()],
            key_workflows: vec!["Holdout Vault Eval + DSR/PBO".into(), "Static Lookahead Lint".into(), "Tail-Latency & PCAP Replay Gate".into(), "Exchange Spec & Fee Diff".into()],
        },
        VerticalPack {
            id: "prediction-markets".into(),
            name: "Prediction Markets & Event Contracts".into(),
            asset_class: "prediction_market".into(),
            target_desks: "Event-contract funds, superforecasting teams, event market makers & platform ops".into(),
            summary: "Resolution-rule forensics (rule_lawyer + UMA precedent corpus), 5-role superforecasting ensembles scored on CLV & Excess-Brier, combinatorial LP arbitrage, correlated fractional Kelly sizing, and OPA-bounded fast execution envelopes.".into(),
            redline_profile: "prediction_rule".into(),
            risk_model: "correlated_binary_kelly".into(),
            margin_model: "binary_collateral_and_lockup_irr".into(),
            compliance_rules: vec!["rule_ambiguity_gate".into(), "venue_stablecoin_cap".into(), "opa_execution_envelope".into(), "quarantined_news_reader".into()],
            roles: vec!["rule_lawyer".into(), "base_rate".into(), "inside_view".into(), "microstructure".into(), "red_team".into(), "judge".into()],
            mcp_servers: vec!["prediction_markets".into(), "credit_macro".into()],
            default_scenarios: vec!["election_sweep_cluster".into(), "recession_joint_collapse".into(), "uma_dispute_freeze".into(), "stablecoin_depeg".into()],
            key_workflows: vec!["Resolution Rule Ambiguity Audit".into(), "CLV & Excess-Brier Calibration".into(), "Combinatorial & Cross-Venue Arb".into(), "Correlated Fractional Kelly Ticket".into()],
        },
        VerticalPack {
            id: "commodities".into(),
            name: "Commodities, Energy, Power & Physical Trading".into(),
            asset_class: "commodity".into(),
            target_desks: "Physical trading houses, commodity hedge funds, power/gas/metals/ags & freight desks".into(),
            summary: "Flow-conservation physical S&D graph & balance sheets, EIA/USDA/LME/AIS/ECMWF/ISO-RTO pollers, forward-curve & crack/crush/spark spread models, CTRM physical-paper recon, SPAN margin squeeze simulation, and CFTC/OFAC guardrails.".into(),
            redline_profile: "isda_tariff".into(),
            risk_model: "commodity_curve_basis_and_sd".into(),
            margin_model: "span_irm_variation_squeeze".into(),
            compliance_rules: vec!["cftc_ice_cme_position_limits".into(), "fnd_delivery_guardrail".into(), "ofac_vessel_sanctions".into(), "remit_ferc_surveillance".into()],
            roles: vec!["sd_analyst".into(), "curve_strategist".into(), "physical_recon".into(), "red_team".into(), "reviewer".into()],
            mcp_servers: vec!["commodities".into(), "warehouse".into()],
            default_scenarios: vec!["hormuz_chokepoint_closure".into(), "ercot_eu_freeze".into(), "refinery_fcc_outage".into(), "backwardation_vm_squeeze".into()],
            key_workflows: vec!["Formula-Verified S&D Balance Sheet".into(), "3-2-1 Crack / Clean Spark / Crush".into(), "Physical vs Paper Hedge Recon".into(), "Offtake / PPA / Tariff Redline".into()],
        },
        VerticalPack {
            id: "credit".into(),
            name: "Credit, Distressed & Special Situations".into(),
            asset_class: "credit".into(),
            target_desks: "Distressed/LME credit funds, leveraged-finance desks, CLO managers & restructuring teams".into(),
            summary: "Credit-agreement & indenture LME trap matrices (J.Crew/Serta/Chewy/double-dip), OpCo/HoldCo guarantor boxes, EV recovery waterfalls, PACER/ISDA DC/TRACE monitoring, DV01/CS01/JTD risk, and private-side NDA/cleansing wall-crossing.".into(),
            redline_profile: "credit_indenture".into(),
            risk_model: "credit_dv01_cs01_jtd".into(),
            margin_model: "repo_haircut_and_isda_simm".into(),
            compliance_rules: vec!["private_side_wall_cross".into(), "nda_cleansing_timer".into(), "mnpi_lender_barrier".into()],
            roles: vec!["covenant_counsel".into(), "restructuring_analyst".into(), "red_team".into(), "reviewer".into(), "auditor".into()],
            mcp_servers: vec!["credit_macro".into(), "warehouse".into()],
            default_scenarios: vec!["spread_widening_250bps".into(), "default_jump_35pct_recovery".into(), "refi_wall_freeze".into(), "lme_priming_shock".into()],
            key_workflows: vec!["LME Covenant Loophole Matrix".into(), "EV Recovery & Fulcrum Waterfall".into(), "RSA / DIP Amendment Redline".into(), "Private-Side Cleansing Audit".into()],
        },
        VerticalPack {
            id: "macro-fx".into(),
            name: "Rates, Sovereign Debt & Global Macro / FX".into(),
            asset_class: "rates_macro_fx".into(),
            target_desks: "Global macro funds, sovereign/rates desks, central-bank watchers & FX carry/basis traders".into(),
            summary: "Word-by-word FOMC/ECB/BoJ/QRA statement redlining, vintage ALFRED macro nowcasting without revision look-ahead, yield-curve KRD/carry/CIP basis risk, sovereign auction pollers, and regime-break stress scenarios.".into(),
            redline_profile: "central_bank_statement".into(),
            risk_model: "rates_krd_and_fx_cip".into(),
            margin_model: "clearinghouse_irs_and_fx_im".into(),
            compliance_rules: vec!["sovereign_sanctions_screen".into(), "fx_global_code_audit".into()],
            roles: vec!["macro_strategist".into(), "central_bank_watcher".into(), "red_team".into(), "judge".into()],
            mcp_servers: vec!["credit_macro".into(), "market_data".into()],
            default_scenarios: vec!["bear_steepener_100bps".into(), "stagflation_shock".into(), "jpy_carry_unwind".into(), "sovereign_spread_blowout".into()],
            key_workflows: vec!["FOMC/ECB/BoJ Statement Redline".into(), "Vintage Macro Nowcast Calibration".into(), "KRD & FX Cross-Currency Basis".into()],
        },
        VerticalPack {
            id: "volatility".into(),
            name: "Volatility, Derivatives & Structured Products".into(),
            asset_class: "volatility".into(),
            target_desks: "Vol hedge funds, options/dispersion desks, convertible-arb & structured-product teams".into(),
            summary: "Bitemporal vol surfaces, higher-order Greeks (vanna/volga/charm/speed/zomma), calendar/butterfly arbitrage-free verification, event-vol decomposition, dispersion monitors, and convertible/autocallable term-sheet parsing.".into(),
            redline_profile: "isda_tariff".into(),
            risk_model: "vol_surface_higher_greeks".into(),
            margin_model: "tims_occ_and_isda_simm".into(),
            compliance_rules: vec!["no_arb_surface_gate".into(), "strike_pin_expiry_alert".into()],
            roles: vec!["vol_quant".into(), "structurer".into(), "red_team".into(), "reviewer".into()],
            mcp_servers: vec!["market_data".into(), "warehouse".into()],
            default_scenarios: vec!["spot_down_vol_up_vanna".into(), "correlation_to_one_dispersion".into(), "dividend_cut_shock".into()],
            key_workflows: vec!["Higher-Order Greeks & Pin Risk".into(), "No-Arb Surface Verification".into(), "Convertible / Autocall Term Audit".into()],
        },
        VerticalPack {
            id: "private-equity".into(),
            name: "Private Equity, Venture Capital & Growth".into(),
            asset_class: "private_equity".into(),
            target_desks: "Buyout funds, growth equity, VC diligence teams & portfolio-ops groups".into(),
            summary: "500-file VDR diligence matrices, formula-verified LBO/cap-table/liquidation-preference waterfalls, monthly portfolio-company KPI monitoring with kill criteria, and citation-backed LP reporting & J-curve pacing.".into(),
            redline_profile: "credit_indenture".into(),
            risk_model: "private_pacing_dpi_tvpi".into(),
            margin_model: "unfunded_commitment_liquidity".into(),
            compliance_rules: vec!["vdr_confidentiality_pod".into(), "sec_marketing_rule_check".into()],
            roles: vec!["diligence_lead".into(), "qoe_modeler".into(), "red_team".into(), "reviewer".into()],
            mcp_servers: vec!["warehouse".into()],
            default_scenarios: vec!["exit_multiple_compression".into(), "churn_spike_cohort".into(), "refi_rate_stepup".into()],
            key_workflows: vec!["VDR Research Matrix".into(), "Cap-Table & LBO Waterfall".into(), "Board-Pack KPI Kill Criteria".into(), "Citation-Backed LP Letter".into()],
        },
        VerticalPack {
            id: "real-estate".into(),
            name: "Real Estate, Infrastructure & Project Finance".into(),
            asset_class: "real_estate".into(),
            target_desks: "REPE, REITs, data-center/energy infrastructure funds & real-estate debt desks".into(),
            summary: "Parallel commercial/data-center lease abstracting & rent-roll reconciliation, zoning/ESA/EPC/PPA redlining, NOI/WALT/DSCR/LTV & refi-wall stress models, and tenant-to-parent-credit submarket graphs.".into(),
            redline_profile: "lease_agreement".into(),
            risk_model: "real_estate_noi_refi_wall".into(),
            margin_model: "dscr_ltv_covenant_headroom".into(),
            compliance_rules: vec!["environmental_title_gate".into(), "tenant_concentration_cap".into()],
            roles: vec!["lease_abstractor".into(), "infra_modeler".into(), "red_team".into(), "reviewer".into()],
            mcp_servers: vec!["warehouse".into(), "commodities".into()],
            default_scenarios: vec!["cap_rate_plus_150bps".into(), "anchor_tenant_default".into(), "floating_cap_expiry".into()],
            key_workflows: vec!["Lease Abstract Matrix".into(), "Rent-Roll Cash Recon".into(), "Refi-Wall & DSCR Stress".into()],
        },
        VerticalPack {
            id: "crypto".into(),
            name: "Crypto, Digital Assets & DeFi".into(),
            asset_class: "crypto_defi".into(),
            target_desks: "Liquid token funds, crypto basis/market-making desks & DeFi risk teams".into(),
            summary: "On-chain/protocol/governance MCP connectors, smart-contract & DAO proposal redlining with exploit red-teaming, bitemporal token-unlock schedules, perp-basis/liquidation/depeg risk, and 24/7 wallet-cluster sanctions screening.".into(),
            redline_profile: "smart_contract".into(),
            risk_model: "crypto_basis_liquidation_depeg".into(),
            margin_model: "cross_margin_liq_distance".into(),
            compliance_rules: vec!["ofac_wallet_cluster_screen".into(), "venue_custodian_cap".into(), "worm_24_7_audit".into()],
            roles: vec!["protocol_auditor".into(), "onchain_analyst".into(), "red_team".into(), "reviewer".into()],
            mcp_servers: vec!["crypto_onchain".into()],
            default_scenarios: vec!["stablecoin_depeg_10pct".into(), "weekend_liquidation_cascade".into(), "bridge_oracle_exploit".into()],
            key_workflows: vec!["Governance & Contract Upgrade Redline".into(), "Token Unlock Overhang Ledger".into(), "Perp-Basis & Liquidation Monitor".into()],
        },
        VerticalPack {
            id: "alternatives".into(),
            name: "Biotech, Litigation Finance & Cat Bonds (ILS)".into(),
            asset_class: "biotech".into(),
            target_desks: "Healthcare/biotech royalty funds, litigation-finance funds & ILS/reinsurance desks".into(),
            summary: "ClinicalTrials/FDA AdComm endpoint & rNPV verification, PACER/PTAB/ITC docket redlining & milestone Kelly sizing, and cat-bond attachment/exhaustion trigger parsing with NOAA/USGS exceedance-probability loss curves.".into(),
            redline_profile: "clinical_protocol".into(),
            risk_model: "milestone_rnpv_and_cat_ep".into(),
            margin_model: "trapped_collateral_and_milestone_reserve".into(),
            compliance_rules: vec!["fda_adcomm_source_bind".into(), "court_docket_provenance".into(), "peak_peril_aggregation_cap".into()],
            roles: vec!["trial_analyst".into(), "docket_counsel".into(), "cat_modeler".into(), "red_team".into(), "judge".into()],
            mcp_servers: vec!["prediction_markets".into(), "credit_macro".into()],
            default_scenarios: vec!["fda_crl_rejection".into(), "summary_judgment_loss".into(), "cat5_florida_landfall".into()],
            key_workflows: vec!["Clinical Endpoint & rNPV Audit".into(), "Docket Redline & Milestone Sizing".into(), "Cat-Bond Trigger & PML Loss Curve".into()],
        },
    ]
}

pub fn find_pack(id: &str) -> Option<VerticalPack> {
    builtin_packs()
        .into_iter()
        .find(|p| p.id.eq_ignore_ascii_case(id) || p.asset_class.eq_ignore_ascii_case(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eleven_vertical_packs_are_well_formed() {
        let packs = builtin_packs();
        assert_eq!(packs.len(), 11);
        assert!(find_pack("prediction-markets").is_some());
        assert!(find_pack("commodities").is_some());
        assert!(find_pack("credit").is_some());
        for p in &packs {
            assert!(!p.roles.is_empty());
            assert!(!p.compliance_rules.is_empty());
            assert!(!p.key_workflows.is_empty());
        }
    }
}
