//! Trigram FTS5 parity, trigger sync, upgrade backfill, and scaling benchmarks (#4800).

use std::path::Path;
use std::time::Instant;

use orbyn_contracts::{AgUiEvent, MemoryScope, MemoryStatus, RunState};
use rusqlite::{Connection, params};

use crate::Store;
use crate::migrations::MIGRATIONS;
use crate::projects::memory::{MemoryFilter, NewMemory, RULE_PROPOSAL_SAVED_BY};
use crate::testing::TempDir;
use crate::tests::{fixture, running, thread_in};
use crate::threads::search::{SearchCursor, SearchScope};

fn say(s: &Store, rid: &str, mid: &str, role: &str, deltas: &[&str]) {
    let ev = AgUiEvent::TextMessageStart {
        message_id: mid.into(),
        role: role.into(),
    };
    s.append_run_event(rid, &ev).unwrap();
    for d in deltas {
        let ev = AgUiEvent::TextMessageContent {
            message_id: mid.into(),
            delta: (*d).into(),
        };
        s.append_run_event(rid, &ev).unwrap();
    }
}

fn hits(s: &Store, q: &str, sc: &SearchScope) -> Vec<String> {
    let res = s.search_messages(q, sc).unwrap();
    res.hits.into_iter().map(|h| h.message_id).collect()
}

fn mems(s: &Store, q: &str) -> Vec<String> {
    let f = MemoryFilter {
        q: Some(q.into()),
        ..Default::default()
    };
    let rows = s.list_memories(&f).unwrap().0;
    rows.into_iter().map(|e| e.id).collect()
}

fn scope(pid: Option<String>, tid: Option<String>, lim: Option<usize>) -> SearchScope {
    SearchScope {
        project_id: pid,
        thread_id: tid,
        archived: false,
        limit: lim,
    }
}

fn db_at_163(path: &Path) -> Connection {
    let c = Connection::open(path).unwrap();
    let init = "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
                CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);";
    c.execute_batch(init).unwrap();
    let ins = "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'legacy')";
    for (v, sql) in MIGRATIONS.iter().filter(|(v, _)| *v <= 163) {
        c.execute_batch(sql).unwrap();
        c.execute(ins, [v]).unwrap();
    }
    c
}

fn seed_msgs(c: &mut Connection, pid: &str, cfg: (usize, usize, usize), tag: &str, pad: &str) {
    let (nt, nm, every) = cfg;
    let tx = c.transaction().unwrap();
    let pq = "INSERT INTO projects (id, name, path, trusted, is_git, created_at)
              VALUES (?1, 'bench', '/bench', 1, 1, '2026-01-01T00:00:00Z')";
    tx.execute(pq, [pid]).unwrap();
    {
        let tq = "INSERT INTO threads (id, project_id, title, engine, cwd, next_seq, created_at, updated_at)
                  VALUES (?1, ?2, ?3, 'fake', '/bench', 1000, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')";
        let mut ts = tx.prepare(tq).unwrap();
        for i in 0..nt {
            ts.execute(params![format!("t-{i:04}"), pid, format!("T{i}")])
                .unwrap();
        }
        let mq = "INSERT INTO thread_messages (thread_id, run_key, message_id, seq, role, ts, text)
                  VALUES (?1, ?2, ?3, ?4, 'assistant', ?5, ?6)";
        let mut ms = tx.prepare(mq).unwrap();
        for i in 0..nm {
            let (h, m, s) = ((i / 3600) % 24, (i / 60) % 60, i % 60);
            let ts_str = format!("2026-01-01T{h:02}:{m:02}:{s:02}Z");
            let body = if i % every == 0 {
                format!("Deployment check {i}: found {tag} in release logs. {pad}")
            } else {
                format!("Routine status {i}: {pad}")
            };
            let tid = format!("t-{:04}", i % nt);
            let (rk, mid) = (format!("r-{}", i % nt), format!("m-{i:06}"));
            ms.execute(params![tid, rk, mid, i as i64 + 1, ts_str, body])
                .unwrap();
        }
    }
    tx.commit().unwrap();
}

#[test]
fn thread_messages_fts_parity_infix_cjk_operators_and_fallback() {
    let f = fixture();
    let s = &f.store;
    let p1 = s.thread(&f.thread).unwrap().project_id;
    let ins_p2 = "INSERT INTO projects (id, name, path, trusted, is_git, created_at)
                  VALUES ('p2', 'b', '/b', 1, 1, 't')";
    s.writer().execute(ins_p2, []).unwrap();
    let t2 = thread_in(s, "p2");

    let r1 = running(s, &f.thread);
    let tail = "gin_page foobar ÉCOLE ПРИВЕТ ᲐᲑᲒ ééİ 登录页面 日本語 ok";
    say(s, &r1, "m-infix", "assistant", &["relo", tail]);
    let ops = r#"AND OR NOT NEAR(a,b) -flag a*b baz:qux "quoted" (paren) 50%_a\b"#;
    say(s, &r1, "m-ops", "assistant", &[ops]);
    let nudge = "<crew-chief-nudge>secret_nudge_token</crew-chief-nudge>";
    say(s, &r1, "m-nudge", "user", &[nudge]);
    let r2 = running(s, &t2);
    say(s, &r2, "m-other", "assistant", &["relogin_page only"]);

    let all = SearchScope::default();
    assert_eq!(hits(s, "login", &all), ["m-other", "m-infix"]);
    assert_eq!(hits(s, "PAGE login", &all), ["m-other", "m-infix"]);
    let infix_qs = "foo bar|login ok|école привет|აბგ|ééi|登录页 日本語|登录|登录 ok";
    for q in infix_qs.split('|') {
        assert_eq!(hits(s, q, &all), ["m-infix"], "query={q}");
    }
    for q in ["login no", "登录 no", "secret_nudge_token"] {
        assert!(hits(s, q, &all).is_empty(), "query={q}");
    }
    for q in ops.split_whitespace().chain(["AND NOT baz:qux"]) {
        if q != "OR" {
            assert_eq!(hits(s, q, &all), ["m-ops"], "query={q}");
        }
    }
    assert_eq!(hits(s, "login", &scope(Some(p1), None, None)), ["m-infix"]);
    assert_eq!(hits(s, "login", &scope(None, Some(t2), None)), ["m-other"]);
}

#[test]
fn thread_messages_fts_pagination_upsert_delete_and_cascade_sync() {
    let f = fixture();
    let s = &f.store;
    let p1 = s.thread(&f.thread).unwrap().project_id;
    let child = thread_in(s, &p1);
    s.writer()
        .execute(
            "UPDATE threads SET parent_thread_id = ?1 WHERE id = ?2",
            params![&f.thread, &child],
        )
        .unwrap();
    let rp = running(s, &f.thread);
    for i in 0..7 {
        let (mid, tail) = (format!("msg-{i}"), format!("item-{i}"));
        say(s, &rp, &mid, "assistant", &["pre_", "kestrel_hit ", &tail]);
    }
    let rc = running(s, &child);
    say(s, &rc, "child-msg", "assistant", &["kestrel_hit child"]);
    s.finish_run(&rp, RunState::Completed, None).unwrap();
    s.finish_run(&rc, RunState::Completed, None).unwrap();

    let sc = scope(None, None, Some(5));
    let full = s.search_messages("kestrel_hit", &sc).unwrap();
    assert_eq!(full.hits.len(), 5);
    assert!(full.truncated);

    let (mut cur, mut paged) = (SearchCursor::default(), Vec::new());
    while !cur.done() {
        let pg = s
            .search_messages_page("kestrel_hit", &sc, &mut cur, 2)
            .unwrap();
        paged.extend(pg.hits);
    }
    let keys = |hs: &[orbyn_contracts::MessageHit]| {
        hs.iter()
            .map(|h| (h.thread_id.clone(), h.message_id.clone(), h.seq))
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&paged), keys(&full.hits));
    assert_eq!(cur.truncated(), full.truncated);

    let del = "DELETE FROM thread_messages WHERE thread_id = ?1 AND message_id = 'msg-0'";
    s.writer().execute(del, [&f.thread]).unwrap();
    assert!(hits(s, "item-0", &SearchScope::default()).is_empty());

    s.writer()
        .execute("DELETE FROM threads WHERE id = ?1", [&f.thread])
        .unwrap();
    assert!(hits(s, "kestrel_hit", &SearchScope::default()).is_empty());
    let cnt = "SELECT (SELECT COUNT(*) FROM thread_messages_fts_map), (SELECT COUNT(*) FROM thread_messages_fts)";
    let counts: (i64, i64) = s
        .reader()
        .query_row(cnt, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(counts, (0, 0));
    let ic = "INSERT INTO thread_messages_fts(thread_messages_fts) VALUES ('integrity-check')";
    s.writer().execute(ic, []).unwrap();
}

#[test]
fn memories_fts_parity_lifecycle_cascade_and_explain_plan() {
    let f = fixture();
    let s = &f.store;
    let p1 = s.thread(&f.thread).unwrap().project_id;
    let m1 = s
        .create_memory(NewMemory {
            title: "Use CSS tokens only".into(),
            lesson: "Run cargo-remote on Mac; ÉCOLE ᲐᲑᲒ ééİ 日本語 ab".into(),
            why: r#"AND NOT foo:bar "quoted" 50%_a\b 登录"#.into(),
            scope: MemoryScope::Project,
            project_id: Some(p1.clone()),
            saved_by: "user".into(),
            status: MemoryStatus::Approved,
        })
        .unwrap();
    let m2 = s
        .create_memory(NewMemory {
            title: "Use CSS".into(),
            lesson: "tokens split".into(),
            why: "pending".into(),
            scope: MemoryScope::Personal,
            project_id: None,
            saved_by: "claude".into(),
            status: MemoryStatus::Pending,
        })
        .unwrap();
    let rp = "INSERT INTO memories (id, title, lesson, why, scope, project_id, saved_by, status, created_at, updated_at)
              VALUES ('rp-1', 'cargo-remote proposal', 'hidden', 'rule', 'project', ?1, ?2, 'pending', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')";
    s.writer()
        .execute(rp, params![&p1, RULE_PROPOSAL_SAVED_BY])
        .unwrap();

    let eqp = "EXPLAIN QUERY PLAN SELECT m.id FROM memories_fts JOIN memories m ON m.rowid = memories_fts.rowid
               WHERE memories_fts MATCH '\"cargo-remote\"' AND m.deleted_at IS NULL
               ORDER BY m.updated_at DESC, m.created_at DESC, m.id DESC";
    let plan: String = {
        let r = s.reader();
        let mut st = r.prepare(eqp).unwrap();
        let rows = st.query_map([], |row| row.get::<_, String>(3)).unwrap();
        rows.map(Result::unwrap).collect::<Vec<_>>().join("\n")
    };
    let ok =
        plan.contains("VIRTUAL TABLE INDEX") && plan.contains("SEARCH m USING INTEGER PRIMARY KEY");
    assert!(ok, "{plan}");

    let qs =
        "CSS tokens|cargo-remote|école|აბგ|ééi|日本語|AND NOT|foo:bar|\"quoted\"|50%_a\\b|ab|登录";
    for q in qs.split('|') {
        assert_eq!(mems(s, q), [m1.id.as_str()], "query={q}");
    }
    s.update_memory(&m1.id, Some("Updated token guide"), None, None)
        .unwrap();
    assert!(mems(s, "CSS tokens").is_empty() && mems(s, "token guide") == [m1.id.as_str()]);
    s.forget_memory(&m1.id).unwrap();
    assert!(mems(s, "token guide").is_empty());
    s.restore_memory(&m1.id).unwrap();
    assert_eq!(mems(s, "token guide"), [m1.id.as_str()]);
    s.discard_memory(&m2.id).unwrap();
    assert!(mems(s, "tokens split").is_empty());

    let w = s.writer();
    w.execute("DELETE FROM threads WHERE project_id = ?1", [&p1])
        .unwrap();
    w.execute("DELETE FROM projects WHERE id = ?1", [&p1])
        .unwrap();
    drop(w);
    assert!(mems(s, "token guide").is_empty());
    let ic = "INSERT INTO memories_fts(memories_fts) VALUES ('integrity-check')";
    s.writer().execute(ic, []).unwrap();
}

#[test]
fn migration_164_backfills_existing_thread_messages_and_memories() {
    let dir = TempDir::new();
    let path = dir.path().join("upgrade-163.sqlite3");
    {
        let c = db_at_163(&path);
        c.execute_batch(
            "INSERT INTO projects (id, name, path, trusted, is_git, created_at)
                 VALUES ('p1', 'p1', '/p1', 1, 1, '2026-01-01T00:00:00Z');
             INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at)
                 VALUES ('t1', 'p1', 'Legacy', 'fake', '/p1', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             INSERT INTO thread_messages (thread_id, run_key, message_id, seq, role, ts, text)
                 VALUES ('t1', 'r1', 'm1', 1, 'assistant', '2026-01-01T00:00:01Z', 'preexisting_kestrel_message');
             INSERT INTO memories (id, title, lesson, why, scope, project_id, saved_by, status, created_at, updated_at)
                 VALUES ('mem1', 'Legacy', 'preexisting_kestrel_memory', 'why', 'project', 'p1', 'user', 'approved', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
        )
        .unwrap();
    }
    let s = Store::open(&path, "epoch").unwrap();
    let up = s.upgrade().expect("upgraded from 163");
    assert_eq!((up.from, up.to), (163, MIGRATIONS.last().unwrap().0));
    let sc = SearchScope::default();
    assert_eq!(hits(&s, "kestrel_message", &sc).len(), 1);
    assert_eq!(mems(&s, "kestrel_memory").len(), 1);
}

fn avg_ms(iters: u32, mut f: impl FnMut()) -> f64 {
    let t0 = Instant::now();
    for _ in 0..iters {
        f();
    }
    t0.elapsed().as_secs_f64() * 1000.0 / f64::from(iters)
}

fn count_rows(s: &Store, sql: &str, col: usize) -> usize {
    let r = s.reader();
    let mut st = r.prepare_cached(sql).unwrap();
    let rows = st.query_map([], |row| row.get::<_, String>(col)).unwrap();
    rows.count()
}

#[test]
#[ignore = "FTS5 20k search speedup and 100k backfill benchmark (#4800)"]
fn fts_bench_20k_search_and_100k_backfill() {
    let dir20 = TempDir::new();
    let s20 = Store::open(&dir20.path().join("bench20k.sqlite3"), "bench").unwrap();
    let pad20 = "Reviewing module boundaries, incremental compilation graph, schema checksums, and isolated worktree runs across workspace crates. ".repeat(2);
    {
        let mut w = s20.writer();
        seed_msgs(&mut w, "p-b", (200, 20_000, 1_000), "canary_token", &pad20);
        let tx = w.transaction().unwrap();
        let m_ins = "INSERT INTO memories (id, title, lesson, why, scope, project_id, saved_by, status, created_at, updated_at)
                     VALUES (?1, ?2, ?3, 'review note', 'project', 'p-b', 'user', 'approved', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')";
        {
            let mut st = tx.prepare(m_ins).unwrap();
            for i in 0..5_000usize {
                let body = if i % 500 == 0 {
                    format!("Lesson {i}: verify canary_mem_token before merging.")
                } else {
                    format!("Lesson {i}: keep SQL migrations additive and reversible.")
                };
                st.execute(params![format!("mem-{i:05}"), format!("Title {i}"), body])
                    .unwrap();
            }
        }
        tx.commit().unwrap();
    }

    let like_sql = "SELECT m.thread_id, t.title, t.project_id, m.message_id, m.seq, m.role, m.ts, m.text
         FROM thread_messages m JOIN threads t ON t.id = m.thread_id
         WHERE (t.archived_at IS NOT NULL) = 0
           AND NOT (m.role = 'user' AND LTRIM(m.text, ' ' || char(9) || char(10) || char(13)) LIKE '<crew-chief-nudge%')
           AND m.text LIKE '%canary_token%' ESCAPE '\\' ORDER BY m.ts DESC, m.seq DESC LIMIT 50";
    let scope = SearchScope::default();
    let tok = "canary_token";
    assert_eq!(hits(&s20, tok, &scope).len(), 20);
    let like_ms = avg_ms(20, || assert_eq!(count_rows(&s20, like_sql, 3), 20));
    let fts_ms = avg_ms(20, || assert_eq!(hits(&s20, tok, &scope).len(), 20));
    let speedup = like_ms / fts_ms.max(0.000_1);

    let mem_like = "SELECT id FROM memories WHERE deleted_at IS NULL AND LOWER(saved_by) != 'crew-rule-proposal'
         AND (LOWER(title) LIKE '%canary_mem_token%' OR LOWER(lesson) LIKE '%canary_mem_token%' OR LOWER(why) LIKE '%canary_mem_token%')
         ORDER BY updated_at DESC, created_at DESC, id DESC";
    let mem_fts = "SELECT m.id FROM memories_fts JOIN memories m ON m.rowid = memories_fts.rowid
         WHERE memories_fts MATCH '\"canary_mem_token\"' AND m.deleted_at IS NULL AND LOWER(m.saved_by) != 'crew-rule-proposal'
         ORDER BY m.updated_at DESC, m.created_at DESC, m.id DESC";
    assert_eq!(mems(&s20, "canary_mem_token").len(), 10);
    let ml_ms = avg_ms(20, || assert_eq!(count_rows(&s20, mem_like, 0), 10));
    let mf_ms = avg_ms(20, || assert_eq!(count_rows(&s20, mem_fts, 0), 10));

    let dir100 = TempDir::new();
    let db100 = dir100.path().join("backfill100k.sqlite3");
    {
        let mut c = db_at_163(&db100);
        let pad100 = "verifying workspace crates and cache artifacts.";
        let cfg = (500, 100_000, 100_000);
        seed_msgs(&mut c, "p-100", cfg, "backfill_sentinel_100k", pad100);
    }
    let t_bf = Instant::now();
    let s100 = Store::open(&db100, "bench-100k").unwrap();
    let backfill_ms = t_bf.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(hits(&s100, "backfill_sentinel_100k", &scope).len(), 1);

    let mem_x = ml_ms / mf_ms.max(0.000_1);
    println!(
        "FTS_BENCH_REPORT: messages_20k_like_ms={like_ms:.3} messages_20k_fts_ms={fts_ms:.3} speedup={speedup:.1}x | memories_5k_like_ms={ml_ms:.3} memories_5k_fts_ms={mf_ms:.3} mem_speedup={mem_x:.1}x | backfill_100k_ms={backfill_ms:.1}"
    );
    assert!(speedup >= 10.0, "expected >= 10x, got {speedup:.1}x");
}

#[test]
fn paged_search_breaks_same_thread_ties_by_run_and_message_at_the_hit_limit() {
    let f = fixture();
    let s = &f.store;
    // Both run and message id are needed to distinguish the tied rows. The
    // short CJK fallback also scans a nonmatching row before the first hit.
    s.writer()
        .execute(
            "INSERT INTO thread_messages(thread_id,run_key,message_id,seq,role,ts,text) VALUES
            (?1,'a','skip',8,'assistant','now','unrelated'),
            (?1,'b','m',7,'assistant','now','oauth 日本 three'),
            (?1,'a','n',7,'assistant','now','oauth 日本 two'),
            (?1,'a','m',7,'assistant','now','oauth 日本 one'),
            (?1,'c','m',6,'assistant','now','oauth 日本 four')",
            [&f.thread],
        )
        .unwrap();
    let expected = [
        "oauth 日本 one",
        "oauth 日本 two",
        "oauth 日本 three",
        "oauth 日本 four",
    ];
    for term in ["auth", "日本"] {
        for limit in [2, 4] {
            let sc = scope(None, Some(f.thread.clone()), Some(limit));
            let mut cursor = SearchCursor::default();
            let mut snippets = Vec::new();
            // Five candidates plus one final empty page must exhaust the scan.
            for _ in 0..6 {
                if cursor.done() {
                    break;
                }
                let page = s.search_messages_page(term, &sc, &mut cursor, 1).unwrap();
                snippets.extend(page.hits.into_iter().map(|hit| hit.snippet));
            }
            assert!(cursor.done(), "{term}, limit {limit}");
            assert_eq!(snippets, expected[..limit], "{term}, limit {limit}");
            assert_eq!(cursor.truncated(), limit < expected.len());
        }
    }
}

#[test]
fn memory_search_keeps_rowid_mapping_after_vacuum() {
    let f = fixture();
    let s = &f.store;
    s.writer().execute_batch(
        "INSERT INTO memories(id,title,lesson,scope,saved_by,status,created_at,updated_at) VALUES
         ('first','first','one','personal','me','approved','now','now'),
         ('middle','removed','two','personal','me','approved','now','now'),
         ('last','surviving','three','personal','me','approved','now','now');
         DELETE FROM memories WHERE id='middle';",
    ).unwrap();
    s.repair_database().unwrap();
    assert_eq!(mems(s, "surviving"), ["last"]);
    assert!(mems(s, "removed").is_empty());
    // rank=1 also compares the inverted index against its external content.
    s.writer()
        .execute(
            "INSERT INTO memories_fts(memories_fts,rank) VALUES ('integrity-check',1)",
            [],
        )
        .unwrap();
}
