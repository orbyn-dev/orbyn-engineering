//! Reading a repository's issue templates through a contents API (docs/issues.md, "As built (#1548)"): the parts a
//! markdown template carries, and nothing else. GitHub and Forgejo keep their templates in repository files, one file
//! per template, and both answer a folder listing and one base64 body per file, so the shape is read once here.
//!
//! This is not a YAML reader: a markdown template's front matter is three `key: value` lines, and a `.yml`/`.yaml`
//! issue form is skipped rather than half-read. Everything here is the repository's text, as untrusted as any issue
//! text: it is cut to the limits below and never parsed for instructions.

use base64::Engine as _;

/// The most characters of a template's name and of its description that are kept, the most label names it carries,
/// and the most characters of each. All of it is the tracker's text and is cut, never trusted to be short.
pub(crate) const MAX_TEMPLATE_NAME_CHARS: usize = 256;
pub(crate) const MAX_TEMPLATE_LABELS: usize = 50;
pub(crate) const MAX_TEMPLATE_LABEL_CHARS: usize = 200;

/// True when a name is one markdown template file in a template folder: a single path segment ending `.md`, which is
/// what the folder's listing offers and what a create names. A `.yml`/`.yaml` issue form needs a YAML reader Orbyn
/// does not carry and is a form, not a body, so it is no template; `config.yml` is not a template at all; and a name
/// with a `/` in it is a path into another folder rather than a file this folder holds. Both forges hold one file per
/// template in one folder, so one rule decides every read of one id (docs/issues.md, "As built (#1548)").
pub(crate) fn template_file(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && name.to_ascii_lowercase().ends_with(".md")
}

/// The parts of a markdown issue template's front matter this reader carries: its name, its one-line description
/// and its label names. Nothing else in the block is read.
#[derive(Default)]
pub(crate) struct TemplateHeader {
    pub(crate) name: Option<String>,
    pub(crate) about: Option<String>,
    pub(crate) labels: Vec<String>,
}

impl TemplateHeader {
    /// One line of the front matter block, as one `key: value` pair. A key this reader does not carry, an indented
    /// continuation and a line without a colon are all dropped rather than guessed, and so is a value that is an
    /// unquoted block-scalar header: that names a block on the following lines, not a scalar.
    fn read(&mut self, line: &str) {
        if line.starts_with([' ', '\t']) {
            return;
        }
        let Some((key, value)) = line.split_once(':') else {
            return;
        };
        let Some(value) = scalar(value) else {
            return;
        };
        match key.trim() {
            "name" => self.name = one_line(value, MAX_TEMPLATE_NAME_CHARS),
            "about" => self.about = one_line(value, MAX_TEMPLATE_NAME_CHARS),
            "labels" => self.labels = label_names(value),
            _ => {}
        }
    }
}

/// One front matter value as the file means it: trimmed, and without a matching pair of `'` or `"` around the whole
/// value, which the templates of both forges write around every one.
///
/// A quoted value carrying the escape syntax of its own quoting answers `None` instead: a `\` inside a `"` pair
/// (YAML's double-quoted escapes, as in `"help\u0020wanted"`) and a doubled `''` inside a `'` pair (as in
/// `'Can''t start'`) each stand for a character this reader does not decode, and stripping only the outer quotes
/// would put the backslash or the doubled apostrophe into a name or a label name. This is not a YAML reader, so an
/// escape is dropped rather than guessed; an unquoted value and a quoted value without an escape are carried as they
/// are.
fn unquoted(value: &str) -> Option<&str> {
    let value = value.trim();
    let bytes = value.as_bytes();
    let paired =
        bytes.len() >= 2 && matches!(bytes[0], b'\'' | b'"') && bytes[bytes.len() - 1] == bytes[0];
    if !paired {
        return Some(value);
    }
    let inner = &value[1..value.len() - 1];
    let escaped = if bytes[0] == b'"' {
        inner.contains('\\')
    } else {
        inner.contains("''")
    };
    (!escaped).then_some(inner)
}

/// True for a YAML block-scalar header: `|` or `>` with at most one chomping modifier (`+`/`-`) and at most one
/// indentation digit (`1`-`9`), in either order, as in `|-`, `>+`, `|2` or `>-2`, and with an optional inline comment
/// after it, as in `> # what this is`, which a space or a tab separates. That header opens a block whose text is on
/// the following, indented lines. This reader keeps one `key: value` line each and reads no block (an indented
/// continuation is already dropped), so the header is not a value: kept as one it would put a `|` or `>-` into a
/// template's name or description, or the raw `> # ...` line, and hide the file name a rejected `name` falls back to.
fn block_scalar_header(value: &str) -> bool {
    let Some(rest) = value.strip_prefix(['|', '>']) else {
        return false;
    };
    // The modifiers end at the first space or tab; what follows is nothing or an inline comment.
    let (modifiers, after) = match rest.find([' ', '\t']) {
        Some(at) => rest.split_at(at),
        None => (rest, ""),
    };
    if !after.trim().is_empty() && !after.trim_start().starts_with('#') {
        return false;
    }
    let (mut chomp, mut indent) = (false, false);
    for modifier in modifiers.chars() {
        match modifier {
            '+' | '-' if !chomp => chomp = true,
            '1'..='9' if !indent => indent = true,
            _ => return false,
        }
    }
    true
}

/// True for a YAML flow collection: an unquoted value that opens with `[`, as in `labels: [bug, ui]`, or with `{`, as
/// in `labels: {bug: ui}`. Its values sit on that one line but reading them means parsing the brackets or braces and
/// the commas between them as YAML, and this reader parses none. Kept as one scalar the line is not the label names
/// either: `labels: [bug, ui]` would be split on the comma into `[bug` and `ui]`, and `labels: {bug: ui, help: wanted}`
/// into `{bug: ui` and `help: wanted}`, putting brackets or braces into label names and turning one unsupported
/// collection into several wrong values. The whole shape is dropped, exactly as an escape and a block-scalar header
/// are.
fn flow_collection(value: &str) -> bool {
    value.starts_with(['[', '{'])
}

/// One front matter value, or `None` when it is an unquoted block-scalar header, which names a block on the following
/// lines, or an unquoted flow collection, which names a list or a map this reader does not parse: neither is a value.
/// The whole value is checked before its quotes come off and before a `labels` value is split on its commas, so its
/// quoting decides: a quoted `"|"` is one scalar, `labels: '|'` names the label `|`, and `name: |` names no name at
/// all; a quoted `'[bug, ui]'` or `'{bug: ui}'` is the one scalar it spells, while an unquoted `labels: [bug, ui]` or
/// `labels: {bug: ui}` names no labels.
fn scalar(value: &str) -> Option<&str> {
    let value = value.trim();
    let quoted = value.starts_with(['\'', '"']);
    if !quoted && (block_scalar_header(value) || flow_collection(value)) {
        return None;
    }
    Some(value)
}

/// One front matter value as a line of at most `chars` characters, or `None` when it is empty or carries an escape
/// this reader does not decode.
fn one_line(value: &str, chars: usize) -> Option<String> {
    let value: String = unquoted(value)?.trim().chars().take(chars).collect();
    (!value.is_empty()).then_some(value)
}

/// The label names one `labels: bug, ui` line lists. The whole value is one scalar, so its quotes go before the
/// commas are split: the forges' own templates write `labels: 'bug, ui'`, and splitting first would keep the quotes. A
/// quoted value with an escape in it is not carried at all rather than read as a list of its raw text.
fn label_names(value: &str) -> Vec<String> {
    let Some(value) = unquoted(value) else {
        return Vec::new();
    };
    value
        .split(',')
        .filter_map(|label| one_line(label, MAX_TEMPLATE_LABEL_CHARS))
        .take(MAX_TEMPLATE_LABELS)
        .collect()
}

/// One markdown issue template split into its front matter and its body. The block is the file's first lines,
/// opened and closed by a line that is exactly `---`; a file without a closed block is all body, because an
/// unterminated block is not front matter. This is not a YAML reader: three keys are read, one `key: value` line
/// each, and a `.yml` issue form is skipped rather than half-read.
pub(crate) fn markdown_template(file: &str) -> (TemplateHeader, &str) {
    let Some(rest) = file
        .strip_prefix("---\r\n")
        .or_else(|| file.strip_prefix("---\n"))
    else {
        return (TemplateHeader::default(), file);
    };
    let mut header = TemplateHeader::default();
    let mut at = file.len() - rest.len();
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return (header, &file[at + line.len()..]);
        }
        header.read(line.trim_end_matches(['\r', '\n']));
        at += line.len();
    }
    (TemplateHeader::default(), file)
}

/// A contents answer's base64 body as bytes. Both forges wrap it in newlines, so the wrapping goes first; a body that
/// is not base64 text is `None` and that one file is skipped.
pub(crate) fn decoded(content: &str) -> Option<Vec<u8>> {
    let packed: String = content.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(packed)
        .ok()
}

/// A file path from a contents listing, with every `/`-separated segment percent-encoded.
///
/// A template's file name is whatever the repository called it, and one may hold a `%`, a `#`, a `?`, a space or a
/// character outside ASCII. A contents endpoint is a URL path, so `#` would start a fragment, `?` a query and a lone
/// `%` an escape the URL parser refuses: the read would go to another path or fail before it is sent, and one such
/// file would fail the whole template read. A segment keeps its `/` separators and every unreserved character, so
/// `bug_report.md` is unchanged.
pub(crate) fn escaped_path(path: &str) -> String {
    let mut escaped = String::new();
    for (at, segment) in path.split('/').enumerate() {
        if at > 0 {
            escaped.push('/');
        }
        for byte in segment.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    escaped.push(char::from(byte));
                }
                _ => escaped.push_str(&format!("%{byte:02X}")),
            }
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_markdown_template_front_matter_gives_its_name_about_and_labels() {
        let (header, body) = markdown_template(
            "---\r\nname: \"Bug report\"\r\nabout: ''\r\nlabels: bug, , ui\nassignees: ann\n  indented: x\nTitle: never read\n---\r\n\r\nThe body\n",
        );
        assert_eq!(header.name, Some("Bug report".to_owned()));
        assert_eq!(header.about, None, "an empty value is not a description");
        assert_eq!(header.labels, vec!["bug".to_owned(), "ui".to_owned()]);
        assert_eq!(
            body, "\r\nThe body\n",
            "the block is not part of the body and the rest of the file is"
        );
    }

    #[test]
    fn a_quoted_front_matter_value_with_an_escape_is_dropped_rather_than_guessed() {
        // docs/issues.md, "As built (#1548)": an escape is dropped rather than guessed. A `"` pair's `\` escape and a
        // `'` pair's doubled apostrophe are both undecoded here, so the value is not carried at all: keeping its raw
        // text would put a backslash or a doubled apostrophe into a template name or a label name.
        let (header, _) = markdown_template(
            "---\nname: 'Can''t start'\nabout: \"help\\u0020wanted\"\nlabels: \"help\\u0020wanted\"\n---\nBody\n",
        );
        assert_eq!(
            header.name, None,
            "a doubled apostrophe is an escape this reader cannot decode, so the name falls back to the file's name"
        );
        assert_eq!(
            header.about, None,
            "a decoded escape is never produced, so an escaped description is dropped"
        );
        assert!(
            header.labels.is_empty(),
            "an escaped label value is dropped, not carried as its raw text: {:?}",
            header.labels
        );
    }

    #[test]
    fn quoted_front_matter_values_without_an_escape_are_still_carried() {
        let (header, _) = markdown_template(
            "---\r\nname: \"Bug report\"\r\nabout: 'Something is wrong'\r\nlabels: 'bug, ui'\r\n---\r\n",
        );
        assert_eq!(header.name, Some("Bug report".to_owned()));
        assert_eq!(header.about, Some("Something is wrong".to_owned()));
        assert_eq!(
            header.labels,
            vec!["bug".to_owned(), "ui".to_owned()],
            "`'bug, ui'` is one quoted scalar whose two names are split on the comma inside the quotes"
        );
    }

    #[test]
    fn a_block_scalar_header_is_not_a_front_matter_value() {
        // docs/issues.md, "As built (#1548)": this is not a YAML reader, so the `|`/`>` header that opens a block of
        // following, indented lines is dropped rather than stored as the value. Keeping it would put a `|` or `>-` in
        // a template's name or description, and would hide the file name the rejected name falls back to.
        for header in [
            "|",
            ">",
            "|-",
            ">+",
            "|2",
            ">-2",
            ">2+",
            "|9-",
            "> # what this is",
            "| # a comment",
            "|2- # a comment",
            ">\t# a tabbed comment",
            "|2\t# a tabbed comment",
        ] {
            let file =
                format!("---\nname: {header}\nabout: {header}\nlabels: {header}\n---\nBody\n");
            let (parsed, body) = markdown_template(&file);
            assert_eq!(
                parsed.name, None,
                "{header:?}: a block header is not a name, so the name falls back to the file's own name"
            );
            assert_eq!(
                parsed.about, None,
                "{header:?}: a block header is not a description"
            );
            assert!(
                parsed.labels.is_empty(),
                "{header:?}: a block header is not a label name: {:?}",
                parsed.labels
            );
            assert_eq!(body, "Body\n", "{header:?}: the block is not the body");
        }
    }

    #[test]
    fn a_quoted_scalar_that_looks_like_a_block_header_is_still_carried() {
        // A quoted value is one scalar whatever its text, so a `"|"` written in quotes is the single character `|`
        // and not the header of a block, and a quoted line that looks like a header with a comment stays that text.
        // The quoting decides for `labels` too, because the whole value is checked before its commas are split.
        let (header, _) = markdown_template("---\nname: \"|\"\nabout: '>'\n---\nBody\n");
        assert_eq!(header.name, Some("|".to_owned()));
        assert_eq!(header.about, Some(">".to_owned()));
        let (header, _) = markdown_template("---\nname: \"> # not a header\"\n---\nBody\n");
        assert_eq!(header.name, Some("> # not a header".to_owned()));
        let (header, _) = markdown_template("---\nlabels: '|'\n---\nBody\n");
        assert_eq!(
            header.labels,
            vec!["|".to_owned()],
            "a quoted `|` names the label `|`, while an unquoted `labels: |` names none"
        );
        let (header, _) = markdown_template("---\nlabels: |\n---\nBody\n");
        assert!(
            header.labels.is_empty(),
            "an unquoted `labels: |` is a block header, not a label name: {:?}",
            header.labels
        );
    }

    #[test]
    fn an_unquoted_flow_collection_is_dropped_rather_than_split() {
        // docs/issues.md, "As built (#1548)": this is not a YAML reader, so `labels: [bug, ui]` is a list and
        // `labels: {bug: ui}` a map it cannot read. Splitting the line on its commas would answer the label names
        // `[bug` and `ui]`, or `{bug: ui` and `help: wanted}`, which are not the template's labels: the whole value is
        // dropped instead, as an escape and a block-scalar header are.
        for collection in ["[bug, ui]", "{bug: ui}", "{bug: ui, help: wanted}"] {
            let file = format!(
                "---\nname: {collection}\nabout: {collection}\nlabels: {collection}\n---\nBody\n"
            );
            let (parsed, body) = markdown_template(&file);
            assert_eq!(
                parsed.name, None,
                "{collection:?}: a flow collection is not a name, so the name falls back to the file's own name"
            );
            assert_eq!(
                parsed.about, None,
                "{collection:?}: a flow collection is not a description"
            );
            assert!(
                parsed.labels.is_empty(),
                "{collection:?}: a flow collection is not label names to split on its commas: {:?}",
                parsed.labels
            );
            assert_eq!(
                body, "Body\n",
                "{collection:?}: the collection is not the body"
            );
        }
    }

    #[test]
    fn a_plain_or_quoted_scalar_is_still_split_on_its_commas() {
        // The quoting decides, exactly as it does for a block-scalar header: `labels: bug, ui` and `labels: 'bug, ui'`
        // are one scalar each and the comma inside it still separates two names. A quoted `'[bug, ui]'` or
        // `'{bug: ui}'` is the one scalar it spells, brackets, braces and all, so an unquoted flow collection is the
        // only shape dropped here.
        let (header, _) = markdown_template("---\nname: Bug report\nlabels: bug, ui\n---\nBody\n");
        assert_eq!(
            header.name,
            Some("Bug report".to_owned()),
            "a plain scalar is still a name"
        );
        assert_eq!(header.labels, vec!["bug".to_owned(), "ui".to_owned()]);
        let (header, _) = markdown_template("---\nlabels: 'bug, ui'\n---\nBody\n");
        assert_eq!(
            header.labels,
            vec!["bug".to_owned(), "ui".to_owned()],
            "`'bug, ui'` is still one quoted scalar split on its comma"
        );
        let (header, _) = markdown_template("---\nlabels: '[bug, ui]'\n---\nBody\n");
        assert_eq!(
            header.labels,
            vec!["[bug".to_owned(), "ui]".to_owned()],
            "a quoted flow list is not the shape this reader drops: it is the scalar it spells, split like any other"
        );
        let (header, _) = markdown_template("---\nlabels: '{bug: ui}'\n---\nBody\n");
        assert_eq!(
            header.labels,
            vec!["{bug: ui}".to_owned()],
            "a quoted flow map is not the shape this reader drops either: it is the one scalar it spells, with no comma to split"
        );
    }

    #[test]
    fn a_template_without_a_closed_front_matter_block_is_all_body() {
        for file in ["Just a body.\n", "---\nname: Bug\n\nstill the block\n"] {
            let (header, body) = markdown_template(file);
            assert_eq!(
                header.name, None,
                "an unterminated block is not front matter"
            );
            assert_eq!(body, file, "the whole file is the template's body");
        }
    }

    #[test]
    fn a_base64_body_keeps_its_text_and_anything_else_is_skipped() {
        // Both forges wrap the base64 in newlines; a body that is not base64 is not a template this reader can carry.
        assert_eq!(
            decoded("QnVnIHJlcG9ydAo=\n"),
            Some(b"Bug report\n".to_vec())
        );
        assert_eq!(decoded("not base64!"), None);
    }

    #[test]
    fn an_escaped_path_escapes_one_segments_url_syntax_and_keeps_its_separators() {
        assert_eq!(
            escaped_path(".github/ISSUE_TEMPLATE/bug_report.md"),
            ".github/ISSUE_TEMPLATE/bug_report.md",
            "an ordinary path is unchanged"
        );
        assert_eq!(
            escaped_path("a b/100% #?.md"),
            "a%20b/100%25%20%23%3F.md",
            "a space, a `%`, a `#` and a `?` are escaped and the `/` separators are not"
        );
        assert_eq!(
            escaped_path("é/x"),
            "%C3%A9/x",
            "a character outside ASCII is escaped by its bytes"
        );
    }
}
