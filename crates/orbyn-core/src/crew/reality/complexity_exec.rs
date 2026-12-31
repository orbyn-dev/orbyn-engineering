//! Read-only isolated candidate check executor for Reality complexity reduction.
//! Clones revisions via `git clone --no-hardlinks` (`git_hardened_capped`), runs allowlisted
//! commands through `host::child_env::for_tool` + `ManagedChild`, never mutating the repo.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use orbyn_contracts::{PropertyVerdict, RealityComplexityReport};
use orbyn_crew::complexity::{BehavioralEvidence, ComplexityPolicy};
use tokio::sync::watch;

use super::Core;
use super::complexity::{
    check_cancelled, check_local_script_path, check_node_paths, check_safe_args, git_read,
    ok_cargo_arg, ok_node_arg, resolve_commit, wait_cancelled,
};
use super::complexity_wire::{build_wire_report, merge_stored_failure};
use crate::crew::verification::{cargo_tests_passed, node_tests_passed};
use crate::error::{CoreError, Result};
use crate::host::process::{CappedOutputError, ManagedChild};
use crate::util::{canonicalize, new_id};

const MAX_CLONE_BYTES: usize = 512 * 1024;
const MAX_STREAM_BYTES: usize = 1024 * 1024;
const MAX_TIMEOUT_MS: u64 = 86_400_000;

/// Allowlisted command kinds for isolated candidate evaluation (no shell interpreters).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovedCheckCommand {
    CargoTest {
        args: Vec<String>,
    },
    NodeTest {
        args: Vec<String>,
    },
    LocalScript {
        relative_path: String,
        args: Vec<String>,
    },
}

/// Check suite executed inside a disposable clone of a candidate revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolatedCheckSpec {
    pub functional: ApprovedCheckCommand,
    pub cancellation: Option<ApprovedCheckCommand>,
    pub coverage: Option<ApprovedCheckCommand>,
    pub timeout_budget_ms: u64,
}

/// Measured process outcome and tri-state [`BehavioralEvidence`] from isolated execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolatedCheckOutput {
    pub resolved_commit: String,
    pub functional_exit_code: Option<i32>,
    pub cancellation_exit_code: Option<i32>,
    pub coverage_exit_code: Option<i32>,
    pub elapsed_ms: u64,
    pub timed_out: bool,
    pub evidence: BehavioralEvidence,
}

struct IsolatedDir(PathBuf);
impl IsolatedDir {
    fn new() -> Result<Self> {
        let raw = std::env::temp_dir().join(format!("orbyn-cx-exec-{}", new_id()));
        let builder = &mut std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&raw)?;
        let root = canonicalize(&raw)?;
        std::fs::create_dir_all(root.join("home"))?;
        std::fs::create_dir_all(root.join("target"))?;
        Ok(Self(root))
    }
}
impl Drop for IsolatedDir {
    fn drop(&mut self) {
        for i in 0..5 {
            if std::fs::remove_dir_all(&self.0).is_ok() || i == 4 {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn inv(msg: impl Into<String>) -> CoreError {
    CoreError::Invalid(msg.into())
}

impl ApprovedCheckCommand {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::CargoTest { args } => check_safe_args(args, "cargoTest", ok_cargo_arg),
            Self::NodeTest { args } => check_safe_args(args, "nodeTest", ok_node_arg),
            Self::LocalScript {
                relative_path,
                args,
            } => {
                check_local_script_path(relative_path)?;
                check_safe_args(args, "localScript", |_| true)
            }
        }
    }
}

impl IsolatedCheckSpec {
    pub fn validate(&self) -> Result<()> {
        if !(1..=MAX_TIMEOUT_MS).contains(&self.timeout_budget_ms) {
            return Err(inv(format!(
                "timeoutBudgetMs must be 1..={MAX_TIMEOUT_MS}."
            )));
        }
        [
            Some(&self.functional),
            self.cancellation.as_ref(),
            self.coverage.as_ref(),
        ]
        .into_iter()
        .flatten()
        .try_for_each(ApprovedCheckCommand::validate)
    }
}

/// Checks out `revision` into a disposable clone (`git clone --no-hardlinks` via `git_hardened_capped`),
/// executes the allowlisted check suite, and returns real measured behavioral evidence.
pub async fn execute_isolated_candidate_check(
    repo_root: &Path,
    revision: &str,
    branch_only: bool,
    spec: &IsolatedCheckSpec,
    cancel: &mut watch::Receiver<bool>,
) -> Result<IsolatedCheckOutput> {
    check_cancelled(cancel)?;
    spec.validate()?;
    let canon_root = canonicalize(repo_root)?;
    let oid = resolve_commit(&canon_root, revision, branch_only, cancel).await?;
    let dir = IsolatedDir::new()?;
    let raw_co = dir.0.join("repo");
    let (src, dst) = (
        canon_root.to_string_lossy().into_owned(),
        raw_co.to_string_lossy().into_owned(),
    );
    git_read(
        &canon_root,
        &["clone", "--no-hardlinks", "--no-checkout", "--", &src, &dst],
        MAX_CLONE_BYTES,
        cancel,
    )
    .await?;
    let co = canonicalize(&raw_co)?;
    git_read(
        &co,
        &["checkout", "--detach", "--force", &oid, "--"],
        MAX_CLONE_BYTES,
        cancel,
    )
    .await?;

    let (budget, started, mut failed) = (
        Duration::from_millis(spec.timeout_budget_ms),
        Instant::now(),
        Vec::new(),
    );
    let mut codes = [None; 3];
    let mut verdicts = [PropertyVerdict::Unknown; 3];
    let mut step_timed_out = false;
    let steps = [
        ("functional", Some(&spec.functional)),
        ("cancellation", spec.cancellation.as_ref()),
        ("coverage", spec.coverage.as_ref()),
    ];
    for (idx, (label, opt)) in steps.into_iter().enumerate() {
        let Some(cmd) = opt else { continue };
        let rem = budget.saturating_sub(started.elapsed());
        let (code, to, verdict) = if rem.is_zero() {
            (None, true, PropertyVerdict::Unknown)
        } else {
            run_step(&dir.0, &co, cmd, rem, cancel).await?
        };
        if to {
            step_timed_out = true;
            break;
        }
        codes[idx] = code;
        verdicts[idx] = verdict;
        if verdict == PropertyVerdict::Failed && idx < 2 {
            failed.push(format!("isolated_{label}_failed"));
        }
    }
    let raw_ms = started.elapsed().as_millis() as u64;
    let timed_out = step_timed_out || raw_ms > spec.timeout_budget_ms;
    let elapsed_ms = if timed_out {
        raw_ms.max(spec.timeout_budget_ms.saturating_add(1))
    } else {
        raw_ms
    };
    let evidence = BehavioralEvidence {
        functional: verdicts[0],
        cancellation: verdicts[1],
        coverage: verdicts[2],
        timeout_budget: if timed_out {
            PropertyVerdict::Failed
        } else {
            PropertyVerdict::Passed
        },
        checks_disagreed: false,
        elapsed_ms: Some(elapsed_ms),
        timeout_budget_ms: Some(spec.timeout_budget_ms),
        failed_checks: failed,
    };
    Ok(IsolatedCheckOutput {
        resolved_commit: oid,
        functional_exit_code: codes[0],
        cancellation_exit_code: codes[1],
        coverage_exit_code: codes[2],
        elapsed_ms,
        timed_out,
        evidence,
    })
}

async fn run_step(
    root: &Path,
    co: &Path,
    cmd: &ApprovedCheckCommand,
    timeout: Duration,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(Option<i32>, bool, PropertyVerdict)> {
    check_cancelled(cancel)?;
    let (prog, args, is_cargo) = match cmd {
        ApprovedCheckCommand::CargoTest { args } => (
            "cargo".into(),
            [vec!["test".into()], args.clone()].concat(),
            true,
        ),
        ApprovedCheckCommand::NodeTest { args } => {
            check_node_paths(co, args)?;
            (
                "node".into(),
                [
                    vec!["--test".into(), "--test-reporter=tap".into()],
                    args.clone(),
                ]
                .concat(),
                false,
            )
        }
        ApprovedCheckCommand::LocalScript {
            relative_path,
            args,
        } => {
            let p = canonicalize(&co.join(relative_path))
                .map_err(|_| inv(format!("Script '{relative_path}' not found.")))?;
            if !p.starts_with(co) || !p.is_file() {
                return Err(inv(format!("Script '{relative_path}' escapes checkout.")));
            }
            (p.to_string_lossy().into_owned(), args.clone(), false)
        }
    };
    let home = root.join("home");
    let mut proc = tokio::process::Command::new(&prog);
    crate::host::child_env::for_tool(proc.as_std_mut());
    proc.args(&args)
        .current_dir(co)
        .env("HOME", &home)
        .env("TMPDIR", &home)
        .env("CI", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if is_cargo {
        proc.env("CARGO_TARGET_DIR", root.join("target"));
    }
    let child =
        ManagedChild::spawn(proc).map_err(|e| inv(format!("Check failed to start: {e}.")))?;
    let fut = tokio::time::timeout(
        timeout,
        child.output_capped(MAX_STREAM_BYTES, MAX_STREAM_BYTES),
    );
    tokio::select! {
        biased;
        () = wait_cancelled(cancel) => Err(inv("Complexity evaluation cancelled.")),
        res = fut => match res {
            Ok(Ok(c)) => {
                let verdict = match cmd {
                    _ if !c.status.success() => PropertyVerdict::Failed,
                    ApprovedCheckCommand::CargoTest { .. } if !cargo_tests_passed(&c.stdout) => PropertyVerdict::Unknown,
                    ApprovedCheckCommand::NodeTest { .. } if !node_tests_passed(&c.stdout) => PropertyVerdict::Unknown,
                    _ => PropertyVerdict::Passed,
                };
                Ok((c.status.code(), false, verdict))
            },
            Ok(Err(CappedOutputError::TooLarge)) => Ok((None, false, PropertyVerdict::Failed)),
            Ok(Err(CappedOutputError::Io(e))) => Err(inv(format!("Output failed: {e}."))),
            Err(_) => Ok((None, true, PropertyVerdict::Unknown)),
        },
    }
}

impl Core {
    /// Evaluates complexity reduction for a Reality run by executing allowlisted checks in
    /// disposable isolated clones (`git clone --no-hardlinks`) for every candidate branch.
    pub async fn evaluate_reality_complexity_with_isolated_checks(
        &self,
        project_id: &str,
        run_id: &str,
        spec: &IsolatedCheckSpec,
        policy: &ComplexityPolicy,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<RealityComplexityReport> {
        check_cancelled(&cancel)?;
        spec.validate()?;
        let run = self.reality_run(project_id, run_id)?;
        let owner = self.store.project(project_id)?;
        if !owner.is_git {
            return Err(CoreError::NotGit(owner.path));
        }
        let (root, receipts, selected) = (
            Path::new(&owner.path),
            self.load_candidate_gate_receipts(project_id, &run.id)?,
            run.candidates.iter().collect::<Vec<_>>(),
        );
        let mut evidence = BTreeMap::new();
        for &cand in &selected {
            let mut ev = execute_isolated_candidate_check(
                root,
                &cand.worktree_branch,
                true,
                spec,
                &mut cancel,
            )
            .await?
            .evidence;
            merge_stored_failure(cand, receipts.get(&cand.id), &mut ev);
            evidence.insert(cand.id.clone(), ev);
        }
        let report = self
            .evaluate_selected_candidates(
                project_id,
                &run,
                &selected,
                None,
                &evidence,
                policy,
                spec.timeout_budget_ms,
                &mut cancel,
            )
            .await?;
        Ok(build_wire_report(&run, &selected, &evidence, report))
    }
}
