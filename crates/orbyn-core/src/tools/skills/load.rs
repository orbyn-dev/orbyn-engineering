//! Reading one allowed skill file: pinned MCP loads with delivery receipts, and the
//! plain reads the bootstrap list and settings use.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use orbyn_contracts::Thread;
use serde_json::json;

use crate::error::{CoreError, Result};
use crate::tools::skills_index::SkillOrigin;
use crate::tools::skills_pin::{
    RunSkills, ServedSkill, SkillUnavailable, SkillUnavailableReason, normalize_skill_file,
};
use crate::tools::skills_refresh::{MAX_REFERENCED_BYTES, MAX_SKILL_BYTES};
use crate::util::canonicalize;

use super::SkillService;

struct ReadPinned {
    text: String,
    source: &'static str,
    file: String,
    digest: String,
}

impl SkillService {
    /// The published overlay root and revision, when a validated revision is current.
    /// `None` means readers use the workspace library root and its own revision.
    pub(crate) fn overlay_library(&self) -> Option<(PathBuf, String)> {
        self.revisions
            .current()
            .map(|current| (current.root, current.revision))
    }

    /// The library root for the current generation: a published revision when one
    /// exists, otherwise the workspace library.
    pub(super) fn library_root(&self) -> Result<Option<PathBuf>> {
        if let Some(root) = self.revisions.current_root() {
            return Ok(Some(root));
        }
        self.library_root_for_generation(0)
    }

    /// The root a pin resolved at `generation` reads. Generation 0 is the workspace
    /// library; a published generation reads its immutable revision root.
    pub(super) fn library_root_for_generation(&self, generation: u64) -> Result<Option<PathBuf>> {
        if let Some(root) = self.revisions.root_for_generation(generation) {
            return Ok(Some(root));
        }
        if generation == 0 || self.revisions.is_current_without_overlay(generation) {
            return match self.workspace.root() {
                Ok(root) => Ok(Some(root)),
                Err(CoreError::WorkspaceRequired) => Ok(None),
                Err(error) => Err(error),
            };
        }
        Ok(None)
    }

    /// Record only bytes actually served through the authenticated MCP binding. The
    /// attempt's pin decides origin, path and expected content; the original and
    /// delivered (capped) digests/bytes and truncation stay separate. Native discovery
    /// and search have no such proof.
    pub(in crate::tools) async fn load_for_run(
        &self,
        scope: &crate::governance::approvals::RunScope,
        name: &str,
        file: Option<&str>,
        purpose: Option<&str>,
        allowed: &[String],
    ) -> Result<ServedSkill> {
        if self.store.run(&scope.run_id)?.thread_id != scope.thread_id {
            return Err(CoreError::RunClosed);
        }
        let thread = self.store.thread(&scope.thread_id)?;
        let pin = self.ensure_pin(&scope.run_id, allowed, false)?;
        let generation = pin.library_generation();
        let current_generation = self.revisions.generation();
        let before = self.workspace.identity().await.ok();
        let read = match self.read_pinned(&pin, &thread, name, file, allowed) {
            Ok(read) => read,
            Err(unavailable) => {
                let source = pin.get(name).map(|skill| skill.origin.as_str());
                let normalized = normalize_skill_file(file);
                let _ = self.store.append_run_event(
                    &scope.run_id,
                    &orbyn_contracts::AgUiEvent::Custom {
                        name: "skill.unavailable".into(),
                        value: json!({
                            "skill_id": name,
                            "source": source,
                            "file": normalized,
                            "reason": unavailable.reason.as_str(),
                            "pinned": true,
                        }),
                    },
                );
                return Err(CoreError::Invalid(unavailable.message()));
            }
        };
        let original_digest = crate::util::sha256_hex(read.text.as_bytes());
        let capped = crate::tools::mcp::capped(&read.text);
        let truncated = capped.as_ref() != read.text.as_str();
        let delivered_digest = crate::util::sha256_hex(capped.as_bytes());
        let revision = if read.source != "library" {
            None
        } else if generation != current_generation {
            // The receipt names the pinned old revision, never the current library.
            self.revisions.revision_for_generation(generation)
        } else if let Some(revision) = self.revisions.current_revision() {
            Some(revision)
        } else {
            match before {
                Some((rev, false))
                    if self.workspace.identity().await.ok() == Some((rev.clone(), false))
                        && matches!(rev.len(), 40 | 64)
                        && rev.bytes().all(|b| b.is_ascii_hexdigit()) =>
                {
                    Some(rev)
                }
                _ => None,
            }
        };
        let original_bytes = read.text.len() as u64;
        let delivered_bytes = capped.len() as u64;
        let delivered = capped.into_owned();
        let (selection_basis, purpose) =
            self.resolve_load_selection(&scope.run_id, &pin, name, purpose);
        let mut receipt = json!({
            "skill_id": name,
            "source": read.source,
            "digest": delivered_digest,
            "library_revision": revision,
            "file": read.file,
            "original_digest": original_digest,
            "original_bytes": original_bytes,
            "delivered_bytes": delivered_bytes,
            "truncated": truncated,
            "pinned": true,
            "body_digest": read.digest,
            "selection_basis": selection_basis.as_str(),
        });
        if let Some(purpose) = &purpose {
            receipt["purpose"] = json!(purpose);
        }
        self.store.append_run_event(
            &scope.run_id,
            &orbyn_contracts::AgUiEvent::Custom {
                name: if crate::tools::mcp::complete_skill(file, &read.text) {
                    "skill.loaded".into()
                } else {
                    "skill.partial".into()
                },
                value: receipt,
            },
        )?;
        Ok(ServedSkill {
            text: delivered,
            original_bytes,
            delivered_bytes,
            original_digest,
            delivered_digest,
            truncated,
            source: read.source,
            file: read.file,
            body_digest: read.digest,
            pinned: true,
        })
    }

    /// Verify a pinned identity against the current inventory and the thread's current
    /// policy, then read the exact file and compare its digest to the pinned digest.
    /// A changed body or removed entry refuses this attempt; it never switches to a
    /// same-named skill from another source or to a newer revision.
    fn read_pinned(
        &self,
        pin: &RunSkills,
        thread: &Thread,
        name: &str,
        file: Option<&str>,
        allowed: &[String],
    ) -> std::result::Result<ReadPinned, SkillUnavailable> {
        let _files = self.revisions.read_files();
        let fail = |reason| SkillUnavailable::new(reason, name);
        if !allowed.iter().any(|skill| skill == name) {
            return Err(fail(SkillUnavailableReason::NotAllowed));
        }
        let pinned = pin
            .get(name)
            .ok_or_else(|| fail(SkillUnavailableReason::NotInInventory))?;
        let generation = pin.library_generation();
        let old_generation = generation != self.revisions.generation();
        let index = self
            .index_unlocked()
            .map_err(|_| fail(SkillUnavailableReason::InventoryUnavailable))?;
        if old_generation && pinned.origin == SkillOrigin::Library {
            // A complete current scan that no longer lists the skill is a confirmed
            // removal: revoke it immediately. A changed body keeps the pinned revision.
            if index.complete && !index.library_listed(name) {
                return Err(fail(SkillUnavailableReason::Missing));
            }
        } else {
            match index.find(name) {
                Some(entry)
                    if entry.origin == pinned.origin && entry.body_digest == pinned.body_digest => {
                }
                Some(entry) if entry.origin != pinned.origin => {
                    return Err(fail(SkillUnavailableReason::SourceChanged));
                }
                Some(_) => return Err(fail(SkillUnavailableReason::RevisionChanged)),
                None => return Err(fail(SkillUnavailableReason::Missing)),
            }
        }
        let current = self.current_allowed(thread.skill_profile.as_deref(), &index);
        if !current.iter().any(|skill| skill == name) {
            return Err(fail(SkillUnavailableReason::Revoked));
        }
        let relative = normalize_skill_file(file)
            .ok_or_else(|| fail(SkillUnavailableReason::NotPartOfPinnedRevision))?;
        let expected = pinned
            .expected_digest(&relative)
            .ok_or_else(|| fail(SkillUnavailableReason::NotPartOfPinnedRevision))?
            .to_owned();
        let folder = match pinned.origin {
            SkillOrigin::Library => {
                let root = self
                    .library_root_for_generation(generation)
                    .ok()
                    .flatten()
                    .ok_or_else(|| fail(SkillUnavailableReason::InventoryUnavailable))?;
                canonicalize(&root.join(&pinned.folder))
                    .map_err(|_| fail(SkillUnavailableReason::Missing))?
            }
            SkillOrigin::Device => canonicalize(&self.local.root().join(&pinned.folder))
                .map_err(|_| fail(SkillUnavailableReason::Missing))?,
        };
        let path = canonicalize(&folder.join(&relative))
            .map_err(|_| fail(SkillUnavailableReason::Missing))?;
        if !path.starts_with(&folder) {
            return Err(fail(SkillUnavailableReason::NotPartOfPinnedRevision));
        }
        let limit = match (pinned.origin, relative.as_str()) {
            (SkillOrigin::Device, "SKILL.md") => crate::tools::local_skills::MAX_SKILL_BYTES as u64,
            (SkillOrigin::Library, "SKILL.md") => MAX_SKILL_BYTES,
            _ => MAX_REFERENCED_BYTES,
        };
        let bytes = read_bounded_bytes(&path, limit).map_err(fail)?;
        if crate::util::sha256_hex(&bytes) != expected {
            // Record the new state for later assignments; this attempt still refuses
            // rather than switching to a different revision mid-attempt.
            let root = self.library_root().ok().flatten();
            let _ = self.index.refresh(root.as_deref(), &self.local);
            return Err(fail(SkillUnavailableReason::RevisionChanged));
        }
        let text =
            String::from_utf8(bytes).map_err(|_| fail(SkillUnavailableReason::Unreadable))?;
        Ok(ReadPinned {
            text,
            source: pinned.origin.as_str(),
            file: relative,
            digest: expected,
        })
    }

    /// Reads an allowed file without attributing it to an engine run.
    pub fn load(&self, name: &str, file: Option<&str>, allowed: &[String]) -> Result<String> {
        self.read_skill(name, file, allowed).map(|(text, _)| text)
    }

    /// Reads a file of an allowed skill. The resolved path must stay inside that
    /// skill's folder, so neither `..` nor a symlink can reach anything else. A name the
    /// shared library holds is read from the library; a local skill is only read when the
    /// library does not hold that name.
    fn read_skill(
        &self,
        name: &str,
        file: Option<&str>,
        allowed: &[String],
    ) -> Result<(String, &'static str)> {
        let _files = self.revisions.read_files();
        if !allowed.iter().any(|skill| skill == name)
            || name.is_empty()
            || name == "."
            || name == ".."
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
        {
            return Err(CoreError::NotFound(format!("skill {name}")));
        }
        let relative = Path::new(file.unwrap_or("SKILL.md"));
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(CoreError::NotFound("skill file".into()));
        }
        // A name the library catalog lists is always the library's, even when its
        // entry could not be read this scan: a device skill of that name never shadows
        // it and a removed entry never silently switches to the device copy.
        let library_holds = self.index_unlocked()?.library_listed(name);
        if !library_holds && self.local.contains(name) {
            return self.local.read(name, file).map(|text| (text, "device"));
        }
        let library_root = self.library_root()?.ok_or(CoreError::WorkspaceRequired)?;
        let root = canonicalize(&library_root.join("skills").join(name))
            .map_err(|_| CoreError::NotFound(format!("skill {name}")))?;
        let path = canonicalize(&root.join(relative))
            .map_err(|_| CoreError::NotFound("skill file".into()))?;
        if !path.starts_with(&root) {
            return Err(CoreError::NotFound("skill file".into()));
        }
        let limit = if relative == Path::new("SKILL.md") {
            MAX_SKILL_BYTES
        } else {
            MAX_REFERENCED_BYTES
        };
        let bytes = read_bounded_bytes(&path, limit).map_err(|reason| {
            let msg = match reason {
                SkillUnavailableReason::TooLarge => format!("skill file exceeds {limit} bytes."),
                _ => "skill file could not be read.".into(),
            };
            CoreError::Invalid(msg)
        })?;
        let text = String::from_utf8(bytes)
            .map_err(|_| CoreError::Invalid("skill file is not valid UTF-8.".into()))?;
        Ok((text, "library"))
    }
}

fn read_bounded_bytes(
    path: &Path,
    limit: u64,
) -> std::result::Result<Vec<u8>, SkillUnavailableReason> {
    let err = |_| SkillUnavailableReason::Unreadable;
    if std::fs::metadata(path).map_err(err)?.len() > limit {
        return Err(SkillUnavailableReason::TooLarge);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(err)?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(err)?;
    (bytes.len() as u64 <= limit)
        .then_some(bytes)
        .ok_or(SkillUnavailableReason::TooLarge)
}
