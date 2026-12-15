pub(super) fn count_file_lines(content: &[u8]) -> usize {
    if content.is_empty() {
        return 0;
    }
    let newlines = content.iter().filter(|byte| **byte == b'\n').count();
    newlines + usize::from(!content.ends_with(b"\n"))
}

/// The file mode Git records for a new file: only the owner's execute bit changes it.
#[cfg(unix)]
pub(super) fn untracked_file_mode(metadata: &std::fs::Metadata) -> &'static str {
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o100 != 0 {
        "100755"
    } else {
        "100644"
    }
}

#[cfg(not(unix))]
pub(super) fn untracked_file_mode(_metadata: &std::fs::Metadata) -> &'static str {
    "100644"
}
