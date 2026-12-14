//! Workspace-confined file reference parsing for markdown links, inline code, and `@mentions`.

use std::path::{Component, Path, PathBuf};
use url::Url;

/// Source syntax kind of a detected [`FileReference`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileRefKind {
    MarkdownLink,
    InlineCode,
    Mention,
}

/// Clickable file reference extracted from agent or user text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReference {
    pub raw: String,
    pub path: String,
    pub line: Option<u32>,
    pub col: Option<u32>,
    pub start: usize,
    pub end: usize,
    pub kind: FileRefKind,
}

const KNOWN_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "md", "mdx", "toml", "json", "yaml",
    "yml", "txt", "sh", "zsh", "bash", "sql", "css", "scss", "html", "htm", "lock", "c", "h", "cc",
    "cpp", "hpp", "java", "kt", "kts", "swift", "rb", "php", "svelte", "vue", "ron", "csv", "xml",
    "svg", "png", "jpg", "jpeg", "webp", "gif", "pdf", "env", "conf", "ini", "cfg", "proto",
    "graphql", "gql", "tf", "hcl", "nix", "lua", "zig", "ex", "exs",
];

const KNOWN_FILENAMES: &[&str] = &[
    "Makefile",
    "Dockerfile",
    "Containerfile",
    "Jenkinsfile",
    "Procfile",
    "Gemfile",
    "Rakefile",
    "LICENSE",
    "README",
    "CHANGELOG",
    ".gitignore",
    ".gitattributes",
    ".dockerignore",
];

/// Resolves and workspace-confines a raw file target (e.g. `src/main.rs#L42C3`,
/// `src/lib.rs:10:2`, or `file:///workspace/app/src/lib.rs:10:2`).
pub fn resolve_file_target(
    raw: &str,
    workspace_root: Option<&str>,
) -> Option<(String, Option<u32>, Option<u32>)> {
    resolve_with_mode(raw, workspace_root, true)
}

/// Extracts non-overlapping, workspace-confined [`FileReference`] spans from `text`.
pub fn parse_file_references(text: &str, workspace_root: Option<&str>) -> Vec<FileReference> {
    let mut refs = Vec::new();
    let mut occupied = Vec::new();
    scan_markdown_links(text, workspace_root, &mut refs, &mut occupied);
    scan_inline_code(text, workspace_root, &mut refs, &mut occupied);
    scan_mentions(text, workspace_root, &mut refs, &mut occupied);
    refs.sort_by_key(|r| r.start);
    refs
}

fn resolve_with_mode(
    raw: &str,
    workspace_root: Option<&str>,
    is_explicit_link: bool,
) -> Option<(String, Option<u32>, Option<u32>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let (without_frag, frag_line, frag_col) = split_fragment(trimmed);
    let (path_part, colon_line, colon_col) = split_colon_line_col(without_frag);
    let (line, col) = (frag_line.or(colon_line), frag_col.or(colon_col));
    if path_part.is_empty() {
        return None;
    }
    if path_part.starts_with("file://") {
        return Some((resolve_file_url(path_part, workspace_root)?, line, col));
    }
    if has_url_scheme(path_part) {
        return None;
    }
    if path_part.starts_with('/') || is_windows_drive_prefix(path_part) {
        return Some((
            confine_raw_absolute_path(path_part, workspace_root)?,
            line,
            col,
        ));
    }
    let mut normalized = path_part;
    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest;
    }
    let disallowed = normalized
        .chars()
        .any(|c| c.is_whitespace() || "()[]{}<>;,'\"*?|=\\@".contains(c));
    if normalized.is_empty()
        || normalized.starts_with('-')
        || normalized.ends_with('/')
        || disallowed
        || has_parent_traversal(normalized)
        || is_version_or_ip(normalized)
        || (!is_explicit_link && !looks_like_file_path(normalized))
    {
        return None;
    }
    Some((normalized.to_owned(), line, col))
}

fn split_fragment(s: &str) -> (&str, Option<u32>, Option<u32>) {
    let Some((base, frag)) = s.split_once('#') else {
        return (s, None, None);
    };
    let frag = frag.trim();
    let Some(rest) = frag.strip_prefix('L').or_else(|| frag.strip_prefix('l')) else {
        return (base, None, None);
    };
    let head = rest.split('-').next().unwrap_or(rest);
    if let Some((l_str, c_str)) = head.split_once(['C', 'c']) {
        return (base, l_str.parse().ok(), c_str.parse().ok());
    }
    (base, head.parse().ok(), None)
}

fn split_colon_line_col(s: &str) -> (&str, Option<u32>, Option<u32>) {
    let search_start = s.find("://").map_or(0, |idx| idx + 3);
    let tail = &s[search_start..];
    let mut parts = tail.rsplitn(3, ':');
    if let (Some(col_s), Some(line_s), Some(prefix)) = (parts.next(), parts.next(), parts.next())
        && !prefix.is_empty()
        && is_digits(col_s)
        && is_digits(line_s)
        && let (Ok(line), Ok(col)) = (line_s.parse::<u32>(), col_s.parse::<u32>())
    {
        return (&s[..search_start + prefix.len()], Some(line), Some(col));
    }
    if let Some((prefix, line_s)) = tail.rsplit_once(':')
        && !prefix.is_empty()
        && is_digits(line_s)
        && let Ok(line) = line_s.parse::<u32>()
    {
        return (&s[..search_start + prefix.len()], Some(line), None);
    }
    (s, None, None)
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_windows_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
}

fn has_url_scheme(s: &str) -> bool {
    if is_windows_drive_prefix(s) {
        return false;
    }
    let Some((scheme, _)) = s.split_once(':') else {
        return false;
    };
    !scheme.is_empty()
        && !scheme.contains('/')
        && !scheme.contains('.')
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn resolve_file_url(raw_url: &str, workspace_root: Option<&str>) -> Option<String> {
    let root = workspace_root?;
    let parsed = Url::parse(raw_url).ok()?;
    if parsed.scheme() != "file" || parsed.query().is_some() {
        return None;
    }
    match parsed.host_str() {
        None | Some("") => {}
        Some(host) if host.eq_ignore_ascii_case("localhost") => {}
        Some(_) => return None,
    }
    if has_parent_traversal(parsed.path()) {
        return None;
    }
    let url_path = parsed.path();
    if url_path.len() >= 4
        && url_path.as_bytes()[0] == b'/'
        && is_windows_drive_prefix(&url_path[1..])
    {
        return confine_raw_absolute_path(&url_path[1..], Some(root));
    }
    let file_path = parsed.to_file_path().ok()?;
    if file_path.to_str()?.chars().any(char::is_control) {
        return None;
    }
    confine_absolute_path(&file_path, Some(root))
}

fn confine_raw_absolute_path(raw_path: &str, workspace_root: Option<&str>) -> Option<String> {
    let root_str = workspace_root?.trim();
    if root_str.is_empty() || root_str.chars().any(char::is_control) {
        return None;
    }
    if is_windows_drive_prefix(root_str) {
        return confine_windows_path(raw_path, root_str);
    }
    if root_str.starts_with('/') && raw_path.starts_with('/') {
        return confine_absolute_path(Path::new(raw_path), Some(root_str));
    }
    None
}

fn confine_windows_path(raw_path: &str, root_str: &str) -> Option<String> {
    if !is_windows_drive_prefix(raw_path)
        || !raw_path.as_bytes()[0].eq_ignore_ascii_case(&root_str.as_bytes()[0])
    {
        return None;
    }
    let root_segs = split_win_segments(&root_str[2..])?;
    let cand_segs = split_win_segments(&raw_path[2..])?;
    if cand_segs.len() <= root_segs.len() {
        return None;
    }
    for (r, c) in root_segs.iter().zip(cand_segs.iter()) {
        if !r.eq_ignore_ascii_case(c) {
            return None;
        }
    }
    Some(cand_segs[root_segs.len()..].join("/"))
}

fn split_win_segments(tail: &str) -> Option<Vec<&str>> {
    let mut segs = Vec::new();
    for seg in tail.split(['/', '\\']) {
        if seg == ".." {
            return None;
        }
        if !seg.is_empty() && seg != "." {
            segs.push(seg);
        }
    }
    Some(segs)
}

fn confine_absolute_path(path: &Path, workspace_root: Option<&str>) -> Option<String> {
    let root_str = workspace_root?.trim();
    if root_str.is_empty()
        || root_str.chars().any(char::is_control)
        || path.components().any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }
    let norm_root = lexical_normalize(Path::new(root_str))?;
    let norm_path = lexical_normalize(path)?;
    let rel = norm_path.strip_prefix(&norm_root).ok()?;
    let rel_str = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/");
    (!rel_str.is_empty()).then_some(rel_str)
}

fn lexical_normalize(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => return None,
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

fn has_parent_traversal(s: &str) -> bool {
    s.split(['/', '\\']).any(|seg| seg == "..")
}

fn is_version_or_ip(s: &str) -> bool {
    if s.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let stripped = s.strip_prefix(['v', 'V']).unwrap_or(s);
    if !stripped.contains('/') && stripped.contains('.') {
        let parts: Vec<&str> = stripped.split('.').collect();
        return parts.len() >= 2 && parts.iter().all(|p| is_digits(p));
    }
    false
}

fn looks_like_file_path(s: &str) -> bool {
    let file_name = s.rsplit('/').next().unwrap_or(s);
    if file_name.is_empty() {
        return false;
    }
    if KNOWN_FILENAMES.contains(&file_name) {
        return true;
    }
    if s.contains('/') {
        if s.split('/').any(|seg| seg.is_empty() || seg == ".") {
            return false;
        }
        return !matches!(file_name.rsplit_once('.'), Some((_, ext)) if is_digits(ext));
    }
    matches!(
        file_name.rsplit_once('.'),
        Some((stem, ext)) if !stem.is_empty() && KNOWN_EXTENSIONS.iter().any(|k| k.eq_ignore_ascii_case(ext))
    )
}

fn overlaps(occupied: &[(usize, usize)], start: usize, end: usize) -> bool {
    occupied.iter().any(|&(s, e)| start < e && end > s)
}

fn scan_markdown_links(
    text: &str,
    workspace_root: Option<&str>,
    refs: &mut Vec<FileReference>,
    occupied: &mut Vec<(usize, usize)>,
) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'[' || (i > 0 && bytes[i - 1] == b'!') {
            i += 1;
            continue;
        }
        let Some(cb_rel) = text[i + 1..].find(']') else {
            break;
        };
        let close_bracket = i + 1 + cb_rel;
        if text[i + 1..close_bracket].contains('\n') || bytes.get(close_bracket + 1) != Some(&b'(')
        {
            i = close_bracket + 1;
            continue;
        }
        let target_start = close_bracket + 2;
        let Some(cp_rel) = text[target_start..].find(')') else {
            break;
        };
        let close_paren = target_start + cp_rel;
        let raw_target = text[target_start..close_paren].trim();
        let full_end = close_paren + 1;
        if !raw_target.contains('\n')
            && let Some((path, line, col)) = resolve_with_mode(raw_target, workspace_root, true)
        {
            push_ref(
                refs,
                occupied,
                raw_target,
                path,
                line,
                col,
                i,
                full_end,
                FileRefKind::MarkdownLink,
            );
        }
        i = full_end;
    }
}

fn scan_inline_code(
    text: &str,
    workspace_root: Option<&str>,
    refs: &mut Vec<FileReference>,
    occupied: &mut Vec<(usize, usize)>,
) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        if bytes.get(i + 1) == Some(&b'`') {
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            continue;
        }
        let Some(end_rel) = text[i + 1..].find('`') else {
            break;
        };
        let end = i + 1 + end_rel + 1;
        let inner = &text[i + 1..end - 1];
        if !inner.contains('\n')
            && !overlaps(occupied, i, end)
            && let Some((path, line, col)) = resolve_with_mode(inner, workspace_root, false)
        {
            push_ref(
                refs,
                occupied,
                inner.trim(),
                path,
                line,
                col,
                i,
                end,
                FileRefKind::InlineCode,
            );
        }
        i = end;
    }
}

fn scan_mentions(
    text: &str,
    workspace_root: Option<&str>,
    refs: &mut Vec<FileReference>,
    occupied: &mut Vec<(usize, usize)>,
) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let prev_ident =
            i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || b"._-/".contains(&bytes[i - 1]));
        if bytes[i] != b'@' || prev_ident {
            i += 1;
            continue;
        }
        let mut token_end = i + 1;
        while token_end < bytes.len() {
            let b = bytes[token_end];
            if b.is_ascii_whitespace() || b",;)]}>\"'`".contains(&b) {
                break;
            }
            token_end += 1;
        }
        let mut raw_token = &text[i + 1..token_end];
        while let Some(stripped) = raw_token.strip_suffix(['.', ':', '!', '?']) {
            raw_token = stripped;
            token_end -= 1;
        }
        if !raw_token.is_empty()
            && !overlaps(occupied, i, token_end)
            && let Some((path, line, col)) = resolve_with_mode(raw_token, workspace_root, false)
        {
            let raw = format!("@{raw_token}");
            push_ref(
                refs,
                occupied,
                &raw,
                path,
                line,
                col,
                i,
                token_end,
                FileRefKind::Mention,
            );
        }
        i = token_end.max(i + 1);
    }
}

#[allow(clippy::too_many_arguments)]
fn push_ref(
    refs: &mut Vec<FileReference>,
    occupied: &mut Vec<(usize, usize)>,
    raw: &str,
    path: String,
    line: Option<u32>,
    col: Option<u32>,
    start: usize,
    end: usize,
    kind: FileRefKind,
) {
    refs.push(FileReference {
        raw: raw.to_owned(),
        path,
        line,
        col,
        start,
        end,
        kind,
    });
    occupied.push((start, end));
}
