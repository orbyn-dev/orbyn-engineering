use super::{CandidateRejection::*, Outcome::*, *};

fn u(p: &str, c: &str, h: bool) -> SourceUnit {
    SourceUnit {
        path: p.into(),
        content: c.into(),
        is_extracted_helper: h,
    }
}
fn p(s: &str) -> Vec<SourceUnit> {
    vec![u("client.rs", s, false)]
}

fn c(id: &str, units: Vec<SourceUnit>, cancel: bool, unc: bool, ms: u64) -> ComplexityCandidate {
    let evidence = BehavioralEvidence {
        functional: PropertyVerdict::Passed,
        cancellation: if cancel {
            PropertyVerdict::Passed
        } else {
            PropertyVerdict::Failed
        },
        coverage: if unc {
            PropertyVerdict::Failed
        } else {
            PropertyVerdict::Passed
        },
        timeout_budget: if ms <= 100 {
            PropertyVerdict::Passed
        } else {
            PropertyVerdict::Failed
        },
        checks_disagreed: unc,
        elapsed_ms: Some(ms),
        timeout_budget_ms: Some(100),
        failed_checks: vec![],
    };
    ComplexityCandidate {
        id: id.into(),
        units,
        evidence,
    }
}

const BASE: &str = "\
fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(1); } i += 1; } Err(\"x\") }\n\
fn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(2); } i += 1; } Err(\"x\") }";
const HELPER: &str = "fn retry(c: bool, n: u32, ok: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(ok); } i += 1; } Err(\"x\") }";

#[test]
fn pilot_6022_evaluates_all_five_candidate_classes() {
    let ph = |s, h| vec![u("client.rs", s, false), u("helper.rs", h, true)];
    let calls = "fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 1) }\nfn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 2) }";
    let nc = "fn f(a: u32) -> u32 { for i in 0..a { if i == 1 { return 1; } } 0 }";
    let sh = "fn u() { h1(); }\nfn o() { h2(); }";
    let cands = [
        c("1-unchanged", p(BASE), true, false, 40),
        c("2-shared-helper", ph(calls, HELPER), true, false, 40),
        c("3-no-cancel", p(nc), false, false, 40),
        c("4-shuffled", ph(sh, BASE), true, false, 40),
        c("5-uncertain", ph(calls, HELPER), true, true, 40),
    ];
    let r = evaluate_candidates(&p(BASE), &cands, &ComplexityPolicy::default());
    assert!(r.human_adoption_required && r.baseline_metrics.total_decision_points == 12);
    assert_eq!(r.recommended_candidate_id, Some("2-shared-helper".into()));
    assert_eq!(r.evaluations[0].outcome, Rejected(InsufficientReduction));
    assert_eq!(r.evaluations[1].outcome, RecommendedForHumanAdoption);
    assert_eq!(r.evaluations[2].outcome, Rejected(BehavioralRegression));
    let shuf = Rejected(ComplexityShuffledIntoHelpers);
    assert_eq!(r.evaluations[3].outcome, shuf);
    assert_eq!(r.evaluations[4].outcome, UncertainKeepBaseline);
    let m3 = &r.evaluations[3].metrics;
    assert_eq!(r.evaluations[1].metrics.helper_decision_points, 6);
    assert_eq!(m3.primary_decision_points, 0);
    assert_eq!(m3.helper_decision_points, 12);
    assert!(r.evaluations[4].rationale.contains("disagreed=true"));
    assert!(r.summary.contains("human_adoption_required=true"));
}

#[test]
fn ignores_comments_strings_lifetimes_and_enforces_budget_deps_serde() {
    let sample = r##"mod only_here; use only_here::a; mod local_m; use serde::Serialize; use std::fmt; use ::anyhow::Result; use foo as bar; use {baz::X}; use local_m::a; use ::local_m::b;
// if while for loop && || ? catch
/* nested /* if && || */ match x { 1 => {} } */
fn parse<'a>(s: &'a str) -> impl Sized + use<'a> {
    let raw = r#"if while && || ? match x { _ => {} }"#; let lit = "if && || ? catch"; let mb = '🦀'; let q = ['\'','"'];
    if q[0] == '\'' && q[1] == '"' && mb != '\'' {
        match s.len() { 0 => Ok(0), _ if !raw.is_empty() || !lit.is_empty() => Ok(1), _ => Err(()) }
    } else { Err(()) }
}"##;
    let m = measure_source_set(&p(sample));
    assert!(m.function_count == 1 && m.total_decision_points == 8 && m.max_nesting_depth == 3);
    assert!(m.external_dependencies == ["anyhow", "baz", "foo", "local_m", "serde"]);
    let c1 = c("over-budget", p("fn f() -> u32 { 1 }"), true, false, 150);
    let c2 = c("adds-dep", p("use anyhow::X;\nfn f() {}"), true, false, 40);
    let r = evaluate_candidates(&p(BASE), &[c1, c2], &ComplexityPolicy::default());
    assert!(r.recommended_candidate_id.is_none());
    assert_eq!(r.evaluations[0].outcome, Rejected(TimeoutBudgetExceeded));
    assert_eq!(r.evaluations[1].outcome, Rejected(AddedDependencies));
    let j = serde_json::to_string(&r).unwrap();
    let d: ComplexityComparisonReport = serde_json::from_str(&j).unwrap();
    assert_eq!(d, r);
}

#[test]
fn unknown_required_properties_block_adoption_with_inconclusive_verdict() {
    let ph = |s, h| vec![u("client.rs", s, false), u("helper.rs", h, true)];
    let calls = "fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 1) }\nfn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 2) }";
    let missing_cand = ComplexityCandidate {
        id: "unknown-cancel-cov".into(),
        units: ph(calls, HELPER),
        evidence: BehavioralEvidence {
            functional: PropertyVerdict::Passed,
            cancellation: PropertyVerdict::Unknown,
            coverage: PropertyVerdict::Unknown,
            timeout_budget: PropertyVerdict::Passed,
            checks_disagreed: false,
            elapsed_ms: Some(15),
            timeout_budget_ms: Some(100),
            failed_checks: vec![],
        },
    };
    let r = evaluate_candidates(&p(BASE), &[missing_cand], &ComplexityPolicy::default());
    assert!(r.recommended_candidate_id.is_none());
    let eval = &r.evaluations[0];
    assert_eq!(eval.outcome, InconclusiveMissingEvidence);
    assert_eq!(
        eval.unknown_properties,
        vec!["cancellation".to_string(), "coverage".to_string()]
    );
    assert_eq!(eval.functional_verdict, PropertyVerdict::Passed);
    assert_eq!(eval.cancellation_verdict, PropertyVerdict::Unknown);
    assert_eq!(eval.coverage_verdict, PropertyVerdict::Unknown);
    assert_eq!(eval.performance_verdict, PropertyVerdict::Passed);
}

#[test]
fn typescript_imports_track_external_packages_across_helpers() {
    let units = [
        u(
            "main.ts",
            r#"
            import { parse } from 'parser/lib';
            import type {
                Options
            } from "@scope/tools/options";
            import 'polyfill';
            export * from "parser";
            import './local';
            import path from 'node:path';
            // import 'comment';
            const text = "import 'string'";
            const use = require('commonjs');
        "#,
            false,
        ),
        u(
            "view.tsx",
            r#"
            const view = import(/* chunk */ "lazy/view");
            import "../local";
            /* require("comment") */
        "#,
            true,
        ),
    ];
    assert_eq!(
        measure_source_set(&units).external_dependencies,
        ["@scope/tools", "commonjs", "lazy", "parser", "polyfill"]
    );
}

#[test]
fn reducing_typescript_decisions_by_importing_a_package_is_rejected() {
    let baseline = [u("client.ts", "if (x) { if (y) run(); }", false)];
    let candidate = c(
        "external",
        vec![u("client.ts", "import { run } from 'lib'; run();", false)],
        true,
        false,
        10,
    );
    let report = evaluate_candidates(&baseline, &[candidate], &ComplexityPolicy::default());
    assert_eq!(report.evaluations[0].outcome, Rejected(AddedDependencies));
    assert_eq!(report.evaluations[0].added_dependencies, ["lib"]);
}
