//! Why a skill was selected for an attempt and the metadata carried by skill receipts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// Why a skill was selected: required by an explicit profile, allowed by the default
/// set, approved as a device-local skill, or chosen through optional discovery during
/// the attempt. Pin-time values are the first three; `optional_discovery` is a
/// load-time basis because optional search happens after the pin is resolved.
pub enum SkillSelectionBasis {
    ExplicitProfile,
    DefaultAllowed,
    DeviceApproved,
    OptionalDiscovery,
}
}

impl SkillSelectionBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExplicitProfile => "explicit_profile",
            Self::DefaultAllowed => "default_allowed",
            Self::DeviceApproved => "device_approved",
            Self::OptionalDiscovery => "optional_discovery",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "explicit_profile" => Some(Self::ExplicitProfile),
            "default_allowed" => Some(Self::DefaultAllowed),
            "device_approved" => Some(Self::DeviceApproved),
            "optional_discovery" => Some(Self::OptionalDiscovery),
            _ => None,
        }
    }
}

wire! {
/// One selected skill recorded in `context.injection`'s skills source. Metadata only:
/// the skill identity and the basis it was pinned under; never content or a reason.
pub struct ContextSelectedSkill {
    pub name: String,
    /// `library` or `device`.
    pub origin: String,
    pub selection_basis: SkillSelectionBasis,
}
}
