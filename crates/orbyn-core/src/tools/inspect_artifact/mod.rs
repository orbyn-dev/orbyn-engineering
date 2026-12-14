//! Bounded, read-only local artifact metadata inspector.
//!
//! Reads at most `MAX_HEADER_READ_BYTES` from a single person-selected regular file without
//! following symlinks, executing code, mounting, extracting, writing, or making network calls.
//! Never returns or logs the full path.

mod parsers;
#[cfg(test)]
mod tests;

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::Path;

use orbyn_contracts::{
    ArtifactInspectLimits, ArtifactInspection, ArtifactSigningInfo, ArtifactSigningStatus,
};

use crate::error::{CoreError, Result};

/// Maximum file size accepted for inspection (2 GiB).
pub const MAX_ARTIFACT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Maximum number of header bytes read from disk (256 KiB).
pub const MAX_HEADER_READ_BYTES: usize = 256 * 1024;

pub(super) const SIGNING_PRESENT_LABEL: &str = "Signature present · verification unavailable";
pub(super) const SIGNING_NOT_FOUND_LABEL: &str = "No signature found";
pub(super) const SIGNING_UNKNOWN_LABEL: &str = "Couldn’t determine signing status";

pub(super) const LC_CODE_SIGNATURE: u32 = 0x0000_001D;

/// Inspects metadata of one local regular file within strict size and read bounds.
pub fn inspect_local_file(raw_path: &str) -> Result<ArtifactInspection> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid("Choose a local file to inspect.".into()));
    }
    if trimmed.contains('\0') {
        return Err(CoreError::Invalid("Choose a valid local file path.".into()));
    }

    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return Err(CoreError::Invalid(
            "Choose an absolute local file path.".into(),
        ));
    }

    // Never follow symlinks: inspect the link entry itself first.
    let meta = std::fs::symlink_metadata(path).map_err(map_metadata_error)?;
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        return Err(CoreError::Invalid(
            "Symbolic links cannot be inspected. Choose a regular file.".into(),
        ));
    }
    if meta.is_dir() {
        return Err(CoreError::Invalid(
            "Folders cannot be inspected. Choose a single regular file.".into(),
        ));
    }
    if !meta.is_file() {
        return Err(CoreError::Invalid(
            "Only regular files can be inspected.".into(),
        ));
    }

    let size_bytes = meta.len();
    if size_bytes > MAX_ARTIFACT_BYTES {
        return Err(CoreError::FileTooLarge {
            size: size_bytes,
            limit: MAX_ARTIFACT_BYTES,
        });
    }

    let basename = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| CoreError::Invalid("Choose a regular file to inspect.".into()))?;

    let file = open_regular_readonly(path)?;
    let opened_meta = file.metadata().map_err(map_metadata_error)?;
    if !opened_meta.is_file() {
        return Err(CoreError::Invalid(
            "Only regular files can be inspected.".into(),
        ));
    }
    let opened_size = opened_meta.len();
    if opened_size > MAX_ARTIFACT_BYTES {
        return Err(CoreError::FileTooLarge {
            size: opened_size,
            limit: MAX_ARTIFACT_BYTES,
        });
    }

    let to_read = usize::try_from(opened_size.min(MAX_HEADER_READ_BYTES as u64))
        .unwrap_or(MAX_HEADER_READ_BYTES);
    let mut header = Vec::with_capacity(to_read);
    file.take(MAX_HEADER_READ_BYTES as u64)
        .read_to_end(&mut header)
        .map_err(|_| CoreError::Unreadable("Couldn’t read bytes from that file.".into()))?;

    Ok(parse_artifact_bytes(basename, opened_size, &header))
}

fn open_regular_readonly(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path).map_err(|err| {
        #[cfg(unix)]
        if err.raw_os_error() == Some(libc::ELOOP) {
            return CoreError::Invalid(
                "Symbolic links cannot be inspected. Choose a regular file.".into(),
            );
        }
        map_metadata_error(err)
    })
}

fn map_metadata_error(err: std::io::Error) -> CoreError {
    match err.kind() {
        ErrorKind::NotFound => CoreError::FileMissing,
        ErrorKind::PermissionDenied => {
            CoreError::PolicyDenied("Orbyn does not have permission to read that file.".into())
        }
        _ => CoreError::Unreadable("Couldn’t read metadata for that file.".into()),
    }
}

fn default_limits() -> ArtifactInspectLimits {
    ArtifactInspectLimits {
        max_bytes: MAX_ARTIFACT_BYTES,
        read_cap_bytes: MAX_HEADER_READ_BYTES as u64,
    }
}

pub(super) fn parse_artifact_bytes(
    basename: String,
    size_bytes: u64,
    bytes: &[u8],
) -> ArtifactInspection {
    if let Some(parsed) = parsers::try_parse_macho(bytes) {
        return parsed.into_inspection(basename, size_bytes);
    }
    if let Some(parsed) = parsers::try_parse_macho_fat(bytes) {
        return parsed.into_inspection(basename, size_bytes);
    }
    if let Some(parsed) = try_parse_elf(bytes) {
        return parsed.into_inspection(basename, size_bytes);
    }
    if let Some(parsed) = parsers::try_parse_pe(bytes, size_bytes) {
        return parsed.into_inspection(basename, size_bytes);
    }
    if let Some(parsed) = try_parse_zip(bytes) {
        return parsed.into_inspection(basename, size_bytes);
    }

    ArtifactInspection {
        basename,
        size_bytes,
        format: "Unsupported format".to_owned(),
        format_source: "File header".to_owned(),
        architectures: Vec::new(),
        signing: ArtifactSigningInfo {
            status: ArtifactSigningStatus::Unknown,
            label: SIGNING_UNKNOWN_LABEL.to_owned(),
            signer: None,
            source: "Unsupported format".to_owned(),
        },
        limits: default_limits(),
        warnings: vec![
            "Unsupported format. Showing only reliably available file facts.".to_owned(),
        ],
    }
}

pub(super) struct ParsedHeader {
    pub(super) format: String,
    pub(super) format_source: String,
    pub(super) architectures: Vec<String>,
    pub(super) signing: ArtifactSigningInfo,
    pub(super) warnings: Vec<String>,
}

impl ParsedHeader {
    fn into_inspection(self, basename: String, size_bytes: u64) -> ArtifactInspection {
        ArtifactInspection {
            basename,
            size_bytes,
            format: self.format,
            format_source: self.format_source,
            architectures: self.architectures,
            signing: self.signing,
            limits: default_limits(),
            warnings: self.warnings,
        }
    }
}

pub(super) fn read_u16(bytes: &[u8], offset: usize, little_endian: bool) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    let arr = [slice[0], slice[1]];
    Some(if little_endian {
        u16::from_le_bytes(arr)
    } else {
        u16::from_be_bytes(arr)
    })
}

pub(super) fn read_u32(bytes: &[u8], offset: usize, little_endian: bool) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    let arr = [slice[0], slice[1], slice[2], slice[3]];
    Some(if little_endian {
        u32::from_le_bytes(arr)
    } else {
        u32::from_be_bytes(arr)
    })
}

pub(super) fn read_u64(bytes: &[u8], offset: usize, little_endian: bool) -> Option<u64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    let arr = [
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ];
    Some(if little_endian {
        u64::from_le_bytes(arr)
    } else {
        u64::from_be_bytes(arr)
    })
}

fn try_parse_elf(bytes: &[u8]) -> Option<ParsedHeader> {
    if bytes.get(0..4) != Some(&[0x7F, b'E', b'L', b'F']) {
        return None;
    }

    let mut architectures = Vec::new();
    let mut warnings = Vec::new();

    if bytes.len() < 20 {
        warnings.push("ELF header was truncated before machine metadata could be read.".to_owned());
    } else {
        let ei_class = bytes[4];
        let ei_data = bytes[5];
        let little_endian = match ei_data {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        };
        if let Some(le) = little_endian {
            if let Some(machine) = read_u16(bytes, 18, le) {
                let arch = match machine {
                    0x00B7 => Some("arm64"),
                    0x003E => Some("x86_64"),
                    0x0003 => Some("x86"),
                    0x0028 => Some("arm"),
                    0x00F3 => Some(if ei_class == 1 { "riscv32" } else { "riscv64" }),
                    0x0014 => Some("ppc"),
                    0x0015 => Some("ppc64"),
                    0x0016 => Some("s390x"),
                    0x0008 => Some("mips"),
                    _ => None,
                };
                if let Some(name) = arch {
                    architectures.push(name.to_owned());
                }
            }
        } else {
            warnings.push("ELF header endianness field was unrecognized.".to_owned());
        }
    }

    Some(ParsedHeader {
        format: "ELF".to_owned(),
        format_source: "ELF header".to_owned(),
        architectures,
        signing: ArtifactSigningInfo {
            status: ArtifactSigningStatus::Unknown,
            label: SIGNING_UNKNOWN_LABEL.to_owned(),
            signer: None,
            source: "ELF header has no standard embedded code signature".to_owned(),
        },
        warnings,
    })
}

fn try_parse_zip(bytes: &[u8]) -> Option<ParsedHeader> {
    let sig = bytes.get(0..4)?;
    if sig != [0x50, 0x4B, 0x03, 0x04] && sig != [0x50, 0x4B, 0x05, 0x06] {
        return None;
    }
    Some(ParsedHeader {
        format: "ZIP / Package".to_owned(),
        format_source: "ZIP local file header".to_owned(),
        architectures: Vec::new(),
        signing: ArtifactSigningInfo {
            status: ArtifactSigningStatus::Unknown,
            label: SIGNING_UNKNOWN_LABEL.to_owned(),
            signer: None,
            source: "ZIP header inspection does not verify archive signatures".to_owned(),
        },
        warnings: Vec::new(),
    })
}
