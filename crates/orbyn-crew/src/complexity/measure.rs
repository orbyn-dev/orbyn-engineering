use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// A single source file measured as part of a complexity candidate or baseline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceUnit {
    pub path: String,
    pub content: String,
    pub is_extracted_helper: bool,
}

/// Deterministic structural and cyclomatic complexity metrics across a source set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComplexityMetrics {
    pub total_decision_points: u32,
    pub primary_decision_points: u32,
    pub helper_decision_points: u32,
    pub max_nesting_depth: u32,
    pub non_blank_lines: u32,
    pub function_count: u32,
    pub external_dependencies: Vec<String>,
}

// UseState flags: 1=root_group, 2=group_leading, 4=expect_root, 8=leading (GLEAD<<2 == LEAD)

/// Measures complexity across all primary and extracted helper units deterministically.
pub fn measure_source_set(units: &[SourceUnit]) -> ComplexityMetrics {
    let (mut pri, mut hlp, mut max_d, mut lines, mut fns) = (0u32, 0u32, 0u32, 0u32, 0u32);
    let mut deps = BTreeSet::new();
    for u in units {
        lines =
            lines.saturating_add(u.content.lines().filter(|l| !l.trim().is_empty()).count() as u32);
        let (d, depth, f) = scan(u, &mut deps);
        let target = if u.is_extracted_helper {
            &mut hlp
        } else {
            &mut pri
        };
        *target = target.saturating_add(d);
        max_d = max_d.max(depth);
        fns = fns.saturating_add(f);
    }
    ComplexityMetrics {
        total_decision_points: pri.saturating_add(hlp),
        primary_decision_points: pri,
        helper_decision_points: hlp,
        max_nesting_depth: max_d,
        non_blank_lines: lines,
        function_count: fns,
        external_dependencies: deps.into_iter().collect(),
    }
}

fn scan(unit: &SourceUnit, deps: &mut BTreeSet<String>) -> (u32, u32, u32) {
    let src = &unit.content;
    let typescript = unit.path.ends_with(".ts") || unit.path.ends_with(".tsx");
    let (mut dec, mut depth, mut max_d, mut fns) = (0u32, 0u32, 0u32, 0u32);
    let (mut pend, mut blocks) = (None::<u8>, Vec::<(u32, u8)>::new());
    let (mut p1, mut p2, mut in_use) = ("", "", None::<(u32, u8)>);
    let (mut unit_mods, mut unit_deps) = (BTreeSet::new(), Vec::<(String, bool)>::new());
    let (b, n, mut i) = (src.as_bytes(), src.len(), 0usize);
    while i < n {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if typescript && matches!(b[i], b'"' | b'\'' | b'`') {
            let quote = b[i];
            let start = i + 1;
            i = start;
            while i < n && b[i] != quote {
                i += 1 + usize::from(b[i] == b'\\');
            }
            if i < n
                && (matches!(p1, "from" | "import")
                    || (p1 == "(" && matches!(p2, "import" | "require")))
            {
                record_package(&src[start..i], deps);
            }
            i += 1;
            (p2, p1) = ("", "");
            continue;
        }
        if let Some(next) = skip_non_code(src, i) {
            i = next;
            continue;
        }
        let (mut sym, mut ch) = ("", 0u8);
        if b[i].is_ascii_alphabetic() || b[i] == b'_' {
            let s = i;
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            sym = &src[s..i];
        } else if i + 1 < n && matches!(&b[i..i + 2], b"=>" | b"::" | b"&&" | b"||") {
            sym = &src[i..i + 2];
            i += 2;
        } else if b[i] == b'?' {
            sym = "?";
            i += if b.get(i + 1) == Some(&b'?') { 2 } else { 1 };
        } else {
            ch = b[i];
            i += 1;
        }
        if typescript && ch == b'(' {
            sym = "(";
        }
        if step_use(&mut in_use, sym, ch, &mut unit_deps) {
            (p2, p1) = (p1, sym);
            continue;
        }
        let top = blocks.last().copied();
        match sym {
            "use" if !typescript => in_use = Some((0, 4)),
            "if" | "for" | "while" | "loop" | "catch" | "&&" | "||" | "?" => {
                dec = dec.saturating_add(1)
            }
            "match" => pend = Some(b'm'),
            "switch" => pend = Some(b's'),
            "case" | "default" if top == Some((depth, b's')) => dec = dec.saturating_add(1),
            "=>" if top == Some((depth, b'm')) => dec = dec.saturating_add(1),
            _ if ch == b'{' => {
                depth = depth.saturating_add(1);
                max_d = max_d.max(depth);
                if let Some(k) = pend.take() {
                    blocks.push((depth, k));
                }
            }
            _ if ch == b'}' => {
                blocks.retain(|&(d, _)| d < depth);
                depth = depth.saturating_sub(1);
            }
            _ if !sym.is_empty() && matches!(p1, "fn" | "function" | "def") => {
                fns = fns.saturating_add(1)
            }
            _ if !sym.is_empty() && p1 == "mod" => _ = unit_mods.insert(sym.to_owned()),
            _ if !sym.is_empty() && p2 == "extern" && p1 == "crate" => {
                unit_deps.push((sym.to_owned(), true))
            }
            _ => {}
        }
        (p2, p1) = (p1, sym);
    }
    let is_std = |d: &str| matches!(d, "crate" | "self" | "super" | "std" | "core" | "alloc");
    for (name, leading) in unit_deps {
        if !is_std(&name) && (leading || !unit_mods.contains(&name)) {
            deps.insert(name);
        }
    }
    (dec, max_d, fns)
}

fn step_use(st: &mut Option<(u32, u8)>, sym: &str, ch: u8, deps: &mut Vec<(String, bool)>) -> bool {
    let Some((d, f)) = st.as_mut() else {
        return false;
    };
    if *d == 0 && *f == 4 && sym.is_empty() && ch != b'{' {
        *st = None;
        return false;
    }
    if ch == b';' {
        *st = None;
        return true;
    }
    if ch == b'{' {
        if *d == 0 && (*f & 4) != 0 {
            *f |= 1 | ((*f & 8) >> 2);
        }
        *d = d.saturating_add(1);
    } else if ch == b'}' && *d == 0 {
        *st = None;
        return false;
    } else if ch == b'}' {
        *d -= 1;
        *f = if *d == 0 { 0 } else { *f };
    } else if ch == b',' && (*d == 0 || (*d == 1 && (*f & 1) != 0)) {
        *f = (*f & 3) | 4 | ((*f & 2) << 2);
    } else if sym == "::" && (*f & 4) != 0 {
        *f |= 8;
    } else if !sym.is_empty() && (*f & 4) != 0 {
        deps.push((sym.to_owned(), (*f & 8) != 0));
        *f &= !12;
    }
    true
}

fn skip_non_code(src: &str, i: usize) -> Option<usize> {
    let (b, n) = (src.as_bytes(), src.len());
    if b[i..].starts_with(b"//") {
        return Some((i + 2..n).find(|&j| b[j] == b'\n').unwrap_or(n));
    }
    if b[i..].starts_with(b"/*") {
        let (mut d, mut j) = (1usize, i + 2);
        while j + 1 < n && d > 0 {
            match &b[j..j + 2] {
                b"/*" => d += 1,
                b"*/" => d -= 1,
                _ => j -= 1,
            }
            j += 2;
        }
        return Some(if d > 0 { n } else { j });
    }
    if b[i] == b'"' {
        let mut j = i + 1;
        while j < n && b[j] != b'"' {
            j += 1 + usize::from(b[j] == b'\\');
        }
        return Some((j + 1).min(n));
    }
    if b[i] == b'\'' && i + 1 < n {
        if b[i + 1] == b'\\' {
            let (lim, mut j) = ((i + 12).min(n), i + 3);
            let ok = i + 2 < n && b[i + 2] != b'\n';
            while ok && j < lim && b[j] != b'\n' && b[j] != b'\'' {
                j += 1;
            }
            return (ok && j < lim && b[j] == b'\'').then_some(j + 1);
        }
        let ch = src[i + 1..].chars().next()?;
        let end = i + 1 + ch.len_utf8();
        return (!matches!(ch, '\'' | '\n') && b.get(end) == Some(&b'\'')).then_some(end + 1);
    }
    let pfx = match b[i] {
        b'r' => 1,
        b'b' | b'c' if b.get(i + 1) == Some(&b'r') => 2,
        _ => return None,
    };
    if i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_') {
        return None;
    }
    let mut j = i + pfx + b[i + pfx..].iter().take_while(|&&c| c == b'#').count();
    let h = j - i - pfx;
    if b.get(j) != Some(&b'"') {
        return None;
    }
    j += 1;
    while j < n && !(b[j] == b'"' && j + h < n && b[j + 1..j + 1 + h].iter().all(|&c| c == b'#')) {
        j += 1;
    }
    Some(if j < n { j + 1 + h } else { n })
}

fn record_package(specifier: &str, deps: &mut BTreeSet<String>) {
    if specifier.is_empty()
        || specifier.starts_with(['.', '/', '#'])
        || specifier.contains(':')
        || specifier.contains("${")
    {
        return;
    }
    let mut parts = specifier.split('/');
    let Some(first) = parts.next() else { return };
    if first.starts_with('@') {
        if let Some(name) = parts.next().filter(|name| !name.is_empty()) {
            deps.insert(format!("{first}/{name}"));
        }
    } else {
        deps.insert(first.to_owned());
    }
}
