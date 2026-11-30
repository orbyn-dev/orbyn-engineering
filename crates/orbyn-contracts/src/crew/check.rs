//! One verifiable check. It sits inside an answer key, a contract fact or a claim and
//! has no id of its own. Only the core runs it.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use super::common::{CrewError, Verdict, text, within};
use super::text::{CrewId, CrewLoopbackUrl, CrewPath, CrewPathPattern, CrewShortText, CrewToken};

wire_enum! {
pub enum CheckKind {
    Command,
    Test,
    Lint,
    Typecheck,
    CustomScript,
    FileScope,
    DiffSize,
    Schema,
    HttpProbe,
    Preview,
    VisualCompare,
    RepoRequired,
    Manual,
    ScreenshotOnly,
    AccessibilityAudit,
    PerformanceBudget,
    SecretScan,
    LicenceScan,
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct CrewCheck {
    pub id: CrewId,
    pub kind: CheckKind,
    /// The shape depends on `kind`; [`CrewCheck::typed_params`] reads it.
    pub params: Value,
    pub proves: CrewShortText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub does_not_prove: Option<CrewShortText>,
}
}

/// The exact command. `expect_exit` defaults to 0.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunParams {
    pub run: String,
    #[serde(default)]
    pub expect_exit: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileScopeParams {
    pub only: Vec<CrewPathPattern>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiffSizeParams {
    #[serde(default)]
    pub max_files: Option<u64>,
    #[serde(default)]
    pub max_lines: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchemaParams {
    pub schema: CrewPath,
    pub instance: CrewPath,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpProbeParams {
    pub url: CrewLoopbackUrl,
    pub expect_status: u16,
}

/// A page that must load, served by the key's own command: it passes with an HTTP 200 and no error-level console message
/// or uncaught exception in the 5 seconds after load. `serve` runs in the task's worktree like a `command` check and is
/// stopped when the page has been seen.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewParams {
    pub serve: String,
    pub url: CrewLoopbackUrl,
    #[serde(default)]
    pub screenshot: Option<bool>,
}

/// An accessibility impact level. The audit's own bar is `serious`; only `moderate` is stricter
/// than it, and every other value leaves the bar where it is, so a key can never lower it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuditImpact {
    Minor,
    Moderate,
    Serious,
    Critical,
}

/// A page that must load.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageParams {
    pub url: CrewLoopbackUrl,
    #[serde(default)]
    pub screenshot: Option<bool>,
    /// The failing bar an `accessibility_audit` asks for. `moderate` makes moderate violations fail
    /// too; `minor`, `serious` and `critical` keep the default `serious` bar.
    #[serde(default)]
    pub impact: Option<AuditImpact>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualParams {
    /// A name for the frame, shown with the result.
    pub frame: CrewShortText,
    /// The baseline PNG, a repository file the answer key protects (the worker cannot rewrite it).
    pub baseline: CrewPath,
    /// The command that serves the page, as for a `preview`.
    pub serve: String,
    pub url: CrewLoopbackUrl,
    /// The share of differing pixels that still passes, in thousandths. It can only tighten [`DEFAULT_TOLERANCE_PERMILLE`].
    #[serde(default)]
    pub tolerance_permille: Option<u32>,
}

/// The share of differing pixels a `visual_compare` allows when the key does not tighten it: 0.1%.
pub const DEFAULT_TOLERANCE_PERMILLE: u32 = 1;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetParams {
    /// The command that serves the page, as for a `preview`.
    pub serve: String,
    pub url: CrewLoopbackUrl,
    /// One of [`BUDGET_METRICS`]; the unit is in its name.
    pub metric: CrewToken,
    pub max: u64,
}

/// The metrics a `performance_budget` can bound: counts and bytes, measured exactly, and `lcp_ms`, the one timing metric.
pub const BUDGET_METRICS: [&str; 4] = ["total_bytes", "js_bytes", "dom_nodes", "lcp_ms"];

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedParams {
    #[serde(default)]
    pub name: Option<CrewShortText>,
    #[serde(default)]
    pub note: Option<CrewShortText>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmptyParams {}

/// A check's `params`, read by its `kind`.
#[derive(Clone, Debug, PartialEq)]
pub enum CheckParams {
    Run(RunParams),
    FileScope(FileScopeParams),
    DiffSize(DiffSizeParams),
    Schema(SchemaParams),
    HttpProbe(HttpProbeParams),
    Preview(PreviewParams),
    Page(PageParams),
    Visual(VisualParams),
    Budget(BudgetParams),
    Named(NamedParams),
    Empty(EmptyParams),
}

fn read<T: serde::de::DeserializeOwned>(kind: CheckKind, params: &Value) -> Result<T, CrewError> {
    if !params.is_object() {
        return Err(CrewError::invalid(format!(
            "params: a {kind:?} check takes an object"
        )));
    }
    serde_path_to_error::deserialize(params).map_err(|e| {
        CrewError::invalid(format!(
            "params: {kind:?} check, {}: {}",
            e.path(),
            e.inner()
        ))
    })
}

impl CrewCheck {
    /// Reads `params` as the shape its `kind` requires.
    pub fn typed_params(&self) -> Result<CheckParams, CrewError> {
        use CheckKind::*;
        let (kind, params) = (self.kind, &self.params);
        Ok(match kind {
            Command | Test | Lint | Typecheck | CustomScript => {
                CheckParams::Run(read(kind, params)?)
            }
            FileScope => CheckParams::FileScope(read(kind, params)?),
            DiffSize => CheckParams::DiffSize(read(kind, params)?),
            Schema => CheckParams::Schema(read(kind, params)?),
            HttpProbe => CheckParams::HttpProbe(read(kind, params)?),
            Preview => CheckParams::Preview(read(kind, params)?),
            ScreenshotOnly | AccessibilityAudit => CheckParams::Page(read(kind, params)?),
            VisualCompare => CheckParams::Visual(read(kind, params)?),
            PerformanceBudget => CheckParams::Budget(read(kind, params)?),
            RepoRequired | Manual => CheckParams::Named(read(kind, params)?),
            SecretScan | LicenceScan => CheckParams::Empty(read(kind, params)?),
        })
    }

    /// The command a run-kind check executes, which is part of the answer key.
    pub fn command(&self) -> Option<String> {
        match self.typed_params() {
            Ok(CheckParams::Run(run)) => Some(run.run),
            _ => None,
        }
    }

    pub fn validate(&self) -> Verdict {
        match self.typed_params()? {
            CheckParams::Run(p) => text("run", &p.run, 1000)?,
            CheckParams::FileScope(p) => super::common::count("only", p.only.len(), 1, 256)?,
            CheckParams::DiffSize(p) if p.max_files.is_none() && p.max_lines.is_none() => {
                return Err(CrewError::invalid(
                    "params: a diff_size check sets max_files or max_lines",
                ));
            }
            CheckParams::Budget(p) => {
                text("serve", &p.serve, 1000)?;
                if !BUDGET_METRICS.contains(&p.metric.as_str()) {
                    return Err(CrewError::invalid(format!(
                        "params: metric is one of {}",
                        BUDGET_METRICS.join(", ")
                    )));
                }
                if p.max == 0 {
                    return Err(CrewError::invalid("params: max is at least 1"));
                }
            }
            CheckParams::Preview(p) => text("serve", &p.serve, 1000)?,
            CheckParams::HttpProbe(p) => within("expect_status", p.expect_status.into(), 100, 599)?,
            CheckParams::Visual(p) => {
                text("serve", &p.serve, 1000)?;
                if p.tolerance_permille
                    .is_some_and(|t| t > DEFAULT_TOLERANCE_PERMILLE)
                {
                    return Err(CrewError::invalid(format!(
                        "params: tolerance_permille only tightens the default of {DEFAULT_TOLERANCE_PERMILLE} (0.1% of pixels)"
                    )));
                }
            }
            _ => {}
        }
        Ok(())
    }
}
