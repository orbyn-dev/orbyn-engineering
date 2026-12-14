/// A shim that hands off to a shell would put arguments back through its parser,
/// which is what following a shim exists to avoid.
fn is_shell_host(file: &str) -> bool {
    let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
    let name = name.to_ascii_lowercase();
    let Some(stem) = name.strip_suffix(".exe") else {
        return false;
    };
    [
        "cmd",
        "powershell",
        "pwsh",
        "wscript",
        "cscript",
        "bash",
        "sh",
        "mshta",
    ]
    .contains(&stem)
}

/// Whether a shim path is a payload this resolver may start itself: a script or
/// program, never `node.exe` (the host it runs) or a shell that would parse the
/// arguments again.
fn is_launchable(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    [".js", ".cjs", ".mjs", ".exe"]
        .iter()
        .any(|ext| lower.ends_with(ext))
        && !lower.ends_with("node.exe")
        && !is_shell_host(&lower)
}

/// Finds the wrapped script in an npm-style `.cmd` shim. npm writes the path two
/// ways: quoted after `%dp0%\` or `%~dp0\` (pnpm's shape too, climbing into its
/// store), or into a variable first as `SET "<NAME>=%~dp0<path>"` and launched
/// as `"%NAME%"`. The placeholder is a cmd.exe variable, so it is matched in any
/// case. The result is relative to the shim's folder.
pub fn parse_cmd_shim(text: &str) -> Option<String> {
    // ASCII lowercasing keeps every byte offset, so a match on the lowercased
    // copy points at the same candidate in the original text.
    let lower = text.to_ascii_lowercase();
    for marker in ["\"%dp0%\\", "\"%~dp0\\", "\"%dp0%/", "\"%~dp0/"] {
        for (start, _) in lower.match_indices(marker) {
            let rest = &text[start + marker.len()..];
            // An occurrence no quote ever closes must not swallow the later
            // ones: the shim may still launch a script it assigns.
            let Some(end) = rest.find('"') else {
                continue;
            };
            let candidate = &rest[..end];
            if is_launchable(candidate) {
                return Some(candidate.replace('\\', std::path::MAIN_SEPARATOR_STR));
            }
        }
    }
    assigned_script(text)
}

/// What a shim set a variable that a later command line expands to.
#[derive(Clone, Debug, PartialEq, Eq)]
enum AssignedValue {
    /// A local payload this resolver may start itself: a native program launched
    /// directly, or JavaScript the Node host runs as its argument.
    Script(String),
    /// The Node host that runs the payload argument, `node.exe` or `node`.
    Host,
    /// A value this resolver does not follow: a shell, an unsupported file, a
    /// path outside the shim's folder, or a name left ambiguous by a conditional
    /// assignment. A launch that depends on it is refused.
    Unfollowable,
}

/// The script a shim sets in a variable before launching it. npm's own npx.cmd
/// and npm.cmd write `SET "NODE_EXE=%~dp0\node.exe"` and a prefix helper before the
/// CLI, then launch the CLI in the file's last command line.
///
/// A `SET` outside an `IF`/`FOR` block replaces the variable's earlier value,
/// even when the new value is not launchable: a shim that supersedes `old.js`
/// with an unsupported path is refused rather than followed to the stale script.
/// A `SET` inside a block may not run, so the name keeps its earlier value only
/// while the conditional value would launch the same thing. A conditional
/// assignment naming a different payload, or the Node host in place of one,
/// leaves the name ambiguous and a launch of it is refused; a value this
/// resolver cannot follow at all does not replace the file's own payload (npm's
/// conditional prefix fallback relies on that). The launch is the last command
/// line that expands a variable the file set; its first reference names the
/// program, so a helper launched before the payload cannot win by assignment
/// order. The Node host loads its payload as JavaScript, so naming a native
/// executable as its argument is refused rather than started as itself.
fn assigned_script(text: &str) -> Option<String> {
    let mut depth = 0usize;
    let mut assigned: Vec<(String, AssignedValue)> = Vec::new();
    let mut launched: Option<Option<String>> = None;
    for line in text.lines() {
        let line = without_echo_prefix(line);
        if let Some((name, value)) = set_assignment(line) {
            apply_assignment(&mut assigned, name, value, depth > 0);
        } else {
            // The line loop reads a `SET` that starts its line; one written after
            // the guard's opening parenthesis is read here as conditional.
            for (command, conditional) in line_commands(line, depth) {
                if conditional && let Some((name, value)) = set_assignment(command) {
                    apply_assignment(&mut assigned, name, value, true);
                }
            }
            if let Some(target) = launch_target(line, &assigned) {
                launched = Some(target);
            }
        }
        depth = block_depth(depth, line);
    }
    launched?
}

/// Records what a `SET` assignment means for a later launch.
fn apply_assignment(
    assigned: &mut Vec<(String, AssignedValue)>,
    name: &str,
    value: &str,
    conditional: bool,
) {
    let name = name.to_ascii_lowercase();
    let value = assigned_value(value);
    match assigned.iter_mut().find(|(known, _)| *known == name) {
        Some((_, current)) if !conditional => *current = value,
        Some((_, current)) if followable(&value) && value != *current => {
            *current = AssignedValue::Unfollowable;
        }
        Some(_) => {}
        None if !conditional => assigned.push((name, value)),
        None => {}
    }
}

/// What a `SET` value means for a launch that expands it.
fn assigned_value(value: &str) -> AssignedValue {
    if let Some(script) = dp0_script(value) {
        return AssignedValue::Script(script);
    }
    if is_node_host(value) {
        return AssignedValue::Host;
    }
    AssignedValue::Unfollowable
}

/// Whether a `SET` value names the Node host, which runs the next argument
/// instead of being a payload itself.
fn is_node_host(value: &str) -> bool {
    let name = value.rsplit(['\\', '/']).next().unwrap_or(value);
    name.eq_ignore_ascii_case("node") || name.eq_ignore_ascii_case("node.exe")
}

/// Whether a payload the Node host runs is JavaScript it can load as a module.
/// A native executable assigned to such a name would be read as a module, not
/// started as itself, so a launch that depends on one is refused.
fn is_javascript_payload(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    [".js", ".cjs", ".mjs"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

/// Whether a `SET` value names something a launch can be followed through. A
/// value this resolver cannot follow is never allowed to replace one it knows.
fn followable(value: &AssignedValue) -> bool {
    !matches!(value, AssignedValue::Unfollowable)
}

/// The script a command line starts, when the line names a program through
/// variables the file set. `None` when the line starts no such command,
/// `Some(None)` when the command is ambiguous or names a value this resolver
/// does not follow, so the shim is refused rather than guessed.
fn launch_target(line: &str, assigned: &[(String, AssignedValue)]) -> Option<Option<String>> {
    if !starts_command(line) {
        return None;
    }
    let mut references = cmd_tokens(line)
        .into_iter()
        .filter_map(variable_name)
        .filter_map(|name| {
            assigned
                .iter()
                .find(|(known, _)| known.eq_ignore_ascii_case(name))
                .map(|(_, value)| value)
        });
    // The command's executable is its first reference. The Node host is the
    // executable only when the next reference is the payload it runs, so an
    // executable-valued argument after the program is not the program.
    match references.next()? {
        AssignedValue::Script(script) => Some(Some(script.clone())),
        AssignedValue::Host => match references.next() {
            // The host loads its argument as JavaScript; a native executable
            // named here would be read as a module, so the launch is refused.
            Some(AssignedValue::Script(payload)) if is_javascript_payload(payload) => {
                Some(Some(payload.clone()))
            }
            _ => Some(None),
        },
        AssignedValue::Unfollowable => Some(None),
    }
}

/// The commands a line runs in order, with whether an `IF`/`FOR` block guards
/// each one. The first command keeps the line's depth; one after an opening
/// parenthesis on the same line is conditional, as in
/// `IF <condition> (SET "NAME=value")`.
fn line_commands(line: &str, depth: usize) -> Vec<(&str, bool)> {
    let mut depth = depth;
    let mut commands = Vec::new();
    let mut start = 0usize;
    let mut quoted = false;
    for (index, character) in line.char_indices() {
        match character {
            '"' => quoted = !quoted,
            '(' if !quoted => {
                push_command(&mut commands, &line[start..index], depth);
                depth += 1;
                start = index + 1;
            }
            ')' if !quoted => {
                push_command(&mut commands, &line[start..index], depth);
                depth = depth.saturating_sub(1);
                start = index + 1;
            }
            _ => {}
        }
    }
    push_command(&mut commands, &line[start..], depth);
    commands
}

fn push_command<'a>(commands: &mut Vec<(&'a str, bool)>, command: &'a str, depth: usize) {
    if !command.trim().is_empty() {
        commands.push((command, depth > 0));
    }
}

/// A command line without its leading echo-suppression prefix. `@` only hides
/// the command from the echo stream; it changes nothing about the program, so
/// classification and tokenization both see the bare line.
fn without_echo_prefix(line: &str) -> &str {
    line.trim_start().trim_start_matches('@').trim_start()
}

/// Whether a line starts a program rather than a batch keyword, a label or the
/// closing line of a block. `SET` lines are handled before this is called, and
/// the line arrives without its echo-suppression prefix.
fn starts_command(line: &str) -> bool {
    let line = line.trim_start();
    if line.is_empty() || line.starts_with(':') || line.starts_with(')') {
        return false;
    }
    let word = line.split_ascii_whitespace().next().unwrap_or_default();
    if word.starts_with('"') || word.starts_with('%') {
        return true;
    }
    !matches!(
        word.to_ascii_lowercase().as_str(),
        "if" | "for"
            | "set"
            | "setlocal"
            | "endlocal"
            | "echo"
            | "rem"
            | "goto"
            | "exit"
            | "pause"
            | "title"
            | "cls"
            | "color"
            | "cd"
            | "chdir"
            | "pushd"
            | "popd"
            | "shift"
            | "verify"
            | "del"
            | "erase"
            | "rd"
            | "rmdir"
            | "md"
            | "mkdir"
            | "copy"
            | "xcopy"
            | "move"
            | "ren"
            | "rename"
            | "type"
            | "dir"
            | "break"
    )
}

/// The words of a command line, quotes kept. Batch operators (`&`, `|`, `<`, `>`,
/// parentheses) separate words too, so a variable matches only as a whole word
/// and never inside a larger argument.
fn cmd_tokens(line: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start = None;
    let mut quoted = false;
    for (index, character) in line.char_indices() {
        if character == '"' {
            quoted = !quoted;
            start.get_or_insert(index);
        } else if !quoted && (character.is_ascii_whitespace() || "&|<>()".contains(character)) {
            if let Some(begin) = start.take() {
                tokens.push(&line[begin..index]);
            }
        } else {
            start.get_or_insert(index);
        }
    }
    if let Some(begin) = start {
        tokens.push(&line[begin..]);
    }
    tokens
}

/// The variable a word expands, from `%NAME%` or `"%NAME%"`; a path or a partial
/// expansion is not a variable reference.
fn variable_name(word: &str) -> Option<&str> {
    let name = word
        .trim_matches('"')
        .strip_prefix('%')?
        .strip_suffix('%')?;
    (!name.is_empty() && !name.contains('%')).then_some(name)
}

/// The `IF`/`FOR` block depth after a line, counting parentheses outside quotes.
/// A `SET` inside a block is conditional and may not run.
fn block_depth(depth: usize, line: &str) -> usize {
    let mut depth = depth;
    let mut quoted = false;
    for character in line.chars() {
        match character {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// The name and value of a `SET` line, written `SET "NAME=value"` or
/// `SET NAME=value`. Every other `SET` form (`/A`, `/P`) names no variable.
fn set_assignment(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    if !line.get(..3)?.eq_ignore_ascii_case("set") {
        return None;
    }
    let rest = line[3..].trim_start();
    let assignment = match rest.strip_prefix('"') {
        Some(quoted) => &quoted[..quoted.rfind('"')?],
        None => rest.trim_end(),
    };
    let (name, value) = assignment.split_once('=')?;
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    (plain && !value.contains('"')).then_some((name, value))
}

/// The path a `SET` value names inside the shim's folder, from `%~dp0` (or
/// `%dp0%`) and a relative path to a launchable file. The placeholder is a
/// cmd.exe variable, so it is matched in any case. A drive or UNC path here
/// would leave the folder, so it is refused rather than followed by accident.
fn dp0_script(value: &str) -> Option<String> {
    let rest = dp0_placeholder(value)?;
    let relative = rest
        .strip_prefix('\\')
        .or_else(|| rest.strip_prefix('/'))
        .unwrap_or(rest);
    let drive = relative
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && relative.as_bytes().get(1) == Some(&b':');
    let rooted = matches!(relative.chars().next(), Some('\\' | '/')) || drive;
    let relative = relative.replace('\\', std::path::MAIN_SEPARATOR_STR);
    (!rooted && is_launchable(&relative)).then_some(relative)
}

/// The part of a `SET` value after its leading `%~dp0` or `%dp0%`. cmd.exe
/// expands variable names in any case, so the placeholder is matched that way.
fn dp0_placeholder(value: &str) -> Option<&str> {
    for placeholder in ["%~dp0", "%dp0%"] {
        if let Some(head) = value.get(..placeholder.len())
            && head.eq_ignore_ascii_case(placeholder)
        {
            return Some(&value[placeholder.len()..]);
        }
    }
    None
}
