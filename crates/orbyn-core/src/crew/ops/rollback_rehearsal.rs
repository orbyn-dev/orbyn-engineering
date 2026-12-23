//! Platform qualification matrix & rollback rehearsal invariants (#4450 / C05).
//!
//! Strictly separates evidence classes so deterministic contract tests
//! (`GuestDesktopContract`) can never promote live hypervisor/hardware
//! qualification (`LiveGuestDesktopHardware`), and models the end-to-end
//! rollback receipt verified by `rollback_rehearsal_tests.rs`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::crew::workspaces::GuestDesktopPlatformSupport;

/// Host operating system targets tracked in the pilot qualification matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetPlatform {
    #[serde(rename = "macos")]
    MacOs,
    Linux,
    Windows,
}

impl TargetPlatform {
    pub const ALL: [Self; 3] = [Self::MacOs, Self::Linux, Self::Windows];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MacOs => "macos",
            Self::Linux => "linux",
            Self::Windows => "windows",
        }
    }

    fn matches_host_platform(self, host_platform: &str) -> bool {
        let trimmed = host_platform.trim().to_ascii_lowercase();
        let prefix = self.as_str();
        trimmed == prefix
            || trimmed
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('-'))
    }
}

/// Strictly separated evidence classes for pilot qualification.
///
/// Evidence from one class can never satisfy or promote a different class;
/// in particular, `GuestDesktopContract` never promotes `LiveGuestDesktopHardware`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceClass {
    /// Browser-isolated worker proof (separate profile, lease, privacy, takeover).
    BrowserSession,
    /// Deterministic software guest/takeover/isolation contract tests (#4447).
    GuestDesktopContract,
    /// Live hypervisor + pinned guest image hardware qualification.
    LiveGuestDesktopHardware,
    /// Local model runtime verification.
    LocalModel,
    /// Live external integration / credentialed provider verification.
    LiveIntegration,
}

impl EvidenceClass {
    pub const ALL: [Self; 5] = [
        Self::BrowserSession,
        Self::GuestDesktopContract,
        Self::LiveGuestDesktopHardware,
        Self::LocalModel,
        Self::LiveIntegration,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BrowserSession => "browser_session",
            Self::GuestDesktopContract => "guest_desktop_contract",
            Self::LiveGuestDesktopHardware => "live_guest_desktop_hardware",
            Self::LocalModel => "local_model",
            Self::LiveIntegration => "live_integration",
        }
    }
}

/// Qualification state for one `(TargetPlatform, EvidenceClass)` cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualificationStatus {
    /// Proved by valid evidence matching this exact evidence class.
    Qualified,
    /// Deterministic contract tests pass; hardware/live proof is still required.
    ContractOnly,
    /// Explicitly unsupported or blocked on this platform.
    Blocked,
    /// No qualifying evidence has been recorded yet.
    Unverified,
}

/// Individual evidence record attached to a platform capability.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualificationEvidence {
    pub class: EvidenceClass,
    pub reference: String,
    pub hardware_attested: bool,
    pub driver: Option<String>,
    pub pinned_image_digest: Option<String>,
}

fn is_synthetic_driver(driver: &str) -> bool {
    let lower = driver.trim().to_ascii_lowercase();
    lower.is_empty()
        || [
            "test",
            "mock",
            "in-memory",
            "in_memory",
            "stub",
            "fake",
            "synthetic",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn is_valid_sha256_digest(digest: &str) -> bool {
    digest
        .trim()
        .strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

impl QualificationEvidence {
    /// Creates non-hardware evidence (for browser, contract, local model, or integration proofs).
    pub fn software(class: EvidenceClass, reference: impl Into<String>) -> Self {
        Self {
            class,
            reference: reference.into(),
            hardware_attested: false,
            driver: None,
            pinned_image_digest: None,
        }
    }

    /// Creates hardware-attested evidence for `LiveGuestDesktopHardware`.
    pub fn hardware(
        reference: impl Into<String>,
        driver: impl Into<String>,
        pinned_image_digest: impl Into<String>,
    ) -> Self {
        Self {
            class: EvidenceClass::LiveGuestDesktopHardware,
            reference: reference.into(),
            hardware_attested: true,
            driver: Some(driver.into()),
            pinned_image_digest: Some(pinned_image_digest.into()),
        }
    }

    fn has_valid_hardware_attestation(&self) -> bool {
        self.class == EvidenceClass::LiveGuestDesktopHardware
            && self.hardware_attested
            && !self.reference.trim().is_empty()
            && self
                .driver
                .as_deref()
                .is_some_and(|d| !is_synthetic_driver(d))
            && self
                .pinned_image_digest
                .as_deref()
                .is_some_and(is_valid_sha256_digest)
    }
}

/// Capability record for a single evidence class on a target platform.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformCapabilityRecord {
    pub class: EvidenceClass,
    pub status: QualificationStatus,
    pub evidence: Vec<QualificationEvidence>,
}

/// Qualification entry for one host platform, including explicit remaining restrictions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformQualificationEntry {
    pub platform: TargetPlatform,
    pub capabilities: BTreeMap<EvidenceClass, PlatformCapabilityRecord>,
    pub restrictions: Vec<String>,
}

/// Fail-closed validation errors for [`PlatformQualificationMatrix`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum QualificationError {
    #[error("qualification matrix is missing platform {0:?}")]
    MissingPlatform(TargetPlatform),
    #[error("qualification matrix key {expected:?} does not match entry platform {found:?}")]
    PlatformKeyMismatch {
        expected: TargetPlatform,
        found: TargetPlatform,
    },
    #[error("platform {platform:?} is missing evidence class {class:?}")]
    MissingEvidenceClass {
        platform: TargetPlatform,
        class: EvidenceClass,
    },
    #[error(
        "platform {platform:?} attached {found:?} evidence to {expected:?}; cross-class promotion is forbidden"
    )]
    CrossClassEvidenceMismatch {
        platform: TargetPlatform,
        expected: EvidenceClass,
        found: EvidenceClass,
    },
    #[error(
        "platform {platform:?} attached hardware_attested evidence to non-hardware class {class:?}"
    )]
    UnexpectedHardwareAttestation {
        platform: TargetPlatform,
        class: EvidenceClass,
    },
    #[error(
        "platform {platform:?} cannot be marked Qualified for LiveGuestDesktopHardware without real hardware_attested evidence, non-synthetic driver, and 64-hex sha256 pinned image digest"
    )]
    HardwareEvidenceRequired { platform: TargetPlatform },
    #[error("platform {platform:?} marked {class:?} Qualified without any evidence")]
    QualifiedWithoutEvidence {
        platform: TargetPlatform,
        class: EvidenceClass,
    },
    #[error("platform {platform:?} has empty evidence reference for {class:?}")]
    EmptyEvidenceReference {
        platform: TargetPlatform,
        class: EvidenceClass,
    },
    #[error("platform {platform:?} has non-qualified capabilities but no documented restrictions")]
    MissingRestrictionsDocumentation { platform: TargetPlatform },
    #[error("cannot promote {platform:?} LiveGuestDesktopHardware on unsupported host: {reason}")]
    UnsupportedHostPromotion {
        platform: TargetPlatform,
        reason: String,
    },
    #[error("host probe platform '{host_platform}' does not match target platform {platform:?}")]
    HostPlatformMismatch {
        platform: TargetPlatform,
        host_platform: String,
    },
    #[error("evidence driver '{evidence_driver}' does not match host probe driver '{host_driver}'")]
    DriverMismatch {
        host_driver: String,
        evidence_driver: String,
    },
    #[error("synthetic/test driver '{driver}' cannot promote hardware qualification")]
    SyntheticDriverForbidden { driver: String },
}

/// Fail-closed platform qualification matrix separating software contracts from hardware proofs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformQualificationMatrix {
    pub entries: BTreeMap<TargetPlatform, PlatformQualificationEntry>,
}

impl PlatformQualificationMatrix {
    /// Builds the honest pilot qualification baseline across macOS, Linux, and Windows.
    ///
    /// Reflects actual per-OS runner evidence:
    /// - Linux (WSL2 remote Rust runner): deterministic Rust browser-session & guest-contract tests verified.
    /// - macOS (Apple Silicon local/Web checks): browser-session & guest-contract baseline tracked; real
    ///   `apple-virtualization` hardware guest desktop run still required.
    /// - Windows: unrun on a native Windows runner (`BrowserSession` `Unverified`, `GuestDesktopContract`
    ///   `ContractOnly`, `LiveGuestDesktopHardware` `Blocked`).
    pub fn pilot_default() -> Self {
        let mut entries = BTreeMap::new();
        entries.insert(
            TargetPlatform::MacOs,
            default_entry(
                TargetPlatform::MacOs,
                QualificationStatus::Qualified,
                vec![QualificationEvidence::software(
                    EvidenceClass::BrowserSession,
                    "macOS Apple Silicon local/Web checks + orbyn-core::crew::workspaces::pilot_qualification_tests (#4438)",
                )],
                QualificationStatus::Qualified,
                QualificationStatus::ContractOnly,
                vec![
                    "LiveGuestDesktopHardware requires a real macOS apple-virtualization run with a pinned 64-hex sha256 guest image.".into(),
                    "LocalModel and LiveIntegration remain unverified in deterministic CI; require explicit local/provider runs.".into(),
                ],
            ),
        );
        entries.insert(
            TargetPlatform::Linux,
            default_entry(
                TargetPlatform::Linux,
                QualificationStatus::Qualified,
                vec![QualificationEvidence::software(
                    EvidenceClass::BrowserSession,
                    "Linux WSL2 remote Rust runner: orbyn-core::crew::workspaces::pilot_qualification_tests (#4438)",
                )],
                QualificationStatus::Qualified,
                QualificationStatus::ContractOnly,
                vec![
                    "LiveGuestDesktopHardware requires a real Linux linux-kvm host run with a pinned 64-hex sha256 guest image.".into(),
                    "LocalModel and LiveIntegration remain unverified in deterministic CI; require explicit local/provider runs.".into(),
                ],
            ),
        );
        entries.insert(
            TargetPlatform::Windows,
            default_entry(
                TargetPlatform::Windows,
                QualificationStatus::Unverified,
                Vec::new(),
                QualificationStatus::ContractOnly,
                QualificationStatus::Blocked,
                vec![
                    "Windows native runner has not been executed; BrowserSession remains Unverified and GuestDesktopContract remains ContractOnly.".into(),
                    "LiveGuestDesktopHardware is blocked on Windows until a supported hypervisor driver and pinned guest image are qualified.".into(),
                    "LocalModel and LiveIntegration remain unverified in deterministic CI.".into(),
                ],
            ),
        );
        Self { entries }
    }

    /// Validates all fail-closed qualification invariants across every platform and evidence class.
    pub fn validate(&self) -> Result<(), QualificationError> {
        for platform in TargetPlatform::ALL {
            let entry = self
                .entries
                .get(&platform)
                .ok_or(QualificationError::MissingPlatform(platform))?;
            if entry.platform != platform {
                return Err(QualificationError::PlatformKeyMismatch {
                    expected: platform,
                    found: entry.platform,
                });
            }
            let mut has_unqualified = false;

            for class in EvidenceClass::ALL {
                let record = entry
                    .capabilities
                    .get(&class)
                    .ok_or(QualificationError::MissingEvidenceClass { platform, class })?;
                if record.class != class {
                    return Err(QualificationError::CrossClassEvidenceMismatch {
                        platform,
                        expected: class,
                        found: record.class,
                    });
                }
                for ev in &record.evidence {
                    if ev.reference.trim().is_empty() {
                        return Err(QualificationError::EmptyEvidenceReference { platform, class });
                    }
                    if ev.class != class {
                        return Err(QualificationError::CrossClassEvidenceMismatch {
                            platform,
                            expected: class,
                            found: ev.class,
                        });
                    }
                    if class != EvidenceClass::LiveGuestDesktopHardware && ev.hardware_attested {
                        return Err(QualificationError::UnexpectedHardwareAttestation {
                            platform,
                            class,
                        });
                    }
                }
                if record.status == QualificationStatus::Qualified {
                    if record.evidence.is_empty() {
                        return Err(QualificationError::QualifiedWithoutEvidence {
                            platform,
                            class,
                        });
                    }
                    if class == EvidenceClass::LiveGuestDesktopHardware
                        && !record
                            .evidence
                            .iter()
                            .all(QualificationEvidence::has_valid_hardware_attestation)
                    {
                        return Err(QualificationError::HardwareEvidenceRequired { platform });
                    }
                } else {
                    has_unqualified = true;
                }
            }

            if has_unqualified && entry.restrictions.iter().all(|item| item.trim().is_empty()) {
                return Err(QualificationError::MissingRestrictionsDocumentation { platform });
            }
        }
        Ok(())
    }

    /// Atomically promotes `LiveGuestDesktopHardware` to `Qualified` for `platform` only when the
    /// host probe reports `Supported` for that exact platform with a non-synthetic driver matching
    /// the hardware-attested evidence. Never mutates `self` on error.
    pub fn promote_hardware_qualification(
        &mut self,
        platform: TargetPlatform,
        support: &GuestDesktopPlatformSupport,
        evidence: QualificationEvidence,
    ) -> Result<(), QualificationError> {
        let (host_platform, host_driver) = match support {
            GuestDesktopPlatformSupport::Unsupported { reason, .. } => {
                return Err(QualificationError::UnsupportedHostPromotion {
                    platform,
                    reason: reason.clone(),
                });
            }
            GuestDesktopPlatformSupport::Supported {
                platform: host_platform,
                driver: host_driver,
            } => (host_platform.as_str(), host_driver.as_str()),
        };
        if !platform.matches_host_platform(host_platform) {
            return Err(QualificationError::HostPlatformMismatch {
                platform,
                host_platform: host_platform.to_owned(),
            });
        }
        if is_synthetic_driver(host_driver) {
            return Err(QualificationError::SyntheticDriverForbidden {
                driver: host_driver.to_owned(),
            });
        }
        if evidence.class != EvidenceClass::LiveGuestDesktopHardware {
            return Err(QualificationError::CrossClassEvidenceMismatch {
                platform,
                expected: EvidenceClass::LiveGuestDesktopHardware,
                found: evidence.class,
            });
        }
        if evidence.reference.trim().is_empty() {
            return Err(QualificationError::EmptyEvidenceReference {
                platform,
                class: EvidenceClass::LiveGuestDesktopHardware,
            });
        }
        let evidence_driver = evidence.driver.as_deref().unwrap_or("");
        if evidence_driver != host_driver {
            return Err(QualificationError::DriverMismatch {
                host_driver: host_driver.to_owned(),
                evidence_driver: evidence_driver.to_owned(),
            });
        }
        if !evidence.has_valid_hardware_attestation() {
            return Err(QualificationError::HardwareEvidenceRequired { platform });
        }

        let mut candidate = self.clone();
        let entry = candidate
            .entries
            .get_mut(&platform)
            .ok_or(QualificationError::MissingPlatform(platform))?;
        let record = entry
            .capabilities
            .get_mut(&EvidenceClass::LiveGuestDesktopHardware)
            .ok_or(QualificationError::MissingEvidenceClass {
                platform,
                class: EvidenceClass::LiveGuestDesktopHardware,
            })?;
        record.status = QualificationStatus::Qualified;
        record.evidence.push(evidence);
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }

    /// Returns `true` only when `platform` is `Qualified` for `class` and passes validation.
    pub fn is_qualified(&self, platform: TargetPlatform, class: EvidenceClass) -> bool {
        self.validate().is_ok()
            && self
                .entries
                .get(&platform)
                .and_then(|e| e.capabilities.get(&class))
                .is_some_and(|r| r.status == QualificationStatus::Qualified)
    }
}

fn cap_record(
    class: EvidenceClass,
    status: QualificationStatus,
    evidence: Vec<QualificationEvidence>,
) -> (EvidenceClass, PlatformCapabilityRecord) {
    (
        class,
        PlatformCapabilityRecord {
            class,
            status,
            evidence,
        },
    )
}

fn default_entry(
    platform: TargetPlatform,
    browser_status: QualificationStatus,
    browser_evidence: Vec<QualificationEvidence>,
    guest_contract_status: QualificationStatus,
    live_guest_status: QualificationStatus,
    restrictions: Vec<String>,
) -> PlatformQualificationEntry {
    let contract_evidence = if guest_contract_status == QualificationStatus::Qualified {
        vec![QualificationEvidence::software(
            EvidenceClass::GuestDesktopContract,
            "orbyn-core::crew::workspaces::guest_desktop_tests (#4447)",
        )]
    } else {
        Vec::new()
    };
    let capabilities = BTreeMap::from([
        cap_record(
            EvidenceClass::BrowserSession,
            browser_status,
            browser_evidence,
        ),
        cap_record(
            EvidenceClass::GuestDesktopContract,
            guest_contract_status,
            contract_evidence,
        ),
        cap_record(
            EvidenceClass::LiveGuestDesktopHardware,
            live_guest_status,
            Vec::new(),
        ),
        cap_record(
            EvidenceClass::LocalModel,
            QualificationStatus::Unverified,
            Vec::new(),
        ),
        cap_record(
            EvidenceClass::LiveIntegration,
            QualificationStatus::Unverified,
            Vec::new(),
        ),
    ]);
    PlatformQualificationEntry {
        platform,
        capabilities,
        restrictions,
    }
}

/// Summary receipt produced by an end-to-end rollback rehearsal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackRehearsalReceipt {
    pub admission_closed: bool,
    pub acquired_takeovers: usize,
    pub revoked_takeovers: usize,
    pub active_jobs: usize,
    pub drained_jobs: usize,
    pub remaining_active_leases: usize,
    pub remaining_reserved_workers: u32,
    pub remaining_reserved_computers: u32,
    pub downgrade_fail_closed: bool,
    pub non_crew_schedules_intact: bool,
    pub approvals_intact: bool,
    pub reconciled_after_reenable: bool,
}

impl RollbackRehearsalReceipt {
    /// Returns `true` only when every rollback, downgrade, and reconciliation invariant held.
    pub const fn is_clean(&self) -> bool {
        self.admission_closed
            && self.acquired_takeovers >= 1
            && self.revoked_takeovers == self.acquired_takeovers
            && self.active_jobs >= 2
            && self.drained_jobs == self.active_jobs
            && self.remaining_active_leases == 0
            && self.remaining_reserved_workers == 0
            && self.remaining_reserved_computers == 0
            && self.downgrade_fail_closed
            && self.non_crew_schedules_intact
            && self.approvals_intact
            && self.reconciled_after_reenable
    }
}
