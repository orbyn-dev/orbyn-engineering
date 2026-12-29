//! Shared desktop shell coordination primitives: canonical macOS window levels,
//! cross-owner global shortcut arbitration, and single-owner audio session arbitration.

#[allow(dead_code)]
pub mod audio_arbiter;
pub mod point_chat;
#[allow(dead_code)]
pub mod shortcuts;
#[allow(dead_code)]
pub mod window_levels;

#[allow(unused_imports)]
pub use audio_arbiter::{AudioArbiter, AudioLease, AudioLeaseGrant, AudioOwner};
#[allow(unused_imports)]
pub use shortcuts::{
    ShortcutApplyError, ShortcutClaim, ShortcutClaimError, ShortcutConflict, ShortcutCoordinator,
    ShortcutOwner, is_reserved_panic_key, normalize_shortcut_key,
};
