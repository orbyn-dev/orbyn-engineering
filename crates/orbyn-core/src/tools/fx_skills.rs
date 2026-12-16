//! fx's own skills, discovered by scanning the `SKILL.md` folders fx reads
//! without starting an `fx acp` session (which fx would persist to disk).

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::util::canonicalize;

const MAX_FRONTMATTER_BYTES: usize = 64 * 1024;
const MAX_NAME_BYTES: usize = 256;

/// A skill fx can find for this thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxSkill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub scope: &'static str,
}

/// `(relative_path, rank, follows_links)` for workspace roots walked upward from `cwd`.
const FX_WORKSPACE_ROOTS: &[(&str, u8, bool)] = &[
    (".fx/skills", 1, true),
    ("skills", 1, true),
    (".opencode/skills", 2, true),
    (".codex/skills", 2, true),
    (".claude/skills", 2, true),
    (".agents/skills", 2, true),
    (".claw/skills", 2, true),
];

/// `(relative_path, rank, follows_links)` for home roots; managed `~/.fx/skills` never follows links.
const FX_HOME_ROOTS: &[(&str, u8, bool)] = &[
    (".fx/skills", 0, false),
    (".config/opencode/skills", 2, true),
    (".codex/skills", 2, true),
    (".claude/skills", 2, true),
    (".agents/skills", 2, true),
    (".claw/skills", 2, true),
];

struct ScanRoot {
    directory: PathBuf,
    scope: &'static str,
    rank: u8,
    follows_links: bool,
}

/// Discovers fx skills in fx's menu order: managed `~/.fx/skills` (rank 0),
/// workspace `.fx/skills` and `skills/` (rank 1, only when `include_workspace`
/// is true), then compatibility roots (rank 2). Deduplicates by canonical
/// folder and exact case-sensitive skill name, then stable-sorts by rank.
pub fn discover(home_dir: Option<&Path>, cwd: &Path, include_workspace: bool) -> Vec<FxSkill> {
    let Some(configured_home) = home_dir.filter(|p| !p.as_os_str().is_empty()) else {
        return Vec::new();
    };
    let (home, cwd_real) = (real_path(configured_home), real_path(cwd));
    let (mut seen_folders, mut seen_names) = (HashSet::new(), HashSet::new());
    let mut found: Vec<(u8, FxSkill)> = Vec::new();
    for root in skill_roots(&cwd_real, &home, include_workspace) {
        for (folder, skill) in discover_in_root(&root) {
            if seen_folders.insert(folder) && seen_names.insert(skill.name.clone()) {
                found.push((root.rank, skill));
            }
        }
    }
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, skill)| skill).collect()
}

fn real_path(path: &Path) -> PathBuf {
    canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn skill_roots(cwd: &Path, home: &Path, include_workspace: bool) -> Vec<ScanRoot> {
    let mut roots = Vec::new();
    if include_workspace {
        let mut current = cwd;
        while current != home {
            for &(rel, rank, follows_links) in FX_WORKSPACE_ROOTS {
                roots.push(ScanRoot {
                    directory: current.join(rel),
                    scope: "project",
                    rank,
                    follows_links,
                });
            }
            let Some(parent) = current.parent().filter(|p| *p != current) else {
                break;
            };
            current = parent;
        }
    }
    for &(rel, rank, follows_links) in FX_HOME_ROOTS {
        roots.push(ScanRoot {
            directory: home.join(rel),
            scope: "user",
            rank,
            follows_links,
        });
    }
    roots
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

fn discover_in_root(root: &ScanRoot) -> Vec<(PathBuf, FxSkill)> {
    // Managed `~/.fx/skills` never follows links to the root, child dir, or SKILL.md.
    if !root.follows_links
        && (is_symlink(&root.directory)
            || canonicalize(&root.directory).is_ok_and(|real| real != root.directory))
    {
        return Vec::new();
    }
    let Ok(read_dir) = std::fs::read_dir(&root.directory) else {
        return Vec::new();
    };
    let mut entries: Vec<(String, PathBuf, Option<std::fs::FileType>)> = read_dir
        .flatten()
        .filter_map(|e| {
            Some((
                e.file_name().into_string().ok()?,
                e.path(),
                e.file_type().ok(),
            ))
        })
        .collect();
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

    let mut skills = Vec::new();
    for (entry_name, child, file_type) in entries {
        if file_type.is_some_and(|ft| ft.is_file() || (!root.follows_links && ft.is_symlink())) {
            continue;
        }
        if (!root.follows_links && is_symlink(&child))
            || !std::fs::metadata(&child).is_ok_and(|m| m.is_dir())
        {
            continue;
        }
        let skill_path = child.join("SKILL.md");
        if (!root.follows_links && is_symlink(&skill_path))
            || !std::fs::metadata(&skill_path).is_ok_and(|m| m.is_file())
        {
            continue;
        }
        let mut prefix = Vec::new();
        let Ok(file) = File::open(&skill_path) else {
            continue;
        };
        if file
            .take((MAX_FRONTMATTER_BYTES + 1) as u64)
            .read_to_end(&mut prefix)
            .is_err()
        {
            continue;
        }
        let Some((name, description)) =
            parse_skill_metadata(&decode_skill_file(&prefix), &entry_name)
        else {
            continue;
        };
        skills.push((
            real_path(&child),
            FxSkill {
                name,
                description,
                path: skill_path,
                scope: root.scope,
            },
        ));
    }
    skills
}

/// Preserves UTF-8 BOM (no frontmatter) and appends NUL to any invalid UTF-8 line
/// so values on that line fail control-byte checks while literal `U+FFFD` stays valid.
fn decode_skill_file(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut start = 0;
    loop {
        let newline = bytes[start..].iter().position(|&b| b == b'\n');
        let end = newline.map_or(bytes.len(), |off| start + off);
        match std::str::from_utf8(&bytes[start..end]) {
            Ok(valid) => out.push_str(valid),
            Err(_) => {
                out.push_str(&String::from_utf8_lossy(&bytes[start..end]));
                out.push('\0');
            }
        }
        if newline.is_some() {
            out.push('\n');
            start = end + 1;
        } else {
            return out;
        }
    }
}

fn trim_space_tab(value: &str) -> &str {
    value.trim_matches([' ', '\t'])
}

fn has_control_byte(value: &str) -> bool {
    value.chars().any(|ch| ch < ' ' || ch == '\x7f')
}

fn recognized_value(raw: &str) -> Option<String> {
    if raw.starts_with(['|', '>']) {
        return None;
    }
    let quoted = raw.starts_with(['\'', '"']) || raw.ends_with(['\'', '"']);
    if !quoted {
        return Some(raw.to_owned());
    }
    let b = raw.as_bytes();
    (b.len() >= 2 && b[0] == b[b.len() - 1]).then(|| raw[1..raw.len() - 1].to_owned())
}

fn valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && !has_control_byte(name)
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\'])
}

/// Line-based frontmatter parser matching fx's `parseSkillFile` (not YAML).
pub(crate) fn parse_skill_metadata(contents: &str, folder_name: &str) -> Option<(String, String)> {
    let opening_len = if contents == "---" {
        3
    } else if contents.starts_with("---\n") {
        4
    } else if contents.starts_with("---\r\n") {
        5
    } else {
        return valid_skill_name(folder_name).then(|| (folder_name.to_owned(), String::new()));
    };
    let lines: Vec<&str> = contents[opening_len..].split('\n').collect();
    let last_idx = lines.len().saturating_sub(1);
    let closing = lines.iter().enumerate().position(|(idx, line)| {
        (if idx == last_idx {
            *line
        } else {
            line.strip_suffix('\r').unwrap_or(line)
        }) == "---"
    })?;
    let header_bytes: usize = opening_len
        + lines
            .iter()
            .enumerate()
            .take(closing + 1)
            .map(|(i, l)| l.len() + usize::from(i < closing || closing < last_idx))
            .sum::<usize>();
    if header_bytes > MAX_FRONTMATTER_BYTES {
        return None;
    }
    let header: Vec<&str> = lines[..closing]
        .iter()
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let (mut name, mut description) = (None, None);
    let (mut saw_name, mut saw_desc, mut prev_recognized) = (false, false, false);
    let mut index = 0;
    while index < header.len() {
        let line = header[index];
        let trimmed = trim_space_tab(line);
        if trimmed.is_empty() || trimmed.starts_with('#') {
            index += 1;
            continue;
        }
        if prev_recognized && line.starts_with([' ', '\t']) {
            return None;
        }
        prev_recognized = false;
        let Some((k, v)) = trimmed.split_once(':') else {
            index += 1;
            continue;
        };
        let (key, raw) = (trim_space_tab(k), trim_space_tab(v));
        if key == "name" {
            if saw_name {
                return None;
            }
            saw_name = true;
            name = Some(recognized_value(raw)?);
            prev_recognized = true;
        } else if key == "description" {
            if saw_desc {
                return None;
            }
            saw_desc = true;
            if matches!(raw, ">" | ">-" | "|") {
                description = Some(parse_block_description(&header, &mut index, raw)?);
            } else {
                let val = recognized_value(raw)?;
                if has_control_byte(&val) {
                    return None;
                }
                description = Some(val);
                prev_recognized = true;
            }
        }
        index += 1;
    }
    let name = name?;
    valid_skill_name(&name).then(|| (name, description.unwrap_or_default()))
}

fn parse_block_description(header: &[&str], index: &mut usize, style: &str) -> Option<String> {
    let mut block: Vec<Option<&str>> = Vec::new();
    let mut base_indent: Option<usize> = None;
    while *index + 1 < header.len() {
        let next = header[*index + 1];
        if trim_space_tab(next).is_empty() {
            block.push(None);
            *index += 1;
            continue;
        }
        let indent = next.bytes().take_while(|&b| b == b' ').count();
        if next.as_bytes().get(indent) == Some(&b'\t') {
            return None;
        }
        if indent == 0 {
            break;
        }
        if base_indent.is_some_and(|base| indent < base) {
            return None;
        }
        let content = &next[*base_indent.get_or_insert(indent)..];
        if has_control_byte(content) {
            return None;
        }
        block.push(Some(content));
        *index += 1;
    }
    let Some(last) = block.iter().rposition(Option::is_some) else {
        return Some(String::new());
    };
    let mut text = String::new();
    for (idx, line) in block.iter().enumerate().take(last + 1) {
        if idx > 0 {
            let sep = if style != "|" && block[idx - 1].is_some() && line.is_some() {
                ' '
            } else {
                '\n'
            };
            text.push(sep);
        }
        if let Some(content) = line {
            text.push_str(content);
        }
    }
    Some(text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn write_skill(root: &Path, folder: &str, body: &[u8]) {
        let dir = root.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), body).unwrap();
    }

    fn names(skills: Vec<FxSkill>) -> Vec<String> {
        skills.into_iter().map(|s| s.name).collect()
    }

    #[test]
    fn lists_skills_in_fx_rank_order_and_stops_walk_before_home() {
        let dir = TempDir::new();
        let home = dir.path().join("home");
        let parent = home.join("projects");
        let ws = parent.join("app");
        for (root, n) in [
            (ws.join(".claude/skills"), "ws-claude"),
            (ws.join(".fx/skills"), "ws-fx"),
            (parent.join(".agents/skills"), "parent-agents"),
            (parent.join("skills"), "parent-shared"),
            (home.join(".claude/skills"), "home-claude"),
            (home.join(".fx/skills"), "home-fx"),
            (home.join("skills"), "home-shared"),
        ] {
            write_skill(
                &root,
                n,
                format!("---\nname: {n}\ndescription: {n}\n---\n").as_bytes(),
            );
        }
        assert_eq!(
            names(discover(Some(&home), &ws, true)),
            [
                "home-fx",
                "ws-fx",
                "parent-shared",
                "ws-claude",
                "parent-agents",
                "home-claude"
            ]
        );
    }

    #[test]
    fn untrusted_workspace_omits_workspace_roots_and_dedupes_case_sensitively() {
        let dir = TempDir::new();
        let (home, ws) = (dir.path().join("home"), dir.path().join("home/repo"));
        write_skill(
            &home.join(".fx/skills"),
            "a",
            b"---\nname: review\ndescription: lo\n---\n",
        );
        write_skill(
            &home.join(".fx/skills"),
            "b",
            b"---\nname: Review\ndescription: hi\n---\n",
        );
        write_skill(
            &home.join(".agents/skills"),
            "c",
            b"---\nname: compat\n---\n",
        );
        write_skill(
            &ws.join(".fx/skills"),
            "d",
            b"---\nname: review\ndescription: ws\n---\n",
        );
        write_skill(&ws.join("skills"), "e", b"---\nname: ws-only\n---\n");
        assert_eq!(
            names(discover(Some(&home), &ws, false)),
            ["review", "Review", "compat"]
        );
        let pairs: Vec<(String, String)> = discover(Some(&home), &ws, true)
            .into_iter()
            .map(|s| (s.name, s.description))
            .collect();
        assert_eq!(
            pairs,
            [
                ("Review".into(), "hi".into()),
                ("review".into(), "ws".into()),
                ("ws-only".into(), "".into()),
                ("compat".into(), "".into()),
            ]
        );
    }

    #[test]
    fn parses_frontmatter_edge_cases() {
        let ok = |src, dir, want: (&str, &str)| {
            assert_eq!(
                parse_skill_metadata(src, dir),
                Some((want.0.into(), want.1.into()))
            );
        };
        ok("# Plain\n", "my-skill", ("my-skill", ""));
        ok(
            "\u{feff}---\nname: ignored\n---\n",
            "bom-dir",
            ("bom-dir", ""),
        );
        ok(
            "---\nname: 'q'\ndescription: |\n  a\n\n  b\n---\n",
            "d",
            ("q", "a\n\nb"),
        );
        ok(
            "---\nname: \"f\"\ndescription: >-\n  a\n  b\n\n  c\n---\n",
            "d",
            ("f", "a b\n\nc"),
        );
        for bad in [
            "---\nname: a\nname: b\n---\n",
            "---\nname: a\n",
            "---\nname: 'bad\"\n---\n",
            "---\nname: a\n  continued\n---\n",
            "---\nname: a\ndescription: |\n\tbad\n---\n",
            "---\nname: a\ndescription: |\n    deep\n  shallow\n---\n",
        ] {
            assert_eq!(parse_skill_metadata(bad, "d"), None, "{bad}");
        }
        assert_eq!(
            parse_skill_metadata(
                &decode_skill_file(b"---\nname: ok\ndescription: bad\xff\n---\n"),
                "d"
            ),
            None
        );
        ok(
            &decode_skill_file("---\nname: ok\ndescription: a\u{fffd}b\n---\n".as_bytes()),
            "d",
            ("ok", "a\u{fffd}b"),
        );
        let huge = format!(
            "---\nname: big\ndescription: {}\n---\n",
            "a".repeat(MAX_FRONTMATTER_BYTES)
        );
        assert_eq!(parse_skill_metadata(&huge, "d"), None);
    }

    #[cfg(unix)]
    #[test]
    fn managed_root_rejects_symlinks_while_compat_roots_follow_them() {
        use std::os::unix::fs::symlink;

        let dir = TempDir::new();
        let (home, ws, outside) = (
            dir.path().join("home"),
            dir.path().join("home/repo"),
            dir.path().join("out"),
        );
        std::fs::create_dir_all(home.join(".fx/skills")).unwrap();
        std::fs::create_dir_all(home.join(".claude/skills")).unwrap();
        std::fs::create_dir_all(&ws).unwrap();
        write_skill(&outside, "linked-dir", b"---\nname: linked-dir\n---\n");
        write_skill(&outside, "linked-file", b"---\nname: linked-file\n---\n");
        symlink(
            outside.join("linked-dir"),
            home.join(".fx/skills/linked-dir"),
        )
        .unwrap();
        let child = home.join(".fx/skills/real-child");
        std::fs::create_dir_all(&child).unwrap();
        symlink(outside.join("linked-file/SKILL.md"), child.join("SKILL.md")).unwrap();
        write_skill(
            &home.join(".fx/skills"),
            "real-managed",
            b"---\nname: real-managed\n---\n",
        );
        symlink(
            outside.join("linked-dir"),
            home.join(".claude/skills/compat-link"),
        )
        .unwrap();
        assert_eq!(
            names(discover(Some(&home), &ws, true)),
            ["real-managed", "linked-dir"]
        );

        let home2 = dir.path().join("home2");
        std::fs::create_dir_all(home2.join(".fx")).unwrap();
        symlink(&outside, home2.join(".fx/skills")).unwrap();
        assert!(discover(Some(&home2), &ws, false).is_empty());
    }
}
