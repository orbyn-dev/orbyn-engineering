use orbyn_contracts::{
    EngineCapabilities, EngineStartIssue, EngineStatus, PermissionMode, ProviderGroup,
    ProviderLabel,
};
use serde_json::json;

use super::{Refused, apps_found};
use crate::testing::TempDir;

fn list(statuses: &[EngineStatus], apps: &[&str]) -> orbyn_contracts::ProviderList {
    super::list(statuses, apps, &[])
}

fn caps() -> EngineCapabilities {
    EngineCapabilities {
        streaming: true,
        approvals: true,
        resume: true,
        mcp: true,
        sandbox: false,
        managed: true,
        skill_delivery: Vec::new(),
        permission_modes: PermissionMode::ALL.to_vec(),
        ..Default::default()
    }
}

fn status(
    id: &str,
    name: &str,
    tier: &str,
    managed: bool,
    compatibility: Option<&str>,
) -> EngineStatus {
    let mut capabilities = caps();
    capabilities.managed = managed;
    capabilities.approvals = managed;
    serde_json::from_value(json!({
        "id": id, "name": name, "tier": tier, "capabilities": capabilities,
        "installed": true, "path": "/bin/x", "version": null, "auth": "not_applicable",
        "installer": "unknown", "latest": null, "support": "unknown",
        "compatibility": compatibility.map(|state| json!({ "status": state, "message": "Older." })),
        "update_command": null, "manual_hint": null, "sign_in_command": null,
        "updating": false, "problem": null
    }))
    .unwrap()
}

fn issue(kind: &str, message: &str) -> EngineStartIssue {
    serde_json::from_value(json!({
        "kind": kind, "message": message, "at": "2026-01-01T00:00:00Z"
    }))
    .unwrap()
}

fn row<'a>(
    list: &'a orbyn_contracts::ProviderList,
    id: &str,
) -> &'a orbyn_contracts::ProviderEntry {
    list.providers
        .iter()
        .find(|entry| entry.id == id)
        .unwrap_or_else(|| panic!("no row for {id}"))
}

#[test]
fn a_known_acp_engine_is_found_and_not_verified_until_a_real_install_ran() {
    let found = list(
        &[
            status("cursor", "Cursor", "acp", true, None),
            status("opencode", "OpenCode", "acp", true, None),
            status("claude", "Claude Code", "native", true, None),
        ],
        &[],
    );
    assert_eq!(row(&found, "cursor").group, ProviderGroup::Found);
    assert_eq!(row(&found, "cursor").labels, [ProviderLabel::NotVerified]);
    assert_eq!(
        row(&found, "cursor").note.as_deref(),
        Some("Starts over ACP. Not verified on a real install.")
    );
    for id in ["opencode", "claude"] {
        assert_eq!(row(&found, id).group, ProviderGroup::InUse, "{id}");
        assert!(row(&found, id).labels.is_empty(), "{id}");
    }
}

#[test]
fn muse_is_a_found_engine_only_tried_with_a_test_agent() {
    let found = list(&[status("muse", "Muse Code", "acp", true, None)], &[]);
    let muse = row(&found, "muse");
    assert_eq!(muse.group, ProviderGroup::Found);
    assert_eq!(muse.labels, [ProviderLabel::NotVerified]);
    assert_eq!(
        muse.note.as_deref(),
        Some("Starts through the engine host. Only tried with a test agent.")
    );
    assert!(muse.registered);
    assert!(muse.openable);
}

#[test]
fn fx_asks_in_supervised_and_says_which_mode_does_not() {
    let found = list(&[status("fx", "fx", "acp", true, None)], &[]);
    let fx = row(&found, "fx");
    assert_eq!(fx.labels, [ProviderLabel::NotVerified]);
    assert_eq!(
        fx.note.as_deref(),
        Some(
            "Starts over ACP. Supervised asks through its own ask mode; its Auto and Full access modes write without asking."
        )
    );
}

#[test]
fn cline_is_not_verified_with_its_program_as_the_note() {
    let found = list(&[status("cline", "Cline", "acp", true, None)], &[]);
    let cline = row(&found, "cline");
    assert_eq!(cline.labels, [ProviderLabel::NotVerified]);
    assert_eq!(cline.group, ProviderGroup::More);
    assert_eq!(cline.note.as_deref(), Some("cline"));
}

#[test]
fn an_older_version_is_limited_support_and_a_broken_one_cannot_start() {
    let found = list(
        &[
            status("codex", "Codex", "native", true, Some("unsupported")),
            status("claude", "Claude Code", "native", true, Some("broken")),
        ],
        &[],
    );
    assert_eq!(row(&found, "codex").labels, [ProviderLabel::LimitedSupport]);
    assert_eq!(row(&found, "codex").group, ProviderGroup::InUse);
    assert_eq!(row(&found, "claude").labels, [ProviderLabel::CantStart]);
    assert_eq!(row(&found, "claude").group, ProviderGroup::CantStart);
    assert_eq!(row(&found, "claude").note.as_deref(), Some("Older."));
}

#[test]
fn an_engine_that_is_not_found_stays_listed_so_it_can_be_edited_or_removed() {
    let mut gone = status("mine", "Mine", "acp", true, None);
    gone.installed = false;
    let found = list(&[gone], &[]);
    let mine = row(&found, "mine");
    assert_eq!(mine.group, ProviderGroup::NotFound);
    assert_eq!(mine.labels, [ProviderLabel::NotFound]);
    assert!(mine.registered && mine.openable);
}

#[test]
fn a_signed_out_start_adds_its_label_and_note_without_moving_the_group() {
    let mut cursor = status("cursor", "Cursor", "acp", true, None);
    let message = "Cursor isn't signed in. Run cursor-agent login, then try again.";
    cursor.start_issue = Some(issue("signed_out", message));
    let found = list(&[cursor], &[]);
    let cursor = row(&found, "cursor");
    assert_eq!(
        cursor.labels,
        [ProviderLabel::SignedOut, ProviderLabel::NotVerified]
    );
    assert_eq!(cursor.note.as_deref(), Some(message));
    assert_eq!(cursor.group, ProviderGroup::Found);
}

#[test]
fn a_failed_start_adds_its_label_and_note() {
    let mut codex = status("codex", "Codex", "native", true, None);
    let message = "Codex did not start: the agent did not answer its handshake.";
    codex.start_issue = Some(issue("failed", message));
    let found = list(&[codex], &[]);
    let codex = row(&found, "codex");
    assert_eq!(codex.labels, [ProviderLabel::StartFailed]);
    assert_eq!(codex.note.as_deref(), Some(message));
    assert_eq!(codex.group, ProviderGroup::InUse);
}

#[test]
fn a_not_found_engine_keeps_saying_only_that_even_with_a_leftover_issue() {
    let mut gone = status("mine", "Mine", "acp", true, None);
    gone.installed = false;
    gone.start_issue = Some(issue("failed", "Mine did not start: it is gone."));
    let found = list(&[gone], &[]);
    let mine = row(&found, "mine");
    assert_eq!(mine.labels, [ProviderLabel::NotFound]);
    assert_eq!(mine.note, None);
    assert_eq!(mine.group, ProviderGroup::NotFound);
}

#[test]
fn deepseek_is_a_found_openable_engine_with_its_own_note() {
    let found = list(&[status("deepseek", "DeepSeek", "acp", true, None)], &[]);
    let deepseek = row(&found, "deepseek");
    assert_eq!(deepseek.group, ProviderGroup::Found);
    assert_eq!(deepseek.labels, [ProviderLabel::NotVerified]);
    assert_eq!(
        deepseek.note.as_deref(),
        Some("Starts over ACP via dsh. Preview.")
    );
    assert!(deepseek.registered);
    assert!(deepseek.openable);
}

#[test]
fn the_other_unverified_engines_read_as_their_program() {
    let found = list(
        &[
            status("kimi", "Kimi Code", "acp", true, None),
            status("droid", "Factory Droid", "acp", false, None),
        ],
        &[],
    );
    assert_eq!(row(&found, "kimi").group, ProviderGroup::More);
    assert_eq!(row(&found, "kimi").note.as_deref(), Some("kimi"));
    let droid = row(&found, "droid");
    assert_eq!(droid.group, ProviderGroup::More);
    assert_eq!(
        droid.labels,
        [ProviderLabel::Unmanaged, ProviderLabel::NotVerified]
    );
    assert_eq!(droid.note.as_deref(), Some("droid"));
}

#[test]
fn all_registered_engines_are_openable_including_named_instances() {
    let mut instance = status("my-open", "My OpenCode", "acp", true, None);
    instance.instance_of = Some("opencode".into());
    let mut other_instance = status("my-kimi", "My Kimi", "acp", true, None);
    other_instance.instance_of = Some("kimi".into());
    let found = super::list(
        &[
            status("claude", "Claude", "native", true, None),
            status("codex", "Codex", "native", true, None),
            status("opencode", "OpenCode", "acp", true, None),
            status("cursor", "Cursor", "acp", true, None),
            status("pi", "Pi", "acp", false, None),
            status("muse", "Muse Code", "acp", true, None),
            status("kiro", "Kiro", "acp", false, None),
            status("fx", "fx", "acp", true, None),
            status("antigravity", "Antigravity", "acp", true, None),
            status("grok", "Grok", "acp", true, None),
            status("deepseek", "DeepSeek", "acp", true, None),
            status("kimi", "Kimi Code", "acp", true, None),
            instance,
            other_instance,
        ],
        &[],
        &[Refused {
            id: "refused-grok",
            path: "/bin/grok".into(),
        }],
    );
    for id in [
        "claude",
        "codex",
        "opencode",
        "cursor",
        "pi",
        "muse",
        "kiro",
        "fx",
        "antigravity",
        "grok",
        "deepseek",
        "kimi",
        "my-open",
        "my-kimi",
    ] {
        assert!(row(&found, id).openable, "{id}");
    }
    assert!(!row(&found, "grok").labels.is_empty());
    assert_eq!(row(&found, "kiro").group, ProviderGroup::Found);
    assert_eq!(row(&found, "antigravity").group, ProviderGroup::InUse);
    assert_eq!(row(&found, "grok").group, ProviderGroup::Found);
    assert_eq!(row(&found, "deepseek").group, ProviderGroup::Found);
}

#[test]
fn a_program_that_is_another_cli_is_a_card_that_says_so() {
    let refused = [Refused {
        id: "grok",
        path: "/usr/local/bin/grok".into(),
    }];
    let found = super::list(&[], &[], &refused);
    let grok = row(&found, "grok");
    assert_eq!(grok.group, ProviderGroup::NotFound);
    assert_eq!(grok.labels, [ProviderLabel::NotFound]);
    assert!(!grok.registered && !grok.openable);
    assert!(grok.note.as_deref().unwrap().starts_with(
        "Found a program named grok at /usr/local/bin/grok, but it is not xAI’s Grok CLI. Orbyn does not use it."
    ));
    // A real Grok that was found wins.
    let real = super::list(&[status("grok", "Grok", "acp", true, None)], &[], &refused);
    assert_eq!(
        real.providers
            .iter()
            .filter(|entry| entry.id == "grok")
            .count(),
        1
    );
    assert!(row(&real, "grok").registered);
}

#[test]
fn antigravity_has_no_app_only_row_and_is_found_when_registered() {
    let with_app = list(&[], &["antigravity"]);
    assert!(
        with_app
            .providers
            .iter()
            .all(|entry| entry.id != "antigravity")
    );
    let both = list(
        &[status("antigravity", "Antigravity", "acp", true, None)],
        &["antigravity"],
    );
    assert_eq!(
        both.providers
            .iter()
            .filter(|entry| entry.id == "antigravity")
            .count(),
        1
    );
    let antigravity = row(&both, "antigravity");
    assert_eq!(antigravity.group, ProviderGroup::InUse);
    assert!(antigravity.registered);
    assert!(antigravity.openable);
    assert!(!antigravity.labels.contains(&ProviderLabel::NotVerified));
    assert!(
        list(&[], &[])
            .providers
            .iter()
            .all(|entry| entry.id != "antigravity")
    );
}

#[test]
fn apps_found_returns_empty_when_no_app_only_entries_exist() {
    let world = TempDir::new();
    let folder = world.path().join("apps");
    std::fs::create_dir_all(folder.join("Antigravity.app")).unwrap();
    assert!(apps_found(std::slice::from_ref(&folder)).is_empty());
    assert!(apps_found(&[folder.join("elsewhere")]).is_empty());
}

#[test]
fn list_emits_no_planned_or_app_only_rows() {
    let found = list(
        &[status("claude", "Claude Code", "native", true, None)],
        &["antigravity"],
    );
    let ids: Vec<&str> = found
        .providers
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    assert_eq!(ids, ["claude"]);
    for absent in ["pi", "zcode", "antigravity"] {
        assert!(!ids.contains(&absent), "{absent} should not be emitted");
    }
}
