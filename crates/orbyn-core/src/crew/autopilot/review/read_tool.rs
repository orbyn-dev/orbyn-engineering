use std::path::Path;

use orbyn_contracts::ActionKind;
use serde_json::Value;

use crate::crew::autopilot::{hard, shell};
use crate::governance::approvals::ActionAsk;

pub(super) struct ReadTool {
    paths: Vec<String>,
    patterns: Vec<String>,
    requires_path: bool,
    unsafe_input: bool,
}

impl ReadTool {
    /// All paths and patterns passed into `hard::context` so `N1..N10` see every target.
    pub(super) fn hard_paths(&self) -> Vec<String> {
        let mut out = self.paths.clone();
        for item in &self.patterns {
            if !out.iter().any(|seen| seen == item) {
                out.push(item.clone());
            }
        }
        out
    }
}

fn push_unique(list: &mut Vec<String>, raw: &str) {
    let trimmed = raw.trim();
    if !trimmed.is_empty() && !list.iter().any(|seen| seen == trimmed) {
        list.push(trimmed.to_owned());
    }
}

fn extract_string_or_array(value: &Value, dest: &mut Vec<String>, unsafe_input: &mut bool) {
    match value {
        Value::Null => {}
        Value::String(s) => push_unique(dest, s),
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(s) => push_unique(dest, s),
                    _ => *unsafe_input = true,
                }
            }
        }
        _ => *unsafe_input = true,
    }
}

pub(super) fn is_safe_read_only_tool(
    read_tool: Option<&ReadTool>,
    lease_base: &Path,
    worktree: &Path,
) -> bool {
    read_tool.is_some_and(|info| {
        !info.unsafe_input
            && (!info.requires_path || !info.paths.is_empty())
            && info
                .paths
                .iter()
                .all(|path| is_inside_worktree(path, lease_base, worktree))
            && info
                .patterns
                .iter()
                .all(|pat| is_pattern_safe(pat, lease_base, worktree))
    })
}

pub(super) fn is_sem_read_tool(tool: &str) -> bool {
    matches!(
        tool,
        "sem_find"
            | "sem_diff"
            | "sem_impact"
            | "sem_certify"
            | "mcp__orbyn_engineering__sem_find"
            | "mcp__orbyn_engineering__sem_diff"
            | "mcp__orbyn_engineering__sem_impact"
            | "mcp__orbyn_engineering__sem_certify"
    )
}

pub(super) fn read_only_tool_paths(ask: &ActionAsk) -> Option<ReadTool> {
    if ask.kind != ActionKind::Tool || ask.target.starts_with("orbyn_") {
        return None;
    }
    let is_acp = ask.detail.get("toolCall").is_some();
    let requires_path = if is_acp {
        // ACP permission_action shape: must be toolCall.kind == "read" with no spoofed detail.tool.
        if ask.detail.pointer("/toolCall/kind").and_then(Value::as_str) != Some("read")
            || ask.detail.get("tool").is_some()
        {
            return None;
        }
        !is_sem_read_tool(ask.target.trim())
    } else if ask.detail.get("input").is_some() || ask.detail.get("tool").is_some() {
        // Native classify_tool shape: { "tool": <name>, "input": { ... } } with target == tool.
        if !ask.detail.get("input").is_some_and(Value::is_object) {
            return None;
        }
        let tool = ask.detail.get("tool").and_then(Value::as_str)?;
        if tool != ask.target {
            return None;
        }
        match tool {
            "Read" | "read" => true,
            "Glob" | "glob" | "Grep" | "grep" | "LS" | "ls" | "list" => false,
            _ if is_sem_read_tool(tool) => false,
            _ => return None,
        }
    } else if is_sem_read_tool(ask.target.trim()) {
        false
    } else {
        return None;
    };

    let mut paths = Vec::new();
    let mut patterns = Vec::new();
    let mut unsafe_input = false;

    for path in &ask.paths {
        push_unique(&mut paths, path);
    }
    for location in ask
        .detail
        .pointer("/toolCall/locations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(path) = location.get("path") {
            match path {
                Value::String(s) => push_unique(&mut paths, s),
                Value::Null => {}
                _ => unsafe_input = true,
            }
        }
    }

    const PATH_KEYS: [&str; 12] = [
        "path",
        "file",
        "file_path",
        "filePath",
        "dir",
        "directory",
        "cwd",
        "root",
        "folder",
        "paths",
        "target",
        "base",
    ];
    const PATTERN_KEYS: [&str; 3] = ["pattern", "glob", "include"];

    for pointer in ["/toolCall/rawInput", "/input"] {
        if let Some(obj) = ask.detail.pointer(pointer).and_then(Value::as_object) {
            for key in PATH_KEYS {
                if let Some(val) = obj.get(key) {
                    extract_string_or_array(val, &mut paths, &mut unsafe_input);
                }
            }
            for key in PATTERN_KEYS {
                if let Some(val) = obj.get(key) {
                    extract_string_or_array(val, &mut patterns, &mut unsafe_input);
                }
            }
        }
    }
    if !is_acp
        && ask.detail.get("input").is_none()
        && let Some(obj) = ask.detail.as_object()
    {
        for key in PATH_KEYS {
            if let Some(val) = obj.get(key) {
                extract_string_or_array(val, &mut paths, &mut unsafe_input);
            }
        }
    }

    let target = ask.target.trim();
    if shell::is_path_like(target) || target.contains('/') || target.contains('\\') {
        push_unique(&mut paths, target);
    } else if is_acp
        && !target.is_empty()
        && !target.eq_ignore_ascii_case("read")
        && !is_sem_read_tool(target)
        && !target.contains(char::is_whitespace)
    {
        // Bare relative filename in ACP title cannot smuggle a relative symlink out of worktree or into N2.
        push_unique(&mut paths, target);
    }

    Some(ReadTool {
        paths,
        patterns,
        requires_path,
        unsafe_input,
    })
}

fn is_pattern_safe(pat: &str, lease_base: &Path, worktree: &Path) -> bool {
    let pat = pat.trim();
    if pat.is_empty() {
        return true;
    }
    let has_bad_start = |part: &str| {
        let part = part.trim();
        let bytes = part.as_bytes();
        let windows_drive =
            bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':');
        part.starts_with(['/', '~', '\\', '$', '%']) || windows_drive
    };
    if has_bad_start(pat) || pat.split(['/', '\\', ',', '{', '}']).any(|seg| seg == "..") {
        return false;
    }
    if pat.split([',', '{', '}']).any(has_bad_start) {
        return false;
    }
    if pat.contains(['/', '\\']) {
        let prefix: Vec<&str> = pat
            .split(['/', '\\'])
            .take_while(|seg| !seg.contains(['*', '?', '[', '{']))
            .collect();
        if !prefix.is_empty() {
            let joined = prefix.join("/");
            return is_inside_worktree(&joined, lease_base, worktree);
        }
    }
    true
}

fn is_inside_worktree(word: &str, lease_base: &Path, worktree: &Path) -> bool {
    let word = word.trim();
    if word.is_empty() || matches!(word, "/dev/null" | "NUL" | "nul") {
        return false;
    }
    if shell::outside_from(word, Some(lease_base), worktree) {
        return false;
    }
    let Ok(canon_worktree) = crate::util::canonicalize(worktree) else {
        return false;
    };
    hard::resolve_real_path(word, lease_base)
        .is_some_and(|resolved| resolved.starts_with(&canon_worktree))
}
