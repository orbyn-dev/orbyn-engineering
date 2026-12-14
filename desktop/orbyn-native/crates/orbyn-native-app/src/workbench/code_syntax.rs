#![forbid(unsafe_code)]
//! Deterministic syntax scanner and `path:line` jump target parser (`#3391`).

/// Parsed `path:line[:column]` navigation target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpTarget {
    pub path: String,
    pub line: u32,
    pub column: Option<u32>,
}

impl JumpTarget {
    pub fn display(&self) -> String {
        match self.column {
            Some(col) => format!("{}:{}:{}", self.path, self.line, col),
            None => format!("{}:{}", self.path, self.line),
        }
    }
}

/// Parses `path:line` or `path:line:column` jump specs, supporting Windows drives and backticks.
pub fn parse_jump_target(input: &str) -> Option<JumpTarget> {
    let trimmed = input.trim().trim_matches('`').trim();
    let (left, last) = trimmed.rsplit_once(':')?;
    let last_num = parse_ascii_u32(last)?;
    if let Some((path_candidate, line_str)) = left.rsplit_once(':')
        && let Some(line_num) = parse_ascii_u32(line_str)
    {
        let path = path_candidate.trim();
        return (!path.is_empty() && line_num > 0).then(|| JumpTarget {
            path: path.to_owned(),
            line: line_num,
            column: Some(last_num),
        });
    }
    let path = left.trim();
    (!path.is_empty() && last_num > 0).then(|| JumpTarget {
        path: path.to_owned(),
        line: last_num,
        column: None,
    })
}

fn parse_ascii_u32(raw: &str) -> Option<u32> {
    (!raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()))
        .then(|| raw.parse::<u32>().ok())
        .flatten()
}

/// Supported source languages for deterministic line highlighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeLanguage {
    Rust,
    TypeScript,
    Python,
    Swift,
    Kotlin,
    Json,
    Shell,
    PlainText,
}

impl CodeLanguage {
    pub fn from_path(path: &str) -> Self {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        match ext.as_deref() {
            Some("rs") => Self::Rust,
            Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs") => Self::TypeScript,
            Some("py" | "pyi") => Self::Python,
            Some("swift") => Self::Swift,
            Some("kt" | "kts") => Self::Kotlin,
            Some("json" | "jsonc") => Self::Json,
            Some("sh" | "bash" | "zsh" | "fish") => Self::Shell,
            _ => Self::PlainText,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::TypeScript => "TypeScript",
            Self::Python => "Python",
            Self::Swift => "Swift",
            Self::Kotlin => "Kotlin",
            Self::Json => "JSON",
            Self::Shell => "Shell",
            Self::PlainText => "Plain Text",
        }
    }
}

/// Token classification for syntax highlighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxTokenKind {
    Plain,
    Keyword,
    StringLiteral,
    Comment,
    Number,
    TypeOrMacro,
    Punctuation,
}

/// Single syntax-colored slice of a source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxSpan {
    pub text: String,
    pub kind: SyntaxTokenKind,
}

/// Deterministic, lossless per-line syntax scanner.
pub fn highlight_line(lang: CodeLanguage, line: &str) -> Vec<SyntaxSpan> {
    if line.is_empty() {
        return Vec::new();
    }
    if lang == CodeLanguage::PlainText {
        return vec![SyntaxSpan {
            text: line.to_owned(),
            kind: SyntaxTokenKind::Plain,
        }];
    }

    let bytes = line.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        if is_line_comment(lang, &line[i..]) {
            push_span(&mut spans, SyntaxTokenKind::Comment, &line[i..]);
            break;
        }
        let b = bytes[i];
        if b == b'"' {
            let end = scan_quoted(bytes, i, b'"');
            push_span(&mut spans, SyntaxTokenKind::StringLiteral, &line[i..end]);
            i = end;
        } else if b == b'\'' && supports_single_quote_string(lang, bytes, i) {
            let end = scan_quoted(bytes, i, b'\'');
            push_span(&mut spans, SyntaxTokenKind::StringLiteral, &line[i..end]);
            i = end;
        } else if b.is_ascii_digit() {
            let end = scan_number(bytes, i);
            push_span(&mut spans, SyntaxTokenKind::Number, &line[i..end]);
            i = end;
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let mut end = i + 1;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            let word = &line[i..end];
            if lang == CodeLanguage::Rust && bytes.get(end) == Some(&b'!') {
                end += 1;
                push_span(&mut spans, SyntaxTokenKind::TypeOrMacro, &line[i..end]);
            } else if is_keyword(lang, word) {
                push_span(&mut spans, SyntaxTokenKind::Keyword, word);
            } else if word.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                push_span(&mut spans, SyntaxTokenKind::TypeOrMacro, word);
            } else {
                push_span(&mut spans, SyntaxTokenKind::Plain, word);
            }
            i = end;
        } else if b.is_ascii_punctuation() {
            push_span(&mut spans, SyntaxTokenKind::Punctuation, &line[i..i + 1]);
            i += 1;
        } else {
            let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
            push_span(&mut spans, SyntaxTokenKind::Plain, &line[i..i + ch_len]);
            i += ch_len;
        }
    }
    spans
}

fn push_span(spans: &mut Vec<SyntaxSpan>, kind: SyntaxTokenKind, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.kind == kind
    {
        last.text.push_str(text);
        return;
    }
    spans.push(SyntaxSpan {
        text: text.to_owned(),
        kind,
    });
}

fn is_line_comment(lang: CodeLanguage, rest: &str) -> bool {
    match lang {
        CodeLanguage::Rust
        | CodeLanguage::TypeScript
        | CodeLanguage::Swift
        | CodeLanguage::Kotlin
        | CodeLanguage::Json => rest.starts_with("//"),
        CodeLanguage::Python | CodeLanguage::Shell => rest.starts_with('#'),
        CodeLanguage::PlainText => false,
    }
}

fn supports_single_quote_string(lang: CodeLanguage, bytes: &[u8], start: usize) -> bool {
    match lang {
        CodeLanguage::TypeScript | CodeLanguage::Python | CodeLanguage::Shell => true,
        CodeLanguage::Rust | CodeLanguage::Swift | CodeLanguage::Kotlin => {
            (start + 2 < bytes.len() && bytes[start + 1] != b'\\' && bytes[start + 2] == b'\'')
                || (start + 3 < bytes.len()
                    && bytes[start + 1] == b'\\'
                    && bytes[start + 3] == b'\'')
        }
        CodeLanguage::Json | CodeLanguage::PlainText => false,
    }
}

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
        } else if bytes[i] == quote {
            return i + 1;
        } else {
            i += 1;
        }
    }
    bytes.len()
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphanumeric()
            || b == b'_'
            || (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            i += 1;
        } else {
            break;
        }
    }
    i
}

const RUST_KW: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while",
];
const TS_KW: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "interface",
    "let",
    "new",
    "null",
    "of",
    "return",
    "switch",
    "throw",
    "true",
    "try",
    "type",
    "undefined",
    "var",
    "while",
];
const PY_KW: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "False", "finally", "for", "from", "if", "import", "in", "is", "lambda",
    "None", "not", "or", "pass", "raise", "return", "True", "try", "while", "with", "yield",
];
const SWIFT_KW: &[&str] = &[
    "actor",
    "as",
    "async",
    "await",
    "break",
    "case",
    "class",
    "continue",
    "default",
    "defer",
    "else",
    "enum",
    "extension",
    "false",
    "for",
    "func",
    "guard",
    "if",
    "import",
    "in",
    "init",
    "let",
    "nil",
    "private",
    "protocol",
    "public",
    "return",
    "self",
    "static",
    "struct",
    "switch",
    "throw",
    "throws",
    "true",
    "try",
    "var",
    "where",
    "while",
];
const KOTLIN_KW: &[&str] = &[
    "abstract",
    "as",
    "break",
    "class",
    "companion",
    "const",
    "continue",
    "data",
    "else",
    "enum",
    "false",
    "for",
    "fun",
    "if",
    "import",
    "in",
    "interface",
    "is",
    "null",
    "object",
    "override",
    "package",
    "private",
    "public",
    "return",
    "sealed",
    "suspend",
    "this",
    "throw",
    "true",
    "try",
    "val",
    "var",
    "when",
    "while",
];
const SHELL_KW: &[&str] = &[
    "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if", "in",
    "local", "readonly", "return", "then", "until", "while",
];

fn is_keyword(lang: CodeLanguage, word: &str) -> bool {
    let table: &[&str] = match lang {
        CodeLanguage::Rust => RUST_KW,
        CodeLanguage::TypeScript => TS_KW,
        CodeLanguage::Python => PY_KW,
        CodeLanguage::Swift => SWIFT_KW,
        CodeLanguage::Kotlin => KOTLIN_KW,
        CodeLanguage::Json => &["true", "false", "null"],
        CodeLanguage::Shell => SHELL_KW,
        CodeLanguage::PlainText => &[],
    };
    table.contains(&word)
}
