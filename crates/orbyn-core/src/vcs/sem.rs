//! Local-only wrapper around the `sem` CLI (`v0.30.1`).
//!
//! Invocations strip cloud/network/telemetry env vars, validate inputs against
//! flag injection and path traversal, cap stdout at 4 MiB, and return typed
//! `available: false` fallbacks when `sem` is unavailable or fails.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use orbyn_contracts::{
    SemBinarySource, SemCertifyResponse, SemChangeKind, SemDiffChange, SemDiffResponse,
    SemDiffSummary, SemEntityRef, SemFindMatch, SemFindResponse, SemImpactResponse, SemStatus,
};
use serde_json::{Map, Value};
use tokio::process::Command;

use crate::app::Core;
use crate::error::{CoreError, Result};

/// Pinned `sem` release tag bundled/tested with Orbyn.
pub const SEM_PINNED_VERSION: &str = "v0.30.1";
/// Pinned `sem` commit hash matching `SEM_PINNED_VERSION`.
pub const SEM_PINNED_COMMIT: &str = "036dde8e9cbeb2e9a835a87558f9ec306415a9bf";

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 256 * 1024;
const DEFAULT_CERTIFY_RANGE: &str = "HEAD~1..HEAD";
const DEFAULT_IMPACT_DIFF_RANGE: &str = "HEAD";

const STRIPPED_ENV_VARS: &[&str] = &[
    "SEM_CLOUD",
    "SEM_CLOUD_URL",
    "SEM_CLOUD_TOKEN",
    "SEM_API_KEY",
    "SEM_TOKEN",
    "SEM_ENDPOINT",
    "SEM_RELATIONS_LOCAL",
];

/// Lookup mode for `Core::sem_find_in`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemFindMode {
    Exact,
    Callers,
    Refs,
    Context,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SemTarget {
    program: PathBuf,
    prefix: Vec<OsString>,
    source: SemBinarySource,
}

fn resolve_sem() -> std::result::Result<SemTarget, (SemBinarySource, String)> {
    if let Some(raw) = std::env::var_os("ORBYN_SEM_BIN")
        && !raw.to_string_lossy().trim().is_empty()
    {
        let path = PathBuf::from(&raw);
        if path.is_file() {
            return Ok(SemTarget {
                program: path,
                prefix: Vec::new(),
                source: SemBinarySource::EnvOverride,
            });
        }
        return Err((
            SemBinarySource::Unavailable,
            format!("ORBYN_SEM_BIN points to a missing file: {}", path.display()),
        ));
    }

    let bin_name = if cfg!(windows) { "sem.exe" } else { "sem" };
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let mut candidates = Vec::new();
        if let Some(parent) = exe_dir.parent() {
            candidates.push(parent.join("Helpers").join(bin_name));
        }
        candidates.push(exe_dir.join(bin_name));
        if let Some(parent) = exe_dir.parent() {
            candidates.push(parent.join("Resources").join("helpers").join(bin_name));
        }
        if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
            return Ok(SemTarget {
                program: found,
                prefix: Vec::new(),
                source: SemBinarySource::Bundled,
            });
        }
    }

    if let Some(resolved) = crate::host::process::resolve("sem") {
        return Ok(SemTarget {
            program: resolved.program,
            prefix: resolved.prefix,
            source: SemBinarySource::Path,
        });
    }

    Err((
        SemBinarySource::Unavailable,
        "sem binary not found (checked ORBYN_SEM_BIN, bundled helpers, and PATH).".to_owned(),
    ))
}

fn build_sem_command(target: &SemTarget, cwd: &Path, args: &[String]) -> Command {
    let mut cmd = Command::new(&target.program);
    cmd.args(&target.prefix)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::host::child_env::for_tool(cmd.as_std_mut());
    for key in STRIPPED_ENV_VARS {
        cmd.env_remove(key);
    }
    cmd.env("SEM_NO_NETWORK", "1")
        .env("SEM_NO_TELEMETRY", "1")
        .env("DO_NOT_TRACK", "1")
        .env("SEM_NO_UPDATE_CHECK", "1")
        .env("SEM_CLOUD", "0")
        .env("NO_COLOR", "1");
    cmd
}

async fn run_sem_raw(
    target: &SemTarget,
    cwd: &Path,
    args: &[String],
    timeout: Duration,
    label: &str,
) -> std::result::Result<(bool, String, String), String> {
    let cmd = build_sem_command(target, cwd, args);
    let child = crate::host::process::ManagedChild::spawn(cmd)
        .map_err(|e| format!("Failed to launch sem: {e}"))?;
    match tokio::time::timeout(
        timeout,
        child.output_capped(MAX_OUTPUT_BYTES, MAX_STDERR_BYTES),
    )
    .await
    {
        Ok(Ok(out)) => Ok((
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )),
        Ok(Err(crate::host::process::CappedOutputError::TooLarge)) => Err(format!(
            "{label} output exceeded {MAX_OUTPUT_BYTES} bytes limit."
        )),
        Ok(Err(crate::host::process::CappedOutputError::Io(e))) => {
            Err(format!("Failed while reading {label} output: {e}"))
        }
        Err(_) => Err(format!("{label} timed out after {}s.", timeout.as_secs())),
    }
}

async fn run_sem_checked(
    target: &SemTarget,
    cwd: &Path,
    args: &[String],
    label: &str,
) -> std::result::Result<String, String> {
    let (ok, stdout, stderr) = run_sem_raw(target, cwd, args, QUERY_TIMEOUT, label).await?;
    if ok {
        Ok(stdout)
    } else {
        Err(failure_detail(
            &stderr,
            &stdout,
            &format!("{label} failed."),
        ))
    }
}

fn failure_detail(stderr: &str, stdout: &str, fallback: &str) -> String {
    [stderr.trim(), stdout.trim()]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

fn canonicalize_checkout(cwd: &Path) -> Result<PathBuf> {
    let canon = crate::util::canonicalize(cwd).map_err(|_| {
        CoreError::Invalid(format!(
            "Checkout directory does not exist: {}",
            cwd.display()
        ))
    })?;
    if !canon.is_dir() {
        return Err(CoreError::Invalid(format!(
            "Checkout path is not a directory: {}",
            canon.display()
        )));
    }
    Ok(canon)
}

/// Rejects empty/whitespace strings, control bytes, and leading `-` flag injection.
pub(crate) fn validate_arg_value<'a>(label: &str, val: &'a str) -> Result<&'a str> {
    if val.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(CoreError::Invalid(format!(
            "{label} contains invalid control characters."
        )));
    }
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid(format!("{label} must not be empty.")));
    }
    if trimmed.starts_with('-') {
        return Err(CoreError::Invalid(format!(
            "{label} must not start with '-'."
        )));
    }
    Ok(trimmed)
}

/// Validates a checkout-relative file path against traversal, absolute paths, and symlink escapes.
pub(crate) fn validate_relative_file<'a>(cwd_canon: &Path, rel: &'a str) -> Result<&'a str> {
    let rel = validate_arg_value("file", rel)?;
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err(CoreError::Invalid(
            "file must be relative to the checkout.".into(),
        ));
    }
    let path = Path::new(rel);
    if path.components().any(|c| {
        matches!(
            c,
            Component::Prefix(_) | Component::RootDir | Component::ParentDir
        )
    }) {
        return Err(CoreError::Invalid(
            "file must not escape the checkout directory.".into(),
        ));
    }
    let joined = cwd_canon.join(path);
    let check_path = if joined.symlink_metadata().is_ok() {
        Some(joined)
    } else {
        std::iter::successors(joined.parent(), |p| p.parent())
            .find(|p| p.symlink_metadata().is_ok())
            .map(Path::to_path_buf)
    };
    if let Some(target) = check_path {
        let resolved = crate::util::canonicalize(&target).map_err(|_| {
            CoreError::Invalid("file path could not be resolved inside checkout.".into())
        })?;
        if !resolved.starts_with(cwd_canon) {
            return Err(CoreError::Invalid(
                "file escapes the checkout directory.".into(),
            ));
        }
    }
    Ok(rel)
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

// --- JSON decoding helpers ---

fn field<'a>(map: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .find_map(|k| map.get(*k))
        .filter(|v| !v.is_null())
}

fn opt_str(map: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    field(map, keys).and_then(Value::as_str).map(str::to_owned)
}

fn str_or_empty(map: &Map<String, Value>, keys: &[&str]) -> String {
    opt_str(map, keys).unwrap_or_default()
}

fn opt_u32(map: &Map<String, Value>, keys: &[&str]) -> Option<u32> {
    field(map, keys)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

fn lines_pair(map: &Map<String, Value>) -> (Option<u32>, Option<u32>) {
    let Some(arr) = field(map, &["lines"]).and_then(Value::as_array) else {
        return (None, None);
    };
    let at = |i: usize| {
        arr.get(i)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    (at(0), at(1))
}

fn parse_change_kind(raw: &str) -> SemChangeKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "added" => SemChangeKind::Added,
        "modified" => SemChangeKind::Modified,
        "deleted" => SemChangeKind::Deleted,
        "renamed" => SemChangeKind::Renamed,
        "moved" => SemChangeKind::Moved,
        "reordered" => SemChangeKind::Reordered,
        _ => SemChangeKind::Unknown,
    }
}

fn decode_summary(value: Option<&Value>) -> SemDiffSummary {
    let Some(Value::Object(m)) = value else {
        return SemDiffSummary::default();
    };
    let u = |keys: &[&str]| opt_u32(m, keys).unwrap_or(0);
    SemDiffSummary {
        file_count: u(&["fileCount", "filesChanged", "file_count"]),
        added: u(&["added"]),
        modified: u(&["modified"]),
        deleted: u(&["deleted"]),
        renamed: u(&["renamed"]),
        moved: u(&["moved"]),
        reordered: u(&["reordered"]),
        total: u(&["total", "entitiesChanged"]),
    }
}

fn decode_diff_change(value: &Value) -> std::result::Result<SemDiffChange, String> {
    let m = value
        .as_object()
        .ok_or_else(|| "Expected object in diff changes.".to_owned())?;
    let (ls, le) = lines_pair(m);
    Ok(SemDiffChange {
        entity_id: str_or_empty(m, &["entityId", "id", "entity_id"]),
        change_type: parse_change_kind(&str_or_empty(m, &["changeType", "change_type", "change"])),
        entity_type: str_or_empty(m, &["entityType", "type", "entity_type"]),
        entity_name: str_or_empty(m, &["entityName", "name", "entity", "entity_name"]),
        file_path: str_or_empty(m, &["filePath", "file", "file_path"]),
        old_file_path: opt_str(m, &["oldFilePath", "old_file_path", "oldFile"]),
        old_entity_name: opt_str(m, &["oldEntityName", "old_entity_name", "oldName"]),
        start_line: opt_u32(m, &["startLine", "line", "start_line"]).or(ls),
        end_line: opt_u32(m, &["endLine", "end_line"]).or(le),
        old_start_line: opt_u32(m, &["oldStartLine", "old_start_line"]),
        old_end_line: opt_u32(m, &["oldEndLine", "old_end_line"]),
        structural_change: field(m, &["structuralChange", "structural_change"])
            .and_then(Value::as_bool),
    })
}

fn decode_entity_ref(value: &Value) -> std::result::Result<SemEntityRef, String> {
    let m = value
        .as_object()
        .ok_or_else(|| "Expected entity object.".to_owned())?;
    let (ls, le) = lines_pair(m);
    Ok(SemEntityRef {
        entity_id: opt_str(m, &["entityId", "id", "entity_id"]).filter(|s| !s.is_empty()),
        entity_type: str_or_empty(m, &["entityType", "type", "entity_type"]),
        name: str_or_empty(m, &["name", "entity", "entityName", "entity_name"]),
        file_path: str_or_empty(m, &["filePath", "file", "file_path"]),
        start_line: opt_u32(m, &["startLine", "line", "start_line"]).or(ls),
        end_line: opt_u32(m, &["endLine", "end_line"]).or(le),
    })
}

fn decode_array<T>(
    value: Option<&Value>,
    decode: fn(&Value) -> std::result::Result<T, String>,
) -> std::result::Result<Vec<T>, String> {
    let Some(Value::Array(items)) = value else {
        return Ok(Vec::new());
    };
    items.iter().map(decode).collect()
}

type EntityKey = (
    Option<String>,
    String,
    String,
    String,
    Option<u32>,
    Option<u32>,
);

fn entity_key(item: &SemEntityRef) -> EntityKey {
    (
        item.entity_id.clone(),
        item.entity_type.clone(),
        item.name.clone(),
        item.file_path.clone(),
        item.start_line,
        item.end_line,
    )
}

#[derive(Default)]
struct ImpactAcc {
    version: Option<String>,
    entities: Vec<SemEntityRef>,
    seen_entities: HashSet<EntityKey>,
    tests: Vec<SemEntityRef>,
    seen_tests: HashSet<EntityKey>,
    files: Vec<String>,
    seen_files: HashSet<String>,
}

impl ImpactAcc {
    fn push_file(&mut self, path: &str) {
        if !path.is_empty() && self.seen_files.insert(path.to_owned()) {
            self.files.push(path.to_owned());
        }
    }

    fn push_ref(&mut self, is_test: bool, item: SemEntityRef) {
        self.push_file(&item.file_path);
        let key = entity_key(&item);
        let (out, seen) = if is_test {
            (&mut self.tests, &mut self.seen_tests)
        } else {
            (&mut self.entities, &mut self.seen_entities)
        };
        if seen.insert(key) {
            out.push(item);
        }
    }

    fn push_test_val(&mut self, value: &Value) -> std::result::Result<(), String> {
        if let Some(path) = value.as_str() {
            if !path.is_empty() {
                self.push_ref(
                    true,
                    SemEntityRef {
                        entity_id: None,
                        entity_type: "test".to_owned(),
                        name: path.to_owned(),
                        file_path: path.to_owned(),
                        start_line: None,
                        end_line: None,
                    },
                );
            }
            Ok(())
        } else {
            self.push_ref(true, decode_entity_ref(value)?);
            Ok(())
        }
    }
}

fn absorb_impact_value(
    value: Value,
    tests_only: bool,
    acc: &mut ImpactAcc,
) -> std::result::Result<(), String> {
    match value {
        Value::Array(items) => {
            for item in items {
                absorb_impact_value(item, tests_only, acc)?;
            }
        }
        Value::String(_) => acc.push_test_val(&value)?,
        Value::Object(m) => {
            const WRAPPERS: &[&str] = &[
                "entity",
                "dependencies",
                "dependents",
                "impact",
                "affectedEntities",
                "affected_entities",
                "tests",
                "affectedTests",
                "affected_tests",
                "affectedFiles",
                "affected_files",
            ];
            if !WRAPPERS.iter().any(|k| m.contains_key(*k))
                && (m.contains_key("name") || m.contains_key("entityId") || m.contains_key("file"))
            {
                acc.push_ref(tests_only, decode_entity_ref(&Value::Object(m))?);
                return Ok(());
            }
            if acc.version.is_none() {
                acc.version = opt_str(&m, &["version"]);
            }
            if let Some(Value::Object(impact)) = m.get("impact") {
                for row in decode_array(impact.get("entities"), decode_entity_ref)? {
                    acc.push_ref(false, row);
                }
                if let Some(Value::Array(items)) = impact.get("tests") {
                    for item in items {
                        acc.push_test_val(item)?;
                    }
                }
                if let Some(Value::Array(files)) = impact.get("files") {
                    for f in files.iter().filter_map(Value::as_str) {
                        acc.push_file(f);
                    }
                }
            }
            for key in ["affectedEntities", "affected_entities", "dependents"] {
                for row in decode_array(m.get(key), decode_entity_ref)? {
                    acc.push_ref(false, row);
                }
            }
            for key in ["tests", "affectedTests", "affected_tests"] {
                if let Some(Value::Array(items)) = m.get(key) {
                    for item in items {
                        acc.push_test_val(item)?;
                    }
                }
            }
            for key in ["affectedFiles", "affected_files"] {
                if let Some(Value::Array(files)) = m.get(key) {
                    for f in files.iter().filter_map(Value::as_str) {
                        acc.push_file(f);
                    }
                }
            }
        }
        _ => return Err("Unexpected JSON value in sem impact output.".to_owned()),
    }
    Ok(())
}

fn absorb_find_item(item: &Value, out: &mut Vec<SemFindMatch>) -> std::result::Result<(), String> {
    let m = item
        .as_object()
        .ok_or_else(|| "Expected object in sem find array.".to_owned())?;
    if let Some(Value::Array(batch)) = m.get("matches") {
        for sub in batch {
            absorb_find_item(sub, out)?;
        }
        return Ok(());
    }
    if let Some(Value::Array(entries)) = m.get("entries")
        && let Some(entity_name) = m.get("entity").and_then(Value::as_str)
    {
        let mut target_ref: Option<SemEntityRef> = None;
        let mut related = Vec::new();
        for entry in entries {
            let role = entry
                .as_object()
                .and_then(|e| e.get("role"))
                .and_then(Value::as_str);
            let decoded = decode_entity_ref(entry)?;
            if role == Some("target") && target_ref.is_none() {
                target_ref = Some(decoded);
            } else {
                related.push(decoded);
            }
        }
        let fallback_id = opt_str(m, &["entityId", "id", "entity_id"]);
        let target = target_ref.unwrap_or_else(|| SemEntityRef {
            entity_id: fallback_id.clone(),
            entity_type: opt_str(m, &["entityType", "type", "entity_type"]).unwrap_or_default(),
            name: entity_name.to_owned(),
            file_path: opt_str(m, &["filePath", "file", "file_path"]).unwrap_or_default(),
            start_line: opt_u32(m, &["startLine", "line", "start_line"]),
            end_line: opt_u32(m, &["endLine", "end_line"]),
        });
        out.push(SemFindMatch {
            entity_id: target.entity_id.or(fallback_id).unwrap_or_default(),
            entity_type: target.entity_type,
            name: if target.name.is_empty() {
                entity_name.to_owned()
            } else {
                target.name
            },
            file_path: target.file_path,
            start_line: target.start_line,
            end_line: target.end_line,
            related,
        });
        return Ok(());
    }
    let (base, related_val) = if let Some(entity) = m.get("entity") {
        (entity, field(m, &["related", "callers", "refs", "context"]))
    } else {
        (item, m.get("related"))
    };
    let r = decode_entity_ref(base)?;
    let related = decode_array(related_val, decode_entity_ref)?;
    out.push(SemFindMatch {
        entity_id: r.entity_id.unwrap_or_default(),
        entity_type: r.entity_type,
        name: r.name,
        file_path: r.file_path,
        start_line: r.start_line,
        end_line: r.end_line,
        related,
    });
    Ok(())
}

// --- Command output parsers ---

fn parse_diff_output(
    stdout: &str,
    range: Option<String>,
    staged: bool,
) -> std::result::Result<SemDiffResponse, String> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Err("sem diff produced empty output.".to_owned());
    }
    let root: Value =
        serde_json::from_str(trimmed).map_err(|e| format!("Failed to parse sem diff JSON: {e}"))?;
    let m = root
        .as_object()
        .ok_or_else(|| "Expected JSON object from sem diff.".to_owned())?;
    Ok(SemDiffResponse {
        available: true,
        local_only: true,
        version: opt_str(m, &["version"]),
        range,
        staged,
        summary: decode_summary(m.get("summary")),
        changes: decode_array(m.get("changes"), decode_diff_change)?,
        fallback_reason: None,
    })
}

fn parse_impact_output(
    stdout: &str,
    target: String,
    tests_only: bool,
) -> std::result::Result<SemImpactResponse, String> {
    let trimmed = stdout.trim();
    let mut acc = ImpactAcc::default();
    if !trimmed.is_empty() {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            absorb_impact_value(value, tests_only, &mut acc)?;
        } else {
            for line in trimmed.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let value: Value = serde_json::from_str(line)
                    .map_err(|e| format!("Failed to parse sem impact JSON/NDJSON: {e}"))?;
                absorb_impact_value(value, tests_only, &mut acc)?;
            }
        }
    }
    Ok(SemImpactResponse {
        available: true,
        local_only: true,
        version: acc.version,
        target,
        tests_only,
        affected_entities: acc.entities,
        affected_tests: acc.tests,
        affected_files: acc.files,
        fallback_reason: None,
    })
}

fn decode_untouched_callers(
    value: Option<&Value>,
) -> std::result::Result<Vec<SemEntityRef>, String> {
    let Some(Value::Array(items)) = value else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |item: SemEntityRef| {
        if seen.insert(entity_key(&item)) {
            out.push(item);
        }
    };
    for item in items {
        if let Some(Value::Array(callers)) = item.as_object().and_then(|m| m.get("callers")) {
            for caller in callers {
                push(decode_entity_ref(caller)?);
            }
        } else {
            push(decode_entity_ref(item)?);
        }
    }
    Ok(out)
}

fn parse_certify_output(
    stdout: &str,
    range: String,
) -> std::result::Result<SemCertifyResponse, String> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Err("sem certify produced empty output.".to_owned());
    }
    let root: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Failed to parse sem certify JSON: {e}"))?;
    let m = root
        .as_object()
        .ok_or_else(|| "Expected JSON object from sem certify.".to_owned())?;
    let affected_tests = field(m, &["affectedTests", "affected_tests"])
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| {
                    v.as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .or_else(|| {
                            decode_entity_ref(v)
                                .ok()
                                .map(|r| {
                                    if r.file_path.is_empty() {
                                        r.name
                                    } else {
                                        r.file_path
                                    }
                                })
                                .filter(|s| !s.is_empty())
                        })
                })
                .collect()
        })
        .unwrap_or_default();
    let limits = field(m, &["limits"]).map(|v| match v.as_str() {
        Some(s) => s.to_owned(),
        None => v.to_string(),
    });
    Ok(SemCertifyResponse {
        available: true,
        local_only: true,
        version: opt_str(m, &["version"]),
        range,
        summary: decode_summary(m.get("summary")),
        changed_entities: decode_array(
            field(m, &["entities", "changedEntities", "changed_entities"]),
            decode_diff_change,
        )?,
        untouched_callers: decode_untouched_callers(field(
            m,
            &["untouchedCallers", "untouched_callers"],
        ))?,
        affected_tests,
        no_test_reaches: field(m, &["noTestReaches", "no_test_reaches"])
            .and_then(Value::as_bool)
            .unwrap_or(false),
        limits,
        fallback_reason: None,
    })
}

fn parse_find_output(stdout: &str, query: String) -> std::result::Result<SemFindResponse, String> {
    let trimmed = stdout.trim();
    let mut matches = Vec::new();
    if !trimmed.is_empty() {
        let value: Value = serde_json::from_str(trimmed)
            .map_err(|e| format!("Failed to parse sem find JSON: {e}"))?;
        match &value {
            Value::Array(items) => {
                for item in items {
                    absorb_find_item(item, &mut matches)?;
                }
            }
            Value::Object(m) => {
                if let Some(Value::Array(list)) = m.get("candidates").or_else(|| m.get("matches")) {
                    for item in list {
                        absorb_find_item(item, &mut matches)?;
                    }
                } else if m.contains_key("entity") {
                    absorb_find_item(&value, &mut matches)?;
                } else if m.get("resolved").and_then(Value::as_bool) != Some(false) {
                    return Err("Unexpected sem find JSON object shape.".to_owned());
                }
            }
            _ => return Err("Unexpected sem find JSON output.".to_owned()),
        }
    }
    Ok(SemFindResponse {
        available: true,
        local_only: true,
        version: None,
        query,
        matches,
        fallback_reason: None,
    })
}

impl Core {
    /// Resolves and canonicalizes the checkout root for a project or one of its threads.
    pub fn resolve_sem_checkout(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
    ) -> Result<PathBuf> {
        let project = self.store.project(project_id)?;
        let raw = if let Some(tid) = thread_id {
            let thread = self.store.thread(tid)?;
            if thread.project_id != project.id {
                return Err(CoreError::NotFound("thread".into()));
            }
            PathBuf::from(&thread.cwd)
        } else {
            PathBuf::from(&project.path)
        };
        canonicalize_checkout(&raw)
    }

    /// Probes local `sem` availability and version without network or cloud access.
    pub async fn sem_status(&self) -> SemStatus {
        let status = |available, version, source, reason| SemStatus {
            available,
            version,
            source,
            local_only: true,
            pinned_version: SEM_PINNED_VERSION.to_owned(),
            pinned_commit: SEM_PINNED_COMMIT.to_owned(),
            reason,
        };
        let target = match resolve_sem() {
            Ok(t) => t,
            Err((source, reason)) => return status(false, None, source, Some(reason)),
        };
        let args = vec!["--version".to_owned()];
        match run_sem_raw(
            &target,
            &std::env::temp_dir(),
            &args,
            VERSION_TIMEOUT,
            "sem",
        )
        .await
        {
            Ok((true, stdout, _)) => {
                let line = stdout.lines().next().unwrap_or("").trim();
                let ver = line.strip_prefix("sem ").unwrap_or(line).trim().to_owned();
                status(true, (!ver.is_empty()).then_some(ver), target.source, None)
            }
            Ok((false, stdout, stderr)) => status(
                false,
                None,
                target.source,
                Some(failure_detail(&stderr, &stdout, "sem --version failed.")),
            ),
            Err(reason) => status(false, None, target.source, Some(reason)),
        }
    }

    /// Runs `sem diff --json` for a project or thread checkout.
    pub async fn sem_diff(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        range: Option<&str>,
        staged: bool,
    ) -> Result<SemDiffResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_diff_in(&cwd, range, staged).await
    }

    /// Runs `sem diff --json` directly inside a validated checkout path.
    pub async fn sem_diff_in(
        &self,
        cwd: &Path,
        range: Option<&str>,
        staged: bool,
    ) -> Result<SemDiffResponse> {
        let cwd_canon = canonicalize_checkout(cwd)?;
        let validated_range = match non_empty(range) {
            Some(r) => Some(validate_arg_value("range", r)?.to_owned()),
            None => None,
        };
        if staged && validated_range.is_some() {
            return Err(CoreError::Invalid(
                "Cannot combine staged with a commit range for sem diff.".into(),
            ));
        }
        let fallback = |reason| SemDiffResponse {
            available: false,
            local_only: true,
            version: None,
            range: validated_range.clone(),
            staged,
            summary: SemDiffSummary::default(),
            changes: Vec::new(),
            fallback_reason: Some(reason),
        };
        let target = match resolve_sem() {
            Ok(t) => t,
            Err((_, reason)) => return Ok(fallback(reason)),
        };
        let mut args = vec!["diff".to_owned()];
        if staged {
            args.push("--staged".to_owned());
        } else if let Some(ref r) = validated_range {
            args.push(r.clone());
        }
        args.push("--json".to_owned());
        Ok(
            match run_sem_checked(&target, &cwd_canon, &args, "sem diff").await {
                Ok(stdout) => parse_diff_output(&stdout, validated_range.clone(), staged)
                    .unwrap_or_else(fallback),
                Err(reason) => fallback(reason),
            },
        )
    }

    /// Runs `sem impact --json` for a project or thread checkout.
    pub async fn sem_impact(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        target: Option<&str>,
        diff_range: Option<&str>,
        file: Option<&str>,
        tests_only: bool,
    ) -> Result<SemImpactResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_impact_in(&cwd, target, diff_range, file, tests_only)
            .await
    }

    /// Runs `sem impact --json` directly inside a validated checkout path.
    pub async fn sem_impact_in(
        &self,
        cwd: &Path,
        target: Option<&str>,
        diff_range: Option<&str>,
        file: Option<&str>,
        tests_only: bool,
    ) -> Result<SemImpactResponse> {
        let cwd_canon = canonicalize_checkout(cwd)?;
        let validated_file = match non_empty(file) {
            Some(f) => Some(validate_relative_file(&cwd_canon, f)?.to_owned()),
            None => None,
        };
        let mut args = vec!["impact".to_owned()];
        let label = if let Some(r) = non_empty(diff_range) {
            let v = validate_arg_value("diff", r)?.to_owned();
            args.extend(["--diff".to_owned(), v.clone()]);
            v
        } else if let Some(t) = non_empty(target) {
            let v = validate_arg_value("target", t)?.to_owned();
            args.push(v.clone());
            if let Some(ref f) = validated_file {
                args.extend(["--file".to_owned(), f.clone()]);
            }
            v
        } else {
            args.extend(["--diff".to_owned(), DEFAULT_IMPACT_DIFF_RANGE.to_owned()]);
            DEFAULT_IMPACT_DIFF_RANGE.to_owned()
        };
        if tests_only {
            args.push("--tests".to_owned());
        }
        args.push("--json".to_owned());
        let fallback = |reason| SemImpactResponse {
            available: false,
            local_only: true,
            version: None,
            target: label.clone(),
            tests_only,
            affected_entities: Vec::new(),
            affected_tests: Vec::new(),
            affected_files: Vec::new(),
            fallback_reason: Some(reason),
        };
        let sem_bin = match resolve_sem() {
            Ok(b) => b,
            Err((_, reason)) => return Ok(fallback(reason)),
        };
        Ok(
            match run_sem_checked(&sem_bin, &cwd_canon, &args, "sem impact").await {
                Ok(stdout) => {
                    parse_impact_output(&stdout, label.clone(), tests_only).unwrap_or_else(fallback)
                }
                Err(reason) => fallback(reason),
            },
        )
    }

    /// Runs `sem certify --json` for a project or thread checkout.
    pub async fn sem_certify(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        range: Option<&str>,
    ) -> Result<SemCertifyResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_certify_in(&cwd, range).await
    }

    /// Runs `sem certify --json` directly inside a validated checkout path.
    pub async fn sem_certify_in(
        &self,
        cwd: &Path,
        range: Option<&str>,
    ) -> Result<SemCertifyResponse> {
        let cwd_canon = canonicalize_checkout(cwd)?;
        let validated_range = match non_empty(range) {
            Some(r) => validate_arg_value("range", r)?.to_owned(),
            None => DEFAULT_CERTIFY_RANGE.to_owned(),
        };
        let fallback = |reason| SemCertifyResponse {
            available: false,
            local_only: true,
            version: None,
            range: validated_range.clone(),
            summary: SemDiffSummary::default(),
            changed_entities: Vec::new(),
            untouched_callers: Vec::new(),
            affected_tests: Vec::new(),
            no_test_reaches: false,
            limits: None,
            fallback_reason: Some(reason),
        };
        let target = match resolve_sem() {
            Ok(b) => b,
            Err((_, reason)) => return Ok(fallback(reason)),
        };
        let args = vec![
            "certify".to_owned(),
            validated_range.clone(),
            "--json".to_owned(),
        ];
        Ok(
            match run_sem_checked(&target, &cwd_canon, &args, "sem certify").await {
                Ok(stdout) => {
                    parse_certify_output(&stdout, validated_range.clone()).unwrap_or_else(fallback)
                }
                Err(reason) => fallback(reason),
            },
        )
    }

    /// Runs `sem find --json` for a project or thread checkout.
    pub async fn sem_find(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        query: &str,
        mode: SemFindMode,
        file: Option<&str>,
    ) -> Result<SemFindResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_find_in(&cwd, query, mode, file).await
    }

    /// Runs `sem find --json` directly inside a validated checkout path.
    pub async fn sem_find_in(
        &self,
        cwd: &Path,
        query: &str,
        mode: SemFindMode,
        file: Option<&str>,
    ) -> Result<SemFindResponse> {
        let cwd_canon = canonicalize_checkout(cwd)?;
        let validated_query = validate_arg_value("query", query)?.to_owned();
        let validated_file = match non_empty(file) {
            Some(f) => Some(validate_relative_file(&cwd_canon, f)?.to_owned()),
            None => None,
        };
        let fallback = |reason| SemFindResponse {
            available: false,
            local_only: true,
            version: None,
            query: validated_query.clone(),
            matches: Vec::new(),
            fallback_reason: Some(reason),
        };
        let target = match resolve_sem() {
            Ok(b) => b,
            Err((_, reason)) => return Ok(fallback(reason)),
        };
        let mut args = vec!["find".to_owned(), validated_query.clone()];
        match mode {
            SemFindMode::Exact => {}
            SemFindMode::Callers => args.push("--callers".to_owned()),
            SemFindMode::Refs => args.push("--refs".to_owned()),
            SemFindMode::Context => args.push("--context".to_owned()),
        }
        if let Some(ref f) = validated_file {
            args.extend(["--file".to_owned(), f.clone()]);
        }
        args.push("--json".to_owned());
        Ok(
            match run_sem_raw(&target, &cwd_canon, &args, QUERY_TIMEOUT, "sem find").await {
                Ok((success, stdout, stderr)) if !success && stdout.trim().is_empty() => {
                    fallback(failure_detail(&stderr, &stdout, "sem find failed."))
                }
                Ok((success, stdout, stderr)) => {
                    // `sem find <miss> --json` exits 1 while emitting valid JSON (`[]` or `{ "resolved": false }`).
                    match parse_find_output(&stdout, validated_query.clone()) {
                        Ok(parsed) => parsed,
                        Err(e) if !success => fallback(failure_detail(&stderr, &stdout, &e)),
                        Err(e) => fallback(e),
                    }
                }
                Err(reason) => fallback(reason),
            },
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::app::{Core, CoreConfig};
    use crate::store::{NewProject, NewThread};
    use crate::testing::TempDir;

    pub(crate) static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    struct EnvVarGuard {
        key: &'static str,
        prev: Option<OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, value: &std::ffi::OsStr) -> Self {
            let prev = std::env::var_os(key);
            // SAFETY: callers hold `ENV_LOCK` for the duration of the guard.
            unsafe { std::env::set_var(key, value) };
            Self { key, prev }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            // SAFETY: callers hold `ENV_LOCK` for the duration of the guard.
            unsafe {
                match &self.prev {
                    Some(v) => std::env::set_var(self.key, v),
                    None => std::env::remove_var(self.key),
                }
            }
        }
    }

    #[test]
    fn parses_diff_json_with_known_and_unknown_kinds() {
        let json = r#"{"summary":{"fileCount":2,"added":1,"modified":1,"total":2},"changes":[
            {"entityId":"fn:a","changeType":"modified","entityType":"function","entityName":"alpha","filePath":"src/a.rs","startLine":10,"endLine":22,"structuralChange":true},
            {"entityId":"fn:b","changeType":"custom_kind","entityType":"function","entityName":"beta","filePath":"src/b.rs"}
        ]}"#;
        let parsed = parse_diff_output(json, Some("HEAD~1..HEAD".into()), false).unwrap();
        assert!(parsed.available && parsed.local_only);
        assert_eq!((parsed.summary.file_count, parsed.summary.total), (2, 2));
        assert_eq!(parsed.changes[0].change_type, SemChangeKind::Modified);
        assert_eq!(parsed.changes[0].start_line, Some(10));
        assert_eq!(parsed.changes[1].change_type, SemChangeKind::Unknown);
    }

    #[test]
    fn parses_impact_single_ndjson_and_empty() {
        let single = r#"{
            "entity":{"entityId":"e1","name":"target_fn","type":"function","file":"src/lib.rs","lines":[1,5]},
            "dependencies":[{"entityId":"dep","name":"helper","type":"function","file":"src/helper.rs","lines":[2,4]}],
            "dependents":[{"entityId":"d1","name":"caller","type":"function","file":"src/caller.rs","lines":[10,20]}],
            "impact":{"entities":[{"entityId":"d1","name":"caller","type":"function","file":"src/caller.rs","lines":[10,20]}]},
            "tests":[{"entityId":"t1","name":"test_caller","type":"function","file":"tests/caller_test.rs","lines":[1,9]}]
        }"#;
        let p = parse_impact_output(single, "target_fn".into(), false).unwrap();
        assert_eq!((p.affected_entities.len(), p.affected_tests.len()), (1, 1));
        assert_eq!(
            p.affected_files,
            vec!["src/caller.rs", "tests/caller_test.rs"]
        );

        let ndjson = concat!(
            r#"{"dependents":[{"entityId":"a","name":"fn_a","type":"function","file":"src/a.rs","lines":[1,2]}],"tests":[]}"#,
            "\n",
            r#"{"dependents":[{"entityId":"a","name":"fn_a","type":"function","file":"src/a.rs","lines":[1,2]}],"tests":["tests/a.test.ts"]}"#,
            "\n"
        );
        let n = parse_impact_output(ndjson, "HEAD".into(), false).unwrap();
        assert_eq!((n.affected_entities.len(), n.affected_tests.len()), (1, 1));
        assert_eq!(n.affected_files, vec!["src/a.rs", "tests/a.test.ts"]);

        let empty = parse_impact_output("  \n", "HEAD".into(), true).unwrap();
        assert!(empty.available && empty.affected_entities.is_empty());
    }

    #[test]
    fn parses_certify_and_find_variants() {
        let cert = r#"{
            "summary":{"filesChanged":2,"added":1,"modified":1,"entitiesChanged":2},
            "entities":[{"entityId":"e1","change":"renamed","type":"function","name":"new_fn","oldName":"old_fn","file":"src/new.rs","oldFile":"src/old.rs","lines":[3,12]}],
            "untouchedCallers":[{"entity":"old_caller","type":"function","file":"src/old.rs","line":44}],
            "affectedTests":["tests/integration.rs"],"noTestReaches":false,"limits":"dynamic dispatch"
        }"#;
        let pc = parse_certify_output(cert, "HEAD~1..HEAD".into()).unwrap();
        assert_eq!((pc.summary.file_count, pc.summary.total), (2, 2));
        assert_eq!(pc.changed_entities[0].change_type, SemChangeKind::Renamed);
        assert_eq!(
            pc.changed_entities[0].old_file_path.as_deref(),
            Some("src/old.rs")
        );
        assert_eq!(
            pc.changed_entities[0].old_entity_name.as_deref(),
            Some("old_fn")
        );
        assert_eq!(pc.changed_entities[0].start_line, Some(3));
        assert_eq!(
            (
                pc.untouched_callers[0].name.as_str(),
                pc.untouched_callers[0].start_line
            ),
            ("old_caller", Some(44))
        );
        assert_eq!(pc.affected_tests, vec!["tests/integration.rs"]);

        let grouped_cert = r#"{
            "summary":{"filesChanged":1,"modified":1,"entitiesChanged":1},
            "entities":[{"entityId":"e2","change":"modified","type":"function","name":"target","file":"src/lib.rs","lines":[1,5]}],
            "untouchedCallers":[
                {"entity":"target","type":"function","file":"src/lib.rs","line":1,"change":"modified","callers":[
                    {"entity":"caller_a","type":"function","file":"src/a.rs","line":10},
                    {"entity":"caller_b","type":"function","file":"src/b.rs","line":20}
                ]},
                {"entity":"other","type":"function","file":"src/lib.rs","line":8,"change":"modified","callers":[
                    {"entity":"caller_a","type":"function","file":"src/a.rs","line":10}
                ]}
            ]
        }"#;
        let pg = parse_certify_output(grouped_cert, "HEAD~1..HEAD".into()).unwrap();
        assert_eq!(pg.untouched_callers.len(), 2);
        assert_eq!(pg.untouched_callers[0].name, "caller_a");
        assert_eq!(pg.untouched_callers[1].name, "caller_b");

        let callers = r#"[{"entity":{"id":"id1","name":"foo","type":"function","file":"src/lib.rs","start_line":5,"end_line":15},"related":[{"id":"id2","name":"bar","type":"function","file":"src/bar.rs"}]}]"#;
        assert_eq!(
            parse_find_output(callers, "foo".into()).unwrap().matches[0].related[0].name,
            "bar"
        );
        let batch = r#"[{"query":"foo","matches":[{"id":"id1","name":"foo","type":"function","file":"src/lib.rs"}]}]"#;
        assert_eq!(
            parse_find_output(batch, "foo".into())
                .unwrap()
                .matches
                .len(),
            1
        );
        let ambig = r#"{"resolved":false,"candidates":[{"id":"c1","name":"dup","type":"function","file":"src/a.rs"}]}"#;
        assert_eq!(
            parse_find_output(ambig, "dup".into())
                .unwrap()
                .matches
                .len(),
            1
        );
        assert!(
            parse_find_output("[]", "miss".into())
                .unwrap()
                .matches
                .is_empty()
        );

        let context = r#"{
            "entity": "foo",
            "entityId": "src/lib.rs::function::foo",
            "entries": [
                {"entityId": "src/lib.rs::function::foo", "name": "foo", "type": "function", "file": "src/lib.rs", "startLine": 5, "endLine": 15, "role": "target"},
                {"entityId": "src/dep.rs::function::helper", "name": "helper", "type": "function", "file": "src/dep.rs", "startLine": 1, "endLine": 8, "role": "dependency"}
            ]
        }"#;
        let ctx = parse_find_output(context, "foo".into()).unwrap();
        assert_eq!(ctx.matches.len(), 1);
        assert_eq!(ctx.matches[0].entity_id, "src/lib.rs::function::foo");
        assert_eq!(ctx.matches[0].name, "foo");
        assert_eq!(ctx.matches[0].file_path, "src/lib.rs");
        assert_eq!(ctx.matches[0].related.len(), 1);
        assert_eq!(ctx.matches[0].related[0].name, "helper");

        let context_no_target = r#"{
            "entity": "foo",
            "entityId": "src/lib.rs::function::foo",
            "entries": [
                {"entityId": "src/dep.rs::function::helper", "name": "helper", "type": "function", "file": "src/dep.rs", "role": "dependent"}
            ]
        }"#;
        let ctx_syn = parse_find_output(context_no_target, "foo".into()).unwrap();
        assert_eq!(ctx_syn.matches[0].entity_id, "src/lib.rs::function::foo");
        assert_eq!(ctx_syn.matches[0].name, "foo");
        assert_eq!(ctx_syn.matches[0].related.len(), 1);
    }

    #[test]
    fn validates_args_and_relative_paths() {
        let dir = TempDir::new();
        let cwd = crate::util::canonicalize(dir.path()).unwrap();
        assert!(validate_arg_value("range", "HEAD~1..HEAD").is_ok());
        for bad in ["-rf", "  --help", "   ", "a\0b", "a\nb"] {
            assert!(validate_arg_value("range", bad).is_err(), "{bad:?}");
        }
        std::fs::create_dir_all(cwd.join("src")).unwrap();
        std::fs::write(cwd.join("src/main.rs"), "fn main() {}\n").unwrap();
        assert_eq!(
            validate_relative_file(&cwd, "src/main.rs").unwrap(),
            "src/main.rs"
        );
        for bad in ["../escape.rs", "/etc/passwd", "-flag", "a\0b"] {
            assert!(validate_relative_file(&cwd, bad).is_err(), "{bad:?}");
        }
    }

    #[tokio::test]
    async fn missing_env_override_reports_unavailable_without_fallback() {
        let _lock = ENV_LOCK.lock().await;
        let dir = TempDir::new();
        let missing = dir.path().join("missing-sem");
        let _guard = EnvVarGuard::set("ORBYN_SEM_BIN", missing.as_os_str());
        let core = Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();

        let status = core.sem_status().await;
        assert!(!status.available && status.local_only);
        assert_eq!(status.source, SemBinarySource::Unavailable);
        assert!(
            status
                .reason
                .as_deref()
                .is_some_and(|r| r.contains("ORBYN_SEM_BIN"))
        );

        let diff = core.sem_diff_in(dir.path(), None, false).await.unwrap();
        assert!(!diff.available && diff.local_only && diff.fallback_reason.is_some());
    }

    #[tokio::test]
    async fn resolve_sem_checkout_enforces_project_thread_ownership() {
        let dir = TempDir::new();
        let (p1, p2, wt) = (
            dir.path().join("p1"),
            dir.path().join("p2"),
            dir.path().join("wt"),
        );
        for d in [&p1, &p2, &wt] {
            std::fs::create_dir_all(d).unwrap();
        }
        let core = Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();
        let proj1 = core
            .store
            .add_project(NewProject {
                path: &p1.to_string_lossy(),
                name: "p1",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let proj2 = core
            .store
            .add_project(NewProject {
                path: &p2.to_string_lossy(),
                name: "p2",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let t2 = core
            .store
            .create_thread(NewThread {
                project_id: proj2.id.clone(),
                title: "t2".into(),
                engine: "claude".into(),
                model: None,
                cwd: wt.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        assert_eq!(
            core.resolve_sem_checkout(&proj1.id, None).unwrap(),
            crate::util::canonicalize(&p1).unwrap()
        );
        assert!(matches!(
            core.resolve_sem_checkout(&proj1.id, Some(&t2.id)),
            Err(CoreError::NotFound(_))
        ));
        assert_eq!(
            core.resolve_sem_checkout(&proj2.id, Some(&t2.id)).unwrap(),
            crate::util::canonicalize(&wt).unwrap()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn executes_fake_sem_binary_with_local_only_env() {
        use std::os::unix::fs::PermissionsExt;

        let _lock = ENV_LOCK.lock().await;
        let dir = TempDir::new();
        let script = dir.path().join("fake-sem");
        let work = dir.path().join("repo");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(
            &script,
            concat!(
                "#!/bin/sh\n",
                "if [ \"$SEM_NO_NETWORK\" != \"1\" ] || [ \"$SEM_CLOUD\" != \"0\" ] || [ -n \"$SEM_CLOUD_TOKEN\" ]; then exit 2; fi\n",
                "case \"$1\" in\n",
                "  --version) echo 'sem 0.30.1' ;;\n",
                "  diff) echo '{\"summary\":{\"fileCount\":1,\"added\":1,\"total\":1},\"changes\":[{\"entityId\":\"e1\",\"changeType\":\"added\",\"entityType\":\"function\",\"entityName\":\"hello\",\"filePath\":\"src/lib.rs\",\"startLine\":1,\"endLine\":3}]}' ;;\n",
                "  find) echo '[]'; exit 1 ;;\n",
                "  *) exit 1 ;;\n",
                "esac\n"
            ),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let _bin = EnvVarGuard::set("ORBYN_SEM_BIN", script.as_os_str());
        let _tok = EnvVarGuard::set("SEM_CLOUD_TOKEN", std::ffi::OsStr::new("secret"));
        let _cloud = EnvVarGuard::set("SEM_CLOUD", std::ffi::OsStr::new("1"));
        let core = Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();

        let status = core.sem_status().await;
        assert!(status.available && status.version.as_deref() == Some("0.30.1"));
        let diff = core.sem_diff_in(&work, None, false).await.unwrap();
        assert!(diff.available && diff.changes.len() == 1);
        let miss = core
            .sem_find_in(&work, "nope", SemFindMode::Exact, None)
            .await
            .unwrap();
        assert!(miss.available && miss.matches.is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sem_find_in_falls_back_on_nonzero_exit_with_empty_stdout() {
        use std::os::unix::fs::PermissionsExt;

        let _lock = ENV_LOCK.lock().await;
        let dir = TempDir::new();
        let script = dir.path().join("fake-sem-err");
        let work = dir.path().join("repo");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(
            &script,
            "#!/bin/sh\necho 'fatal: index failed' >&2\nexit 2\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let _bin = EnvVarGuard::set("ORBYN_SEM_BIN", script.as_os_str());
        let core = Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();

        let res = core
            .sem_find_in(&work, "foo", SemFindMode::Exact, None)
            .await
            .unwrap();
        assert!(!res.available);
        assert!(res.local_only);
        assert!(res.matches.is_empty());
        assert!(
            res.fallback_reason
                .as_deref()
                .is_some_and(|r| r.contains("fatal: index failed"))
        );
    }
}
