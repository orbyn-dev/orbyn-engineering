use std::path::{Component, Path, PathBuf};

use crate::error::{CoreError, Result};

pub(super) fn canonicalize_checkout(cwd: &Path) -> Result<PathBuf> {
    let canon = crate::util::canonicalize(cwd).map_err(|_| {
        CoreError::Invalid(format!(
            "Checkout directory does not exist: {}",
            cwd.display()
        ))
    })?;
    if !canon.is_dir() {
        return Err(CoreError::Invalid(format!(
            "Checkout path is not a directory: {}",
            canon.display()
        )));
    }
    Ok(canon)
}

/// Rejects empty/whitespace strings, control bytes, and leading `-` flag injection.
pub(crate) fn validate_arg_value<'a>(label: &str, val: &'a str) -> Result<&'a str> {
    if val.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(CoreError::Invalid(format!(
            "{label} contains invalid control characters."
        )));
    }
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid(format!("{label} must not be empty.")));
    }
    if trimmed.starts_with('-') {
        return Err(CoreError::Invalid(format!(
            "{label} must not start with '-'."
        )));
    }
    Ok(trimmed)
}

/// Validates a checkout-relative file path against traversal, absolute paths, and symlink escapes.
pub(crate) fn validate_relative_file<'a>(cwd_canon: &Path, rel: &'a str) -> Result<&'a str> {
    let rel = validate_arg_value("file", rel)?;
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err(CoreError::Invalid(
            "file must be relative to the checkout.".into(),
        ));
    }
    let path = Path::new(rel);
    if path.components().any(|c| {
        matches!(
            c,
            Component::Prefix(_) | Component::RootDir | Component::ParentDir
        )
    }) {
        return Err(CoreError::Invalid(
            "file must not escape the checkout directory.".into(),
        ));
    }
    let joined = cwd_canon.join(path);
    let check_path = if joined.symlink_metadata().is_ok() {
        Some(joined)
    } else {
        std::iter::successors(joined.parent(), |p| p.parent())
            .find(|p| p.symlink_metadata().is_ok())
            .map(Path::to_path_buf)
    };
    if let Some(target) = check_path {
        let resolved = crate::util::canonicalize(&target).map_err(|_| {
            CoreError::Invalid("file path could not be resolved inside checkout.".into())
        })?;
        if !resolved.starts_with(cwd_canon) {
            return Err(CoreError::Invalid(
                "file escapes the checkout directory.".into(),
            ));
        }
    }
    Ok(rel)
}

pub(super) fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}
