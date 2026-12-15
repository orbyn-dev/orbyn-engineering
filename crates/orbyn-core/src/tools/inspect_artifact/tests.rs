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
