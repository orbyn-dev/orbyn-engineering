use super::*;
use crate::{
    CoreConfig,
    testing::{TempDir, library, run_git},
};
use orbyn_contracts::{PreferenceEdit, ScopedPreferencesResult};

async fn ch(c: &Core, s: &Value, k: &str, eng: &str, dis: bool) -> Result<ScopedPreferencesResult> {
    let q = serde_json::from_value(json!({"scope": s, "keys": ["disabled_engines"]})).unwrap();
    let r = c.scoped_preferences(&q).await.unwrap();
    let v = json!({"scope": s, "membership_version": r.catalog.version, "if_match": {k: r.rows[0].revision}, "edits": {k: {"op": "set_disabled_engine", "engine": eng, "disabled": dis}}});
    c.change_scoped_preferences(&serde_json::from_value(v).unwrap())
        .await
}

#[tokio::test]
async fn set_disabled_engine_handles_scopes_idempotency_validation_and_serde() {
    let raw = json!({"op": "set_disabled_engine", "engine": "codex", "disabled": true});
    let ed: PreferenceEdit = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(serde_json::to_value(&ed).unwrap(), raw);
    let dir = TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    let core = Core::open(cfg).unwrap();
    let adopt = json!({"adopt_path": library(&dir.path().join("library"))});
    core.workspace
        .setup(serde_json::from_value(adopt).unwrap())
        .await
        .unwrap();
    let mut ids = Vec::new();
    for (name, init) in [("a", json!(["claude", "codex"])), ("b", json!(["claude"]))] {
        let p = dir.path().join(name);
        std::fs::create_dir_all(&p).unwrap();
        run_git(&p, &["init", "-q"]);
        run_git(&p, &["config", "remote.origin.url", "https://host/O/R.git"]);
        let id = core.add_project(p.to_str().unwrap()).await.unwrap().id;
        core.set_preferences(
            Some(&id),
            &BTreeMap::from([("disabled_engines".into(), init)]),
        )
        .unwrap();
        ids.push(id);
    }
    let cat = core
        .project_scope_catalog(&Default::default())
        .await
        .unwrap();
    let gk = cat
        .groups
        .into_iter()
        .find(|g| g.members.iter().any(|m| m.project_id == ids[0]))
        .unwrap()
        .key;
    let grp = json!({"selection": {"kind": "project_group", "group_key": gk}});
    for (k, eng) in [
        ("default_model", "codex".into()),
        ("disabled_engines", "  ".into()),
        ("disabled_engines", "a".repeat(129)),
    ] {
        assert!(matches!(
            ch(&core, &grp, k, &eng, true).await,
            Err(CoreError::Invalid(_))
        ));
    }
    let mut r = ch(&core, &grp, "disabled_engines", "gemini", true)
        .await
        .unwrap();
    for (eng, dis) in [("gemini", true), ("codex", false), ("codex", false)] {
        r = ch(&core, &grp, "disabled_engines", eng, dis).await.unwrap();
    }
    assert!(!r.rows[0].mixed && r.rows[0].value == json!(["claude", "gemini"]));
    let co = json!({"selection": {"kind": "checkout", "group_key": gk, "project_id": ids[1]}});
    for (s, eng, dis) in [(json!({}), "cursor", true), (co, "gemini", false)] {
        ch(&core, &s, "disabled_engines", eng, dis).await.unwrap();
    }
    let p = |id: Option<&str>| core.preference("disabled_engines", id).unwrap();
    assert_eq!(
        (p(None), p(Some(&ids[1])), p(Some(&ids[0]))),
        (
            json!(["cursor"]),
            json!(["claude"]),
            json!(["claude", "gemini"])
        )
    );
}
