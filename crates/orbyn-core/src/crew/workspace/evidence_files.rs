//! Task-owned immutable PNGs and check logs. Only successful writes produce public metadata; bytes and paths stay private.
use orbyn_contracts::{ArtifactKind, CrewHash, CrewShortText, EvidenceArtifact};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};

pub(in crate::crew) enum Role {
    Capture,
    Difference,
}
impl Role {
    /// The contract kind this kept image is, so the record says what the file is.
    fn kind(&self) -> ArtifactKind {
        match self {
            Role::Capture => ArtifactKind::Screenshot,
            Role::Difference => ArtifactKind::Diff,
        }
    }
}
struct Pending(PathBuf);
impl Drop for Pending {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Atomic publication without replacement. A repeated capture may reuse identical bytes in this task only.
pub(in crate::crew) fn keep(
    dir: &Path,
    png: &[u8],
    role: Role,
) -> Result<EvidenceArtifact, String> {
    if png.is_empty()
        || png.len() > crate::crew::browser::MAX_IMAGE_BYTES
        || !png.starts_with(b"\x89PNG\r\n\x1a\n")
    {
        return Err("The image is not a PNG within the size limit.".into());
    }
    let digest = write_object(dir, png, "png")?;
    Ok(EvidenceArtifact {
        kind: role.kind(),
        hash: CrewHash::new(format!("sha256:{digest}"))?,
        name: Some(CrewShortText::new(match role {
            Role::Capture => "Page capture",
            Role::Difference => "Pixel difference",
        })?),
    })
}

/// Keeps a check's own output, already redacted and capped by the caller, as a `log` artifact.
pub(in crate::crew) fn keep_log(dir: &Path, text: &str) -> Result<EvidenceArtifact, String> {
    if text.is_empty() {
        return Err("The check printed no output to keep.".into());
    }
    let digest = write_object(dir, text.as_bytes(), "log")?;
    Ok(EvidenceArtifact {
        kind: ArtifactKind::Log,
        hash: CrewHash::new(format!("sha256:{digest}"))?,
        name: Some(CrewShortText::new("Check output")?),
    })
}

fn write_object(dir: &Path, png: &[u8], extension: &str) -> Result<String, String> {
    let digest = crate::util::hex(&Sha256::digest(png));
    let objects = dir.join("objects");
    std::fs::create_dir_all(&objects).map_err(|e| e.to_string())?;
    let destination = objects.join(format!("{digest}.{extension}"));
    if !std::fs::symlink_metadata(&objects)
        .map_err(|e| e.to_string())?
        .is_dir()
    {
        return Err("The evidence objects path is not an owned directory.".into());
    }
    let temporary = objects.join(format!(".{}.tmp", crate::util::new_id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary).map_err(|e| e.to_string())?;
    // Only create_new establishes ownership of this temporary file.
    let pending = Pending(temporary);
    file.write_all(png)
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    match std::fs::hard_link(&pending.0, &destination) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = std::fs::symlink_metadata(&destination).map_err(|e| e.to_string())?;
            if !meta.is_file()
                || meta.len() != png.len() as u64
                || std::fs::read(&destination).map_err(|e| e.to_string())? != png
            {
                return Err("The retained file does not match its hash.".into());
            }
        }
        Err(e) => return Err(e.to_string()),
    }
    Ok(digest)
}
