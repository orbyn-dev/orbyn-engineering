use super::{signed_version, update_channel_from, version_binding};

const SIGNED: &str = "timestamp:1700000000\tfile:app_1.2.3_x64.msi.zip\tversion:1.2.3";

/// A minisign `.sig` file, base64 encoded the way an update manifest carries it. The signature
/// bodies are placeholders: these tests cover the version binding, not the cryptography, which
/// stays the updater plugin's (`Update::download`/`verify`).
fn signature(trusted_comment: &str) -> String {
    use base64::Engine;
    let file = format!(
        "untrusted comment: signature from tauri secret key\nplaceholder signature\n\
         trusted comment: {trusted_comment}\nplaceholder global signature"
    );
    base64::engine::general_purpose::STANDARD.encode(file)
}

#[test]
fn a_release_signed_for_the_announced_version_is_accepted() {
    let signature = signature(SIGNED);
    assert_eq!(signed_version(&signature).as_deref(), Some("1.2.3"));
    assert!(version_binding("1.2.3", &signature).is_ok());
    // The CLI and the endpoint may spell the same version differently.
    assert!(version_binding("v1.2.3", &signature).is_ok());
}

#[test]
fn a_release_without_a_versioned_signature_is_rejected() {
    // Unsigned, blank, or not a signature at all.
    assert!(version_binding("1.2.3", "").is_err());
    assert!(version_binding("1.2.3", "   ").is_err());
    assert!(version_binding("1.2.3", "not base64").is_err());
    // A signature made by a CLI that did not record the version names no version.
    let unversioned = signature("timestamp:1600000000\tfile:app_1.0.0_x64.msi.zip");
    assert_eq!(signed_version(&unversioned), None);
    assert!(version_binding("1.2.3", &unversioned).is_err());
}

#[test]
fn a_tampered_signature_is_rejected() {
    // An endpoint announcing a newer version than the artifact was signed for.
    let err = version_binding("9.9.9", &signature(SIGNED)).unwrap_err();
    assert!(err.contains("1.2.3") && err.contains("9.9.9"), "{err}");
    // A trusted comment edited after signing no longer names the announced version.
    let edited = signature("timestamp:1700000000\tfile:app.zip\tversion:1.2.4");
    assert!(version_binding("1.2.3", &edited).is_err());
    // Only a whole `version:` field counts, never the tail of another field.
    assert_eq!(
        signed_version(&signature("timestamp:1\tfile:app-version:2.zip")),
        None
    );
}

#[test]
fn the_shipped_updater_configuration_requires_a_signed_version() {
    let config: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json"))
        .expect("tauri.conf.json is not valid JSON");
    let updater: tauri_plugin_updater::Config =
        serde_json::from_value(config["plugins"]["updater"].clone())
            .expect("the updater configuration does not match the plugin's schema");
    assert!(
        updater.require_signed_version,
        "the app updater must reject a version its signature does not cover"
    );
}

#[test]
fn empty_or_invalid_update_channel_values_mean_no_channel() {
    assert!(update_channel_from(None, None).is_none());
    assert!(update_channel_from(Some(""), Some("https://example.test/latest.json")).is_none());
    assert!(update_channel_from(Some("key"), Some("")).is_none());
    assert!(update_channel_from(Some("key"), Some("not a url")).is_none());
    assert!(update_channel_from(Some("key"), Some("file:///tmp/latest.json")).is_none());
    let (key, endpoint) =
        update_channel_from(Some(" key "), Some(" http://127.0.0.1:47155/latest.json ")).unwrap();
    assert_eq!(key, "key");
    assert_eq!(endpoint.as_str(), "http://127.0.0.1:47155/latest.json");
}
