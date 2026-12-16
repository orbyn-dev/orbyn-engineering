//! Engines Orbyn ships itself. They are never looked for on PATH, never installed
//! from a package manager and never replaced by a custom engine or a path override;
//! their runtime is resolved only from the package's own bundled resources.

/// Engine ids whose runtime Orbyn ships inside its own package.
pub const BUNDLED_ENGINE_IDS: &[&str] = &["deepseek"];

pub fn is_bundled(id: &str) -> bool {
    BUNDLED_ENGINE_IDS.contains(&id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::known::known_engine;

    #[test]
    fn a_dsh_on_path_is_never_treated_as_deepseek_installation() {
        let dir = crate::testing::TempDir::new();
        let dsh = dir
            .path()
            .join(if cfg!(windows) { "dsh.exe" } else { "dsh" });
        std::fs::copy(std::env::current_exe().unwrap(), &dsh).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dsh, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let search = std::env::join_paths([dir.path()]).unwrap();
        let deepseek = known_engine("deepseek").unwrap();
        assert!(is_bundled("deepseek"));
        assert!(!deepseek.found_in(&search), "a dsh on PATH is ignored");
        assert!(!deepseek.is_installed());
        // Another engine still discovers its own CLI on the same PATH.
        let gemini = dir.path().join(if cfg!(windows) {
            "gemini.exe"
        } else {
            "gemini"
        });
        std::fs::copy(std::env::current_exe().unwrap(), &gemini).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&gemini, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(known_engine("gemini").unwrap().found_in(&search));
        assert!(!is_bundled("gemini"));
    }
}
