//! Pure unified & split diff parser and semantic grouping transforms.

/// Display layout for rendered diffs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffViewMode {
    #[default]
    Unified,
    Split,
}

/// Grouping granularity for diff hunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffGranularity {
    #[default]
    Line,
    Semantic,
}

/// Classification of a single line inside a diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Addition,
    Deletion,
}

/// Single line inside a unified diff hunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub kind: DiffLineKind,
    pub text: String,
}

/// Aligned left/right row for side-by-side split diff rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitDiffRow {
    pub left: Option<DiffLine>,
    pub right: Option<DiffLine>,
}

/// A parsed unified diff hunk (`@@ -old +new @@ [symbol]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub id: usize,
    pub header: String,
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub semantic_symbol: Option<String>,
    pub staged: bool,
    pub lines: Vec<DiffLine>,
}

/// All parsed diff hunks and summary counts for one file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedFileDiff {
    pub old_path: String,
    pub new_path: String,
    pub additions: usize,
    pub deletions: usize,
    pub hunks: Vec<DiffHunk>,
}

impl ParsedFileDiff {
    /// Returns the preferred display path (`new_path` unless deleted to `/dev/null`).
    pub fn display_path(&self) -> &str {
        if self.new_path == "/dev/null" && !self.old_path.is_empty() {
            &self.old_path
        } else if !self.new_path.is_empty() {
            &self.new_path
        } else {
            &self.old_path
        }
    }
}

/// Logical grouping of hunks sharing the same enclosing `semantic_symbol`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticGroup {
    pub symbol: String,
    pub hunk_indices: Vec<usize>,
    pub additions: usize,
    pub deletions: usize,
}

struct ActiveHunk {
    hunk: DiffHunk,
    cur_old: u32,
    cur_new: u32,
    old_rem: u32,
    new_rem: u32,
}

impl ActiveHunk {
    fn is_complete(&self) -> bool {
        self.old_rem == 0 && self.new_rem == 0
    }
}

/// Parses a multi-file unified diff into structured [`ParsedFileDiff`] records.
pub fn parse_unified_diff(input: &str) -> Vec<ParsedFileDiff> {
    let mut files: Vec<ParsedFileDiff> = Vec::new();
    let mut current_file: Option<ParsedFileDiff> = None;
    let mut active_hunk: Option<ActiveHunk> = None;
    let mut saw_plus_header = false;

    for raw_line in input.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);

        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush_hunk(&mut current_file, &mut active_hunk);
            flush_file(&mut files, &mut current_file);
            saw_plus_header = false;
            let (old_path, new_path) = parse_git_diff_paths(rest);
            current_file = Some(ParsedFileDiff {
                old_path,
                new_path,
                ..Default::default()
            });
            continue;
        }

        if let Some((old_start, old_count, new_start, new_count, semantic_symbol)) =
            parse_hunk_header(line)
        {
            flush_hunk(&mut current_file, &mut active_hunk);
            let file = current_file.get_or_insert_with(ParsedFileDiff::default);
            active_hunk = Some(ActiveHunk {
                hunk: DiffHunk {
                    id: file.hunks.len(),
                    header: line.to_owned(),
                    old_start,
                    old_count,
                    new_start,
                    new_count,
                    semantic_symbol,
                    staged: false,
                    lines: Vec::new(),
                },
                cur_old: old_start,
                cur_new: new_start,
                old_rem: old_count,
                new_rem: new_count,
            });
            continue;
        }

        let in_incomplete_hunk = active_hunk.as_ref().is_some_and(|h| !h.is_complete());
        if !in_incomplete_hunk {
            if let Some(path_part) = line.strip_prefix("--- ") {
                flush_hunk(&mut current_file, &mut active_hunk);
                if current_file
                    .as_ref()
                    .is_some_and(|f| !f.hunks.is_empty() || saw_plus_header)
                {
                    flush_file(&mut files, &mut current_file);
                    saw_plus_header = false;
                }
                let file = current_file.get_or_insert_with(ParsedFileDiff::default);
                file.old_path = clean_header_path(path_part, "a/");
                continue;
            }
            if let Some(path_part) = line.strip_prefix("+++ ") {
                flush_hunk(&mut current_file, &mut active_hunk);
                saw_plus_header = true;
                let file = current_file.get_or_insert_with(ParsedFileDiff::default);
                file.new_path = clean_header_path(path_part, "b/");
                continue;
            }
        }

        if let Some(hunk_state) = active_hunk.as_mut() {
            if line == "\\ No newline at end of file" {
                continue;
            }
            if let Some(text) = line.strip_prefix('+') {
                hunk_state.hunk.lines.push(DiffLine {
                    old_line: None,
                    new_line: Some(hunk_state.cur_new),
                    kind: DiffLineKind::Addition,
                    text: text.to_owned(),
                });
                hunk_state.cur_new = hunk_state.cur_new.saturating_add(1);
                hunk_state.new_rem = hunk_state.new_rem.saturating_sub(1);
                if let Some(file) = current_file.as_mut() {
                    file.additions += 1;
                }
            } else if let Some(text) = line.strip_prefix('-') {
                hunk_state.hunk.lines.push(DiffLine {
                    old_line: Some(hunk_state.cur_old),
                    new_line: None,
                    kind: DiffLineKind::Deletion,
                    text: text.to_owned(),
                });
                hunk_state.cur_old = hunk_state.cur_old.saturating_add(1);
                hunk_state.old_rem = hunk_state.old_rem.saturating_sub(1);
                if let Some(file) = current_file.as_mut() {
                    file.deletions += 1;
                }
            } else if let Some(text) = line.strip_prefix(' ') {
                push_context_line(hunk_state, text);
            } else if line.is_empty() && !hunk_state.is_complete() {
                push_context_line(hunk_state, "");
            }
        }
    }

    flush_hunk(&mut current_file, &mut active_hunk);
    flush_file(&mut files, &mut current_file);
    files
}

fn push_context_line(hunk_state: &mut ActiveHunk, text: &str) {
    hunk_state.hunk.lines.push(DiffLine {
        old_line: Some(hunk_state.cur_old),
        new_line: Some(hunk_state.cur_new),
        kind: DiffLineKind::Context,
        text: text.to_owned(),
    });
    hunk_state.cur_old = hunk_state.cur_old.saturating_add(1);
    hunk_state.cur_new = hunk_state.cur_new.saturating_add(1);
    hunk_state.old_rem = hunk_state.old_rem.saturating_sub(1);
    hunk_state.new_rem = hunk_state.new_rem.saturating_sub(1);
}

fn flush_hunk(current_file: &mut Option<ParsedFileDiff>, active_hunk: &mut Option<ActiveHunk>) {
    if let (Some(file), Some(active)) = (current_file.as_mut(), active_hunk.take()) {
        file.hunks.push(active.hunk);
    }
}

fn flush_file(files: &mut Vec<ParsedFileDiff>, current_file: &mut Option<ParsedFileDiff>) {
    if let Some(file) = current_file.take()
        && (!file.old_path.is_empty() || !file.new_path.is_empty() || !file.hunks.is_empty())
    {
        files.push(file);
    }
}

fn parse_git_diff_paths(rest: &str) -> (String, String) {
    if let Some(idx) = rest.find(" b/") {
        return (
            clean_header_path(&rest[..idx], "a/"),
            clean_header_path(&rest[idx + 1..], "b/"),
        );
    }
    let mut parts = rest.split_whitespace();
    let old_path = parts
        .next()
        .map(|p| clean_header_path(p, "a/"))
        .unwrap_or_default();
    let new_path = parts
        .next()
        .map(|p| clean_header_path(p, "b/"))
        .unwrap_or_default();
    (old_path, new_path)
}

fn clean_header_path(raw: &str, prefix: &str) -> String {
    let without_ts = raw.split('\t').next().unwrap_or(raw).trim();
    let unquoted = without_ts
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(without_ts);
    if unquoted == "/dev/null" {
        return "/dev/null".to_owned();
    }
    unquoted.strip_prefix(prefix).unwrap_or(unquoted).to_owned()
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32, Option<String>)> {
    let rest = line.strip_prefix("@@ ")?;
    let (ranges, context) = if let Some(idx) = rest.find(" @@") {
        (&rest[..idx], rest[idx + 3..].trim())
    } else {
        (rest.strip_suffix("@@")?.trim(), "")
    };
    let mut tokens = ranges.split_whitespace();
    let (old_start, old_count) = parse_hunk_range(tokens.next()?, '-')?;
    let (new_start, new_count) = parse_hunk_range(tokens.next()?, '+')?;
    let semantic_symbol = (!context.is_empty()).then(|| context.to_owned());
    Some((old_start, old_count, new_start, new_count, semantic_symbol))
}

fn parse_hunk_range(token: &str, prefix: char) -> Option<(u32, u32)> {
    let body = token.strip_prefix(prefix)?;
    match body.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((body.parse().ok()?, 1)),
    }
}

/// Aligns contiguous deletion/addition runs side-by-side and mirrors context lines.
pub fn build_split_rows(hunk: &DiffHunk) -> Vec<SplitDiffRow> {
    let mut rows = Vec::new();
    let mut dels: Vec<DiffLine> = Vec::new();
    let mut adds: Vec<DiffLine> = Vec::new();

    let flush_changes =
        |dels: &mut Vec<DiffLine>, adds: &mut Vec<DiffLine>, rows: &mut Vec<SplitDiffRow>| {
            for idx in 0..dels.len().max(adds.len()) {
                rows.push(SplitDiffRow {
                    left: dels.get(idx).cloned(),
                    right: adds.get(idx).cloned(),
                });
            }
            dels.clear();
            adds.clear();
        };

    for line in &hunk.lines {
        match line.kind {
            DiffLineKind::Context => {
                flush_changes(&mut dels, &mut adds, &mut rows);
                rows.push(SplitDiffRow {
                    left: Some(line.clone()),
                    right: Some(line.clone()),
                });
            }
            DiffLineKind::Deletion => dels.push(line.clone()),
            DiffLineKind::Addition => adds.push(line.clone()),
        }
    }
    flush_changes(&mut dels, &mut adds, &mut rows);
    rows
}

/// Groups a file's hunks by `semantic_symbol`, falling back to `"Top-level changes"`.
pub fn group_hunks_semantically(file: &ParsedFileDiff) -> Vec<SemanticGroup> {
    let mut groups: Vec<SemanticGroup> = Vec::new();

    for (idx, hunk) in file.hunks.iter().enumerate() {
        let symbol = hunk
            .semantic_symbol
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Top-level changes");

        let (mut additions, mut deletions) = (0usize, 0usize);
        for line in &hunk.lines {
            match line.kind {
                DiffLineKind::Addition => additions += 1,
                DiffLineKind::Deletion => deletions += 1,
                DiffLineKind::Context => {}
            }
        }

        if let Some(group) = groups.iter_mut().find(|g| g.symbol == symbol) {
            group.hunk_indices.push(idx);
            group.additions += additions;
            group.deletions += deletions;
        } else {
            groups.push(SemanticGroup {
                symbol: symbol.to_owned(),
                hunk_indices: vec![idx],
                additions,
                deletions,
            });
        }
    }

    groups
}
