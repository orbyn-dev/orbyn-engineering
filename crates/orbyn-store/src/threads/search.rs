//! Finding a message across threads. Every word must appear in one message, in any
//! order, ignoring case. Tokens of 3+ chars narrow candidates via the `trigram` FTS5
//! index (`thread_messages_fts`), falling back to indexed `LIKE` for shorter tokens;
//! the final word check runs here so any script folds identically.

use orbyn_contracts::{MessageHit, MessageSearch, ThreadMessage};
use rusqlite::types::Value as SqlValue;
use rusqlite::{OptionalExtension, params_from_iter};

use crate::Store;
use crate::error::{CoreError, Result};

const MIN_WORD: usize = 3;
/// These scripts have no spaces, and two characters already make a word.
const MIN_CJK_WORD: usize = 2;
const MAX_QUERY_CHARS: usize = 200;
const MAX_WORDS: usize = 16;
const DEFAULT_HITS: usize = 50;
const MAX_HITS: usize = 200;
/// How many messages one search reads, newest first.
const MAX_SCAN: usize = 50_000;
/// Characters shown on each side of a match.
const SNIPPET_SIDE: usize = 80;
const MAX_MESSAGES: usize = 1000;

/// What to search. Empty fields mean everything live.
#[derive(Clone, Debug, Default)]
pub struct SearchScope {
    pub project_id: Option<String>,
    pub thread_id: Option<String>,
    pub archived: bool,
    pub limit: Option<usize>,
}

/// One page of a message search: every match among the messages this page read, in the
/// same newest-first order the whole read returns them.
#[derive(Clone, Debug, Default)]
pub struct SearchPage {
    pub hits: Vec<MessageHit>,
    /// The words to highlight, lower-cased.
    pub words: Vec<String>,
    /// No word was long enough to search for, so nothing was searched.
    pub too_short: bool,
}

/// Where a paged search continues and what it has said so far. One loop of
/// [`Store::search_messages_page`] over one cursor returns exactly the hits and flags
/// [`Store::search_messages`] returns, in the same order.
#[derive(Clone, Debug, Default)]
pub struct SearchCursor {
    after: Option<SearchPosition>,
    scanned: usize,
    emitted: usize,
    limit: usize,
    done: bool,
    truncated: bool,
}

/// Forks can share both a timestamp and a sequence number with the parent.
/// Use the entire message key to break ties in either search path.
#[derive(Clone, Debug)]
struct SearchPosition {
    ts: String,
    seq: i64,
    thread_id: String,
    run_key: String,
    message_id: String,
}

impl SearchCursor {
    /// No message is left to read; a further page is empty.
    pub fn done(&self) -> bool {
        self.done
    }

    /// The read stopped before it could rule out more matches.
    pub fn truncated(&self) -> bool {
        self.truncated
    }
}

/// Han, Kana, Hangul and their punctuation-free extensions.
fn is_cjk(c: char) -> bool {
    matches!(u32::from(c),
        0x3040..=0x30FF | 0x31F0..=0x31FF
        | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
        | 0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF
        | 0xFF66..=0xFF9F | 0x20000..=0x323AF)
}

fn long_enough(word: &str) -> bool {
    let count = word.chars().count();
    let needed = if word.chars().any(is_cjk) {
        MIN_CJK_WORD
    } else {
        MIN_WORD
    };
    count >= needed
}

/// True when `token` can be queried via SQLite's `trigram` FTS5 tokenizer without
/// Unicode case-folding divergence: at least 3 Unicode scalar values, no NUL, and
/// every character is ASCII or caseless Unicode (covering CJK, kana, hangul, digits,
/// and punctuation while falling back to Rust `.to_lowercase()` for non-ASCII cased
/// scripts where SQLite's Unicode 6.1 folder diverges from Rust).
pub(crate) fn can_use_trigram(token: &str) -> bool {
    token.chars().count() >= MIN_WORD
        && token.chars().all(|ch| {
            !matches!(ch, '\0' | '\u{0307}')
                && (ch.is_ascii()
                    || (ch.to_lowercase().eq(std::iter::once(ch))
                        && ch.to_uppercase().eq(std::iter::once(ch))))
        })
}

/// Wraps `token` as a single quoted FTS5 phrase so operators (`AND`, `OR`, `NOT`, `NEAR`)
/// and punctuation (`-`, `*`, `:`, quotes, parens) are matched literally.
pub(crate) fn fts_trigram_phrase(token: &str) -> String {
    let mut out = String::with_capacity(token.len() + 2);
    out.push('"');
    for ch in token.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

fn fts_match_query(words: &[String]) -> Option<String> {
    let mut query = String::new();
    for word in words.iter().filter(|w| can_use_trigram(w)) {
        if !query.is_empty() {
            query.push(' ');
        }
        query.push_str(&fts_trigram_phrase(word));
    }
    (!query.is_empty()).then_some(query)
}

fn ensure_thread_exists(conn: &rusqlite::Connection, thread_id: &str) -> Result<()> {
    let exists: Option<i64> = conn
        .prepare_cached("SELECT 1 FROM threads WHERE id = ?1")?
        .query_row([thread_id], |row| row.get(0))
        .optional()?;
    if exists.is_none() {
        return Err(CoreError::NotFound("thread".into()));
    }
    Ok(())
}

/// Escapes `LIKE`'s own characters so a person's `%` is only a `%`.
fn like_pattern(word: &str) -> String {
    let mut pattern = String::with_capacity(word.len() + 2);
    pattern.push('%');
    for c in word.chars() {
        if matches!(c, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

/// The words of a query, lower-cased, each once.
fn words_of(query: &str) -> Result<Vec<String>> {
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(CoreError::Invalid("That search is too long.".into()));
    }
    let mut words: Vec<String> = Vec::new();
    for word in query.split_whitespace() {
        let word = word.to_lowercase();
        if !words.contains(&word) {
            words.push(word);
        }
    }
    if words.len() > MAX_WORDS {
        return Err(CoreError::Invalid("That search has too many words.".into()));
    }
    Ok(words)
}

/// The text around the first word found, cut on character boundaries.
fn snippet(text: &str, lowered: &str, words: &[String]) -> String {
    let at = words
        .iter()
        .filter_map(|word| lowered.find(word.as_str()))
        .min()
        .unwrap_or(0);
    // Lower-casing can change a character's length, so go by characters.
    let total = text.chars().count();
    let hit = lowered[..at].chars().count().min(total);
    let start = hit.saturating_sub(SNIPPET_SIDE);
    let end = (hit + SNIPPET_SIDE * 2).min(total);
    let body: String = text.chars().skip(start).take(end - start).collect();
    let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let lead = if start > 0 { "…" } else { "" };
    let tail = if end < total { "…" } else { "" };
    format!("{lead}{body}{tail}")
}

impl Store {
    /// The messages of one run, in order, whole. Only user/assistant message text is
    /// indexed here; tool calls, tool output and reasoning are not. Used to capture
    /// selected finished turns for a worker's bounded history.
    pub fn run_messages(&self, run_id: &str, limit: usize) -> Result<Vec<ThreadMessage>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT message_id, seq, role, ts, text FROM thread_messages
             WHERE run_key = ?1
               AND NOT (role = 'user' AND LTRIM(text, ' ' || char(9) || char(10) || char(13)) LIKE '<crew-chief-nudge%')
             ORDER BY seq ASC LIMIT ?2",
        )?;
        let limit = i64::try_from(limit.clamp(1, 100)).unwrap_or(1);
        let rows = statement.query_map(rusqlite::params![run_id, limit], |row| {
            Ok(ThreadMessage {
                message_id: row.get(0)?,
                seq: row.get(1)?,
                role: row.get(2)?,
                ts: row.get(3)?,
                text: row.get(4)?,
            })
        })?;
        let messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(messages
            .into_iter()
            .filter(|m| !crate::threads::is_internal_chief_nudge_text(&m.role, &m.text))
            .collect())
    }

    /// A thread's newest messages, in order, whole.
    pub fn thread_messages(&self, thread_id: &str, limit: usize) -> Result<Vec<ThreadMessage>> {
        let conn = self.reader();
        ensure_thread_exists(&conn, thread_id)?;
        let mut statement = conn.prepare_cached(
            "SELECT message_id, seq, role, ts, text FROM thread_messages
             WHERE thread_id = ?1
               AND NOT (role = 'user' AND LTRIM(text, ' ' || char(9) || char(10) || char(13)) LIKE '<crew-chief-nudge%')
             ORDER BY seq DESC LIMIT ?2",
        )?;
        let limit = i64::try_from(limit.clamp(1, MAX_MESSAGES)).unwrap_or(1);
        let rows = statement.query_map(rusqlite::params![thread_id, limit], |row| {
            Ok(ThreadMessage {
                message_id: row.get(0)?,
                seq: row.get(1)?,
                role: row.get(2)?,
                ts: row.get(3)?,
                text: row.get(4)?,
            })
        })?;
        let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        messages.retain(|m| !crate::threads::is_internal_chief_nudge_text(&m.role, &m.text));
        messages.reverse();
        Ok(messages)
    }

    /// One message of a thread by id. The Counterexamples provenance check uses this to prove
    /// that the correction a scenario cites belongs to the thread and project it names.
    pub fn thread_message(
        &self,
        thread_id: &str,
        message_id: &str,
    ) -> Result<Option<ThreadMessage>> {
        let conn = self.reader();
        ensure_thread_exists(&conn, thread_id)?;
        let mut statement = conn.prepare_cached(
            "SELECT message_id, seq, role, ts, text FROM thread_messages
             WHERE thread_id = ?1 AND message_id = ?2 LIMIT 1",
        )?;
        let mut rows = statement.query_map(rusqlite::params![thread_id, message_id], |row| {
            Ok(ThreadMessage {
                message_id: row.get(0)?,
                seq: row.get(1)?,
                role: row.get(2)?,
                ts: row.get(3)?,
                text: row.get(4)?,
            })
        })?;
        Ok(rows.next().transpose()?)
    }

    /// Reads up to `rows` messages from the cursor and returns every match among them.
    /// The cursor carries the position, the hit limit and the flags, so a loop of
    /// pages fits together as the same matches, in the same order, as one whole read.
    pub fn search_messages_page(
        &self,
        query: &str,
        scope: &SearchScope,
        cursor: &mut SearchCursor,
        rows: usize,
    ) -> Result<SearchPage> {
        let words = words_of(query)?;
        if !words.iter().any(|word| long_enough(word)) {
            cursor.done = true;
            return Ok(SearchPage {
                hits: Vec::new(),
                words,
                too_short: true,
            });
        }
        if cursor.done {
            return Ok(SearchPage {
                hits: Vec::new(),
                words,
                too_short: false,
            });
        }
        if cursor.limit == 0 {
            cursor.limit = scope.limit.unwrap_or(DEFAULT_HITS).clamp(1, MAX_HITS);
        }
        let unscanned = MAX_SCAN.saturating_sub(cursor.scanned);
        if unscanned == 0 {
            cursor.done = true;
            cursor.truncated = true;
            return Ok(SearchPage {
                hits: Vec::new(),
                words,
                too_short: false,
            });
        }
        let rows = rows.max(1).min(unscanned);

        let fts_match = fts_match_query(&words);
        let fts_used = fts_match.is_some();
        let (mut sql, mut values) = if let Some(match_expr) = fts_match {
            (
                String::from(
                    "SELECT m.thread_id, t.title, t.project_id, m.message_id, m.seq, m.role, m.ts, m.text, m.run_key
                     FROM thread_messages_fts
                     JOIN thread_messages_fts_map fm ON fm.fts_id = thread_messages_fts.rowid
                     JOIN thread_messages m
                       ON m.thread_id = fm.thread_id
                      AND m.run_key = fm.run_key
                      AND m.message_id = fm.message_id
                     JOIN threads t ON t.id = m.thread_id
                     WHERE thread_messages_fts MATCH ?
                       AND (t.archived_at IS NOT NULL) = ?
                       AND NOT (m.role = 'user' AND LTRIM(m.text, ' ' || char(9) || char(10) || char(13)) LIKE '<crew-chief-nudge%')",
                ),
                vec![SqlValue::from(match_expr), SqlValue::from(scope.archived)],
            )
        } else {
            (
                String::from(
                    "SELECT m.thread_id, t.title, t.project_id, m.message_id, m.seq, m.role, m.ts, m.text, m.run_key
                     FROM thread_messages m JOIN threads t ON t.id = m.thread_id
                     WHERE (t.archived_at IS NOT NULL) = ?
                       AND NOT (m.role = 'user' AND LTRIM(m.text, ' ' || char(9) || char(10) || char(13)) LIKE '<crew-chief-nudge%')",
                ),
                vec![SqlValue::from(scope.archived)],
            )
        };
        if let Some(project) = &scope.project_id {
            sql.push_str(" AND t.project_id = ?");
            values.push(project.clone().into());
        }
        if let Some(thread) = &scope.thread_id {
            sql.push_str(" AND m.thread_id = ?");
            values.push(thread.clone().into());
        }
        for word in words
            .iter()
            .filter(|word| word.is_ascii() && !(fts_used && can_use_trigram(word)))
        {
            sql.push_str(" AND m.text LIKE ? ESCAPE '\\'");
            values.push(like_pattern(word).into());
        }
        if let Some(pos) = &cursor.after {
            sql.push_str(
                " AND ((m.ts, m.seq) < (?, ?) OR
                       ((m.ts, m.seq) = (?, ?) AND (m.thread_id, m.run_key, m.message_id) > (?, ?, ?)))",
            );
            values.extend([
                SqlValue::from(pos.ts.clone()),
                pos.seq.into(),
                SqlValue::from(pos.ts.clone()),
                pos.seq.into(),
                pos.thread_id.clone().into(),
                pos.run_key.clone().into(),
                pos.message_id.clone().into(),
            ]);
        }
        // Match the order of the time index and its implicit primary-key suffix.
        sql.push_str(
            " ORDER BY m.ts DESC, m.seq DESC, m.thread_id, m.run_key, m.message_id LIMIT ?",
        );
        values.push(SqlValue::from(i64::try_from(rows).unwrap_or(i64::MAX)));

        let conn = self.reader();
        let mut statement = conn.prepare(&sql)?;
        let mut read_rows = statement.query(params_from_iter(values))?;
        let mut page = SearchPage {
            hits: Vec::new(),
            words,
            too_short: false,
        };
        let mut read = 0usize;
        let mut at_limit = false;
        while let Some(row) = read_rows.next()? {
            read += 1;
            let ts: String = row.get(6)?;
            let seq: i64 = row.get(4)?;
            // Only a full page can have a continuation. Advance even if this
            // last candidate is rejected by the exact substring check below.
            if read == rows {
                cursor.after = Some(SearchPosition {
                    ts: ts.clone(),
                    seq,
                    thread_id: row.get(0)?,
                    run_key: row.get(8)?,
                    message_id: row.get(3)?,
                });
            }
            let role: String = row.get(5)?;
            let text: String = row.get(7)?;
            if crate::threads::is_internal_chief_nudge_text(&role, &text) {
                continue;
            }
            let lowered = text.to_lowercase();
            if !page
                .words
                .iter()
                .all(|word| lowered.contains(word.as_str()))
            {
                continue;
            }
            if cursor.emitted + page.hits.len() == cursor.limit {
                at_limit = true;
                break;
            }
            page.hits.push(MessageHit {
                thread_id: row.get(0)?,
                thread_title: row.get(1)?,
                project_id: row.get(2)?,
                message_id: row.get(3)?,
                seq,
                role,
                ts,
                snippet: snippet(&text, &lowered, &page.words),
            });
        }
        cursor.scanned += read;
        cursor.emitted += page.hits.len();
        if at_limit {
            cursor.truncated = true;
            cursor.done = true;
        } else if read < rows || cursor.scanned >= MAX_SCAN {
            cursor.done = true;
            cursor.truncated |= cursor.scanned >= MAX_SCAN;
        }
        Ok(page)
    }

    pub fn search_messages(&self, query: &str, scope: &SearchScope) -> Result<MessageSearch> {
        let mut cursor = SearchCursor::default();
        // One whole read fits in the first page, so its words and `too_short` hold for
        // the rest; only a later page can add hits.
        let first = self.search_messages_page(query, scope, &mut cursor, MAX_SCAN)?;
        let (mut hits, words, too_short) = (first.hits, first.words, first.too_short);
        while !cursor.done() {
            hits.extend(
                self.search_messages_page(query, scope, &mut cursor, MAX_SCAN)?
                    .hits,
            );
        }
        Ok(MessageSearch {
            hits,
            words,
            too_short,
            truncated: cursor.truncated(),
        })
    }
}

#[cfg(test)]
#[path = "fts/tests.rs"]
mod fts_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_minimum_depends_on_the_script() {
        for short in ["a", "ab", "好", "の"] {
            assert!(!long_enough(short), "{short}");
        }
        for fine in ["abc", "修复", "ログ", "검색", "aé1"] {
            assert!(long_enough(fine), "{fine}");
        }
    }

    #[test]
    fn like_characters_stay_literal() {
        assert_eq!(like_pattern("50%_a\\b"), "%50\\%\\_a\\\\b%");
    }

    #[test]
    fn words_repeat_once_and_long_queries_are_refused() {
        assert_eq!(words_of("Fix fix  LOGIN").unwrap(), ["fix", "login"]);
        assert!(words_of(&"a".repeat(201)).is_err());
        let many = (0..17)
            .map(|n| format!("w{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(words_of(&many).is_err());
    }

    #[test]
    fn a_snippet_centres_on_the_match_and_never_splits_a_character() {
        let text = format!("{}NEEDLE{}", "é".repeat(300), "ß".repeat(300));
        let lowered = text.to_lowercase();
        let shown = snippet(&text, &lowered, &["needle".to_owned()]);
        assert!(shown.starts_with('…') && shown.ends_with('…'));
        assert!(shown.contains("NEEDLE"));
        assert_eq!(snippet("short", "short", &["short".to_owned()]), "short");
        // A letter whose lower case is longer must not shift the cut past the text.
        let turkish = "İ".repeat(10);
        let lowered = turkish.to_lowercase();
        assert!(!snippet(&turkish, &lowered, &["i".to_owned()]).is_empty());
    }

    #[test]
    fn fts_quoting_escapes_operators_and_quotes_and_gates_short_tokens() {
        assert!(!can_use_trigram("ab"));
        assert!(!can_use_trigram("登录"));
        assert!(!can_use_trigram("a\0bc"));
        assert!(!can_use_trigram(&"İst".to_lowercase()));
        assert!(!can_use_trigram("აბგ"));
        assert!(!can_use_trigram("ééi"));
        assert!(can_use_trigram("abc"));
        assert!(can_use_trigram("登录页"));
        assert_eq!(fts_trigram_phrase("AND"), "\"AND\"");
        assert_eq!(fts_trigram_phrase("a\"b"), "\"a\"\"b\"");
        assert_eq!(
            fts_match_query(&["ok".into(), "foo:bar".into(), "not".into()]),
            Some("\"foo:bar\" \"not\"".into())
        );
        assert_eq!(fts_match_query(&["登录".into(), "ok".into()]), None);
    }

    #[test]
    fn thread_messages_existence_check_returns_not_found_and_fts_plan_uses_vtab() {
        let dir = crate::testing::TempDir::new();
        let store = Store::open(&dir.path().join("search.sqlite3"), "epoch").unwrap();
        assert!(matches!(
            store.thread_messages("missing", 10),
            Err(CoreError::NotFound(_))
        ));
        assert!(matches!(
            store.thread_message("missing", "m1"),
            Err(CoreError::NotFound(_))
        ));
        let conn = store.reader();
        let mut stmt = conn
            .prepare(
                "EXPLAIN QUERY PLAN
                 SELECT m.thread_id, t.title, t.project_id, m.message_id, m.seq, m.role, m.ts, m.text
                 FROM thread_messages_fts
                 JOIN thread_messages_fts_map fm ON fm.fts_id = thread_messages_fts.rowid
                 JOIN thread_messages m
                   ON m.thread_id = fm.thread_id AND m.run_key = fm.run_key AND m.message_id = fm.message_id
                 JOIN threads t ON t.id = m.thread_id
                 WHERE thread_messages_fts MATCH '\"needle\"' AND (t.archived_at IS NOT NULL) = 0
                 ORDER BY m.ts DESC, m.seq DESC LIMIT 50",
            )
            .unwrap();
        let plan: Vec<String> = stmt
            .query_map([], |r| r.get(3))
            .unwrap()
            .map(std::result::Result::unwrap)
            .collect();
        let joined = plan.join("\n");
        assert!(
            joined.contains("VIRTUAL TABLE INDEX"),
            "expected FTS5 virtual table index:\n{joined}"
        );
        assert!(
            !joined.contains("SCAN m"),
            "must not full-scan thread_messages:\n{joined}"
        );
    }
}
