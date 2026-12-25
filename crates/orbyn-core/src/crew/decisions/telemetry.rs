//! Native `SKILL.md` filesystem read telemetry (`verified_fs`), obligation verdicts,
//! and verification-gate decision evidence recording.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use orbyn_contracts::{
    AttachDecisionEvidenceRequest, CrewRunSkillLedgerEntry, DecisionEvidenceCheckKind,
    DecisionEvidenceResult, SkillReadState, SkillSatisfiedState,
};

use super::validate_safe_text;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::tools::local_skills::{AREA_DIR, MAX_SKILL_BYTES};
use crate::util::{canonicalize, new_id, now, sha256_hex};

impl Core {
    /// Records a native `SKILL.md` read observed in a file-read tool event whose arguments
    /// name the path. Only read-like tools are accepted; the path must pass the same
    /// containment and regular-file checks as [`Self::note_native_skill_read`].
    pub(crate) fn note_native_skill_read_tool(
        &self,
        run_id: &str,
        project_id: &str,
        checkout: &Path,
        tool_name: &str,
        args: &str,
    ) -> Result<bool> {
        if !is_native_file_read_tool(tool_name) {
            return Ok(false);
        }
        let Some(raw) = native_file_read_path(args) else {
            return Ok(false);
        };
        let candidates = if raw.is_absolute() {
            vec![raw]
        } else {
            let mut candidates = vec![checkout.join(&raw)];
            if let Ok(root) = self.workspace.root() {
                candidates.push(root.join(&raw));
            }
            candidates
        };
        for path in candidates {
            if self.note_native_skill_read(run_id, project_id, &path)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Records a verified filesystem read (`verified_fs`) when an engine reads a native
    /// `SKILL.md` under `.claude/skills/<name>/SKILL.md`, `.agents/skills/<name>/SKILL.md`,
    /// or `skills-local/<name>/SKILL.md`. Enforces trusted-project access, rejects symlinks
    /// and `..` segments, verifies `SKILL.md` is a regular file, and confirms the canonical
    /// path is strictly contained within an allowed root (project checkout, managed library,
    /// `<data>/skills-local`, or `<data>/runs/<run_id>/skills-local-view`).
    pub fn note_native_skill_read(
        &self,
        run_id: &str,
        project_id: &str,
        path: &Path,
    ) -> Result<bool> {
        self.decision_access(project_id)?;
        if path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        {
            return Ok(false);
        }
        let Some(skill_name) = extract_native_skill_name(path) else {
            return Ok(false);
        };
        let Ok(file_meta) = std::fs::symlink_metadata(path) else {
            return Ok(false);
        };
        if file_meta.file_type().is_symlink() || !file_meta.is_file() {
            return Ok(false);
        }
        let Some(skill_dir) = path.parent() else {
            return Ok(false);
        };
        let Ok(dir_meta) = std::fs::symlink_metadata(skill_dir) else {
            return Ok(false);
        };
        if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
            return Ok(false);
        }
        let Ok(canon_path) = canonicalize(path) else {
            return Ok(false);
        };
        let allowed_roots = self.allowed_native_skill_roots(project_id, run_id);
        if !allowed_roots
            .iter()
            .any(|root| canon_path.starts_with(root))
        {
            return Ok(false);
        }
        let Ok(file) = std::fs::File::open(&canon_path) else {
            return Ok(false);
        };
        let mut bytes = Vec::new();
        if file
            .take((MAX_SKILL_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() > MAX_SKILL_BYTES
        {
            return Ok(false);
        }
        let skill_revision = sha256_hex(&bytes);
        let entry = CrewRunSkillLedgerEntry {
            id: new_id(),
            run_id: run_id.to_owned(),
            project_id: project_id.to_owned(),
            skill_name: skill_name.clone(),
            skill_revision,
            selection_reason: "native_skill_read".into(),
            delivery_route: "native_fs".into(),
            observed_read_state: SkillReadState::VerifiedFs,
            obligations: super::verify_link::obligation_ids(&skill_name),
            satisfied_state: SkillSatisfiedState::Unknown,
            recorded_at: now(),
        };
        self.store.record_skill_read(&entry)?;
        Ok(true)
    }

    fn allowed_native_skill_roots(&self, project_id: &str, run_id: &str) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        if let Ok(project) = self.store.project(project_id)
            && let Ok(canon) = canonicalize(Path::new(&project.path))
        {
            roots.push(canon);
        }
        if let Ok(lib_root) = self.workspace.root()
            && let Ok(canon) = canonicalize(&lib_root)
        {
            roots.push(canon);
        }
        if let Ok(canon) = canonicalize(&self.config.data_dir.join(AREA_DIR)) {
            roots.push(canon);
        }
        if !run_id.is_empty()
            && !run_id.contains(['/', '\\', ':'])
            && run_id != "."
            && run_id != ".."
        {
            let run_view = self
                .config
                .data_dir
                .join("runs")
                .join(run_id)
                .join("skills-local-view");
            if let Ok(canon) = canonicalize(&run_view) {
                roots.push(canon);
            }
        }
        roots
    }

    /// Transitions `satisfied_state` (`Unknown -> Verified | Failed | Waived`) for a skill
    /// in `crew_run_skill_ledger` after verification gates complete. Enforces trusted-project
    /// access and writes an append-only audit row before mutating.
    pub fn record_skill_obligation_verdict(
        &self,
        run_id: &str,
        project_id: &str,
        skill_name: &str,
        satisfied_state: SkillSatisfiedState,
    ) -> Result<()> {
        self.decision_access(project_id)?;
        let trimmed = skill_name.trim();
        if trimmed.is_empty() {
            return Err(CoreError::Invalid("skill_name cannot be empty.".into()));
        }
        self.store
            .update_skill_obligation_verdict(run_id, project_id, trimmed, satisfied_state)
    }

    /// Records code-decided verification evidence for active decision versions on the exact
    /// tested commit SHA. Passing evidence transitions `Challenged | Contradicted -> Revalidated`
    /// and `Recorded -> Applicable`; failing evidence transitions to `Contradicted`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_verification_decision_evidence(
        &self,
        project_id: &str,
        decision_version_ids: &[String],
        check_id: &str,
        check_kind: DecisionEvidenceCheckKind,
        commit: &str,
        passed: bool,
        evidence_uri: Option<&str>,
    ) -> Result<usize> {
        if decision_version_ids.is_empty() {
            return Ok(0);
        }
        self.decision_access(project_id)?;
        let safe_check_id = validate_safe_text(check_id, 128, false, "checkId")?;
        let safe_commit = validate_safe_text(commit, 128, false, "testedRevision")?;
        let safe_uri = match evidence_uri {
            Some(uri) => Some(validate_safe_text(uri, 256, false, "evidenceUri")?),
            None => None,
        };
        let config_digest = sha256_hex(format!("{safe_check_id}:{safe_commit}").as_bytes());
        let result = if passed {
            DecisionEvidenceResult::Pass
        } else {
            DecisionEvidenceResult::Fail
        };

        let mut recorded = 0usize;
        let mut seen = HashSet::new();
        for version_id in decision_version_ids {
            if !seen.insert(version_id.as_str()) {
                continue;
            }
            let Some(decision_id) = self.store.decision_id_for_version(project_id, version_id)?
            else {
                continue;
            };
            let req = AttachDecisionEvidenceRequest {
                version_id: Some(version_id.clone()),
                check_id: safe_check_id.clone(),
                check_kind,
                tested_revision: safe_commit.clone(),
                config_digest: config_digest.clone(),
                result,
                evidence_uri: safe_uri.clone(),
            };
            self.store
                .attach_decision_evidence(project_id, &decision_id, &req)?;
            recorded += 1;
        }
        Ok(recorded)
    }
}

/// True for engine tool names that read one file from disk.
pub(crate) fn is_native_file_read_tool(tool_name: &str) -> bool {
    matches!(
        tool_name.trim().to_ascii_lowercase().as_str(),
        "read" | "read_file" | "file_read" | "view_file"
    )
}

/// Extracts the path an engine's file-read tool was called with from its JSON arguments.
pub(crate) fn native_file_read_path(args: &str) -> Option<PathBuf> {
    fn path_from_value(value: &serde_json::Value) -> Option<&str> {
        let object = value.as_object()?;
        for key in ["file_path", "filePath", "path", "target_file"] {
            if let Some(path) = object.get(key).and_then(serde_json::Value::as_str)
                && !path.trim().is_empty()
            {
                return Some(path.trim());
            }
        }
        for key in ["input", "arguments"] {
            if let Some(path) = object.get(key).and_then(path_from_value) {
                return Some(path);
            }
        }
        None
    }

    let value: serde_json::Value = serde_json::from_str(args).ok()?;
    path_from_value(&value).map(PathBuf::from)
}

/// Extracts `<name>` if `path` points to `.claude/skills/<name>/SKILL.md`,
/// `.agents/skills/<name>/SKILL.md`, or `skills-local/<name>/SKILL.md`.
pub(crate) fn extract_native_skill_name(path: &Path) -> Option<String> {
    let raw = path.to_string_lossy().replace('\\', "/");
    let parts: Vec<&str> = raw.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 3 || !parts.last().is_some_and(|f| *f == "SKILL.md") {
        return None;
    }
    let name = parts[parts.len() - 2];
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains([':', '/'])
        || name.chars().any(char::is_control)
    {
        return None;
    }
    let parent = parts[parts.len() - 3];
    if parent == "skills-local" {
        return Some(name.to_owned());
    }
    if parent == "skills" && parts.len() >= 4 {
        let grand = parts[parts.len() - 4];
        if grand == ".claude" || grand == ".agents" {
            return Some(name.to_owned());
        }
    }
    None
}
