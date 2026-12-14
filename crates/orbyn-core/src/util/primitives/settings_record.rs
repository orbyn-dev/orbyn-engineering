//! The `engineering.settings` record: which preferences sync, how each becomes one or
//! more fields, and the field-name hashing for elements.

use std::collections::BTreeSet;

use orbyn_contracts::KeybindingRule;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const ZONE: &str = "engineering.settings";

/// The 11 allowlisted catalog keys. Keybindings are one more group of fields. A key that
/// can raise cost or widen what an agent may do is not here, by the rule in
/// docs/account.md (What never syncs): the engine, model and effort defaults, the model
/// options, the thread environment mode and the settings that switch model calls on
/// among them.
pub const SYNCED_KEYS: [&str; 11] = [
    "default_theme",
    "response_streaming_mode",
    "preview_appearance",
    "preview_zoom",
    "open_web_links_in_app",
    "quit_confirmation",
    "favorite_models",
    "hidden_models",
    "model_order",
    "branch_name_prefix",
    "branch_name_instructions",
];

/// Keys with set semantics: one field per element, removal is a tombstone.
pub const SET_KEYS: [&str; 2] = ["favorite_models", "hidden_models"];

/// The field-name prefix of keybinding rules.
pub const KEYBINDINGS: &str = "keybindings";

pub const MAX_FIELD_NAME: usize = 64;
pub const MAX_VALUE_BYTES: usize = 8 * 1024;
pub const MAX_RECORD_BYTES: usize = 64 * 1024;
pub const MAX_LIST: usize = 500;
/// A removal marker of a set element older than this is dropped when the record is
/// uploaded. A device offline for longer than this can bring a removed element back.
pub const TOMBSTONE_HORIZON_MS: i64 = 90 * 24 * 60 * 60 * 1000;

/// A field ready to stage, or one over a limit that stays local.
#[derive(Clone, Debug, PartialEq)]
pub enum Staged {
    Field { name: String, value: Value },
    Skipped { name: String },
}

pub fn is_synced_key(key: &str) -> bool {
    SYNCED_KEYS.contains(&key)
}

pub fn is_set_key(key: &str) -> bool {
    SET_KEYS.contains(&key)
}

/// A field name is at most 64 characters from `a-z 0-9 _ . :`.
pub fn valid_field_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FIELD_NAME
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b':')
        })
}

/// The first 16 characters of the lowercase base32 of the SHA-256 of an identity, so
/// any model id or key chord fits the field alphabet.
pub(crate) fn hash16(identity: &str) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let digest = Sha256::digest(identity.as_bytes());
    let mut out = String::with_capacity(16);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in digest.iter() {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 && out.len() < 16 {
            bits -= 5;
            out.push(char::from(ALPHABET[((buffer >> bits) & 31) as usize]));
        }
        if out.len() == 16 {
            break;
        }
    }
    out
}

/// The field of one element of a set key.
pub fn element_name(key: &str, id: &str) -> String {
    format!("{key}:{}", hash16(id))
}

/// A key chord as compared: trimmed, lowercase, no spaces around `+`.
pub fn normalize_key(key: &str) -> String {
    key.split('+')
        .map(|part| part.trim().to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("+")
}

/// The field of one keybinding rule: one per key and `when`. The key is normalised
/// first, so `Mod+Y` and `mod+y` are one field.
pub fn keybinding_name(key: &str, when: Option<&str>) -> String {
    format!(
        "{KEYBINDINGS}:{}",
        hash16(&format!(
            "{}\u{1f}{}",
            normalize_key(key),
            when.unwrap_or_default()
        ))
    )
}

/// The set key a field name belongs to, if it is an element field.
pub fn set_key_of(name: &str) -> Option<&'static str> {
    SET_KEYS.into_iter().find(|key| {
        name.strip_prefix(*key)
            .is_some_and(|rest| rest.starts_with(':'))
    })
}

pub fn is_keybinding_name(name: &str) -> bool {
    name.strip_prefix(KEYBINDINGS)
        .is_some_and(|rest| rest.starts_with(':'))
}

fn fits(name: String, value: Value) -> Staged {
    if valid_field_name(&name) && value.to_string().len() <= MAX_VALUE_BYTES {
        Staged::Field { name, value }
    } else {
        Staged::Skipped { name }
    }
}

fn strings(value: Option<&Value>) -> BTreeSet<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// The fields one person-level preference change stages. `old` and `new` are the
/// stored values; `new` is `None` when the value went back to its default. A key
/// outside the allowlist stages nothing, so the four that must never sync cannot.
pub fn stage_preference(key: &str, old: Option<&Value>, new: Option<&Value>) -> Vec<Staged> {
    if !is_synced_key(key) {
        return Vec::new();
    }
    if is_set_key(key) {
        let after = strings(new);
        if after.len() > MAX_LIST {
            return vec![Staged::Skipped {
                name: key.to_owned(),
            }];
        }
        let before = strings(old);
        let added = after
            .difference(&before)
            .map(|id| (id, json!({ "id": id })));
        let removed = before
            .difference(&after)
            .map(|id| (id, json!({ "id": id, "removed": true })));
        return added
            .chain(removed)
            .map(|(id, value)| fits(element_name(key, id), value))
            .collect();
    }
    if old == new {
        return Vec::new();
    }
    if new
        .and_then(Value::as_array)
        .is_some_and(|list| list.len() > MAX_LIST)
    {
        return vec![Staged::Skipped {
            name: key.to_owned(),
        }];
    }
    vec![fits(key.to_owned(), new.cloned().unwrap_or(Value::Null))]
}

/// The field one keybinding rule stages.
pub fn stage_keybinding(rule: &KeybindingRule) -> Staged {
    let value = json!({
        "key": rule.key,
        "command": rule.command,
        "when": rule.when,
        "remove": rule.remove,
    });
    fits(keybinding_name(&rule.key, rule.when.as_deref()), value)
}

/// The rule a keybinding field holds, if its name is the hash of its own identity.
pub fn keybinding_of(name: &str, value: &Value) -> Option<KeybindingRule> {
    let rule = KeybindingRule {
        key: value.get("key")?.as_str()?.to_owned(),
        command: value.get("command")?.as_str()?.to_owned(),
        when: match value.get("when") {
            None | Some(Value::Null) => None,
            Some(when) => Some(when.as_str()?.to_owned()),
        },
        remove: value
            .get("remove")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    (keybinding_name(&rule.key, rule.when.as_deref()) == name).then_some(rule)
}

/// The element a set field holds and whether it was removed, if the name is the hash
/// of the element's own id.
pub fn element_of(name: &str, value: &Value) -> Option<(&'static str, String, bool)> {
    let key = set_key_of(name)?;
    let id = value.get("id")?.as_str()?;
    let removed = value
        .get("removed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    (!id.is_empty() && id.len() <= 256 && element_name(key, id) == name)
        .then(|| (key, id.to_owned(), removed))
}

/// The size a record uploads as: every name and value.
pub fn record_bytes(record: &super::account_merge::Record) -> usize {
    record
        .iter()
        .map(|(name, field)| name.len() + field.value.to_string().len())
        .sum()
}
