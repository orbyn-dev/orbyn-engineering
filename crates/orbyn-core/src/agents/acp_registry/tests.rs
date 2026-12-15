use super::*;
use crate::Core;
use orbyn_contracts::EngineTier;
use serde_json::json;

#[test]
fn names_that_reach_a_path_are_checked() {
    for bad in ["", ".", "..", "a/b", "a\\b", "../x", "a b", &"x".repeat(65)] {
        assert!(!safe_name(bad), "{bad}");
    }
    assert!(safe_name("agent-1.2.3+build"));
    for bad in ["-rf", "--registry=evil", "a b", "a;b", "$(x)"] {
        assert!(!safe_package(bad), "{bad}");
    }
    assert!(safe_package("@scope/agent@1.2.3"));
    assert!(safe_package("agent==1.2"));
}

#[test]
fn a_bad_entry_costs_only_itself() {
    let registry = Registry {
        agents: vec![
            json!({ "id": "good", "name": "Good", "version": "1.0" }),
            json!({ "id": "no-name" }),
            json!({ "id": "../up", "name": "Up", "version": "1.0" }),
            json!({ "id": "bad-version", "name": "V", "version": "../../x" }),
            json!("nonsense"),
        ],
    };
    let agents = parse_agents(registry);
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].id, "good");
}

#[test]
fn only_https_or_this_machine_is_fetched() {
    assert!(fetchable("https://example.com/a.tgz"));
    assert!(fetchable("http://127.0.0.1:9/a.tgz"));
    for bad in [
        "http://example.com/a",
        "file:///etc/passwd",
        "ftp://x/y",
        "nonsense",
    ] {
        assert!(!fetchable(bad), "{bad}");
    }
}

#[test]
fn a_binary_without_a_digest_cannot_be_installed() {
    let key = platform_candidates().into_iter().next().unwrap();
    let agent: Agent = serde_json::from_value(json!({
        "id": "a", "name": "A", "version": "1",
        "distribution": { "binary": { key: { "archive": "https://x/a.tgz", "cmd": "a" } } },
    }))
    .unwrap();
    assert!(!installable(&agent).contains(&"binary"));
}

#[test]
fn a_command_stays_inside_its_folder() {
    let dir = crate::testing::TempDir::new();
    std::fs::write(dir.path().join("agent"), "x").unwrap();
    assert!(command_path(dir.path(), "./agent").is_ok());
    for bad in ["../agent", "/bin/sh", "missing", "."] {
        assert!(command_path(dir.path(), bad).is_err(), "{bad}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_out_of_an_archive_is_refused() {
    let dir = crate::testing::TempDir::new();
    std::os::unix::fs::symlink("/etc/hosts", dir.path().join("agent")).unwrap();
    assert!(check_tree(dir.path()).is_err());
    assert!(command_path(dir.path(), "agent").is_err());
}

#[test]
fn platform_candidates_include_musl_and_windows_arm64_fallbacks() {
    assert_eq!(
        platform_candidates_for("linux", "x86_64", true),
        vec!["linux-x86_64-musl", "linux-x86_64"]
    );
    assert_eq!(
        platform_candidates_for("linux", "aarch64", true),
        vec!["linux-aarch64-musl", "linux-aarch64"]
    );
    assert_eq!(
        platform_candidates_for("linux", "x86_64", false),
        vec!["linux-x86_64"]
    );
    assert_eq!(
        platform_candidates_for("windows", "aarch64", false),
        vec!["windows-aarch64", "windows-x86_64"]
    );
    assert_eq!(
        platform_candidates_for("macos", "aarch64", false),
        vec!["darwin-aarch64"]
    );
    assert!(platform_candidates_for("freebsd", "x86_64", false).is_empty());

    if let Some(fallback) = platform_candidates().into_iter().last() {
        let agent: Agent = serde_json::from_value(json!({
            "id": "a", "name": "A", "version": "1",
            "distribution": {
                "binary": {
                    fallback: {
                        "archive": "https://example.com/agent.tgz",
                        "cmd": "agent",
                        "sha256": "deadbeef"
                    }
                }
            },
        }))
        .unwrap();
        assert!(installable(&agent).contains(&"binary"));
        assert_eq!(
            launch_line(&agent, "binary"),
            "Download and verify https://example.com/agent.tgz"
        );
    }
}

#[test]
fn search_ranking_orders_exact_prefix_word_substring_then_id() {
    let make = |id: &str, name: &str, description: &str| Agent {
        id: id.into(),
        name: name.into(),
        version: "1.0.0".into(),
        description: description.into(),
        distribution: Distribution::default(),
    };
    let ranked = rank_agents(
        vec![
            make("supercodexing", "Supercodexing", "substring match"),
            make("my-codex-b", "My Codex B", "word match b"),
            make("my-codex-a", "My Codex A", "word match a"),
            make("codex-cli", "Codex CLI", "prefix match"),
            make("codex", "Codex", "exact match"),
            make("unrelated", "Other", "no match"),
        ],
        "codex",
    );
    let ids: Vec<&str> = ranked.iter().map(|agent| agent.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "codex",
            "codex-cli",
            "my-codex-a",
            "my-codex-b",
            "supercodexing"
        ]
    );
}

#[test]
fn registry_cache_respects_fresh_ttl_and_stale_window() {
    let cache = RegistryCache::default();
    let url = "https://example.test/registry.json";
    let t0 = Instant::now();
    let sample = vec![Agent {
        id: "alpha".into(),
        name: "Alpha".into(),
        version: "1.0.0".into(),
        description: String::new(),
        distribution: Distribution::default(),
    }];
    cache.put(url, sample, t0);

    let before_ttl = t0 + REGISTRY_CACHE_TTL - Duration::from_secs(1);
    assert_eq!(cache.get_fresh(url, before_ttl).unwrap().len(), 1);

    let after_ttl = t0 + REGISTRY_CACHE_TTL + Duration::from_secs(1);
    assert!(cache.get_fresh(url, after_ttl).is_none());
    assert_eq!(cache.get_stale(url, after_ttl).unwrap().len(), 1);

    let after_stale = t0 + REGISTRY_STALE_TTL + Duration::from_secs(1);
    assert!(cache.get_stale(url, after_stale).is_none());
}

#[tokio::test]
async fn registry_agents_cache_serves_fresh_hit_and_stale_fallback_on_error() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let hits = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_hits = hits.clone();
    let server = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 1024];
            let _ = socket.read(&mut buf).await;
            let n = server_hits.fetch_add(1, Ordering::SeqCst);
            let body = r#"{"agents":[{"id":"cached-agent","name":"Cached","version":"1.0.0"}]}"#;
            let reply = if n == 0 {
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                )
            } else {
                "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n".to_owned()
            };
            let _ = socket.write_all(reply.as_bytes()).await;
        }
    });

    let dir = crate::testing::TempDir::new();
    let mut config =
        crate::app::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    let url = format!("http://{addr}/registry.json");
    config.acp_registry_url = url.clone();
    let core = Core::open(config).unwrap();

    let first = core.search_acp_registry("").await.unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // Fresh cache hit does not hit the server again.
    let second = core.search_acp_registry("").await.unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // Expire fresh TTL (keeping within 1h stale window): server returns 503 -> stale fallback succeeds.
    {
        let mut entries = REGISTRY_CACHE
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = entries.get_mut(&url)
            && let Some(aged) =
                Instant::now().checked_sub(REGISTRY_CACHE_TTL + Duration::from_secs(5))
        {
            entry.fetched_at = aged;
        } else {
            // On systems with very low uptime, Instant::now() - 305s would underflow; skip the aged test part cleanly.
            server.abort();
            return;
        }
    }
    let stale = core.search_acp_registry("").await.unwrap();
    assert_eq!(stale.len(), 1);
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    server.abort();
}

fn build_raw_tar_gz(entry_name: &str, payload: &[u8]) -> Vec<u8> {
    let mut header = [0u8; 512];
    let name_bytes = entry_name.as_bytes();
    header[..name_bytes.len()].copy_from_slice(name_bytes);
    header[100..108].copy_from_slice(b"0000644\0");
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");
    let size_octal = format!("{:011o}\0", payload.len());
    header[124..136].copy_from_slice(size_octal.as_bytes());
    header[136..148].copy_from_slice(b"00000000000\0");
    header[148..156].copy_from_slice(b"        ");
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let cksum: u32 = header.iter().map(|&b| u32::from(b)).sum();
    let cksum_field = format!("{cksum:06o}\0 ");
    header[148..156].copy_from_slice(cksum_field.as_bytes());

    let mut tar_bytes = Vec::new();
    tar_bytes.extend_from_slice(&header);
    tar_bytes.extend_from_slice(payload);
    let pad = (512 - (payload.len() % 512)) % 512;
    tar_bytes.extend(std::iter::repeat_n(0u8, pad));
    tar_bytes.extend(std::iter::repeat_n(0u8, 1024));

    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut gz, &tar_bytes).unwrap();
    gz.finish().unwrap()
}

fn build_raw_zip(entry_name: &str, payload: &[u8]) -> Vec<u8> {
    let name = entry_name.as_bytes();
    let name_len = u16::try_from(name.len()).unwrap();
    let payload_len = u32::try_from(payload.len()).unwrap();
    let mut out = Vec::new();
    // Local file header
    out.extend_from_slice(b"PK\x03\x04");
    out.extend_from_slice(&20u16.to_le_bytes()); // version needed
    out.extend_from_slice(&0u16.to_le_bytes()); // flags
    out.extend_from_slice(&0u16.to_le_bytes()); // method: store
    out.extend_from_slice(&0u16.to_le_bytes()); // mod time
    out.extend_from_slice(&0u16.to_le_bytes()); // mod date
    out.extend_from_slice(&0u32.to_le_bytes()); // crc32 (unused by entry scanner)
    out.extend_from_slice(&payload_len.to_le_bytes()); // compressed
    out.extend_from_slice(&payload_len.to_le_bytes()); // uncompressed
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // extra len
    out.extend_from_slice(name);
    out.extend_from_slice(payload);

    let cd_offset = u32::try_from(out.len()).unwrap();
    // Central directory header
    out.extend_from_slice(b"PK\x01\x02");
    out.extend_from_slice(&20u16.to_le_bytes()); // version made by
    out.extend_from_slice(&20u16.to_le_bytes()); // version needed
    out.extend_from_slice(&0u16.to_le_bytes()); // flags
    out.extend_from_slice(&0u16.to_le_bytes()); // method
    out.extend_from_slice(&0u16.to_le_bytes()); // mod time
    out.extend_from_slice(&0u16.to_le_bytes()); // mod date
    out.extend_from_slice(&0u32.to_le_bytes()); // crc32
    out.extend_from_slice(&payload_len.to_le_bytes());
    out.extend_from_slice(&payload_len.to_le_bytes());
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // extra len
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
    out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
    out.extend_from_slice(&0u32.to_le_bytes()); // local header offset
    out.extend_from_slice(name);

    let cd_size = u32::try_from(out.len()).unwrap() - cd_offset;
    // EOCD
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes()); // disk
    out.extend_from_slice(&0u16.to_le_bytes()); // cd disk
    out.extend_from_slice(&1u16.to_le_bytes()); // entries on disk
    out.extend_from_slice(&1u16.to_le_bytes()); // total entries
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out
}

#[tokio::test]
async fn pre_extract_guard_rejects_traversal_and_absolute_entries_before_staging() {
    for bad in [
        "../escape",
        "sub/../../escape",
        "/etc/passwd",
        "C:\\evil.exe",
    ] {
        assert!(validate_archive_entry_name(bad).is_err(), "{bad}");

        let dir = crate::testing::TempDir::new();
        let staging = dir.path().join("staging");
        std::fs::create_dir_all(&staging).unwrap();

        let tgz = dir.path().join("bad.tar.gz");
        std::fs::write(&tgz, build_raw_tar_gz(bad, b"x")).unwrap();
        assert!(extract(&tgz, "bad.tar.gz", &staging).await.is_err());
        assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);

        let zip = dir.path().join("bad.zip");
        std::fs::write(&zip, build_raw_zip(bad, b"x")).unwrap();
        assert!(extract(&zip, "bad.zip", &staging).await.is_err());
        assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
    }

    let dir = crate::testing::TempDir::new();
    let staging = dir.path().join("staging");
    std::fs::create_dir_all(&staging).unwrap();
    let good_tgz = dir.path().join("good.tar.gz");
    std::fs::write(&good_tgz, build_raw_tar_gz("bin/agent", b"ok")).unwrap();
    extract(&good_tgz, "good.tar.gz", &staging).await.unwrap();
    assert!(staging.join("bin/agent").is_file());
}

#[test]
fn registry_agent_maps_and_dedups_built_in_engines() {
    assert_eq!(built_in_engine_for_registry_agent("gemini"), Some("gemini"));
    assert_eq!(
        built_in_engine_for_registry_agent("gemini-cli"),
        Some("gemini")
    );
    assert_eq!(built_in_engine_for_registry_agent("kiro"), Some("kiro"));
    assert_eq!(built_in_engine_for_registry_agent("unknown-agent"), None);

    let acp_gemini = CustomEngine {
        id: "acp-gemini".into(),
        name: "Gemini".into(),
        tier: EngineTier::Acp,
        target: "npx".into(),
        args: vec!["-y".into(), "@google/gemini-cli".into(), "--acp".into()],
    };
    let custom_gemini = CustomEngine {
        id: "gemini".into(),
        name: "Gemini".into(),
        tier: EngineTier::Acp,
        target: "gemini".into(),
        args: vec!["--acp".into()],
    };

    assert_eq!(
        resolved_registry_engine("gemini-cli", &[], |id| id == "gemini").as_deref(),
        Some("gemini")
    );
    assert_eq!(
        resolved_registry_engine("gemini", std::slice::from_ref(&acp_gemini), |id| {
            id == "gemini"
        })
        .as_deref(),
        Some("gemini")
    );
    assert_eq!(
        resolved_registry_engine("gemini", std::slice::from_ref(&acp_gemini), |_| false).as_deref(),
        Some("acp-gemini")
    );
    assert_eq!(
        resolved_registry_engine("gemini-cli", &[custom_gemini], |_| false).as_deref(),
        Some("gemini")
    );
    assert_eq!(resolved_registry_engine("gemini", &[], |_| false), None);
}

#[tokio::test]
async fn install_acp_agent_returns_existing_built_in_without_duplicate_custom_entry() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let body = r#"{"agents":[{"id":"gemini-cli","name":"Gemini CLI","version":"0.20.0","distribution":{"npx":{"package":"@google/gemini-cli","args":["--acp"]}}}]}"#;
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 1024];
            let _ = socket.read(&mut buf).await;
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
        }
    });

    let dir = crate::testing::TempDir::new();
    let mut config =
        crate::app::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.acp_registry_url = format!("http://{addr}/registry.json");
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    core.store
        .save_custom_engine(
            &CustomEngine {
                id: "gemini".into(),
                name: "Gemini".into(),
                tier: EngineTier::Acp,
                target: "gemini".into(),
                args: vec!["--acp".into()],
            },
            "tester",
        )
        .unwrap();

    let entries = core.search_acp_registry("gemini").await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].engine.as_deref(), Some("gemini"));

    let status = core
        .install_acp_agent("gemini-cli", None, "tester")
        .await
        .unwrap();
    assert_eq!(status.id, "gemini");
    let custom_ids: Vec<String> = core
        .store
        .list_custom_engines()
        .unwrap()
        .into_iter()
        .map(|engine| engine.id)
        .collect();
    assert_eq!(custom_ids, vec!["gemini"]);
    server.abort();
}
