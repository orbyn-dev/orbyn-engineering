//! HTTP parity and untrusted secondary repo refusal tests for `scm.thread_watches.read.v1`.

use super::*;

#[tokio::test]
async fn thread_watches_http_parity_between_legacy_and_kernel_read_and_untrusted_refusal() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let opts = |sel: &str| Options {
        env: vec![
            ("ORBYN_MULTI_REPO".into(), "1".into()),
            ("ORBYN_KERNEL_READS".into(), sel.into()),
        ],
        ..Options::default()
    };
    let svc = Service::start(&data, opts("scm.thread_watches.read.v1"));
    let project = svc.project(&dir.path().join("project"), true).await;
    let main = dir.path().join("library/repo/project");
    seed_repo(&main, &[("base.txt", "base\n")]);
    let other = seed_repo(&dir.path().join("other"), &[("a.txt", "one\n")]);
    let other_id = add_trusted(&svc, &project, &other).await;
    let body = start_body(&[project.clone(), other_id.clone()]);
    let url = format!("/api/projects/{project}/repo-threads");
    let (st, thread) = svc.send(&url, body).await;
    assert_eq!(st, 200, "{thread}");
    let tid = thread["id"].as_str().unwrap().to_owned();
    let w1 = format!("/api/threads/{tid}/pulls/12/watch");
    let w2 = format!("/api/threads/{tid}/pulls/19/watch?repo_id={other_id}");
    assert_eq!(svc.send(&w1, json!({})).await.0, 201);
    assert_eq!(svc.send(&w2, json!({})).await.0, 201);
    let p_url = format!("/api/threads/{tid}/watches");
    let o_url = format!("/api/threads/{tid}/watches?repo_id={other_id}");
    let reg = (svc.json(&p_url).await, svc.json(&o_url).await);
    svc.stop().await;

    let legacy = Service::start(&data, opts("legacy"));
    assert_eq!((legacy.json(&p_url).await, legacy.json(&o_url).await), reg);
    let db = rusqlite::Connection::open(data.join("orbyn.sqlite3")).unwrap();
    let sql = "UPDATE project_repos SET trusted = 0 WHERE id = ?1";
    db.execute(sql, [&other_id]).unwrap();
    let r1 = legacy.get(&o_url).send().await.unwrap();
    assert_eq!(r1.status().as_u16(), 409);
    assert_eq!(r1.json::<Value>().await.unwrap()["code"], "repo_untrusted");
    legacy.stop().await;

    let kernel = Service::start(&data, opts("scm.thread_watches.read.v1"));
    let r2 = kernel.get(&o_url).send().await.unwrap();
    assert_eq!(r2.status().as_u16(), 409);
    assert_eq!(r2.json::<Value>().await.unwrap()["code"], "repo_untrusted");
    kernel.stop().await;
}
