//! Bounded, read-only local artifact metadata inspector.
//!
//! Reads at most `MAX_HEADER_READ_BYTES` from a single person-selected regular file without
//! following symlinks, executing code, mounting, extracting, writing, or making network calls.
//! Never returns or logs the full path.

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

const SIGNING_PRESENT_LABEL: &str = "Signature present · verification unavailable";
const SIGNING_NOT_FOUND_LABEL: &str = "No signature found";
const SIGNING_UNKNOWN_LABEL: &str = "Couldn’t determine signing status";

const LC_CODE_SIGNATURE: u32 = 0x0000_001D;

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

fn parse_artifact_bytes(basename: String, size_bytes: u64, bytes: &[u8]) -> ArtifactInspection {
    if let Some(parsed) = try_parse_macho(bytes) {
        return parsed.into_inspection(basename, size_bytes);
    }
    if let Some(parsed) = try_parse_macho_fat(bytes) {
        return parsed.into_inspection(basename, size_bytes);
    }
    if let Some(parsed) = try_parse_elf(bytes) {
        return parsed.into_inspection(basename, size_bytes);
    }
    if let Some(parsed) = try_parse_pe(bytes, size_bytes) {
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

struct ParsedHeader {
    format: String,
    format_source: String,
    architectures: Vec<String>,
    signing: ArtifactSigningInfo,
    warnings: Vec<String>,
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

fn read_u16(bytes: &[u8], offset: usize, little_endian: bool) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    let arr = [slice[0], slice[1]];
    Some(if little_endian {
        u16::from_le_bytes(arr)
    } else {
        u16::from_be_bytes(arr)
    })
}

fn read_u32(bytes: &[u8], offset: usize, little_endian: bool) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    let arr = [slice[0], slice[1], slice[2], slice[3]];
    Some(if little_endian {
        u32::from_le_bytes(arr)
    } else {
        u32::from_be_bytes(arr)
    })
}

fn read_u64(bytes: &[u8], offset: usize, little_endian: bool) -> Option<u64> {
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

fn macho_cpu_name(cputype: u32) -> Option<&'static str> {
    match cputype {
        0x0100_000C => Some("arm64"),
        0x0200_000C => Some("arm64_32"),
        0x0100_0007 => Some("x86_64"),
        0x0000_000C => Some("arm"),
        0x0000_0007 => Some("x86"),
        0x0000_0012 => Some("ppc"),
        0x0100_0012 => Some("ppc64"),
        _ => None,
    }
}

fn try_parse_macho(bytes: &[u8]) -> Option<ParsedHeader> {
    let magic = read_u32(bytes, 0, false)?;
    let (is_64, little_endian) = match magic {
        0xFEED_FACF => (true, false),
        0xCFFA_EDFE => (true, true),
        0xFEED_FACE => (false, false),
        0xCEFA_EDFE => (false, true),
        _ => return None,
    };

    let header_size: usize = if is_64 { 32 } else { 28 };
    let mut architectures = Vec::new();
    if let Some(cputype) = read_u32(bytes, 4, little_endian)
        && let Some(name) = macho_cpu_name(cputype)
    {
        architectures.push(name.to_owned());
    }

    let mut warnings = Vec::new();
    if bytes.len() < header_size {
        warnings.push("Mach-O header was truncated before load commands could be read.".to_owned());
        return Some(ParsedHeader {
            format: "Mach-O".to_owned(),
            format_source: "Mach-O header".to_owned(),
            architectures,
            signing: ArtifactSigningInfo {
                status: ArtifactSigningStatus::Unknown,
                label: SIGNING_UNKNOWN_LABEL.to_owned(),
                signer: None,
                source: "Mach-O header (truncated)".to_owned(),
            },
            warnings,
        });
    }

    let ncmds = read_u32(bytes, 16, little_endian).unwrap_or(0);
    let sizeofcmds = read_u32(bytes, 20, little_endian).unwrap_or(0) as usize;
    let cmds_end = header_size.checked_add(sizeofcmds);

    let mut offset = header_size;
    let mut found_signature = false;
    let mut truncated = false;

    for _ in 0..ncmds {
        let Some(cmd) = read_u32(bytes, offset, little_endian) else {
            truncated = true;
            break;
        };
        let Some(cmdsize) = read_u32(bytes, offset.saturating_add(4), little_endian) else {
            truncated = true;
            break;
        };
        let cmdsize_usize = cmdsize as usize;
        if cmdsize_usize < 8 {
            truncated = true;
            break;
        }
        let Some(next) = offset.checked_add(cmdsize_usize) else {
            truncated = true;
            break;
        };
        if next > bytes.len() {
            truncated = true;
            break;
        }
        if let Some(end) = cmds_end
            && next > end
        {
            truncated = true;
            break;
        }
        if cmd == LC_CODE_SIGNATURE {
            found_signature = true;
            break;
        }
        offset = next;
    }

    let signing = if found_signature {
        ArtifactSigningInfo {
            status: ArtifactSigningStatus::PresentUnverified,
            label: SIGNING_PRESENT_LABEL.to_owned(),
            signer: None,
            source: "Mach-O LC_CODE_SIGNATURE load command".to_owned(),
        }
    } else if truncated || cmds_end.is_none_or(|end| end > bytes.len()) {
        warnings.push(
            "Mach-O load commands were truncated before finishing; signing status could not be determined."
                .to_owned(),
        );
        ArtifactSigningInfo {
            status: ArtifactSigningStatus::Unknown,
            label: SIGNING_UNKNOWN_LABEL.to_owned(),
            signer: None,
            source: "Mach-O load commands (truncated)".to_owned(),
        }
    } else {
        ArtifactSigningInfo {
            status: ArtifactSigningStatus::NotFound,
            label: SIGNING_NOT_FOUND_LABEL.to_owned(),
            signer: None,
            source: "Mach-O load commands".to_owned(),
        }
    };

    Some(ParsedHeader {
        format: "Mach-O".to_owned(),
        format_source: "Mach-O header".to_owned(),
        architectures,
        signing,
        warnings,
    })
}

fn try_parse_macho_fat(bytes: &[u8]) -> Option<ParsedHeader> {
    let magic = read_u32(bytes, 0, false)?;
    let (is_64, little_endian) = match magic {
        0xCAFE_BABE => (false, false),
        0xBEBA_FECA => (false, true),
        0xCAFE_BABF => (true, false),
        0xBFBA_FECA => (true, true),
        _ => return None,
    };

    let nfat_arch = read_u32(bytes, 4, little_endian)?;
    // Distinguish Mach-O Universal binaries from Java class files (which also start with 0xCAFEBABE).
    if nfat_arch == 0 || nfat_arch > 32 {
        return None;
    }

    let entry_size: usize = if is_64 { 32 } else { 20 };
    let mut architectures = Vec::new();
    let mut first_slice_offset: Option<usize> = None;
    let mut warnings = Vec::new();
    let mut table_truncated = false;

    for idx in 0..nfat_arch as usize {
        let Some(entry_offset) = 8usize.checked_add(idx.checked_mul(entry_size)?) else {
            table_truncated = true;
            break;
        };
        if entry_offset
            .checked_add(entry_size)
            .is_none_or(|end| end > bytes.len())
        {
            table_truncated = true;
            break;
        }
        if let Some(cputype) = read_u32(bytes, entry_offset, little_endian)
            && let Some(name) = macho_cpu_name(cputype)
            && !architectures.iter().any(|existing| existing == name)
        {
            architectures.push(name.to_owned());
        }
        if first_slice_offset.is_none() {
            first_slice_offset = if is_64 {
                read_u64(bytes, entry_offset + 8, little_endian)
                    .and_then(|v| usize::try_from(v).ok())
            } else {
                read_u32(bytes, entry_offset + 8, little_endian).map(|v| v as usize)
            };
        }
    }

    if table_truncated {
        warnings.push("Mach-O Universal slice table was truncated.".to_owned());
    }

    let signing = if let Some(slice_start) = first_slice_offset {
        if let Some(slice_bytes) = bytes.get(slice_start..) {
            if let Some(slice_parsed) = try_parse_macho(slice_bytes) {
                warnings.extend(slice_parsed.warnings);
                ArtifactSigningInfo {
                    status: slice_parsed.signing.status,
                    label: slice_parsed.signing.label,
                    signer: slice_parsed.signing.signer,
                    source: format!(
                        "Mach-O Universal first slice ({})",
                        slice_parsed.signing.source
                    ),
                }
            } else {
                ArtifactSigningInfo {
                    status: ArtifactSigningStatus::Unknown,
                    label: SIGNING_UNKNOWN_LABEL.to_owned(),
                    signer: None,
                    source: "Mach-O Universal header".to_owned(),
                }
            }
        } else {
            warnings.push(
                "First Mach-O Universal slice starts beyond the header read limit; signing status could not be determined."
                    .to_owned(),
            );
            ArtifactSigningInfo {
                status: ArtifactSigningStatus::Unknown,
                label: SIGNING_UNKNOWN_LABEL.to_owned(),
                signer: None,
                source: "Mach-O Universal header".to_owned(),
            }
        }
    } else {
        ArtifactSigningInfo {
            status: ArtifactSigningStatus::Unknown,
            label: SIGNING_UNKNOWN_LABEL.to_owned(),
            signer: None,
            source: "Mach-O Universal header".to_owned(),
        }
    };

    Some(ParsedHeader {
        format: "Mach-O Universal".to_owned(),
        format_source: "Mach-O Universal header".to_owned(),
        architectures,
        signing,
        warnings,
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

fn try_parse_pe(bytes: &[u8], size_bytes: u64) -> Option<ParsedHeader> {
    if bytes.get(0..2) != Some(b"MZ") {
        return None;
    }
    let pe_offset = read_u32(bytes, 0x3C, true)? as usize;

    let mut warnings = Vec::new();
    let mut architectures = Vec::new();

    let Some(sig) = bytes.get(pe_offset..pe_offset.checked_add(4)?) else {
        if (pe_offset as u64) < size_bytes {
            warnings.push(
                "PE header starts beyond the header read limit; signing status could not be determined."
                    .to_owned(),
            );
            return Some(ParsedHeader {
                format: "PE".to_owned(),
                format_source: "MZ / PE header".to_owned(),
                architectures,
                signing: ArtifactSigningInfo {
                    status: ArtifactSigningStatus::Unknown,
                    label: SIGNING_UNKNOWN_LABEL.to_owned(),
                    signer: None,
                    source: "PE header (truncated)".to_owned(),
                },
                warnings,
            });
        }
        return None;
    };

    if sig != b"PE\0\0" {
        return None;
    }

    let coff_offset = pe_offset.checked_add(4)?;
    if coff_offset
        .checked_add(20)
        .is_none_or(|end| end > bytes.len())
    {
        warnings.push("PE COFF header was truncated.".to_owned());
        return Some(ParsedHeader {
            format: "PE".to_owned(),
            format_source: "PE header".to_owned(),
            architectures,
            signing: ArtifactSigningInfo {
                status: ArtifactSigningStatus::Unknown,
                label: SIGNING_UNKNOWN_LABEL.to_owned(),
                signer: None,
                source: "PE header (truncated)".to_owned(),
            },
            warnings,
        });
    }

    if let Some(machine) = read_u16(bytes, coff_offset, true) {
        let arch = match machine {
            0x8664 => Some("x86_64"),
            0xAA64 => Some("arm64"),
            0x014C => Some("x86"),
            0x01C0 | 0x01C4 => Some("arm"),
            _ => None,
        };
        if let Some(name) = arch {
            architectures.push(name.to_owned());
        }
    }

    let opt_size = read_u16(bytes, coff_offset + 16, true).unwrap_or(0) as usize;
    let opt_offset = coff_offset + 20;

    let signing = if opt_size == 0 {
        ArtifactSigningInfo {
            status: ArtifactSigningStatus::NotFound,
            label: SIGNING_NOT_FOUND_LABEL.to_owned(),
            signer: None,
            source: "PE header (no optional header)".to_owned(),
        }
    } else if opt_offset
        .checked_add(opt_size)
        .is_none_or(|end| end > bytes.len())
    {
        warnings.push(
            "PE optional header was truncated; signing status could not be determined.".to_owned(),
        );
        ArtifactSigningInfo {
            status: ArtifactSigningStatus::Unknown,
            label: SIGNING_UNKNOWN_LABEL.to_owned(),
            signer: None,
            source: "PE optional header (truncated)".to_owned(),
        }
    } else {
        let opt_magic = read_u16(bytes, opt_offset, true).unwrap_or(0);
        let dir_offsets = match opt_magic {
            0x010B => Some((92usize, 96usize)),   // PE32
            0x020B => Some((108usize, 112usize)), // PE32+
            _ => None,
        };
        if let Some((count_rel, dirs_rel)) = dir_offsets {
            let num_dirs = if count_rel + 4 <= opt_size {
                read_u32(bytes, opt_offset + count_rel, true).unwrap_or(0)
            } else {
                0
            };
            // Security Data Directory is index 4 (8 bytes: virtual_address u32, size u32).
            let sec_rel = dirs_rel + 4 * 8;
            if num_dirs <= 4 {
                ArtifactSigningInfo {
                    status: ArtifactSigningStatus::NotFound,
                    label: SIGNING_NOT_FOUND_LABEL.to_owned(),
                    signer: None,
                    source: "PE Security Data Directory".to_owned(),
                }
            } else if sec_rel + 8 <= opt_size {
                let sec_va = read_u32(bytes, opt_offset + sec_rel, true).unwrap_or(0);
                let sec_size = read_u32(bytes, opt_offset + sec_rel + 4, true).unwrap_or(0);
                if sec_va > 0 && sec_size > 0 {
                    ArtifactSigningInfo {
                        status: ArtifactSigningStatus::PresentUnverified,
                        label: SIGNING_PRESENT_LABEL.to_owned(),
                        signer: None,
                        source: "PE Security Data Directory".to_owned(),
                    }
                } else {
                    ArtifactSigningInfo {
                        status: ArtifactSigningStatus::NotFound,
                        label: SIGNING_NOT_FOUND_LABEL.to_owned(),
                        signer: None,
                        source: "PE Security Data Directory".to_owned(),
                    }
                }
            } else {
                warnings.push(
                    "PE Security Data Directory was truncated; signing status could not be determined."
                        .to_owned(),
                );
                ArtifactSigningInfo {
                    status: ArtifactSigningStatus::Unknown,
                    label: SIGNING_UNKNOWN_LABEL.to_owned(),
                    signer: None,
                    source: "PE Security Data Directory (truncated)".to_owned(),
                }
            }
        } else {
            ArtifactSigningInfo {
                status: ArtifactSigningStatus::Unknown,
                label: SIGNING_UNKNOWN_LABEL.to_owned(),
                signer: None,
                source: "PE optional header".to_owned(),
            }
        }
    };

    Some(ParsedHeader {
        format: "PE".to_owned(),
        format_source: "PE header".to_owned(),
        architectures,
        signing,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "orbyn-inspect-test-{}-{}-{}",
            std::process::id(),
            id,
            label
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn build_macho_64_le(cputype: u32, cmds: &[(u32, u32)]) -> Vec<u8> {
        let sizeofcmds: u32 = cmds.iter().map(|(_, size)| *size).sum();
        let mut buf = Vec::new();
        buf.extend_from_slice(&0xFEED_FACFu32.to_le_bytes()); // MH_MAGIC_64 in LE -> CF FA ED FE
        buf.extend_from_slice(&cputype.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // cpusubtype
        buf.extend_from_slice(&2u32.to_le_bytes()); // MH_EXECUTE
        buf.extend_from_slice(&(cmds.len() as u32).to_le_bytes());
        buf.extend_from_slice(&sizeofcmds.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // flags
        buf.extend_from_slice(&0u32.to_le_bytes()); // reserved
        for &(cmd, size) in cmds {
            buf.extend_from_slice(&cmd.to_le_bytes());
            buf.extend_from_slice(&size.to_le_bytes());
            if size > 8 {
                buf.resize(buf.len() + (size as usize - 8), 0);
            }
        }
        buf
    }

    #[test]
    fn i1_macho_arm64_with_code_signature_is_present_unverified() {
        let dir = temp_dir("i1-arm64-signed");
        let file_path = dir.join("OrbynBuild");
        let bytes = build_macho_64_le(0x0100_000C, &[(0x19, 16), (LC_CODE_SIGNATURE, 16)]);
        fs::write(&file_path, &bytes).expect("write fixture");

        let info = inspect_local_file(file_path.to_str().unwrap()).expect("inspect succeeds");
        assert_eq!(info.basename, "OrbynBuild");
        assert_eq!(info.size_bytes, bytes.len() as u64);
        assert_eq!(info.format, "Mach-O");
        assert_eq!(info.format_source, "Mach-O header");
        assert_eq!(info.architectures, vec!["arm64".to_owned()]);
        assert_eq!(
            info.signing.status,
            ArtifactSigningStatus::PresentUnverified
        );
        assert_eq!(info.signing.label, SIGNING_PRESENT_LABEL);
        assert_eq!(info.limits.max_bytes, MAX_ARTIFACT_BYTES);
        assert_eq!(info.limits.read_cap_bytes, MAX_HEADER_READ_BYTES as u64);
        assert!(info.warnings.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn i2_macho_x86_64_without_code_signature_is_not_found() {
        let dir = temp_dir("i2-x86-unsigned");
        let file_path = dir.join("unsigned-tool");
        let bytes = build_macho_64_le(0x0100_0007, &[(0x19, 16)]);
        fs::write(&file_path, &bytes).expect("write fixture");

        let info = inspect_local_file(file_path.to_str().unwrap()).expect("inspect succeeds");
        assert_eq!(info.basename, "unsigned-tool");
        assert_eq!(info.format, "Mach-O");
        assert_eq!(info.architectures, vec!["x86_64".to_owned()]);
        assert_eq!(info.signing.status, ArtifactSigningStatus::NotFound);
        assert_eq!(info.signing.label, SIGNING_NOT_FOUND_LABEL);
        assert!(info.warnings.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn i3_truncated_macho_header_reports_unknown_with_warning() {
        let dir = temp_dir("i3-truncated");
        let file_path = dir.join("truncated.bin");
        // Claims 2 load commands (32 bytes) but file ends right after the 32-byte Mach-O header.
        let mut bytes = build_macho_64_le(0x0100_000C, &[(0x19, 16), (LC_CODE_SIGNATURE, 16)]);
        bytes.truncate(36);
        fs::write(&file_path, &bytes).expect("write fixture");

        let info = inspect_local_file(file_path.to_str().unwrap()).expect("inspect succeeds");
        assert_eq!(info.basename, "truncated.bin");
        assert_eq!(info.format, "Mach-O");
        assert_eq!(info.architectures, vec!["arm64".to_owned()]);
        assert_eq!(info.signing.status, ArtifactSigningStatus::Unknown);
        assert_eq!(info.signing.label, SIGNING_UNKNOWN_LABEL);
        assert!(!info.warnings.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn i2_unsupported_format_retains_basename_and_size() {
        let dir = temp_dir("i2-unsupported");
        let file_path = dir.join("notes.txt");
        let content = b"just plain text, not an executable";
        fs::write(&file_path, content).expect("write fixture");

        let info = inspect_local_file(file_path.to_str().unwrap()).expect("inspect succeeds");
        assert_eq!(info.basename, "notes.txt");
        assert_eq!(info.size_bytes, content.len() as u64);
        assert_eq!(info.format, "Unsupported format");
        assert!(info.architectures.is_empty());
        assert_eq!(info.signing.status, ArtifactSigningStatus::Unknown);
        assert_eq!(info.signing.label, SIGNING_UNKNOWN_LABEL);
        assert!(!info.warnings.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn i5_rejects_directory_relative_path_missing_file_and_symlink_without_leaking_path() {
        let secret_marker = "secret-parent-folder-marker";
        let dir = temp_dir(secret_marker);
        let regular = dir.join("real.bin");
        fs::write(&regular, b"hello").expect("write fixture");

        // Directory rejected
        let dir_err = inspect_local_file(dir.to_str().unwrap()).unwrap_err();
        assert_eq!(dir_err.code(), "invalid_input");
        assert!(!dir_err.public_message().contains(secret_marker));

        // Relative path rejected
        let rel_err = inspect_local_file("relative/secret-file.bin").unwrap_err();
        assert_eq!(rel_err.code(), "invalid_input");
        assert!(!rel_err.public_message().contains("secret-file.bin"));

        // Missing file rejected without leaking path
        let missing = dir.join("does-not-exist.bin");
        let missing_err = inspect_local_file(missing.to_str().unwrap()).unwrap_err();
        assert_eq!(missing_err.code(), "not_found");
        assert!(!missing_err.public_message().contains(secret_marker));
        assert!(!missing_err.public_message().contains("does-not-exist.bin"));

        // Symlink rejected without leaking path
        #[cfg(unix)]
        {
            let link = dir.join("link.bin");
            std::os::unix::fs::symlink(&regular, &link).expect("create symlink");
            let link_err = inspect_local_file(link.to_str().unwrap()).unwrap_err();
            assert_eq!(link_err.code(), "invalid_input");
            assert!(!link_err.public_message().contains(secret_marker));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_elf_pe_and_zip_headers() {
        // ELF x86_64
        let mut elf = vec![0u8; 24];
        elf[0..4].copy_from_slice(&[0x7F, b'E', b'L', b'F']);
        elf[4] = 2; // 64-bit
        elf[5] = 1; // little-endian
        elf[18..20].copy_from_slice(&0x003Eu16.to_le_bytes());
        let elf_info = parse_artifact_bytes("service".into(), elf.len() as u64, &elf);
        assert_eq!(elf_info.format, "ELF");
        assert_eq!(elf_info.architectures, vec!["x86_64".to_owned()]);
        assert_eq!(elf_info.signing.status, ArtifactSigningStatus::Unknown);

        // PE32+ x86_64 with Security Data Directory entry
        let mut pe = vec![0u8; 0x200];
        pe[0..2].copy_from_slice(b"MZ");
        let pe_off: usize = 0x80;
        pe[0x3C..0x40].copy_from_slice(&(pe_off as u32).to_le_bytes());
        pe[pe_off..pe_off + 4].copy_from_slice(b"PE\0\0");
        let coff = pe_off + 4;
        pe[coff..coff + 2].copy_from_slice(&0x8664u16.to_le_bytes());
        let opt_size: u16 = 0xF0;
        pe[coff + 16..coff + 18].copy_from_slice(&opt_size.to_le_bytes());
        let opt = coff + 20;
        pe[opt..opt + 2].copy_from_slice(&0x020Bu16.to_le_bytes()); // PE32+
        pe[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes()); // 16 data directories
        let sec = opt + 112 + 4 * 8;
        pe[sec..sec + 4].copy_from_slice(&0x2000u32.to_le_bytes());
        pe[sec + 4..sec + 8].copy_from_slice(&0x400u32.to_le_bytes());
        let pe_info = parse_artifact_bytes("app.exe".into(), pe.len() as u64, &pe);
        assert_eq!(pe_info.format, "PE");
        assert_eq!(pe_info.architectures, vec!["x86_64".to_owned()]);
        assert_eq!(
            pe_info.signing.status,
            ArtifactSigningStatus::PresentUnverified
        );

        // ZIP package
        let zip = [0x50, 0x4B, 0x03, 0x04, 0, 0, 0, 0];
        let zip_info = parse_artifact_bytes("release.ipa".into(), zip.len() as u64, &zip);
        assert_eq!(zip_info.format, "ZIP / Package");
        assert_eq!(zip_info.signing.status, ArtifactSigningStatus::Unknown);
    }
}
