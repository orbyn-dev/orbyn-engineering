//! Thread-safe global shortcut registry coordinating `Voice`, `QuickLauncher`, and `PointAndChat`
//! while protecting Computer Use panic keys (`Escape` / `Double-Esc`).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutOwner {
    Voice,
    QuickLauncher,
    PointAndChat,
}

impl ShortcutOwner {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Voice => "Voice",
            Self::QuickLauncher => "Quick Launcher",
            Self::PointAndChat => "Point and Chat",
        }
    }
}

impl fmt::Display for ShortcutOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutConflict {
    OwnedBy(ShortcutOwner),
    ReservedPanicKey,
}

impl fmt::Display for ShortcutConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OwnedBy(owner) => write!(f, "shortcut is already used by {owner}"),
            Self::ReservedPanicKey => f.write_str("shortcut is reserved for emergency stop"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutClaimError {
    InvalidShortcut,
    Conflict(ShortcutConflict),
}

impl fmt::Display for ShortcutClaimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidShortcut => f.write_str("shortcut is empty or malformed"),
            Self::Conflict(conflict) => conflict.fmt(f),
        }
    }
}

impl std::error::Error for ShortcutClaimError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutClaim {
    pub owner: ShortcutOwner,
    pub claimed: String,
    pub previous: Option<String>,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutApplyError<E> {
    Claim(ShortcutClaimError),
    RegisterFailed {
        error: E,
        restored: Option<String>,
        restore_error: Option<String>,
    },
}

/// Canonicalizes a shortcut into lowercase `meta+ctrl+alt+shift+key` form, or `""` if malformed.
///
/// Accepts single-space key tokens (`" "` and trailing `"+ "` such as `"Alt+ "` or `"Ctrl+Shift+ "`)
/// as `"space"` while rejecting empty strings and multi-space whitespace-only tokens.
pub fn normalize_shortcut_key(raw: &str) -> String {
    if raw == " " {
        return "space".to_owned();
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lowered = trimmed.to_ascii_lowercase();
    if matches!(
        lowered.as_str(),
        "double-esc"
            | "double-escape"
            | "double_esc"
            | "double_escape"
            | "double esc"
            | "double escape"
    ) {
        return "double-escape".to_owned();
    }

    let raw_parts: Vec<&str> = raw.split('+').collect();
    let last_idx = raw_parts.len() - 1;
    let (mut meta, mut ctrl, mut alt, mut shift, mut double_prefix) =
        (false, false, false, false, false);
    let mut key: Option<String> = None;

    for (idx, raw_part) in raw_parts.into_iter().enumerate() {
        if idx == last_idx && raw_part == " " {
            if key.is_some() {
                return String::new();
            }
            key = Some("space".to_owned());
            continue;
        }
        let part = raw_part.trim();
        if part.is_empty() {
            return String::new();
        }
        let lower = part.to_ascii_lowercase();
        match lower.as_str() {
            "cmd" | "command" | "meta" | "super" | "⌘" => meta = true,
            "ctrl" | "control" | "⌃" => ctrl = true,
            "alt" | "option" | "opt" | "⌥" => alt = true,
            "shift" | "⇧" => shift = true,
            "mod" | "commandorcontrol" | "cmdorctrl" => {
                if cfg!(target_os = "macos") {
                    meta = true;
                } else {
                    ctrl = true;
                }
            }
            "double" if !double_prefix && key.is_none() => double_prefix = true,
            _ if key.is_some() => return String::new(),
            _ => key = normalize_key_token(&lower),
        }
    }
    let Some(mut key) = key else {
        return String::new();
    };
    if double_prefix {
        if key == "escape" && !(meta || ctrl || alt || shift) {
            key = "double-escape".to_owned();
        } else {
            return String::new();
        }
    }
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    for (on, name) in [
        (meta, "meta"),
        (ctrl, "ctrl"),
        (alt, "alt"),
        (shift, "shift"),
    ] {
        if on {
            parts.push(name);
        }
    }
    parts.push(&key);
    parts.join("+")
}

fn normalize_key_token(lower: &str) -> Option<String> {
    if lower.is_empty() {
        return None;
    }
    let tok = match lower {
        "space" | "spacebar" => "space",
        "esc" | "escape" => "escape",
        "return" | "enter" => "enter",
        "del" | "delete" => "delete",
        "up" | "arrowup" => "arrowup",
        "down" | "arrowdown" => "arrowdown",
        "left" | "arrowleft" => "arrowleft",
        "right" | "arrowright" => "arrowright",
        _ => match (lower.strip_prefix("key"), lower.strip_prefix("digit")) {
            (Some(r), _) if r.len() == 1 && r.as_bytes()[0].is_ascii_alphabetic() => r,
            (_, Some(r)) if r.len() == 1 && r.as_bytes()[0].is_ascii_digit() => r,
            _ => lower,
        },
    };
    Some(tok.to_owned())
}

fn is_reserved_normalized(normalized: &str) -> bool {
    matches!(normalized, "escape" | "double-escape")
}

pub fn is_reserved_panic_key(chord: &str) -> bool {
    is_reserved_normalized(&normalize_shortcut_key(chord))
}

#[derive(Debug, Default)]
struct ShortcutState {
    by_owner: HashMap<ShortcutOwner, (String, u64)>,
    by_key: HashMap<String, ShortcutOwner>,
    next_generation: u64,
}

impl ShortcutState {
    fn bump_generation(&mut self) -> u64 {
        self.next_generation = self.next_generation.wrapping_add(1);
        self.next_generation
    }
}

/// Thread-safe registry preventing global shortcut collisions across desktop owners.
#[derive(Debug, Default)]
pub struct ShortcutCoordinator {
    /// Serializes full OS register/restore transactions in [`Self::apply_with_rollback`] while
    /// leaving `state` unlocked for non-blocking read queries (`current_for`, `conflicts_with`).
    apply_lock: Mutex<()>,
    state: Mutex<ShortcutState>,
}

impl ShortcutCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock_state(&self) -> MutexGuard<'_, ShortcutState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn conflicts_with(&self, owner: ShortcutOwner, chord: &str) -> Option<ShortcutConflict> {
        let key = normalize_shortcut_key(chord);
        if key.is_empty() {
            return None;
        }
        if is_reserved_normalized(&key) {
            return Some(ShortcutConflict::ReservedPanicKey);
        }
        self.lock_state()
            .by_key
            .get(&key)
            .copied()
            .filter(|&holder| holder != owner)
            .map(ShortcutConflict::OwnedBy)
    }

    pub fn current_for(&self, owner: ShortcutOwner) -> Option<String> {
        self.lock_state()
            .by_owner
            .get(&owner)
            .map(|(key, _)| key.clone())
    }

    /// Validates and claims `chord` before OS registration; re-claiming own chord succeeds and
    /// bumps the monotonic claim generation so earlier claim tokens cannot roll back newer state.
    pub fn try_claim(
        &self,
        owner: ShortcutOwner,
        chord: &str,
    ) -> Result<ShortcutClaim, ShortcutClaimError> {
        let key = normalize_shortcut_key(chord);
        if key.is_empty() {
            return Err(ShortcutClaimError::InvalidShortcut);
        }
        if is_reserved_normalized(&key) {
            return Err(ShortcutClaimError::Conflict(
                ShortcutConflict::ReservedPanicKey,
            ));
        }
        let mut state = self.lock_state();
        if let Some(&holder) = state.by_key.get(&key)
            && holder != owner
        {
            return Err(ShortcutClaimError::Conflict(ShortcutConflict::OwnedBy(
                holder,
            )));
        }
        let previous = state.by_owner.get(&owner).map(|(k, _)| k.clone());
        let generation = state.bump_generation();
        if previous.as_deref() != Some(key.as_str()) {
            if let Some(old) = previous.as_deref()
                && state.by_key.get(old).copied() == Some(owner)
            {
                state.by_key.remove(old);
            }
            state.by_key.insert(key.clone(), owner);
        }
        state.by_owner.insert(owner, (key.clone(), generation));
        Ok(ShortcutClaim {
            owner,
            claimed: key,
            previous,
            generation,
        })
    }

    pub fn release(&self, owner: ShortcutOwner) -> Option<String> {
        let mut state = self.lock_state();
        let (removed, _) = state.by_owner.remove(&owner)?;
        if state.by_key.get(&removed).copied() == Some(owner) {
            state.by_key.remove(&removed);
        }
        state.bump_generation();
        Some(removed)
    }

    fn release_if_generation(&self, owner: ShortcutOwner, expected_gen: u64) -> bool {
        let mut state = self.lock_state();
        let matches = state
            .by_owner
            .get(&owner)
            .is_some_and(|(_, g)| *g == expected_gen);
        if !matches {
            return false;
        }
        if let Some((removed, _)) = state.by_owner.remove(&owner)
            && state.by_key.get(&removed).copied() == Some(owner)
        {
            state.by_key.remove(&removed);
        }
        state.bump_generation();
        true
    }

    fn rollback_with_gen(
        &self,
        claim: &ShortcutClaim,
    ) -> Result<Option<(String, u64)>, ShortcutClaimError> {
        let mut state = self.lock_state();
        let matches = state
            .by_owner
            .get(&claim.owner)
            .is_some_and(|(k, g)| k == &claim.claimed && *g == claim.generation);
        if !matches {
            return Ok(None);
        }
        state.by_owner.remove(&claim.owner);
        if state.by_key.get(&claim.claimed).copied() == Some(claim.owner) {
            state.by_key.remove(&claim.claimed);
        }
        let next_gen = state.bump_generation();
        // Failed brand-new claim or failed same-chord re-claim: leave owner cleanly unbound.
        let Some(prev) = claim
            .previous
            .as_ref()
            .filter(|prev| prev.as_str() != claim.claimed.as_str())
        else {
            return Ok(None);
        };
        if let Some(&other) = state.by_key.get(prev)
            && other != claim.owner
        {
            return Err(ShortcutClaimError::Conflict(ShortcutConflict::OwnedBy(
                other,
            )));
        }
        state.by_owner.insert(claim.owner, (prev.clone(), next_gen));
        state.by_key.insert(prev.clone(), claim.owner);
        Ok(Some((prev.clone(), next_gen)))
    }

    /// Restores the owner's previous chord if `claim` is still current (matching both key and
    /// generation) and frees the failed chord. Failed same-chord re-claims release `owner` cleanly.
    pub fn rollback(&self, claim: &ShortcutClaim) -> Result<Option<String>, ShortcutClaimError> {
        self.rollback_with_gen(claim)
            .map(|restored| restored.map(|(key, _)| key))
    }

    /// Serializes claim, OS `register`, and optional rollback + fallible `restore_os` across
    /// concurrent `apply_with_rollback` calls while keeping read queries (`current_for`,
    /// `conflicts_with`) non-blocking.
    ///
    /// Non-reentrant: `register` and `restore_os` must not call `apply_with_rollback` again on the
    /// same [`ShortcutCoordinator`] instance (read queries remain safe).
    pub fn apply_with_rollback<T, E, F, R>(
        &self,
        owner: ShortcutOwner,
        chord: &str,
        register: F,
        restore_os: R,
    ) -> Result<T, ShortcutApplyError<E>>
    where
        F: FnOnce(&str, Option<&str>) -> Result<T, E>,
        R: FnOnce(&str) -> Result<(), String>,
    {
        let _apply_guard = self
            .apply_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let claim = self
            .try_claim(owner, chord)
            .map_err(ShortcutApplyError::Claim)?;
        match register(&claim.claimed, claim.previous.as_deref()) {
            Ok(val) => Ok(val),
            Err(error) => {
                let (restored, restore_error) = match self.rollback_with_gen(&claim) {
                    Ok(Some((prev, restored_gen))) => match restore_os(&prev) {
                        Ok(()) => (Some(prev), None),
                        Err(restore_err) => {
                            let _ = self.release_if_generation(owner, restored_gen);
                            (None, Some(restore_err))
                        }
                    },
                    Ok(None) => (None, None),
                    Err(rollback_err) => (None, Some(rollback_err.to_string())),
                };
                Err(ShortcutApplyError::RegisterFailed {
                    error,
                    restored,
                    restore_error,
                })
            }
        }
    }
}

#[cfg(test)]
#[path = "shortcuts_tests.rs"]
mod tests;
