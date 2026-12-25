//! Guest Desktop Backend Contract & Honest Platform Gating (#4447 / C02).

use std::path::{Component, Path, PathBuf};

use orbyn_contracts::WorkerPointerEvent;

/// Resource caps enforced for each disposable guest desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestResourceLimits {
    pub cpu_cores: u32,
    pub ram_mb: u32,
    pub disk_mb: u32,
    pub egress_restricted: bool,
}

impl Default for GuestResourceLimits {
    fn default() -> Self {
        Self {
            cpu_cores: 2,
            ram_mb: 2048,
            disk_mb: 8192,
            egress_restricted: true,
        }
    }
}

impl GuestResourceLimits {
    pub fn validate(&self) -> Result<(), GuestDesktopError> {
        if self.cpu_cores == 0 || self.ram_mb < 512 || self.disk_mb < 1024 {
            return Err(GuestDesktopError::InvalidSpec(
                "limits require cpu_cores >= 1, ram_mb >= 512, disk_mb >= 1024".into(),
            ));
        }
        Ok(())
    }
}

/// Platform capability descriptor reported by a guest desktop backend or host probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuestDesktopPlatformSupport {
    Supported { platform: String, driver: String },
    Unsupported { platform: String, reason: String },
}

impl GuestDesktopPlatformSupport {
    pub fn is_supported(&self) -> bool {
        matches!(self, Self::Supported { .. })
    }
}

/// Specification for provisioning one isolated disposable guest desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestDesktopSpec {
    pub project_id: String,
    pub workspace_id: String,
    pub worker_id: String,
    pub generation: u64,
    pub overlay_dir: PathBuf,
    pub limits: GuestResourceLimits,
    pub display_width: u32,
    pub display_height: u32,
}

/// Runtime handle for a provisioned isolated guest desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestDesktopHandle {
    pub guest_id: String,
    pub project_id: String,
    pub workspace_id: String,
    pub worker_id: String,
    pub generation: u64,
    pub overlay_dir: PathBuf,
    pub limits: GuestResourceLimits,
    pub display_width: u32,
    pub display_height: u32,
}

/// Input actions dispatched inside an isolated guest desktop.
#[derive(Clone, Debug, PartialEq)]
pub enum GuestInputAction {
    PointerMove {
        x: f64,
        y: f64,
    },
    Click {
        x: f64,
        y: f64,
        label: Option<String>,
    },
    TypeText {
        text: String,
        is_secret: bool,
    },
}

/// Captured guest desktop frame snapshot after pre-transmission privacy gating.
#[derive(Clone, Debug, PartialEq)]
pub struct GuestFrameSnapshot {
    pub guest_id: String,
    pub workspace_id: String,
    pub generation: u64,
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    pub pointer: Option<WorkerPointerEvent>,
    pub redacted: bool,
    pub redact_reason: Option<String>,
    pub jpeg_base64: Option<String>,
    pub visible_log_entries: Vec<String>,
}

/// Errors returned by [`GuestDesktopBackend`] implementations.
#[derive(Debug, thiserror::Error)]
pub enum GuestDesktopError {
    #[error("guest desktops are unsupported on {platform}: {reason}")]
    UnsupportedPlatform { platform: String, reason: String },
    #[error("personal desktop mode is forbidden in the guest desktop backend")]
    PersonalDesktopForbidden,
    #[error("guest desktop not found: {0}")]
    GuestNotFound(String),
    #[error("invalid guest desktop specification: {0}")]
    InvalidSpec(String),
    #[error("cross-guest or escaping file access denied for guest {guest_id}: {path}")]
    CrossGuestAccessDenied { guest_id: String, path: String },
    #[error("guest desktop backend failure: {0}")]
    BackendFailure(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Backend contract for provisioning, driving, viewing, and tearing down isolated guest desktops.
pub trait GuestDesktopBackend: Send + Sync {
    fn platform_support(&self) -> GuestDesktopPlatformSupport;
    fn provision(&self, spec: &GuestDesktopSpec) -> Result<GuestDesktopHandle, GuestDesktopError>;
    fn dispatch_input(
        &self,
        guest_id: &str,
        actor_id: &str,
        actor_name: &str,
        action: &GuestInputAction,
        now_ms: u64,
    ) -> Result<Option<WorkerPointerEvent>, GuestDesktopError>;
    fn capture_frame(
        &self,
        guest_id: &str,
        now_ms: u64,
    ) -> Result<GuestFrameSnapshot, GuestDesktopError>;
    fn write_guest_file(
        &self,
        guest_id: &str,
        rel_path: &str,
        contents: &[u8],
    ) -> Result<PathBuf, GuestDesktopError>;
    fn read_guest_file(&self, guest_id: &str, rel_path: &str)
    -> Result<Vec<u8>, GuestDesktopError>;
    fn teardown(&self, guest_id: &str) -> Result<bool, GuestDesktopError>;
}

/// Probes host virtualization readiness without claiming support on untested/unprovisioned hosts.
pub struct HostGuestDesktopProbe;

impl HostGuestDesktopProbe {
    /// Returns [`GuestDesktopPlatformSupport::Unsupported`] on unprovisioned or untested hosts;
    /// never silently substitutes the user's personal desktop.
    pub fn current_platform() -> GuestDesktopPlatformSupport {
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        let has_hv = match os {
            "linux" => Path::new("/dev/kvm").exists(),
            "macos" => Path::new("/System/Library/Frameworks/Virtualization.framework").exists(),
            _ => false,
        };
        Self::evaluate(os, arch, has_hv, false)
    }

    pub fn evaluate(
        os: &str,
        arch: &str,
        has_hypervisor: bool,
        approved_image_provisioned: bool,
    ) -> GuestDesktopPlatformSupport {
        let platform = format!("{os}-{arch}");
        let driver = match (os, arch) {
            ("macos", "aarch64") => Some("apple-virtualization"),
            ("linux", "x86_64" | "aarch64") => Some("linux-kvm"),
            _ => None,
        };
        let Some(driver) = driver else {
            return GuestDesktopPlatformSupport::Unsupported {
                platform,
                reason: "untested host platform; never substitutes personal desktop".into(),
            };
        };
        if !has_hypervisor {
            return GuestDesktopPlatformSupport::Unsupported {
                platform,
                reason: format!("required hypervisor driver '{driver}' is unavailable"),
            };
        }
        if !approved_image_provisioned {
            return GuestDesktopPlatformSupport::Unsupported {
                platform,
                reason: format!("no approved guest image provisioned for '{driver}'"),
            };
        }
        GuestDesktopPlatformSupport::Supported {
            platform,
            driver: driver.into(),
        }
    }
}

/// Fail-closed host backend that refuses provisioning on unsupported/unprovisioned hosts.
#[derive(Clone, Debug)]
pub struct HostGuestDesktopBackend {
    support: GuestDesktopPlatformSupport,
}

impl Default for HostGuestDesktopBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl HostGuestDesktopBackend {
    pub fn new() -> Self {
        Self {
            support: HostGuestDesktopProbe::current_platform(),
        }
    }

    fn unsupported_err(&self) -> GuestDesktopError {
        match &self.support {
            GuestDesktopPlatformSupport::Unsupported { platform, reason } => {
                GuestDesktopError::UnsupportedPlatform {
                    platform: platform.clone(),
                    reason: reason.clone(),
                }
            }
            GuestDesktopPlatformSupport::Supported { platform, .. } => {
                GuestDesktopError::UnsupportedPlatform {
                    platform: platform.clone(),
                    reason: "host guest VM driver is not attached in this build".into(),
                }
            }
        }
    }
}

impl GuestDesktopBackend for HostGuestDesktopBackend {
    fn platform_support(&self) -> GuestDesktopPlatformSupport {
        self.support.clone()
    }
    fn provision(&self, _: &GuestDesktopSpec) -> Result<GuestDesktopHandle, GuestDesktopError> {
        Err(self.unsupported_err())
    }
    fn dispatch_input(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &GuestInputAction,
        _: u64,
    ) -> Result<Option<WorkerPointerEvent>, GuestDesktopError> {
        Err(self.unsupported_err())
    }
    fn capture_frame(&self, _: &str, _: u64) -> Result<GuestFrameSnapshot, GuestDesktopError> {
        Err(self.unsupported_err())
    }
    fn write_guest_file(&self, _: &str, _: &str, _: &[u8]) -> Result<PathBuf, GuestDesktopError> {
        Err(self.unsupported_err())
    }
    fn read_guest_file(&self, _: &str, _: &str) -> Result<Vec<u8>, GuestDesktopError> {
        Err(self.unsupported_err())
    }
    fn teardown(&self, _: &str) -> Result<bool, GuestDesktopError> {
        Err(self.unsupported_err())
    }
}

/// Validates and resolves a relative file path strictly within `overlay_dir`,
/// rejecting path traversal, backslashes, and symlink escapes at any ancestor or leaf.
pub fn resolve_confined_guest_path(
    guest_id: &str,
    overlay_dir: &Path,
    rel_path: &str,
) -> Result<PathBuf, GuestDesktopError> {
    let trimmed = rel_path.trim();
    let candidate = Path::new(trimmed);
    let deny = || GuestDesktopError::CrossGuestAccessDenied {
        guest_id: guest_id.to_owned(),
        path: rel_path.to_owned(),
    };
    if trimmed.is_empty()
        || candidate.is_absolute()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || !candidate
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(deny());
    }
    let root_meta = std::fs::symlink_metadata(overlay_dir).map_err(|_| deny())?;
    if root_meta.file_type().is_symlink() {
        return Err(deny());
    }
    let canon_root = std::fs::canonicalize(overlay_dir).map_err(|_| deny())?;
    let mut current = canon_root.clone();
    for comp in candidate.components() {
        current.push(comp);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(deny());
                }
                let canon_cur = std::fs::canonicalize(&current).map_err(|_| deny())?;
                if !canon_cur.starts_with(&canon_root) {
                    return Err(deny());
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(deny()),
        }
    }
    if !current.starts_with(&canon_root) {
        return Err(deny());
    }
    Ok(current)
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_backend {
    //! Deterministic in-memory guest desktop backend for automated two-guest challenge tests.

    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    use orbyn_contracts::{PointerKind, PointerPhase, WorkerPointerEvent};

    use super::{
        GuestDesktopBackend, GuestDesktopError, GuestDesktopHandle, GuestDesktopPlatformSupport,
        GuestDesktopSpec, GuestFrameSnapshot, GuestInputAction, resolve_confined_guest_path,
    };

    struct InMemoryGuest {
        handle: GuestDesktopHandle,
        sequence: u64,
        last_pointer: Option<WorkerPointerEvent>,
        secret_active: bool,
        visible_log_entries: Vec<String>,
    }

    #[derive(Default)]
    pub struct InMemoryGuestDesktopBackend {
        guests: Mutex<HashMap<String, InMemoryGuest>>,
        next_id: AtomicU64,
        host_personal_pointer_touches: AtomicU64,
    }

    impl InMemoryGuestDesktopBackend {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn host_personal_pointer_touches(&self) -> u64 {
            self.host_personal_pointer_touches.load(Ordering::SeqCst)
        }

        fn lock_guests(&self) -> std::sync::MutexGuard<'_, HashMap<String, InMemoryGuest>> {
            self.guests
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }

        fn overlay_dir(&self, guest_id: &str) -> Result<PathBuf, GuestDesktopError> {
            self.lock_guests()
                .get(guest_id)
                .map(|g| g.handle.overlay_dir.clone())
                .ok_or_else(|| GuestDesktopError::GuestNotFound(guest_id.to_owned()))
        }
    }

    impl GuestDesktopBackend for InMemoryGuestDesktopBackend {
        fn platform_support(&self) -> GuestDesktopPlatformSupport {
            GuestDesktopPlatformSupport::Supported {
                platform: "in-memory-test".into(),
                driver: "deterministic-test-guest".into(),
            }
        }

        fn provision(
            &self,
            spec: &GuestDesktopSpec,
        ) -> Result<GuestDesktopHandle, GuestDesktopError> {
            spec.limits.validate()?;
            if spec.display_width == 0 || spec.display_height == 0 {
                return Err(GuestDesktopError::InvalidSpec(
                    "display size must be > 0".into(),
                ));
            }
            std::fs::create_dir_all(&spec.overlay_dir)?;
            let seq = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
            let guest_id = format!("guest-{}-{seq}", spec.workspace_id);
            let handle = GuestDesktopHandle {
                guest_id: guest_id.clone(),
                project_id: spec.project_id.clone(),
                workspace_id: spec.workspace_id.clone(),
                worker_id: spec.worker_id.clone(),
                generation: spec.generation,
                overlay_dir: spec.overlay_dir.clone(),
                limits: spec.limits,
                display_width: spec.display_width,
                display_height: spec.display_height,
            };
            self.lock_guests().insert(
                guest_id,
                InMemoryGuest {
                    handle: handle.clone(),
                    sequence: 0,
                    last_pointer: None,
                    secret_active: false,
                    visible_log_entries: Vec::new(),
                },
            );
            Ok(handle)
        }

        fn dispatch_input(
            &self,
            guest_id: &str,
            actor_id: &str,
            actor_name: &str,
            action: &GuestInputAction,
            now_ms: u64,
        ) -> Result<Option<WorkerPointerEvent>, GuestDesktopError> {
            let mut map = self.lock_guests();
            let g = map
                .get_mut(guest_id)
                .ok_or_else(|| GuestDesktopError::GuestNotFound(guest_id.to_owned()))?;
            g.sequence = g.sequence.saturating_add(1);

            let pointer_spec = match action {
                GuestInputAction::PointerMove { x, y } => Some((PointerPhase::Move, *x, *y, None)),
                GuestInputAction::Click { x, y, label } => {
                    Some((PointerPhase::Click, *x, *y, label.clone()))
                }
                GuestInputAction::TypeText { text, is_secret } => {
                    if *is_secret {
                        g.secret_active = true;
                        g.visible_log_entries
                            .push(format!("{actor_name}:type([REDACTED])"));
                    } else {
                        g.visible_log_entries
                            .push(format!("{actor_name}:type({text})"));
                    }
                    None
                }
            };

            let Some((phase, x, y, action_label)) = pointer_spec else {
                return Ok(None);
            };
            let event = WorkerPointerEvent {
                workspace_id: g.handle.workspace_id.clone(),
                generation: g.handle.generation,
                surface_id: g.handle.guest_id.clone(),
                viewport_epoch: 1,
                sequence: g.sequence,
                captured_at_ms: now_ms,
                x,
                y,
                width: g.handle.display_width,
                height: g.handle.display_height,
                scale: 1.0,
                worker_id: actor_id.to_owned(),
                worker_name: actor_name.to_owned(),
                kind: PointerKind::GuestPointer,
                phase,
                acknowledged: true,
                action_label,
            };
            g.last_pointer = Some(event.clone());
            g.visible_log_entries
                .push(format!("{actor_name}:ptr({x:.0},{y:.0})"));
            Ok(Some(event))
        }

        fn capture_frame(
            &self,
            guest_id: &str,
            _now_ms: u64,
        ) -> Result<GuestFrameSnapshot, GuestDesktopError> {
            let mut map = self.lock_guests();
            let g = map
                .get_mut(guest_id)
                .ok_or_else(|| GuestDesktopError::GuestNotFound(guest_id.to_owned()))?;
            g.sequence = g.sequence.saturating_add(1);
            let (redacted, redact_reason, jpeg_base64, pointer) = if g.secret_active {
                (
                    true,
                    Some("Secret input suppressed before pixels".into()),
                    None,
                    None,
                )
            } else {
                (
                    false,
                    None,
                    Some(format!(
                        "guest-frame:{}:seq-{}",
                        g.handle.guest_id, g.sequence
                    )),
                    g.last_pointer.clone(),
                )
            };
            Ok(GuestFrameSnapshot {
                guest_id: g.handle.guest_id.clone(),
                workspace_id: g.handle.workspace_id.clone(),
                generation: g.handle.generation,
                sequence: g.sequence,
                width: g.handle.display_width,
                height: g.handle.display_height,
                pointer,
                redacted,
                redact_reason,
                jpeg_base64,
                visible_log_entries: g.visible_log_entries.clone(),
            })
        }

        fn write_guest_file(
            &self,
            guest_id: &str,
            rel_path: &str,
            contents: &[u8],
        ) -> Result<PathBuf, GuestDesktopError> {
            let dir = self.overlay_dir(guest_id)?;
            let target = resolve_confined_guest_path(guest_id, &dir, rel_path)?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&target, contents)?;
            Ok(target)
        }

        fn read_guest_file(
            &self,
            guest_id: &str,
            rel_path: &str,
        ) -> Result<Vec<u8>, GuestDesktopError> {
            let dir = self.overlay_dir(guest_id)?;
            Ok(std::fs::read(resolve_confined_guest_path(
                guest_id, &dir, rel_path,
            )?)?)
        }

        fn teardown(&self, guest_id: &str) -> Result<bool, GuestDesktopError> {
            let Some(g) = self.lock_guests().remove(guest_id) else {
                return Err(GuestDesktopError::GuestNotFound(guest_id.to_owned()));
            };
            if g.handle.overlay_dir.exists() {
                std::fs::remove_dir_all(&g.handle.overlay_dir)?;
                return Ok(true);
            }
            Ok(false)
        }
    }
}
