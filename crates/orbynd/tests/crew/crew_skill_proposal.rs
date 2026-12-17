//! Approving a Crew skill proposal through the real `orbynd` process (KC9, docs/crew-lessons.md). The proposals are made by
//! the debug-only dev seed route (`ORBYN_DEV_SEED_PROPOSALS=1`), which runs the same maker the real learners use, so no
//! engine, task or network is involved. The real routes then approve: the first Approve writes `SKILL.md` under
//! `<data>/skills-local/<name>/` with a `local_revision` and one `skills.local.write` audit row; a second proposal whose
//! text names the same skill is refused `409 name_taken` and leaves the file's bytes alone; a text that looks like a
//! secret is refused `400 secret_refused` and writes neither a folder nor an audit row. The audit table is read with
//! SQLite after the service has stopped.

use crate::support;

use std::path::Path;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, setup, text_of};

const SECRET_REFUSAL: &str =
    "Not saved: this looks like it holds a secret. Edit it and save again.";

async fn seed(service: &Service, repo: &str, area: &str) -> String {
    let (status, body) = service
        .send(
            "/api/crew/dev/seed-proposal",
            json!({ "repo": repo, "lessons": 3, "area": area }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    body["proposal_id"]
        .as_str()
        .unwrap_or_else(|| panic!("three lessons make a proposal: {body}"))
        .to_owned()
}

async fn proposal(service: &Service, repo: &str, id: &str) -> Value {
    let list = service
        .json(&format!("/api/crew/skill-proposals?repo={repo}"))
        .await;
    list["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap_or_else(|| panic!("proposal {id} in {list}"))
        .clone()
}

fn audit_rows(data: &Path, action: &str) -> Vec<(String, Value)> {
    let conn = rusqlite::Connection::open_with_flags(
        data.join("orbyn.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut statement = conn
        .prepare("SELECT target, detail FROM audit_events WHERE action = ?1 ORDER BY id")
        .unwrap();
    statement
        .query_map([action], |row| {
            let detail: String = row.get(1)?;
            Ok((row.get(0)?, serde_json::from_str(&detail).unwrap()))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[tokio::test]
async fn approve_writes_the_skill_once_refuses_a_taken_name_and_a_secret() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let service = Service::start(
        &data,
        Options {
            env: vec![
                ("ORBYN_CREW_PREVIEW".into(), "1".into()),
                ("ORBYN_DEV_SEED_PROPOSALS".into(), "1".into()),
            ],
            ..Options::default()
        },
    );
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let repo = service.project(&folder, true).await;

    let first = seed(&service, &repo, "src/alpha").await;
    let second = seed(&service, &repo, "src/beta").await;
    let third = seed(&service, &repo, "src/gamma").await;
    let proposed = proposal(&service, &repo, &first).await;
    assert_eq!(proposed["state"], "open");
    let text = proposed["text"].as_str().unwrap().to_owned();
    let rev = proposed["rev"].as_u64().unwrap();
    assert!(
        text.starts_with("---\nname: crew-escape-src-alpha\n"),
        "{text}"
    );
    let name = "crew-escape-src-alpha";
    let skill_file = data.join("skills-local").join(name).join("SKILL.md");
    assert!(!skill_file.exists(), "nothing is written before Approve");

    // Approve writes the skill and answers the approved proposal.
    let (status, approved) = service
        .send(
            &format!("/api/crew/skill-proposals/{first}/approve"),
            json!({ "text": text, "rev": rev }),
        )
        .await;
    assert_eq!(status, 200, "{approved}");
    assert_eq!(approved["state"], "approved");
    assert_eq!(approved["skill"], json!({ "name": name }));
    assert_eq!(approved["can_approve"], false);
    let written = std::fs::read_to_string(&skill_file).unwrap();
    assert!(written.contains(&format!("name: {name}")), "{written}");
    assert!(written.contains("local_revision"), "{written}");
    assert!(
        written.contains("- Dev seed lesson 1 for src/alpha."),
        "{written}"
    );
    let bytes = std::fs::read(&skill_file).unwrap();

    // A second proposal whose text names the same skill is refused and the file stays as it was.
    let other = proposal(&service, &repo, &second).await;
    let taken = format!("---\nname: {name}\ndescription: Another.\n---\n\n- Other.\n");
    let (status, refused) = service
        .send(
            &format!("/api/crew/skill-proposals/{second}/approve"),
            json!({ "text": taken, "rev": other["rev"] }),
        )
        .await;
    assert_eq!(
        (status, &refused["code"]),
        (409, &json!("name_taken")),
        "{refused}"
    );
    assert!(
        refused["message"].as_str().unwrap().contains("this device"),
        "{refused}"
    );
    assert_eq!(std::fs::read(&skill_file).unwrap(), bytes);
    assert_eq!(proposal(&service, &repo, &second).await["state"], "open");

    // A text that looks like a secret is refused with the exact sentence and writes nothing.
    let secret = format!(
        "---\nname: crew-escape-src-secret\ndescription: A template.\n---\n\nThe token is ghp_{}.",
        "q".repeat(36)
    );
    let gamma = proposal(&service, &repo, &third).await;
    let (status, refused) = service
        .send(
            &format!("/api/crew/skill-proposals/{third}/approve"),
            json!({ "text": secret, "rev": gamma["rev"] }),
        )
        .await;
    assert_eq!(
        (status, &refused["code"]),
        (400, &json!("secret_refused")),
        "{refused}"
    );
    assert_eq!(refused["message"], SECRET_REFUSAL);
    assert!(
        !data
            .join("skills-local")
            .join("crew-escape-src-secret")
            .exists()
    );
    assert_eq!(proposal(&service, &repo, &third).await["state"], "open");

    // Approving the approved proposal again is not open.
    let (status, again) = service
        .send(
            &format!("/api/crew/skill-proposals/{first}/approve"),
            json!({ "text": text, "rev": rev + 1 }),
        )
        .await;
    assert_eq!(
        (status, &again["code"]),
        (409, &json!("not_open")),
        "{again}"
    );
    service.stop().await;

    // Exactly one skill write was audited, by name, with ids and no text.
    let writes = audit_rows(&data, "skills.local.write");
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].0, name);
    assert_eq!(writes[0].1["name"], name);
    assert_eq!(writes[0].1["created"], true);
    assert_eq!(writes[0].1["proposal"], first.as_str());
    assert_eq!(writes[0].1["lessons"].as_array().unwrap().len(), 3);
    assert!(!writes[0].1.to_string().contains("Dev seed lesson"));
    assert_eq!(audit_rows(&data, "crew.proposal.approve").len(), 1);
}

/// KC9, the MCP read: once a proposal is approved, a Codex-style engine reaches the new local
/// skill through `skill_search` and `skill_load` (it has no native skill route), over the real
/// service's MCP endpoint, and loads the same bytes Approve wrote.
#[tokio::test]
async fn an_approved_local_skill_is_found_and_loaded_through_the_mcp_tools() {
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            env: vec![
                ("ORBYN_CREW_PREVIEW".into(), "1".into()),
                ("ORBYN_DEV_SEED_PROPOSALS".into(), "1".into()),
            ],
            ..Options::default()
        },
        "codex",
    )
    .await;
    let projects = service.json("/api/projects").await;
    let repo = projects[0]["id"].as_str().unwrap().to_owned();
    let id = seed(&service, &repo, "src/alpha").await;
    let proposed = proposal(&service, &repo, &id).await;
    let (status, approved) = service
        .send(
            &format!("/api/crew/skill-proposals/{id}/approve"),
            json!({ "text": proposed["text"], "rev": proposed["rev"] }),
        )
        .await;
    assert_eq!(status, 200, "{approved}");
    let name = "crew-escape-src-alpha";

    // One thread per call, so each reply is read on its own.
    let call = async |thread: &str, tool: &str, args: Value| {
        service
            .admit(thread, &format!("[mcp-call:{tool}]{args}[/mcp-call]"))
            .await;
        assert_eq!(service.finished(thread).await, "completed");
        text_of(&service.all_events(thread).await)
    };
    let second = service.thread(&repo, "codex").await;
    let found = call(&thread, "skill_search", json!({ "query": "alpha" })).await;
    assert!(found.contains("tool error=false"), "{found}");
    assert!(found.contains(name), "{found}");
    let loaded = call(&second, "skill_load", json!({ "name": name })).await;
    assert!(loaded.contains("tool error=false"), "{loaded}");
    assert!(
        loaded.contains("- Dev seed lesson 1 for src/alpha."),
        "{loaded}"
    );
    let receipts = async |thread: &str| {
        service
            .all_events(thread)
            .await
            .into_iter()
            .filter(|row| row["event"]["name"] == "skill.loaded")
            .collect::<Vec<_>>()
    };
    assert!(receipts(&thread).await.is_empty());
    let rows = receipts(&second).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["thread_id"], second);
    let run = rows[0]["run_id"].as_str().unwrap();
    let receipt = &rows[0]["event"]["value"];
    // The receipt carries identity and delivered-vs-original evidence only: no content.
    let fields: std::collections::BTreeSet<&str> = receipt
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        [
            "body_digest",
            "delivered_bytes",
            "digest",
            "file",
            "library_revision",
            "original_bytes",
            "original_digest",
            "pinned",
            "selection_basis",
            "skill_id",
            "source",
            "truncated",
        ]
        .into_iter()
        .collect(),
        "{receipt}"
    );
    assert_eq!(receipt["selection_basis"], "optional_discovery");
    assert!(
        receipt.get("purpose").is_none(),
        "no purpose was given for this load"
    );
    let written = std::fs::read(
        dir.path()
            .join("data/skills-local")
            .join(name)
            .join("SKILL.md"),
    )
    .unwrap();
    let expected = orbyn_core::util::sha256_hex(&written);
    assert_eq!(receipt["skill_id"], name);
    assert_eq!(receipt["source"], "device");
    assert_eq!(receipt["file"], "SKILL.md");
    assert!(receipt["library_revision"].is_null());
    assert_eq!(receipt["digest"], expected);
    assert_eq!(receipt["original_digest"], expected);
    assert_eq!(receipt["body_digest"], expected);
    assert_eq!(
        receipt["original_bytes"].as_u64(),
        Some(written.len() as u64)
    );
    assert_eq!(
        receipt["delivered_bytes"].as_u64(),
        Some(written.len() as u64)
    );
    assert_eq!(receipt["truncated"], false);
    assert_eq!(receipt["pinned"], true);
    assert!(
        !receipt.to_string().contains("Dev seed lesson"),
        "receipt must not carry skill content: {receipt}"
    );
    let gate = service
        .json(&format!("/api/threads/{second}/runs/{run}/gate"))
        .await;
    assert_eq!(
        gate,
        json!({"status":"unknown","task_id":null,"reviewed_commit":null,"current_commit":null})
    );
    let denied = service.thread(&repo, "codex").await;
    let result = call(
        &denied,
        "skill_load",
        json!({"name": name,"file":"../outside"}),
    )
    .await;
    assert!(result.contains("tool error=true"), "{result}");
    assert!(receipts(&denied).await.is_empty());

    let library_thread = service.thread(&repo, "codex").await;
    let reply = call(&library_thread, "skill_load", json!({"name": "how"})).await;
    assert!(reply.contains("tool error=false"), "{reply}");
    let rows = receipts(&library_thread).await;
    assert_eq!(rows.len(), 1);
    let receipt = &rows[0]["event"]["value"];
    let bytes = std::fs::read(dir.path().join("library/skills/how/SKILL.md")).unwrap();
    let expected = orbyn_core::util::sha256_hex(&bytes);
    assert_eq!(receipt["source"], "library");
    assert_eq!(receipt["skill_id"], "how");
    assert_eq!(receipt["file"], "SKILL.md");
    assert_eq!(receipt["digest"], expected);
    assert_eq!(receipt["original_digest"], expected);
    assert_eq!(receipt["body_digest"], expected);
    assert_eq!(receipt["original_bytes"].as_u64(), Some(bytes.len() as u64));
    assert_eq!(
        receipt["delivered_bytes"].as_u64(),
        Some(bytes.len() as u64)
    );
    assert_eq!(receipt["truncated"], false);
    assert_eq!(receipt["pinned"], true);
    assert!(matches!(
        receipt["library_revision"].as_str().unwrap().len(),
        40 | 64
    ));
    service.stop().await;
}
