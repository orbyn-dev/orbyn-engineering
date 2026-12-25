//! Host confinement probing and predeclared non-shell verification profile validation.

use std::path::Path;

/// Shell and command-wrapper executables rejected by [`ApprovedVerificationProfile`].
const FORBIDDEN_SHELL_NAMES: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "fish",
    "csh",
    "tcsh",
    "ksh",
    "ash",
    "rbash",
    "mksh",
    "nu",
    "cmd",
    "powershell",
    "pwsh",
    "wsl",
    "env",
    "busybox",
    "xargs",
];

/// Whether the current host can confine verification commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostConfinementCapability {
    Supported { backend: String },
    Unsupported { reason: String },
}

impl HostConfinementCapability {
    pub fn is_supported(&self) -> bool {
        matches!(self, Self::Supported { .. })
    }
}

/// Probes actual host confinement capability for verification commands.
pub fn probe_verification_confinement() -> HostConfinementCapability {
    #[cfg(target_os = "macos")]
    {
        match crate::host::confine::unavailable() {
            None => HostConfinementCapability::Supported {
                backend: "macos-sandbox-exec".into(),
            },
            Some(reason) => HostConfinementCapability::Unsupported { reason },
        }
    }

    #[cfg(target_os = "linux")]
    {
        if crate::host::confine::supports_checkout_confinement() {
            HostConfinementCapability::Supported {
                backend: "linux-bwrap".into(),
            }
        } else {
            let reason = crate::host::confine::unavailable()
                .unwrap_or_else(|| "Linux checkout confinement (bwrap) is unavailable".into());
            HostConfinementCapability::Unsupported { reason }
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let reason = crate::host::confine::unavailable()
            .unwrap_or_else(|| crate::host::confine::UNSUPPORTED_PLATFORM.into());
        HostConfinementCapability::Unsupported { reason }
    }
}

/// Test-only deterministic platform probe for multi-OS capability unit tests.
#[cfg(test)]
pub(crate) fn probe_verification_confinement_for_platform(
    platform: &str,
) -> HostConfinementCapability {
    match platform.trim().to_ascii_lowercase().as_str() {
        "macos" | "darwin" => HostConfinementCapability::Supported {
            backend: "macos-sandbox-exec".into(),
        },
        "linux" => HostConfinementCapability::Supported {
            backend: "linux-bwrap".into(),
        },
        "windows" => HostConfinementCapability::Unsupported {
            reason: crate::host::confine::UNSUPPORTED_PLATFORM.into(),
        },
        other => HostConfinementCapability::Unsupported {
            reason: format!("host confinement is unsupported on platform '{other}'"),
        },
    }
}

/// Predeclared verification command profile with an exact executable and argument vector.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ApprovedVerificationProfile {
    pub profile_id: String,
    pub executable: String,
    pub args: Vec<String>,
    pub timeout_ms: u64,
    pub max_output_bytes: usize,
}

impl ApprovedVerificationProfile {
    /// Validates that the profile names a non-shell executable and bounded limits.
    pub fn validate(&self) -> Result<(), String> {
        if self.profile_id.is_empty()
            || self.profile_id.contains('\0')
            || self.profile_id.chars().any(char::is_whitespace)
        {
            return Err("verification profile_id must be non-empty without whitespace".into());
        }
        if self.executable.is_empty() || self.executable.contains('\0') {
            return Err("verification executable must be non-empty".into());
        }
        let exe_path = Path::new(&self.executable);
        if !exe_path.is_absolute()
            && (self.executable.contains('/') || self.executable.contains('\\'))
        {
            return Err(
                "relative verification executable paths with separators are not permitted".into(),
            );
        }
        if exe_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(
                "verification executable path must not contain parent directory traversal".into(),
            );
        }
        if is_shell_executable(&self.executable) {
            return Err(format!(
                "shell executable '{}' is not permitted for verification commands",
                self.executable
            ));
        }
        if self.args.iter().any(|arg| arg.contains('\0')) {
            return Err("verification command arguments must not contain NUL bytes".into());
        }
        if self.timeout_ms == 0 {
            return Err("verification timeout_ms must be greater than zero".into());
        }
        if self.max_output_bytes == 0 {
            return Err("verification max_output_bytes must be greater than zero".into());
        }
        Ok(())
    }
}

/// True when `executable` names a forbidden shell or command wrapper (with or without path/extension).
pub fn is_shell_executable(executable: &str) -> bool {
    let trimmed = executable.trim();
    if trimmed.is_empty() {
        return false;
    }
    let basename = trimmed
        .rsplit(['/', '\\'])
        .find(|segment| !segment.is_empty())
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    let stem = basename
        .strip_suffix(".exe")
        .or_else(|| basename.strip_suffix(".cmd"))
        .or_else(|| basename.strip_suffix(".bat"))
        .or_else(|| basename.strip_suffix(".com"))
        .unwrap_or(&basename);
    FORBIDDEN_SHELL_NAMES.contains(&basename.as_str()) || FORBIDDEN_SHELL_NAMES.contains(&stem)
}
