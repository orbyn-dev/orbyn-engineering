//! Profile upgrade, rollback and preflight tests from the runtime fixture suite.

use super::super::upgrade::ensure;
use super::super::{PRIVACY_PATCH, PRIVACY_PATCH_FILE, verify_against};
use super::{P1, P2, probe_lines, stage};
use crate::testing::TempDir;

#[test]
fn an_upgrade_snapshots_the_profile_and_a_rollback_restores_it_without_losing_sessions() {
    let temp = TempDir::new();
    let one = stage(&temp.path().join("v1"), &P1, 0);
    let two = stage(&temp.path().join("v2"), &P2, 0);
    let data = temp.path().join("data");
    let home = data.join("deepseek/dsh-home");
    let profile = home.join("profiles/acp");
    std::fs::create_dir_all(&profile).unwrap();
    let manifest_v1 = "{\"name\":\"dsh-profile-acp\",\"dsh\":{\"profile\":{\"bundles\":[\"@deepseek-ai/dsh-base\",\"@deepseek-ai/dsh-acp-app\"]}}}\n";
    let overlay_v1 = "# user overlay\n- id: my-plugin\n  disabled: true\n";
    std::fs::write(profile.join("package.json"), manifest_v1).unwrap();
    std::fs::write(profile.join("cordis.patch.yml"), overlay_v1).unwrap();
    let sessions = home.join("sessions/acp");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join("session-1.jsonl"), "{\"session\":1}\n").unwrap();

    ensure(&data, &verify_against(&one.dir, &P1).unwrap()).unwrap();
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("deepseek/state.json")).unwrap())
            .unwrap();
    assert_eq!(state["active"]["commit"], P1.commit);
    assert!(state["previous"].is_null());
    let policy = data.join("deepseek").join(PRIVACY_PATCH_FILE);
    assert_eq!(
        std::fs::read_to_string(&policy).unwrap(),
        PRIVACY_PATCH,
        "launch and preflight use Orbyn's privacy overlay"
    );

    // The new runtime starts and updates the profile (overlay, new file, sessions).
    ensure(&data, &verify_against(&two.dir, &P2).unwrap()).unwrap();
    let backup = data.join("deepseek/profiles-backups").join(P1.commit);
    assert_eq!(
        std::fs::read_to_string(backup.join("cordis.patch.yml")).unwrap(),
        overlay_v1
    );
    assert_eq!(
        std::fs::read_to_string(backup.join("package.json")).unwrap(),
        manifest_v1
    );
    let overlay_v2 = "# user overlay after upgrade\n- id: new-plugin\n";
    std::fs::write(profile.join("cordis.patch.yml"), overlay_v2).unwrap();
    std::fs::write(profile.join("pnpm-workspace.yaml"), "packages:\n  - .\n").unwrap();
    std::fs::write(sessions.join("session-2.jsonl"), "{\"session\":2}\n").unwrap();
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("deepseek/state.json")).unwrap())
            .unwrap();
    assert_eq!(state["active"]["commit"], P2.commit);
    assert_eq!(state["previous"]["commit"], P1.commit);
    assert_eq!(state["profileBackup"], P1.commit);

    // Orbyn rolls back to the previous runtime: the pre-upgrade profile returns,
    // the newer overlay is kept in a backup, and both sessions remain. Orbyn's
    // privacy overlay is outside the profile snapshot, is not restored or removed
    // by rollback, and is rewritten on the next resolve.
    std::fs::remove_file(&policy).unwrap();
    ensure(&data, &verify_against(&one.dir, &P1).unwrap()).unwrap();
    assert_eq!(
        std::fs::read_to_string(&policy).unwrap(),
        PRIVACY_PATCH,
        "a missing privacy overlay is restored on the next resolve, including rollback"
    );
    assert!(!backup.join(PRIVACY_PATCH_FILE).exists());
    assert_eq!(
        std::fs::read_to_string(profile.join("cordis.patch.yml")).unwrap(),
        overlay_v1
    );
    assert!(
        !profile.join("pnpm-workspace.yaml").exists(),
        "a file the new runtime added is removed by rollback"
    );
    assert_eq!(
        std::fs::read_to_string(
            data.join("deepseek/profiles-backups")
                .join(format!("rolled-back-{}", P2.commit))
                .join("cordis.patch.yml")
        )
        .unwrap(),
        overlay_v2
    );
    assert_eq!(
        std::fs::read_to_string(sessions.join("session-1.jsonl")).unwrap(),
        "{\"session\":1}\n"
    );
    assert_eq!(
        std::fs::read_to_string(sessions.join("session-2.jsonl")).unwrap(),
        "{\"session\":2}\n"
    );
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("deepseek/state.json")).unwrap())
            .unwrap();
    assert_eq!(state["active"]["commit"], P1.commit);
    assert!(state["previous"].is_null());
    assert!(state["profileBackup"].is_null());

    // Neither activation nor rollback ever used a profile replacement flag.
    let mut logs = probe_lines(&one);
    logs.push_str(&probe_lines(&two));
    assert!(!logs.contains("from-default-profile"), "{logs}");
}
