//! Semantic 3-tier risk classification (`Safe` / `Risky` / `Forbidden`) for Computer Use actions.
//!
//! - `Forbidden`: hard-blocked always (protected apps, secure fields, credential/OTP targets).
//! - `Risky`: always prompts for human approval even when the app has an `AlwaysAllow` grant.
//! - `Safe`: auto-acts under `AlwaysAllow` while still honoring explicit policy rules and reviews.

pub(super) mod hint;

use orbyn_contracts::ComputerAction;
use serde_json::Value;

use super::ResolvedTarget;
use super::native_parse::opt_str;
use super::policy::{is_protected_resolved_target, string_args};
use super::redact::{TEXT_ENTRY_ACTIONS, redact_target};
use crate::store::Store;

/// Semantic risk tier assigned to a Computer Use action before approval and dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionRiskTier {
    /// Read-only, focus, scroll, safe navigation shortcuts, or clicks on non-risky elements.
    Safe,
    /// High-impact, mutating, text-entry, app-lifecycle, or risky-label actions that always prompt.
    Risky { reason: String },
    /// Protected apps, secure text fields, or credential/OTP targets that are always hard-blocked.
    Forbidden { reason: String },
}

impl ActionRiskTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Risky { .. } => "risky",
            Self::Forbidden { .. } => "forbidden",
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Safe => None,
            Self::Risky { reason } | Self::Forbidden { reason } => Some(reason.as_str()),
        }
    }

    pub fn is_safe(&self) -> bool {
        matches!(self, Self::Safe)
    }

    pub fn is_risky(&self) -> bool {
        matches!(self, Self::Risky { .. })
    }

    pub fn is_forbidden(&self) -> bool {
        matches!(self, Self::Forbidden { .. })
    }
}

const MAX_REASON_LABEL_CHARS: usize = 80;
const FORBIDDEN_REASON: &str = "Computer Use is blocked on protected password, keychain, credential, and authentication targets.";

const SAFE_ACTIONS: &str = "desktop.list-apps desktop.list-windows desktop.list-displays \
    desktop.observe-window desktop.screenshot desktop.snapshot desktop.find desktop.wait \
    desktop.status desktop.list-surfaces desktop.get desktop.is desktop.activate-window \
    desktop.focus-window desktop.focus desktop.scroll desktop.scroll-to desktop.hover \
    desktop.expand desktop.collapse desktop.resize-window desktop.move-window desktop.minimize \
    desktop.maximize desktop.restore overlay.annotate overlay.draw overlay.clear overlay.stop \
    browser.text browser.screenshot";

const PROTECTED_METADATA_KEYS: &str =
    "app_id bundle_or_aumid app target selector window_id role subrole label title element_id";

const PROTECTED_CREDENTIAL_TOKENS: &str =
    "otp totp 2fa mfa passkey authenticator passphrase keychain";

const PROTECTED_CREDENTIAL_PHRASES: &str = "one time password|one time code|verification code|\
    security code|auth code|two factor|secure text field";
const RISKY_LABEL_PHRASES: &str = "place order|confirm payment|sign out|log out|check out";
const RISKY_FIELD_PHRASES: &str = "card number|credit card|debit card|api key";

const RISKY_LABEL_VERBS: &str = "send delete remove trash erase destroy buy purchase pay \
    checkout transfer wire publish merge deploy submit post uninstall format reset revoke \
    approve grant signout logout cvv cvc pin ssn routing iban token secret";

fn list_has(space_list: &str, needle: &str) -> bool {
    space_list.split_ascii_whitespace().any(|w| w == needle)
}

pub(super) fn action_kind_arg(args: &Value) -> Option<String> {
    opt_str(args, "kind")
        .or_else(|| opt_str(args, "type"))
        .or_else(|| opt_str(args, "action"))
        .map(str::to_ascii_lowercase)
}

fn strip_semantic_wrapper(raw: &str) -> &str {
    let without_at = raw.trim().strip_prefix('@').unwrap_or(raw.trim()).trim();
    for quote in ['"', '\''] {
        if let Some(inner) = without_at
            .strip_prefix(quote)
            .and_then(|s| s.strip_suffix(quote))
        {
            return inner.trim();
        }
    }
    without_at
}

fn tokenize_alnum(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for run in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
    {
        let chars: Vec<char> = run.chars().collect();
        let mut start = 0;
        for i in 1..chars.len() {
            let prev = chars[i - 1];
            let curr = chars[i];
            let next_lower = chars.get(i + 1).is_some_and(|c| c.is_lowercase());
            if (prev.is_lowercase() && curr.is_uppercase())
                || (prev.is_uppercase() && curr.is_uppercase() && next_lower)
            {
                out.push(
                    chars[start..i]
                        .iter()
                        .collect::<String>()
                        .to_ascii_lowercase(),
                );
                start = i;
            }
        }
        out.push(
            chars[start..]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase(),
        );
    }
    out
}

fn contains_token_phrase(tokens: &[String], phrase: &str) -> bool {
    let words: Vec<&str> = phrase.split_ascii_whitespace().collect();
    !words.is_empty()
        && tokens.len() >= words.len()
        && tokens
            .windows(words.len())
            .any(|win| win.iter().zip(words.iter()).all(|(a, b)| a == b))
}

pub(super) fn is_forbidden_text(raw: &str) -> bool {
    let cleaned = strip_semantic_wrapper(raw);
    if cleaned.is_empty() {
        return false;
    }
    if Store::is_protected_computer_target(cleaned) {
        return true;
    }
    let tokens = tokenize_alnum(cleaned);
    tokens
        .iter()
        .any(|tok| list_has(PROTECTED_CREDENTIAL_TOKENS, tok))
        || PROTECTED_CREDENTIAL_PHRASES
            .split('|')
            .any(|phrase| contains_token_phrase(&tokens, phrase))
}

pub(super) fn match_risky_label(raw: &str) -> Option<&'static str> {
    let tokens = tokenize_alnum(strip_semantic_wrapper(raw));
    if tokens.is_empty() {
        return None;
    }
    RISKY_LABEL_PHRASES
        .split('|')
        .find(|phrase| contains_token_phrase(&tokens, phrase))
        .or_else(|| {
            tokens.iter().find_map(|tok| {
                RISKY_LABEL_VERBS
                    .split_ascii_whitespace()
                    .find(|&v| v == tok.as_str())
            })
        })
        .or_else(|| {
            RISKY_FIELD_PHRASES
                .split('|')
                .find(|phrase| contains_token_phrase(&tokens, phrase))
        })
}

fn format_safe_label(raw: &str) -> String {
    let scrubbed = redact_target("desktop.pointer", strip_semantic_wrapper(raw));
    let mut out: String = scrubbed.chars().take(MAX_REASON_LABEL_CHARS).collect();
    if scrubbed.chars().count() > MAX_REASON_LABEL_CHARS {
        out.push_str("...");
    }
    out
}

fn risky(reason: impl Into<String>) -> ActionRiskTier {
    ActionRiskTier::Risky {
        reason: reason.into(),
    }
}

fn check_forbidden(
    action: &ComputerAction,
    resolved_target: Option<&ResolvedTarget>,
    target_label_hint: Option<&str>,
) -> Option<ActionRiskTier> {
    let forbidden = || ActionRiskTier::Forbidden {
        reason: FORBIDDEN_REASON.to_owned(),
    };
    if let Some(rt) = resolved_target {
        let fields = [
            Some(rt.app_id.as_str()),
            rt.bundle_id.as_deref(),
            rt.app_name.as_deref(),
            rt.window_title.as_deref(),
        ];
        if is_protected_resolved_target(rt) || fields.into_iter().flatten().any(is_forbidden_text) {
            return Some(forbidden());
        }
    }
    let meta_blocked = PROTECTED_METADATA_KEYS.split_ascii_whitespace().any(|key| {
        action
            .args
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(is_forbidden_text)
    });
    if target_label_hint.is_some_and(is_forbidden_text)
        || is_forbidden_text(&action.target)
        || meta_blocked
    {
        return Some(forbidden());
    }
    let pos_args = string_args(&action.args);
    let pos_blocked = if TEXT_ENTRY_ACTIONS.contains(&action.action.as_str()) {
        pos_args
            .iter()
            .any(|arg| Store::is_protected_computer_app(arg))
            || (action.target.trim().is_empty()
                && pos_args.first().is_some_and(|arg| is_forbidden_text(arg)))
    } else {
        pos_args.iter().any(|arg| is_forbidden_text(arg))
    };
    pos_blocked.then(forbidden)
}

fn action_target_is_app_or_window_ref(
    action: &ComputerAction,
    resolved_target: Option<&ResolvedTarget>,
) -> bool {
    let trimmed = action.target.trim();
    let is_pid = trimmed.split_once(':').is_some_and(|(p, rest)| {
        p.eq_ignore_ascii_case("pid") && rest.trim().parse::<u32>().is_ok()
    });
    if trimmed.is_empty() || trimmed.parse::<u64>().is_ok() || is_pid {
        return true;
    }
    let matches_rt = resolved_target.is_some_and(|rt| {
        rt.app_id.eq_ignore_ascii_case(trimmed)
            || rt
                .bundle_id
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(trimmed))
            || rt
                .app_name
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(trimmed))
    });
    let matches_meta = ["app_id", "bundle_or_aumid", "window_id"].iter().any(|k| {
        action
            .args
            .get(*k)
            .and_then(Value::as_str)
            .is_some_and(|val| val.trim().eq_ignore_ascii_case(trimmed))
    });
    matches_rt || matches_meta
}

fn classify_click_like_target(
    action: &ComputerAction,
    resolved_target: Option<&ResolvedTarget>,
    target_label_hint: Option<&str>,
    include_positional_args: bool,
) -> ActionRiskTier {
    let mut candidates: Vec<&str> = Vec::new();
    if let Some(hint) = target_label_hint.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(hint);
    }
    for key in ["target", "label", "title", "selector"] {
        if let Some(val) = opt_str(&action.args, key) {
            candidates.push(val);
        }
    }
    if !action_target_is_app_or_window_ref(action, resolved_target) {
        candidates.push(action.target.trim());
    }
    let pos_owned = if include_positional_args {
        string_args(&action.args)
    } else {
        Vec::new()
    };
    for raw in candidates
        .into_iter()
        .chain(pos_owned.iter().map(String::as_str))
    {
        if let Some(matched) = match_risky_label(raw) {
            return risky(format!(
                "Risky action: target '{}' matches '{matched}'",
                format_safe_label(raw)
            ));
        }
    }
    ActionRiskTier::Safe
}

#[derive(Clone, Debug, Default)]
struct ParsedChord {
    cmd: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: String,
}

const RISKY_QUIT_CHORDS: &str = "cmd+q alt+f4 cmd+w ctrl+w ctrl+f4";
const RISKY_DELETE_CHORDS: &str = "cmd+backspace cmd+delete ctrl+backspace ctrl+delete shift+delete cmd+shift+delete delete backspace";
const RISKY_SUBMIT_CHORDS: &str = "cmd+enter ctrl+enter shift+enter alt+enter";
const RISKY_EDIT_CHORDS: &str = "cmd+v ctrl+v cmd+shift+v ctrl+shift+v cmd+x ctrl+x cmd+s ctrl+s";

const SAFE_UNMOD_KEYS: &str = "tab pageup pagedown up down left right home end escape f5";
const SAFE_CMD_KEYS: &str = "[ ] r f g = + - 0 t tab z l up down left right";
const SAFE_CTRL_KEYS: &str = "tab pageup pagedown r f g = + - 0 t z y l home end";

impl ParsedChord {
    fn display(&self) -> String {
        let mut parts: Vec<&str> = [
            (self.cmd, "cmd"),
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.shift, "shift"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
        parts.push(&self.key);
        parts.join("+")
    }

    fn is_safe_navigation(&self) -> bool {
        let k = self.key.as_str();
        let digit = matches!(k.as_bytes(), [b'1'..=b'9']);
        match (self.cmd, self.ctrl, self.alt, self.shift) {
            (false, false, false, false) => list_has(SAFE_UNMOD_KEYS, k),
            (false, false, false, true) => matches!(k, "tab" | "pageup" | "pagedown"),
            (true, false, false, false) => digit || list_has(SAFE_CMD_KEYS, k),
            (true, false, false, true) => matches!(k, "[" | "]" | "r" | "g" | "tab" | "z"),
            (false, true, false, false) => digit || list_has(SAFE_CTRL_KEYS, k),
            (false, true, false, true) => matches!(k, "tab" | "r" | "g" | "z"),
            (false, false, true, false) => matches!(k, "left" | "right" | "tab" | "up" | "down"),
            (false, false, true, true) => k == "tab",
            _ => false,
        }
    }
}

fn normalize_key_token(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "return" => "enter",
        "esc" => "escape",
        "del" | "forwarddelete" => "delete",
        "arrowup" => "up",
        "arrowdown" => "down",
        "arrowleft" => "left",
        "arrowright" => "right",
        "page_up" => "pageup",
        "page_down" => "pagedown",
        "equal" | "equals" => "=",
        "minus" => "-",
        "plus" => "+",
        "bracketleft" => "[",
        "bracketright" => "]",
        _ => return lower,
    }
    .to_owned()
}

fn parse_key_chord(action: &ComputerAction) -> Option<ParsedChord> {
    let pos_args = if action.action == "desktop.press" {
        string_args(&action.args)
    } else {
        Vec::new()
    };
    let raw_key = match opt_str(&action.args, "key") {
        Some(k) => {
            if !pos_args.is_empty() {
                return None;
            }
            k
        }
        None if action.action == "desktop.press" && !action.target.trim().is_empty() => {
            if !pos_args.is_empty() {
                return None;
            }
            action.target.trim()
        }
        None if action.action == "desktop.press" => {
            if pos_args.len() != 1 {
                return None;
            }
            pos_args[0].trim()
        }
        None => return None,
    };
    if raw_key.chars().any(char::is_whitespace) {
        return None;
    }
    let mut chord = ParsedChord::default();
    let mut record_mod = |raw: &str| -> bool {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cmd" | "command" | "meta" | "super" => chord.cmd = true,
            "ctrl" | "control" => chord.ctrl = true,
            "alt" | "option" => chord.alt = true,
            "shift" => chord.shift = true,
            _ => return false,
        }
        true
    };
    if let Some(items) = action.args.get("modifiers").and_then(Value::as_array) {
        for item in items {
            if !record_mod(item.as_str()?) {
                return None;
            }
        }
    }
    let key_part = if raw_key.len() > 1 && raw_key.contains('+') {
        let (prefix, last) = raw_key
            .strip_suffix("++")
            .map(|p| (p, "+"))
            .or_else(|| raw_key.rsplit_once('+'))?;
        if prefix
            .split('+')
            .any(|p| !p.trim().is_empty() && !record_mod(p))
        {
            return None;
        }
        last
    } else {
        raw_key
    };
    chord.key = normalize_key_token(key_part);
    (!chord.key.is_empty()).then_some(chord)
}

fn classify_verified_input(
    action: &ComputerAction,
    rt: Option<&ResolvedTarget>,
    hint: Option<&str>,
    missing: &'static str,
) -> ActionRiskTier {
    if hint.map(str::trim).is_none_or(str::is_empty) {
        return risky(missing);
    }
    classify_click_like_target(action, rt, hint, false)
}

fn classify_key_action(
    action: &ComputerAction,
    rt: Option<&ResolvedTarget>,
    hint: Option<&str>,
) -> ActionRiskTier {
    let kind = action_kind_arg(&action.args);
    let is_text_typing = matches!(kind.as_deref(), Some("type_text" | "type"))
        || (kind.is_none()
            && opt_str(&action.args, "key").is_none()
            && action.args.get("text").and_then(Value::as_str).is_some());
    if is_text_typing {
        return classify_verified_input(
            action,
            rt,
            hint,
            "Risky action: text entry target could not be verified",
        );
    }
    let Some(parsed) = parse_key_chord(action) else {
        return risky("Risky action: unrecognized keyboard input requires confirmation");
    };
    let chord = parsed.display();
    if chord == "enter" {
        return classify_verified_input(
            action,
            rt,
            hint,
            "Risky action: Return/Enter target could not be verified",
        );
    }
    for (list, suffix) in [
        (RISKY_QUIT_CHORDS, "closes or quits the app"),
        (RISKY_DELETE_CHORDS, "deletes content"),
        (RISKY_SUBMIT_CHORDS, "may submit or confirm"),
        (RISKY_EDIT_CHORDS, "modifies or pastes content"),
    ] {
        if list_has(list, &chord) {
            return risky(format!(
                "Risky action: keyboard shortcut '{chord}' {suffix}"
            ));
        }
    }
    if parsed.is_safe_navigation() {
        return ActionRiskTier::Safe;
    }
    risky(format!(
        "Risky action: keyboard input '{chord}' is not a safe navigation shortcut"
    ))
}

const SIDECAR_CLICK_ACTIONS: &str = "desktop.click desktop.double-click desktop.triple-click \
    desktop.right-click desktop.drag desktop.toggle desktop.check desktop.uncheck desktop.select";

/// Classifies a Computer Use action into [`ActionRiskTier::Safe`], [`ActionRiskTier::Risky`],
/// or [`ActionRiskTier::Forbidden`].
pub fn classify_computer_action(
    action: &ComputerAction,
    resolved_target: Option<&ResolvedTarget>,
    target_label_hint: Option<&str>,
) -> ActionRiskTier {
    if let Some(forbidden) = check_forbidden(action, resolved_target, target_label_hint) {
        return forbidden;
    }
    let name = action.action.as_str();
    if list_has(SAFE_ACTIONS, name) {
        return ActionRiskTier::Safe;
    }
    if list_has(SIDECAR_CLICK_ACTIONS, name) {
        return classify_click_like_target(action, resolved_target, target_label_hint, true);
    }
    const UNVERIFIED_TEXT: &str = "Risky action: text entry target could not be verified";
    const UNVERIFIED_AX: &str = "Risky action: accessibility element label could not be verified";
    match name {
        "desktop.launch" => ActionRiskTier::Safe,
        "desktop.type" | "desktop.set-value" => {
            classify_verified_input(action, resolved_target, target_label_hint, UNVERIFIED_TEXT)
        }
        "desktop.close-app" => risky("Risky action: closing an application requires confirmation"),
        "desktop.paste" => risky("Risky action: clipboard paste requires confirmation"),
        "desktop.clipboard-set" | "desktop.clipboard-clear" | "desktop.clipboard-get" => {
            risky("Risky action: clipboard access requires confirmation")
        }
        "desktop.clear" => risky("Risky action: clearing content requires confirmation"),
        "desktop.key" | "desktop.press" => {
            classify_key_action(action, resolved_target, target_label_hint)
        }
        "desktop.pointer" => match action_kind_arg(&action.args).as_deref() {
            Some("scroll" | "move" | "hover") => ActionRiskTier::Safe,
            Some(
                "click" | "double_click" | "double-click" | "right_click" | "right-click" | "drag",
            ) => classify_click_like_target(action, resolved_target, target_label_hint, false),
            _ => risky("Risky action: unrecognized pointer action requires confirmation"),
        },
        "desktop.ax-action" => match opt_str(&action.args, "action")
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("set_value" | "set-value") => {
                classify_verified_input(action, resolved_target, target_label_hint, UNVERIFIED_AX)
            }
            Some("focus" | "raise" | "scroll_to_visible" | "scroll-to-visible") => {
                ActionRiskTier::Safe
            }
            Some("press" | "confirm" | "show_menu" | "show-menu" | "increment" | "decrement") => {
                let tier =
                    classify_click_like_target(action, resolved_target, target_label_hint, false);
                if tier.is_risky() {
                    return tier;
                }
                let has_snap_ref = opt_str(&action.args, "snapshot_id").is_some()
                    && opt_str(&action.args, "element_id")
                        .or_else(|| opt_str(&action.args, "element_ref"))
                        .is_some();
                if has_snap_ref && target_label_hint.is_none() {
                    return risky(UNVERIFIED_AX);
                }
                ActionRiskTier::Safe
            }
            _ => risky("Risky action: unrecognized accessibility action requires confirmation"),
        },
        _ => risky(format!("Risky action: '{name}' requires confirmation")),
    }
}

#[cfg(test)]
#[path = "../tests/risk_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/risk_hardening_tests.rs"]
mod hardening_tests;
