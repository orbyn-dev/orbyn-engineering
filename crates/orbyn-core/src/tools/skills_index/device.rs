//! Device skill directory enumeration and missing-area detection for cached and fresh scans.

use std::path::Path;

use crate::tools::local_skills::LocalSkills;

// Windows can report NotFound for a child of a regular file. Only a missing
// path below a directory counts as an empty device area, including on cache hits.
pub(super) fn missing_area(root: &Path) -> bool {
    for path in root.ancestors() {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) => {
                return path != root
                    && (metadata.is_dir() || (metadata.is_symlink() && path.is_dir()));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    true
}

pub(super) fn local_names(local: &LocalSkills) -> (bool, Vec<String>) {
    match std::fs::read_dir(local.root()) {
        Ok(entries) => {
            let mut names: Vec<String> = entries
                .filter_map(std::result::Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
                .collect();
            names.sort();
            (true, names)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (missing_area(local.root()), Vec::new())
        }
        Err(_) => (false, Vec::new()),
    }
}
