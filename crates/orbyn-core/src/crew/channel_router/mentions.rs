use std::collections::HashSet;

use orbyn_contracts::CrewBotConfig;

fn compact_bot_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<String>()
        .to_ascii_lowercase()
}

fn first_word_bot_name(name: &str) -> Option<String> {
    name.split_whitespace()
        .next()
        .map(str::to_ascii_lowercase)
        .filter(|w| !w.is_empty())
}

/// Returns true if `needle` matches `bot` by exact `id`, full `name`, or space-stripped compact
/// `name` (case-insensitive).
pub(crate) fn bot_matches_identifier(bot: &CrewBotConfig, needle: &str) -> bool {
    let trimmed = needle.trim();
    if trimmed.is_empty() {
        return false;
    }
    let compact_needle = compact_bot_name(trimmed);
    bot.id.eq_ignore_ascii_case(trimmed)
        || bot.name.eq_ignore_ascii_case(trimmed)
        || (!compact_needle.is_empty() && compact_bot_name(&bot.name) == compact_needle)
}

fn is_mention_boundary_before(text: &str, at_byte: usize) -> bool {
    if at_byte == 0 {
        return true;
    }
    text[..at_byte]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{' | ',' | ';'))
}

fn is_mention_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn has_path_suffix(rest: &str) -> bool {
    let mut chars = rest.chars();
    match (chars.next(), chars.next()) {
        (Some('.' | '/'), Some(next)) => is_mention_token_char(next),
        _ => false,
    }
}

fn matches_case_insensitive_phrase(rest: &str, phrase: &str) -> Option<usize> {
    let phrase_trimmed = phrase.trim();
    if phrase_trimmed.is_empty() {
        return None;
    }
    let phrase_words: Vec<&str> = phrase_trimmed.split_whitespace().collect();
    if phrase_words.is_empty() {
        return None;
    }
    let mut cursor = 0usize;
    for (idx, word) in phrase_words.iter().enumerate() {
        if idx > 0 {
            let ws_len = rest[cursor..]
                .chars()
                .take_while(|c| c.is_whitespace())
                .map(char::len_utf8)
                .sum::<usize>();
            if ws_len == 0 {
                return None;
            }
            cursor += ws_len;
        }
        let slice = &rest[cursor..];
        let mut word_bytes = 0usize;
        let mut s_chars = slice.chars();
        let mut w_chars = word.chars();
        loop {
            match (w_chars.next(), s_chars.next()) {
                (Some(wc), Some(sc)) if wc.eq_ignore_ascii_case(&sc) => {
                    word_bytes += sc.len_utf8();
                }
                (None, _) => break,
                _ => return None,
            }
        }
        cursor += word_bytes;
    }
    let tail = &rest[cursor..];
    if tail.chars().next().is_some_and(is_mention_token_char) || has_path_suffix(tail) {
        return None;
    }
    Some(cursor)
}

/// Checks whether `text` contains a standalone `@everyone` mention (ignoring file paths/emails).
pub(super) fn has_everyone_mention(text: &str) -> bool {
    for (at_byte, ch) in text.char_indices() {
        if ch != '@' || !is_mention_boundary_before(text, at_byte) {
            continue;
        }
        let after = &text[at_byte + 1..];
        if matches_case_insensitive_phrase(after, "everyone").is_some() {
            return true;
        }
    }
    false
}

/// Resolves `@Name` / `@id` / `@"Multi Word"` / `@FirstWord` / `@CompactName` mentions in order
/// against `enabled_bots`, staying aligned with frontend `hasBotMentionInText` while ignoring file
/// references such as `@README.md` or `@src/lib.rs`.
pub(super) fn resolve_mentioned_bots<'a>(
    text: &str,
    enabled_bots: &[&'a CrewBotConfig],
) -> Vec<&'a CrewBotConfig> {
    let mut matched: Vec<&'a CrewBotConfig> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // Sort multi-word full-name candidates longest-first so `@QA Lead` wins over `@QA`.
    let mut by_name_len: Vec<&'a CrewBotConfig> = enabled_bots.to_vec();
    by_name_len.sort_by_key(|a| std::cmp::Reverse(a.name.trim().len()));

    let mut byte_idx = 0usize;
    while byte_idx < text.len() {
        let Some(rel_at) = text[byte_idx..].find('@') else {
            break;
        };
        let at_byte = byte_idx + rel_at;
        byte_idx = at_byte + 1;
        if !is_mention_boundary_before(text, at_byte) {
            continue;
        }
        let after = &text[at_byte + 1..];
        if after.is_empty() {
            break;
        }

        // 1. Quoted multi-word mention: `@"QA Lead"` or `@'QA Lead'`.
        if let Some(quote) = after.chars().next().filter(|&c| c == '"' || c == '\'') {
            let inner = &after[quote.len_utf8()..];
            if let Some(end_rel) = inner.find(quote) {
                let candidate = inner[..end_rel].trim();
                if let Some(cfg) = enabled_bots
                    .iter()
                    .find(|b| bot_matches_identifier(b, candidate))
                    .copied()
                {
                    if seen.insert(cfg.id.clone()) {
                        matched.push(cfg);
                    }
                    byte_idx = at_byte + 1 + quote.len_utf8() + end_rel + quote.len_utf8();
                    continue;
                }
            }
        }

        // 2. Unquoted full multi-word bot name match (longest name first).
        if let Some((cfg, consumed)) = by_name_len.iter().find_map(|b| {
            let trimmed = b.name.trim();
            if trimmed.contains(char::is_whitespace) {
                matches_case_insensitive_phrase(after, trimmed).map(|len| (*b, len))
            } else {
                None
            }
        }) {
            if seen.insert(cfg.id.clone()) {
                matched.push(cfg);
            }
            byte_idx = at_byte + 1 + consumed;
            continue;
        }

        // 3. Single-token mention `@token` (aligned with frontend `/(?:^|\s)@([A-Za-z0-9_-]+)(?![./A-Za-z0-9_-])/`).
        let token_len: usize = after
            .chars()
            .take_while(|c| is_mention_token_char(*c))
            .map(char::len_utf8)
            .sum();
        if token_len == 0 {
            continue;
        }
        let tail = &after[token_len..];
        if has_path_suffix(tail) {
            byte_idx = at_byte + 1 + token_len;
            continue;
        }
        let token = after[..token_len].to_ascii_lowercase();
        let found = enabled_bots
            .iter()
            .find(|b| b.id.eq_ignore_ascii_case(&token) || b.name.eq_ignore_ascii_case(&token))
            .or_else(|| {
                enabled_bots
                    .iter()
                    .find(|b| compact_bot_name(&b.name) == token)
            })
            .or_else(|| {
                let mut first_matches = enabled_bots
                    .iter()
                    .filter(|b| first_word_bot_name(&b.name).as_deref() == Some(token.as_str()));
                let first = first_matches.next()?;
                if first_matches.next().is_none() {
                    Some(first)
                } else {
                    // Ambiguous first word across multiple bots: match first only if exact prefix; avoid misrouting.
                    None
                }
            })
            .copied();
        if let Some(cfg) = found
            && seen.insert(cfg.id.clone())
        {
            matched.push(cfg);
        }
        byte_idx = at_byte + 1 + token_len;
    }

    matched
}

pub(crate) fn is_continue_command(text: &str) -> bool {
    let normalized = text
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_ascii_lowercase();
    matches!(normalized.as_str(), "continue" | "resume")
}
