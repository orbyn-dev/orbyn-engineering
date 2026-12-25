//! Keybindings: built-in defaults, then the person's file over them. The file is
//! read leniently, with `//` comments and trailing commas allowed, and one bad entry
//! is reported without losing the others. New defaults reach a person with an
//! existing file, because the file holds only their changes.

use std::path::{Path, PathBuf};

use orbyn_contracts::{KeybindingConflict, KeybindingRule, KeybindingViewRule, KeybindingsView};
use serde_json::Value;

use crate::app::Core;
use crate::error::{CoreError, Result};

const MAX_RULES: usize = 256;
const MAX_FIELD: usize = 256;

/// `(key, command, when)`.
pub(crate) const DEFAULTS: &[(&str, &str, &str)] = &[
    ("mod+b", "sidebar.toggle", ""),
    ("f6", "workspace.focusNext", ""),
    ("shift+f6", "workspace.focusPrevious", ""),
    ("mod+[", "navigation.back", "!terminalFocus"),
    ("mod+]", "navigation.forward", "!terminalFocus"),
    ("mod+j", "terminal.toggle", ""),
    ("mod+alt+b", "rightPanel.toggle", ""),
    ("mod+shift+b", "threadPanel.toggle", "!terminalFocus"),
    (
        "mod+t",
        "rightPanel.new",
        "rightPanelOpen && !terminalFocus",
    ),
    // Maximise is the shift variant of the panel toggle, as appearance.cycle is of theme.select.
    (
        "mod+alt+shift+b",
        "rightPanel.maximize",
        "rightPanelOpen && !terminalFocus",
    ),
    ("mod+d", "terminal.split", "terminalFocus"),
    ("mod+shift+d", "terminal.splitVertical", "terminalFocus"),
    ("mod+n", "terminal.new", "terminalFocus"),
    ("mod+w", "terminal.close", "terminalFocus"),
    ("mod+w", "rightPanel.close", "!terminalFocus"),
    ("mod+shift+t", "view.reopenClosed", ""),
    (
        "mod+shift+d",
        "diff.toggle",
        "!terminalFocus && !dialogOpen",
    ),
    ("mod+shift+j", "preview.toggle", ""),
    ("mod+r", "preview.refresh", "previewFocus"),
    ("mod+l", "preview.focusUrl", "previewFocus"),
    ("mod+=", "preview.zoomIn", "previewFocus"),
    ("mod+-", "preview.zoomOut", "previewFocus"),
    ("mod+0", "preview.resetZoom", "previewFocus"),
    ("mod+k", "commandPalette.toggle", "!terminalFocus"),
    ("mod+p", "filePicker.toggle", "!terminalFocus"),
    ("mod+shift+f", "projectSearch.toggle", "!terminalFocus"),
    ("mod+u", "usage.open", "!terminalFocus"),
    ("mod+s", "composer.stash", "!terminalFocus"),
    ("mod+d", "composer.dictate", "!terminalFocus"),
    (
        "mod+shift+enter",
        "thread.steerQueuedMessage",
        "!terminalFocus",
    ),
    ("alt+arrowup", "thread.editQueuedMessage", "composerFocus"),
    (
        "mod+enter",
        "composer.sendAlternate",
        "composerFocus && turnRunning",
    ),
    (
        "mod+enter",
        "composer.sendBackground",
        "composerFocus && draftRoute",
    ),
    (
        "mod+alt+enter",
        "composer.sendBackground",
        "composerFocus && draftRoute",
    ),
    (
        "mod+alt+enter",
        "composer.sendAndNewThread",
        "composerFocus && !draftRoute",
    ),
    ("mod+n", "chat.new", "!terminalFocus"),
    ("mod+shift+n", "chat.newLocal", "!terminalFocus"),
    ("mod+alt+n", "chat.newWithoutProject", "!terminalFocus"),
    ("mod+f", "chat.find", "!terminalFocus && !previewFocus"),
    ("mod+shift+m", "modelPicker.toggle", "!terminalFocus"),
    ("mod+shift+e", "composer.effort", "!terminalFocus"),
    ("mod+shift+a", "composer.mode", "!terminalFocus"),
    ("mod+shift+g", "composer.branch", "!terminalFocus"),
    ("mod+shift+x", "composer.workspace", "!terminalFocus"),
    ("mod+shift+l", "composer.previousWorktree", "!terminalFocus"),
    ("mod+alt+a", "theme.select", "!terminalFocus"),
    ("mod+alt+shift+a", "appearance.cycle", "!terminalFocus"),
    ("mod+alt+shift+t", "themeEditor.toggle", ""),
    ("mod+shift+k", "pullRequest.copyNumber", "!terminalFocus"),
    ("mod+o", "editor.openFavorite", ""),
    ("mod+shift+[", "thread.previous", ""),
    ("mod+shift+]", "thread.next", ""),
    ("mod+1", "thread.jump.1", "!terminalFocus"),
    ("mod+2", "thread.jump.2", "!terminalFocus"),
    ("mod+3", "thread.jump.3", "!terminalFocus"),
    ("mod+4", "thread.jump.4", "!terminalFocus"),
    ("mod+5", "thread.jump.5", "!terminalFocus"),
    ("mod+6", "thread.jump.6", "!terminalFocus"),
    ("mod+7", "thread.jump.7", "!terminalFocus"),
    ("mod+8", "thread.jump.8", "!terminalFocus"),
    ("mod+9", "thread.jump.9", "!terminalFocus"),
    ("mod+shift+c", "thread.copyReference", "!terminalFocus"),
    ("mod+shift+s", "thread.settle", "!terminalFocus"),
    ("mod+shift+p", "thread.pin", "!terminalFocus"),
    ("mod+z", "thread.undo", "!terminalFocus && !editableFocus"),
    ("c", "usage.cost", "usagePageOpen"),
    ("t", "usage.tokens", "usagePageOpen"),
    ("l", "usage.limits", "usagePageOpen"),
    ("mod+shift+1", "usage.period.day", "usagePageOpen"),
    ("mod+shift+2", "usage.period.week", "usagePageOpen"),
    ("mod+shift+3", "usage.period.month", "usagePageOpen"),
    ("mod+shift+4", "usage.period.quarter", "usagePageOpen"),
    ("mod+alt+e", "ide.toggleMode", ""),
    ("mod+alt+f", "focus.toggle", "!previewFocus"),
];

fn defaults() -> Vec<KeybindingRule> {
    DEFAULTS
        .iter()
        .map(|(key, command, when)| KeybindingRule {
            key: (*key).to_owned(),
            command: (*command).to_owned(),
            when: (!when.is_empty()).then(|| (*when).to_owned()),
            remove: false,
        })
        .collect()
}

/// Removes `//` comments and trailing commas, leaving strings alone.
fn relax(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                out.extend(chars.next());
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ']' | '}' => {
                let kept = out.trim_end().len();
                if out[..kept].ends_with(',') {
                    out.truncate(kept - 1);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

fn valid(rule: &KeybindingRule) -> bool {
    !rule.key.trim().is_empty()
        && !rule.command.trim().is_empty()
        && rule.key.len() <= MAX_FIELD
        && rule.command.len() <= MAX_FIELD
        && rule
            .when
            .as_ref()
            .is_none_or(|when| when.len() <= MAX_FIELD)
}

/// The rules a file holds, and what was wrong with the rest of it.
fn parse(text: &str) -> (Vec<KeybindingRule>, Vec<String>) {
    let items = match serde_json::from_str::<Value>(&relax(text)) {
        Ok(Value::Array(items)) => items,
        Ok(_) => {
            return (
                Vec::new(),
                vec!["The file must hold a list of rules.".into()],
            );
        }
        Err(error) => return (Vec::new(), vec![format!("The file is not valid: {error}")]),
    };
    let mut rules = Vec::new();
    let mut issues = Vec::new();
    for (index, item) in items.into_iter().take(MAX_RULES).enumerate() {
        match serde_json::from_value::<KeybindingRule>(item) {
            Ok(rule) if valid(&rule) => rules.push(rule),
            _ => issues.push(format!("Rule {} was skipped.", index + 1)),
        }
    }
    (rules, issues)
}

/// The file's rules over the defaults, each marked with whether it is the person's own.
/// A later rule for one key and context wins, and `remove` takes a rule out.
fn merged(own: &[KeybindingRule]) -> Vec<(KeybindingRule, bool)> {
    let mut rules: Vec<(KeybindingRule, bool)> =
        defaults().into_iter().map(|rule| (rule, false)).collect();
    for rule in own {
        let rule_key = crate::account::settings_record::normalize_key(&rule.key);
        let same_key = |known: &KeybindingRule| {
            crate::account::settings_record::normalize_key(&known.key) == rule_key
        };
        if rule.remove {
            rules.retain(|(known, _)| {
                !(same_key(known) && known.command == rule.command && known.when == rule.when)
            });
            continue;
        }
        rules.retain(|(known, _)| !(known.command == rule.command && known.when == rule.when));
        rules.retain(|(known, _)| !(same_key(known) && known.when == rule.when));
        rules.push((rule.clone(), true));
    }
    rules
}

/// True when the rule is a built-in one: the same key (however spelled), command and context.
fn is_built_in(rule: &KeybindingRule) -> bool {
    let key = crate::account::settings_record::normalize_key(&rule.key);
    let when = rule.when.as_deref().filter(|when| !when.trim().is_empty());
    DEFAULTS.iter().any(|(known_key, command, known_when)| {
        *command == rule.command
            && crate::account::settings_record::normalize_key(known_key) == key
            && (!known_when.trim().is_empty()).then_some(*known_when) == when
    })
}

/// The built-in keys of a command in a context, in table order.
fn default_keys(command: &str, when: Option<&str>) -> Vec<String> {
    let when = when.filter(|when| !when.trim().is_empty());
    DEFAULTS
        .iter()
        .filter(|(_, known_command, known_when)| {
            *known_command == command
                && (!known_when.trim().is_empty()).then_some(*known_when) == when
        })
        .map(|(key, _, _)| (*key).to_owned())
        .collect()
}

/// Report exact-context collisions and unconditional bindings that overlap a context.
/// Distinct nonempty contexts are left separate because they may be disjoint.
fn conflicts(rules: &[KeybindingRule]) -> Vec<KeybindingConflict> {
    let mut found: Vec<KeybindingConflict> = Vec::new();
    for rule in rules {
        let key = crate::account::settings_record::normalize_key(&rule.key);
        let when = rule.when.as_ref().filter(|when| !when.trim().is_empty());
        match found
            .iter_mut()
            .find(|known| known.key == key && known.when.as_ref() == when)
        {
            Some(known) => known.commands.push(rule.command.clone()),
            None => found.push(KeybindingConflict {
                key,
                when: when.cloned(),
                commands: vec![rule.command.clone()],
            }),
        }
    }
    for conflict in &mut found {
        if conflict
            .when
            .as_deref()
            .is_some_and(|when| !when.trim().is_empty())
        {
            let mut unconditional: Vec<String> = rules
                .iter()
                .filter(|rule| {
                    crate::account::settings_record::normalize_key(&rule.key) == conflict.key
                        && rule
                            .when
                            .as_deref()
                            .is_none_or(|when| when.trim().is_empty())
                })
                .map(|rule| rule.command.clone())
                .collect();
            unconditional.append(&mut conflict.commands);
            conflict.commands = unconditional;
        }
    }
    for conflict in &mut found {
        let mut seen = std::collections::HashSet::new();
        conflict
            .commands
            .retain(|command| seen.insert(command.clone()));
    }
    found.retain(|conflict| conflict.commands.len() > 1);
    found
}

fn read(path: &Path) -> (Vec<KeybindingRule>, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (Vec::new(), Vec::new()),
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "could not read keybindings file");
            (
                Vec::new(),
                vec![format!("Could not read keybindings file: {error}")],
            )
        }
    }
}

impl Core {
    fn keybindings_path(&self) -> PathBuf {
        self.config.data_dir.join("keybindings.json")
    }

    pub fn keybindings(&self) -> KeybindingsView {
        let path = self.keybindings_path();
        let (own, issues) = read(&path);
        let rules = merged(&own);
        let plain: Vec<KeybindingRule> = rules.iter().map(|(rule, _)| rule).cloned().collect();
        KeybindingsView {
            path: path.to_string_lossy().into_owned(),
            conflicts: conflicts(&plain),
            rules: rules
                .into_iter()
                .map(|(rule, custom)| {
                    let default_keys = default_keys(&rule.command, rule.when.as_deref());
                    KeybindingViewRule {
                        key: rule.key,
                        command: rule.command,
                        when: rule.when,
                        remove: false,
                        custom: Some(custom),
                        default_keys: Some(default_keys),
                    }
                })
                .collect(),
            issues,
        }
    }

    /// Adds or changes a rule in the file, by rename so a crash cannot truncate it.
    /// A file that does not parse is left for the person to fix.
    pub fn save_keybinding(&self, rule: &KeybindingRule) -> Result<KeybindingsView> {
        let _writer = self
            .keybinding_writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !valid(rule) {
            return Err(CoreError::Invalid(
                "A rule needs a key and a command.".into(),
            ));
        }
        let path = self.keybindings_path();
        let (mut own, issues) = read(&path);
        if !issues.is_empty() {
            return Err(CoreError::Invalid(
                "Fix the keybindings file before changing it here.".into(),
            ));
        }
        // What this rule displaces leaves a removal marker for the account's record, or
        // another device would keep the old rule beside the new one.
        let key = crate::account::settings_record::normalize_key(&rule.key);
        let same_key = |known: &KeybindingRule| {
            crate::account::settings_record::normalize_key(&known.key) == key
        };
        let replaces_existing = |known: &KeybindingRule| {
            (known.command == rule.command
                && known.when == rule.when
                && !(rule.remove && known.remove))
                || (same_key(known) && known.command == rule.command)
        };
        let displaced: Vec<KeybindingRule> = own
            .iter()
            .filter(|known| replaces_existing(known))
            .filter(|known| !(same_key(known) && known.when == rule.when))
            .map(|known| KeybindingRule {
                remove: true,
                ..known.clone()
            })
            .collect();
        own.retain(|known| !replaces_existing(known));
        own.push(rule.clone());
        write_rules(&path, &own)?;
        // Queued for sync when the account is on; the file is already saved, so a
        // failure here never fails the person's edit.
        let staged: Vec<_> = displaced
            .iter()
            .chain(std::iter::once(rule))
            .map(crate::account::settings_record::stage_keybinding)
            .collect();
        if let Err(error) = self
            .store
            .account_stage(crate::account::settings_record::ZONE, &staged)
        {
            tracing::warn!(%error, "could not queue a keybinding for sync");
        }
        Ok(self.keybindings())
    }

    /// Drops the person's own rules for a command and context, so the built-in binding
    /// shows again. A hidden default stays hidden.
    pub fn reset_keybinding(&self, command: &str, when: Option<&str>) -> Result<KeybindingsView> {
        let _writer = self
            .keybinding_writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if command.trim().is_empty() || command.len() > MAX_FIELD {
            return Err(CoreError::Invalid("A reset needs a command.".into()));
        }
        let path = self.keybindings_path();
        let (mut own, issues) = read(&path);
        if !issues.is_empty() {
            return Err(CoreError::Invalid(
                "Fix the keybindings file before changing it here.".into(),
            ));
        }
        let when = when.filter(|when| !when.trim().is_empty());
        let same = |rule: &KeybindingRule| {
            !rule.remove
                && rule.command == command
                && rule.when.as_deref().filter(|when| !when.trim().is_empty()) == when
        };
        let dropped: Vec<KeybindingRule> = own
            .iter()
            .filter(|rule| same(rule))
            .map(|rule| KeybindingRule {
                remove: true,
                ..rule.clone()
            })
            .collect();
        if dropped.is_empty() {
            return Ok(self.keybindings());
        }
        own.retain(|rule| !same(rule));
        write_rules(&path, &own)?;
        // Queued for sync when the account is on; the file is already saved, so a
        // failure here never fails the person's reset.
        // A dropped rule that is the same chord as a built-in one stages nothing: its removal marker would hide that
        // built-in binding on every other device, and the rule there already reads as the default.
        let staged: Vec<_> = dropped
            .iter()
            .filter(|rule| !is_built_in(rule))
            .map(crate::account::settings_record::stage_keybinding)
            .collect();
        if let Err(error) = self
            .store
            .account_stage(crate::account::settings_record::ZONE, &staged)
        {
            tracing::warn!(%error, "could not queue a keybinding for sync");
        }
        Ok(self.keybindings())
    }
}

/// Saves the file by rename, so a crash cannot truncate it.
/// Uses a unique sibling temp file and removes it on any write, sync, or rename error.
pub(crate) fn write_rules(path: &Path, rules: &[KeybindingRule]) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(rules)?;
    crate::project::files::atomic_write(path, ".orbyn-keybindings-", &bytes, false)?;
    Ok(())
}

/// The rules the person's own file holds, for the account to queue on first sync.
pub(crate) fn own_rules(path: &Path) -> Vec<KeybindingRule> {
    read(path).0
}

/// Writes rules that arrived from another device, and queues nothing. A rule replaces
/// the one with the same key and context, and one already in the file is left alone, so
/// applying the same record twice changes nothing. A file that does not parse is left
/// for the person to fix. Returns whether the file changed.
pub(crate) fn write_synced_rules(
    path: &Path,
    writer: &std::sync::Mutex<()>,
    rules: &[KeybindingRule],
) -> Result<bool> {
    let _writer = writer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut own, issues) = read(path);
    if !issues.is_empty() {
        return Err(CoreError::Invalid(
            "Fix the keybindings file before changing it here.".into(),
        ));
    }
    let mut changed = false;
    // The same chord however it is spelled: `Mod+Y` and `mod+y` are one rule.
    let same_chord = |a: &KeybindingRule, b: &KeybindingRule| {
        crate::account::settings_record::normalize_key(&a.key)
            == crate::account::settings_record::normalize_key(&b.key)
            && a.when == b.when
    };
    for rule in rules.iter().filter(|rule| valid(rule)) {
        if own.iter().any(|known| {
            same_chord(known, rule) && known.command == rule.command && known.remove == rule.remove
        }) {
            continue;
        }
        own.retain(|known| !same_chord(known, rule));
        own.push(rule.clone());
        changed = true;
    }
    if changed {
        write_rules(path, &own)?;
    }
    Ok(changed)
}

#[cfg(test)]
#[path = "keybindings_tests.rs"]
mod tests;
