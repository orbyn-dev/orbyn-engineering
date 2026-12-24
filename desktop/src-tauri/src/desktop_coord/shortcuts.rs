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
            Self::PointAndChat => "Point & Chat",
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutApplyError<E> {
    Claim(ShortcutClaimError),
    RegisterFailed { error: E, restored: Option<String> },
}

/// Canonicalizes a shortcut into lowercase `meta+ctrl+alt+shift+key` form, or `""` if malformed.
pub fn normalize_shortcut_key(raw: &str) -> String {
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

    let (mut meta, mut ctrl, mut alt, mut shift, mut double_prefix) =
        (false, false, false, false, false);
    let mut key: Option<String> = None;
    for raw_part in trimmed.split('+') {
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
    by_owner: HashMap<ShortcutOwner, String>,
    by_key: HashMap<String, ShortcutOwner>,
}

/// Thread-safe registry preventing global shortcut collisions across desktop owners.
#[derive(Debug, Default)]
pub struct ShortcutCoordinator {
    state: Mutex<ShortcutState>,
}

impl ShortcutCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, ShortcutState> {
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
        self.lock()
            .by_key
            .get(&key)
            .copied()
            .filter(|&holder| holder != owner)
            .map(ShortcutConflict::OwnedBy)
    }

    pub fn current_for(&self, owner: ShortcutOwner) -> Option<String> {
        self.lock().by_owner.get(&owner).cloned()
    }

    /// Validates and claims `chord` before OS registration; re-claiming own chord is idempotent.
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
        let mut state = self.lock();
        if let Some(&holder) = state.by_key.get(&key)
            && holder != owner
        {
            return Err(ShortcutClaimError::Conflict(ShortcutConflict::OwnedBy(
                holder,
            )));
        }
        let previous = state.by_owner.get(&owner).cloned();
        if previous.as_deref() != Some(key.as_str()) {
            if let Some(old) = previous.as_deref()
                && state.by_key.get(old).copied() == Some(owner)
            {
                state.by_key.remove(old);
            }
            state.by_owner.insert(owner, key.clone());
            state.by_key.insert(key.clone(), owner);
        }
        Ok(ShortcutClaim {
            owner,
            claimed: key,
            previous,
        })
    }

    pub fn release(&self, owner: ShortcutOwner) -> Option<String> {
        let mut state = self.lock();
        let removed = state.by_owner.remove(&owner)?;
        if state.by_key.get(&removed).copied() == Some(owner) {
            state.by_key.remove(&removed);
        }
        Some(removed)
    }

    /// Restores the owner's previous chord if `claim` is still current; frees the failed chord.
    pub fn rollback(&self, claim: &ShortcutClaim) -> Result<Option<String>, ShortcutClaimError> {
        let mut state = self.lock();
        if state.by_owner.get(&claim.owner).map(String::as_str) != Some(claim.claimed.as_str()) {
            return Ok(None);
        }
        if claim.previous.as_deref() == Some(claim.claimed.as_str()) {
            return Ok(claim.previous.clone());
        }
        state.by_owner.remove(&claim.owner);
        if state.by_key.get(&claim.claimed).copied() == Some(claim.owner) {
            state.by_key.remove(&claim.claimed);
        }
        let Some(prev) = &claim.previous else {
            return Ok(None);
        };
        if let Some(&other) = state.by_key.get(prev)
            && other != claim.owner
        {
            return Err(ShortcutClaimError::Conflict(ShortcutConflict::OwnedBy(
                other,
            )));
        }
        state.by_owner.insert(claim.owner, prev.clone());
        state.by_key.insert(prev.clone(), claim.owner);
        Ok(Some(prev.clone()))
    }

    /// Claims `chord`, runs `register` outside the mutex, and rolls back + calls `restore_os` on failure.
    pub fn apply_with_rollback<T, E, F, R>(
        &self,
        owner: ShortcutOwner,
        chord: &str,
        register: F,
        restore_os: R,
    ) -> Result<T, ShortcutApplyError<E>>
    where
        F: FnOnce(&str, Option<&str>) -> Result<T, E>,
        R: FnOnce(&str),
    {
        let claim = self
            .try_claim(owner, chord)
            .map_err(ShortcutApplyError::Claim)?;
        match register(&claim.claimed, claim.previous.as_deref()) {
            Ok(val) => Ok(val),
            Err(error) => {
                let restored = self.rollback(&claim).ok().flatten();
                if let Some(prev) = restored.as_deref() {
                    restore_os(prev);
                }
                Err(ShortcutApplyError::RegisterFailed { error, restored })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};

    use super::ShortcutApplyError::RegisterFailed;
    use super::ShortcutClaimError::{Conflict, InvalidShortcut};
    use super::ShortcutConflict::{OwnedBy, ReservedPanicKey};
    use super::ShortcutOwner::{PointAndChat, QuickLauncher, Voice};
    use super::*;

    #[test]
    fn normalizes_aliases_case_whitespace_and_ordering() {
        for s in [
            "Alt+Space",
            "Option+Space",
            "option+space",
            " Opt + Spacebar ",
            "Option+Alt+Space",
        ] {
            assert_eq!(normalize_shortcut_key(s), "alt+space", "{s}");
        }
        for s in ["Cmd+Shift+9", "Meta+Shift+9", "Shift+Command+Digit9"] {
            assert_eq!(normalize_shortcut_key(s), "meta+shift+9", "{s}");
        }
        assert_eq!(normalize_shortcut_key("Control+Option+KeyK"), "ctrl+alt+k");
        for bad in [
            "",
            "   ",
            "Option+",
            "+Space",
            "Cmd+Shift",
            "Cmd+A+B",
            "Double+A",
        ] {
            assert_eq!(normalize_shortcut_key(bad), "", "{bad}");
        }
    }

    #[test]
    fn rejects_reserved_panic_keys_and_invalid_chords() {
        let c = ShortcutCoordinator::new();
        c.try_claim(Voice, "Option+Shift+Space").unwrap();
        assert_eq!(c.try_claim(Voice, "   "), Err(InvalidShortcut));
        for key in [
            "Escape",
            "esc",
            "Double-Esc",
            "double-escape",
            "Double Esc",
            "Double+Esc",
        ] {
            assert!(is_reserved_panic_key(key), "{key}");
            assert_eq!(c.conflicts_with(Voice, key), Some(ReservedPanicKey));
            assert_eq!(c.try_claim(Voice, key), Err(Conflict(ReservedPanicKey)));
        }
        assert_eq!(c.current_for(Voice).as_deref(), Some("alt+shift+space"));
    }

    #[test]
    fn detects_conflicts_and_allows_reclaiming_own_chord() {
        let c = ShortcutCoordinator::new();
        let first = c.try_claim(QuickLauncher, "Option+Space").unwrap();
        assert_eq!(
            (first.claimed.as_str(), first.previous),
            ("alt+space", None)
        );
        assert_eq!(
            c.conflicts_with(Voice, "Alt+Space"),
            Some(OwnedBy(QuickLauncher))
        );
        assert_eq!(
            c.try_claim(Voice, "option+space"),
            Err(Conflict(OwnedBy(QuickLauncher)))
        );

        assert_eq!(c.conflicts_with(QuickLauncher, "Alt+Space"), None);
        assert_eq!(
            c.try_claim(QuickLauncher, "Alt+Space")
                .unwrap()
                .previous
                .as_deref(),
            Some("alt+space")
        );

        c.try_claim(PointAndChat, "Cmd+Shift+9").unwrap();
        assert_eq!(
            c.try_claim(Voice, "Meta+Shift+9"),
            Err(Conflict(OwnedBy(PointAndChat)))
        );
        assert_eq!(c.release(QuickLauncher).as_deref(), Some("alt+space"));
        assert_eq!(c.release(QuickLauncher), None);
        assert!(c.try_claim(Voice, "Alt+Space").is_ok());
    }

    #[test]
    fn rollback_restores_previous_chord_and_handles_unbound_or_stale() {
        let c = ShortcutCoordinator::new();
        c.try_claim(QuickLauncher, "Alt+Space").unwrap();
        let mut restored_os = Vec::new();
        let fail = |k: &str, p: Option<&str>| {
            assert_eq!((k, p), ("alt+shift+k", Some("alt+space")));
            Err::<(), _>("os busy")
        };
        let err = c
            .apply_with_rollback(QuickLauncher, "Option+Shift+K", fail, |p| {
                restored_os.push(p.to_owned())
            })
            .unwrap_err();
        assert_eq!(
            err,
            RegisterFailed {
                error: "os busy",
                restored: Some("alt+space".into())
            }
        );
        assert_eq!(restored_os, vec!["alt+space"]);
        assert_eq!(c.current_for(QuickLauncher).as_deref(), Some("alt+space"));
        assert!(c.try_claim(Voice, "Alt+Shift+K").is_ok());

        let mut called = false;
        let err = c
            .apply_with_rollback(
                PointAndChat,
                "Cmd+Shift+8",
                |_, _| Err::<(), _>("os busy"),
                |_| called = true,
            )
            .unwrap_err();
        assert_eq!(
            err,
            RegisterFailed {
                error: "os busy",
                restored: None
            }
        );
        assert!(!called && c.current_for(PointAndChat).is_none());
        assert!(c.try_claim(PointAndChat, "Meta+Shift+8").is_ok());

        let stale = c.try_claim(Voice, "Alt+Shift+V").unwrap();
        let moved = c.try_claim(Voice, "Alt+Shift+M").unwrap();
        assert_eq!(c.rollback(&stale), Ok(None));
        assert_eq!(c.current_for(Voice).as_deref(), Some("alt+shift+m"));
        // Switching Voice to Alt+Shift+M freed Alt+Shift+V; if another owner takes it, rollback fails cleanly.
        assert!(c.try_claim(QuickLauncher, "Alt+Shift+V").is_ok());
        assert_eq!(c.rollback(&moved), Err(Conflict(OwnedBy(QuickLauncher))));
        assert_eq!(c.current_for(Voice), None);
    }

    #[test]
    fn concurrent_claims_allow_only_one_owner_to_win() {
        let c = Arc::new(ShortcutCoordinator::new());
        let b = Arc::new(Barrier::new(3));
        let racers = [
            (Voice, "Option+Space"),
            (QuickLauncher, "Alt+Space"),
            (PointAndChat, "option+space"),
        ];
        let handles: Vec<_> = racers
            .into_iter()
            .map(|(owner, chord)| {
                let (c, b) = (Arc::clone(&c), Arc::clone(&b));
                std::thread::spawn(move || {
                    b.wait();
                    (owner, c.try_claim(owner, chord))
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let winners: Vec<_> = results
            .iter()
            .filter_map(|(o, r)| r.is_ok().then_some(*o))
            .collect();
        assert_eq!(winners.len(), 1);
        assert_eq!(c.current_for(winners[0]).as_deref(), Some("alt+space"));
        for (owner, res) in results {
            if owner != winners[0] {
                assert_eq!(res, Err(Conflict(OwnedBy(winners[0]))));
            }
        }
    }
}
