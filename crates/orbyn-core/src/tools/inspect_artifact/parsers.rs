//! Binary header parsers for Mach-O, Mach-O Universal (fat), and PE artifacts.

use orbyn_contracts::{ArtifactSigningInfo, ArtifactSigningStatus};

use super::{
    LC_CODE_SIGNATURE, ParsedHeader, SIGNING_NOT_FOUND_LABEL, SIGNING_PRESENT_LABEL,
    SIGNING_UNKNOWN_LABEL, read_u16, read_u32, read_u64,
};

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

pub(super) fn try_parse_macho(bytes: &[u8]) -> Option<ParsedHeader> {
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

pub(super) fn try_parse_macho_fat(bytes: &[u8]) -> Option<ParsedHeader> {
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

pub(super) fn try_parse_pe(bytes: &[u8], size_bytes: u64) -> Option<ParsedHeader> {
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
