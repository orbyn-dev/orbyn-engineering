//! Default production Bug Immunity evaluator using hardened `node` and `git` execution.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

use super::{
    ExecutionTrace, ImmunityTargetContext, ImmunityTargetEvaluator, TransferSchedule, err_trace,
};
use crate::error::{CoreError, Result};
use crate::source_control::git::git_hardened_output_capped;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
const TERMINATE_GRACE: Duration = Duration::from_secs(3);
const MAX_SOURCE_BYTES: usize = 512 * 1024;
const MAX_STDOUT_BYTES: usize = 512 * 1024;
const MAX_STDERR_BYTES: usize = 64 * 1024;
const MAX_REV_LEN: usize = 64;
const HARNESS_JS: &str = include_str!("harness.mjs");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImmunityTargetKind {
    Billing,
    Permissions,
    DiffOpenChanged,
}

impl ImmunityTargetKind {
    fn from_component_id(component_id: &str) -> Result<Self> {
        match component_id {
            "billing" => Ok(Self::Billing),
            "permissions" => Ok(Self::Permissions),
            "diff_open_changed" => Ok(Self::DiffOpenChanged),
            _ => Err(CoreError::Invalid(format!(
                "Unsupported Bug Immunity target component '{component_id}'."
            ))),
        }
    }

    fn harness_key(self) -> &'static str {
        match self {
            Self::Billing => "billing",
            Self::Permissions => "permissions",
            Self::DiffOpenChanged => "diff_open_changed",
        }
    }

    fn repo_relative_path(self) -> &'static str {
        match self {
            Self::Billing => "web/src/features/usage/orgBilling/useOrgBilling.ts",
            Self::Permissions => "web/src/features/plugins/state/permissionsBridge.ts",
            Self::DiffOpenChanged => "web/src/features/panels/diff/openChanged.ts",
        }
    }
}

/// Removes the private evaluator working directory on every exit path.
struct EvalTempDir(PathBuf);

impl EvalTempDir {
    fn create() -> Result<Self> {
        let parent = std::env::temp_dir();
        std::fs::create_dir_all(&parent).map_err(|error| {
            CoreError::Internal(format!(
                "Could not create Bug Immunity temp parent directory: {error}."
            ))
        })?;
        let dir = parent.join(format!("orbyn-immunity-eval-{}", crate::util::new_id()));
        let builder = &mut std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).map_err(|error| {
            CoreError::Internal(format!(
                "Could not create Bug Immunity temp directory: {error}."
            ))
        })?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for EvalTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Default production [`ImmunityTargetEvaluator`] executing real repository targets via Node.js.
#[derive(Debug, Clone)]
pub struct ProcessImmunityTargetEvaluator {
    node_program: String,
    timeout: Duration,
}

impl Default for ProcessImmunityTargetEvaluator {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessImmunityTargetEvaluator {
    pub fn new() -> Self {
        Self {
            node_program: "node".to_owned(),
            timeout: DEFAULT_TIMEOUT,
        }
    }

    pub fn with_config(node_program: impl Into<String>, timeout: Duration) -> Self {
        Self {
            node_program: node_program.into(),
            timeout,
        }
    }

    async fn run_node_harness(
        &self,
        target: ImmunityTargetKind,
        ts_source: &str,
        schedule: &TransferSchedule,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<ExecutionTrace> {
        if self.node_program.trim().is_empty() {
            return Err(unavailable_runtime("node", "empty runtime program"));
        }
        if *cancel.borrow() {
            return Ok(err_trace());
        }

        let temp = EvalTempDir::create()?;
        let harness_path = temp.path().join("harness.mjs");
        tokio::fs::write(&harness_path, HARNESS_JS).await?;

        let payload = serde_json::to_vec(&serde_json::json!({
            "target": target.harness_key(),
            "tsSource": ts_source,
            "schedule": schedule,
        }))?;

        let mut command = tokio::process::Command::new(&self.node_program);
        crate::host::child_env::for_tool(command.as_std_mut());
        command
            .arg(&harness_path)
            .current_dir(temp.path())
            .env("ORBYN_IMMUNITY_TEMP_ROOT", temp.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = crate::host::process::ManagedChild::spawn(command)
            .map_err(|error| unavailable_runtime(&self.node_program, &error.to_string()))?;

        let stdin = child.child_mut().stdin.take();
        let stdout = child.child_mut().stdout.take().ok_or_else(|| {
            CoreError::Unreadable("Bug Immunity harness has no stdout pipe.".into())
        })?;
        let stderr = child.child_mut().stderr.take().ok_or_else(|| {
            CoreError::Unreadable("Bug Immunity harness has no stderr pipe.".into())
        })?;

        let write_task = tokio::spawn(async move {
            if let Some(mut pipe) = stdin
                && pipe.write_all(&payload).await.is_ok()
            {
                let _ = pipe.shutdown().await;
            }
        });
        let out_task = tokio::spawn(read_bounded(stdout, MAX_STDOUT_BYTES));
        let err_task = tokio::spawn(read_bounded(stderr, MAX_STDERR_BYTES));

        enum Waited {
            Exit(std::io::Result<std::process::ExitStatus>),
            Timeout,
            Cancelled,
        }

        let waited = tokio::select! {
            res = tokio::time::timeout(self.timeout, child.wait()) => match res {
                Ok(status) => Waited::Exit(status),
                Err(_) => Waited::Timeout,
            },
            _ = wait_cancelled(&mut cancel) => Waited::Cancelled,
        };

        let status = match waited {
            Waited::Exit(Ok(status)) => {
                drop(child);
                status
            }
            Waited::Exit(Err(error)) => {
                child.terminate();
                drop(child);
                out_task.abort();
                err_task.abort();
                write_task.abort();
                return Err(CoreError::Unreadable(format!(
                    "Bug Immunity evaluator wait failed: {error}."
                )));
            }
            Waited::Timeout => {
                child.terminate();
                let _ = tokio::time::timeout(TERMINATE_GRACE, child.wait()).await;
                drop(child);
                out_task.abort();
                err_task.abort();
                write_task.abort();
                return Err(CoreError::Refused {
                    status: 504,
                    code: "immunity_evaluation_timed_out",
                    message: "Bug Immunity target evaluation exceeded its time limit.".into(),
                    detail: serde_json::json!({
                        "timeoutMs": u64::try_from(self.timeout.as_millis()).unwrap_or(u64::MAX),
                    }),
                });
            }
            Waited::Cancelled => {
                child.terminate();
                let _ = tokio::time::timeout(TERMINATE_GRACE, child.wait()).await;
                drop(child);
                out_task.abort();
                err_task.abort();
                write_task.abort();
                return Ok(err_trace());
            }
        };

        let (stdout_bytes, overflow) = out_task.await.unwrap_or((Vec::new(), false));
        let (stderr_bytes, _) = err_task.await.unwrap_or((Vec::new(), false));
        let _ = write_task.await;

        if overflow {
            return Err(CoreError::Unreadable(
                "Bug Immunity target harness output exceeded the byte limit.".into(),
            ));
        }
        if !status.success() {
            let detail = diagnostic(&String::from_utf8_lossy(&stderr_bytes), 240);
            let msg = if detail.is_empty() {
                "Bug Immunity target harness exited with a non-zero status.".to_owned()
            } else {
                format!("Bug Immunity target harness failed: {detail}")
            };
            return Err(CoreError::Unreadable(msg));
        }

        serde_json::from_slice(&stdout_bytes).map_err(|error| {
            CoreError::Unreadable(format!(
                "Bug Immunity target harness returned invalid trace JSON: {error}."
            ))
        })
    }
}

#[async_trait]
impl ImmunityTargetEvaluator for ProcessImmunityTargetEvaluator {
    async fn execute(
        &self,
        _schedule: &TransferSchedule,
        _cancel: watch::Receiver<bool>,
    ) -> Result<ExecutionTrace> {
        Err(CoreError::Invalid(
            "Bug Immunity target evaluation requires a trusted project context.".into(),
        ))
    }

    async fn execute_with_context(
        &self,
        ctx: &ImmunityTargetContext,
        schedule: &TransferSchedule,
        cancel: watch::Receiver<bool>,
    ) -> Result<ExecutionTrace> {
        if *cancel.borrow() {
            return Ok(err_trace());
        }
        let target = ImmunityTargetKind::from_component_id(&ctx.component_id)?;
        let ts_source = load_target_source(ctx, target).await?;
        self.run_node_harness(target, &ts_source, schedule, cancel)
            .await
    }
}

fn unavailable_runtime(program: &str, detail: &str) -> CoreError {
    CoreError::Refused {
        status: 503,
        code: "immunity_runtime_unavailable",
        message: format!(
            "Node.js runtime '{program}' is unavailable for Bug Immunity evaluation: {detail}"
        ),
        detail: serde_json::json!({ "runtime": "node" }),
    }
}

fn validate_revision(rev: &str) -> Result<&str> {
    let valid = !rev.is_empty()
        && rev.chars().count() <= MAX_REV_LEN
        && rev
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && !rev.ends_with('.')
        && !rev.contains("..")
        && !rev.chars().any(char::is_control)
        && rev
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._~^-".contains(c));
    if !valid {
        return Err(CoreError::Invalid(
            "Invalid targetRevision in Bug Immunity evaluation request.".into(),
        ));
    }
    Ok(rev)
}

async fn load_target_source(
    ctx: &ImmunityTargetContext,
    target: ImmunityTargetKind,
) -> Result<String> {
    let canonical_root = crate::util::canonicalize(&ctx.project_root).map_err(|_| {
        CoreError::NotFound(
            "Trusted project folder for Bug Immunity evaluation was not found.".into(),
        )
    })?;
    if !canonical_root.is_dir() {
        return Err(CoreError::NotFound(
            "Trusted project folder for Bug Immunity evaluation is not a directory.".into(),
        ));
    }
    let rel_path = target.repo_relative_path();

    let bytes = if let Some(raw_rev) = ctx.target_revision.as_deref() {
        let rev = validate_revision(raw_rev)?;
        let (git_status, git_out) = git_hardened_output_capped(
            &canonical_root,
            &["rev-parse", "--is-inside-work-tree"],
            256,
        )
        .await?;
        if !git_status.success() || String::from_utf8_lossy(&git_out).trim() != "true" {
            return Err(CoreError::NotGit(
                "Bug Immunity revision evaluation requires a Git repository.".into(),
            ));
        }
        let spec = format!("{rev}:{rel_path}");
        let (status, out) =
            git_hardened_output_capped(&canonical_root, &["show", &spec], MAX_SOURCE_BYTES).await?;
        if !status.success() {
            let shallow = is_shallow_repo(&canonical_root).await;
            let suffix = if shallow {
                " (repository is shallow)"
            } else {
                ""
            };
            return Err(CoreError::NotFound(format!(
                "Bug Immunity fixture '{rel_path}' at revision '{rev}' is unavailable{suffix}."
            )));
        }
        out
    } else {
        let candidate = canonical_root.join(rel_path);
        let canonical_file = crate::util::canonicalize(&candidate).map_err(|_| {
            CoreError::NotFound(format!(
                "Bug Immunity fixture '{rel_path}' was not found in the project checkout."
            ))
        })?;
        if !canonical_file.starts_with(&canonical_root) || !canonical_file.is_file() {
            return Err(CoreError::NotFound(format!(
                "Bug Immunity fixture '{rel_path}' is outside or missing from the project checkout."
            )));
        }
        let meta = tokio::fs::metadata(&canonical_file).await?;
        if meta.len() > MAX_SOURCE_BYTES as u64 {
            return Err(CoreError::Unreadable(format!(
                "Bug Immunity fixture '{rel_path}' exceeds the source size cap."
            )));
        }
        tokio::fs::read(&canonical_file).await?
    };

    if bytes.is_empty() {
        return Err(CoreError::Unreadable(format!(
            "Bug Immunity fixture '{rel_path}' is empty."
        )));
    }
    String::from_utf8(bytes).map_err(|_| {
        CoreError::Unreadable(format!(
            "Bug Immunity fixture '{rel_path}' is not valid UTF-8."
        ))
    })
}

async fn is_shallow_repo(root: &Path) -> bool {
    let Ok((status, out)) =
        git_hardened_output_capped(root, &["rev-parse", "--is-shallow-repository"], 256).await
    else {
        return false;
    };
    status.success() && String::from_utf8_lossy(&out).trim() == "true"
}

fn diagnostic(raw: &str, max: usize) -> String {
    raw.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

async fn wait_cancelled(cancel: &mut watch::Receiver<bool>) {
    loop {
        if *cancel.borrow() {
            return;
        }
        if cancel.changed().await.is_err() {
            std::future::pending::<()>().await;
            return;
        }
    }
}

async fn read_bounded(mut reader: impl AsyncRead + Unpin, limit: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => return (out, false),
            Ok(n) => {
                if out.len() + n > limit {
                    return (out, true);
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(_) => return (out, false),
        }
    }
}
