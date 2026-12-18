//! Step-title cleanup, prompt detail extraction, and retry-matching helpers for `SessionPlan` sync.

use orbyn_contracts::SessionPlanStep;

pub(super) const MAX_TITLE_CHARS: usize = 200;
pub(super) const MAX_STEP_TITLE_CHARS: usize = 72;
pub(super) const MAX_FIELD_BYTES: usize = 2048;

pub(super) fn is_nonempty(field: &Option<String>) -> bool {
    field.as_deref().is_some_and(|s| !s.trim().is_empty())
}

pub(super) fn find_retry_step_index(
    steps: &[SessionPlanStep],
    owner_bot: &str,
    step_title: &str,
) -> Option<usize> {
    let target = normalize_title(step_title);
    steps.iter().rposition(|step| {
        !step.completed
            && matches!(step.status.as_deref(), Some("failed" | "cancelled"))
            && step.owner_bot.as_deref() == Some(owner_bot)
            && normalize_title(&step.title) == target
    })
}

fn normalize_title(title: &str) -> String {
    let collapsed = title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let mut s = collapsed.as_str();
    while let Some(rest) = s.strip_prefix("retry:") {
        s = rest.trim_start();
    }
    loop {
        let trimmed = s.trim_end();
        if let Some(open) = trimmed.rfind("(retry #") {
            let suffix = &trimmed[open + "(retry #".len()..];
            if let Some(digits) = suffix.strip_suffix(')')
                && !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
            {
                s = trimmed[..open].trim_end();
                continue;
            }
        }
        return trimmed.to_owned();
    }
}

fn strip_markdown_prefix(mut line: &str) -> &str {
    loop {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix('#') {
            line = rest.trim_start_matches('#');
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('>') {
            line = rest;
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            line = rest;
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("[ ] ")
            .or_else(|| trimmed.strip_prefix("[x] "))
            .or_else(|| trimmed.strip_prefix("[X] "))
        {
            line = rest;
            continue;
        }
        let digits_len = trimmed.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len > 0 {
            let after_digits = &trimmed[digits_len..];
            if let Some(rest) = after_digits
                .strip_prefix(". ")
                .or_else(|| after_digits.strip_prefix(") "))
            {
                line = rest;
                continue;
            }
        }
        return trimmed;
    }
}

fn strip_boilerplate_prefix(mut line: &str) -> &str {
    const PREFIXES: &[&str] = &[
        "task:",
        "objective:",
        "goal:",
        "prompt:",
        "please ",
        "can you ",
        "could you ",
    ];
    loop {
        let trimmed = line.trim_start();
        let lower = trimmed.to_ascii_lowercase();
        let matched = PREFIXES
            .iter()
            .find(|prefix| lower.starts_with(*prefix))
            .copied();
        if let Some(prefix) = matched {
            line = &trimmed[prefix.len()..];
            continue;
        }
        return trimmed;
    }
}

fn collapse_abs_path_token(token: &str) -> String {
    let lead_trim = token.trim_start_matches(['"', '\'', '`', '(', '[']);
    let lead_len = token.len() - lead_trim.len();
    let lead = &token[..lead_len];
    let core = lead_trim.trim_end_matches([',', '.', ':', ';', ')', ']', '"', '\'', '`']);
    let trail = &lead_trim[core.len()..];

    const UNIX_ROOTS: &[&str] = &[
        "/Users/",
        "/home/",
        "/var/",
        "/tmp/",
        "/opt/",
        "/etc/",
        "/usr/",
        "/root/",
        "/Volumes/",
        "/private/",
    ];
    let is_unix_abs = UNIX_ROOTS.iter().any(|root| core.starts_with(root));
    let is_win_abs = core.len() >= 4
        && core.as_bytes()[0].is_ascii_alphabetic()
        && core.as_bytes()[1] == b':'
        && core.as_bytes()[2] == b'\\';

    if is_unix_abs || is_win_abs {
        let trimmed_sep = core.trim_end_matches(['/', '\\']);
        if let Some(base) = trimmed_sep.rsplit(['/', '\\']).next()
            && !base.is_empty()
        {
            return format!("{lead}{base}{trail}");
        }
    }
    token.to_owned()
}

fn clean_first_line(line: &str) -> String {
    let stripped = strip_boilerplate_prefix(strip_markdown_prefix(line));
    stripped
        .split_whitespace()
        .map(collapse_abs_path_token)
        .collect::<Vec<_>>()
        .join(" ")
}

fn truncate_word_boundary(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 1 {
        return "…".to_owned();
    }
    let budget = max_chars - 1;
    let prefix: String = text.chars().take(budget).collect();
    let min_keep = budget / 3;
    let cut = prefix
        .char_indices()
        .rev()
        .find(|(idx, ch)| ch.is_whitespace() && prefix[..*idx].chars().count() >= min_keep)
        .map(|(idx, _)| prefix[..idx].trim_end_matches([' ', ',', ';', ':', '-', '—']))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| prefix.trim_end());
    format!("{cut}…")
}

fn first_cleaned_line(prompt: &str) -> Option<String> {
    prompt
        .lines()
        .map(clean_first_line)
        .find(|cleaned| !cleaned.is_empty())
}

pub(super) fn derive_step_title(prompt: &str, bot_id: &str) -> String {
    match first_cleaned_line(prompt) {
        Some(cleaned) => truncate_word_boundary(&cleaned, MAX_STEP_TITLE_CHARS),
        None => truncate_word_boundary(&format!("Delegate to @{bot_id}"), MAX_STEP_TITLE_CHARS),
    }
}

pub(super) fn derive_step_detail(prompt: &str, derived_title: &str) -> Option<String> {
    first_cleaned_line(prompt)?;
    let trimmed = prompt.trim();
    let collapsed = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() || collapsed == derived_title {
        None
    } else {
        Some(truncate_bytes(trimmed, MAX_FIELD_BYTES))
    }
}

pub(super) fn derive_plan_title(thread_title: &str, fallback: &str) -> String {
    let trimmed = thread_title.trim();
    if !trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case("new thread")
        && !trimmed.eq_ignore_ascii_case("untitled")
    {
        truncate_chars(trimmed, MAX_TITLE_CHARS)
    } else {
        truncate_chars(fallback, MAX_TITLE_CHARS)
    }
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

pub(super) fn truncate_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}
