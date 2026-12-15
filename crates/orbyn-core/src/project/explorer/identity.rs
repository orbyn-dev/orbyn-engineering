use super::sha256_hex;
/// The id of a worktree: a digest of where it is, so a client cannot name another place.
pub(super) fn worktree_id(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    format!("wt-{}", &sha256_hex(text.as_bytes())[..16])
}
