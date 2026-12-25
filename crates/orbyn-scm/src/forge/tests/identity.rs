//! Unit tests for forge identity parsing, precedence resolution, and `gh auth status` parsing.

use orbyn_contracts::{
    ForgeIdentityRule, ForgeIdentityScope, ForgeIdentityStatus, ForgeProvider,
    ResolvedForgeIdentity,
};

use super::super::identity::{
    ResolveForgeIdentityInput, parse_remote_origin, resolve_forge_identity,
};
use super::super::status::{auth_accounts, auth_host_accounts};

fn rule(
    scope: ForgeIdentityScope,
    target: &str,
    account: &str,
    origin_id: Option<&str>,
) -> ForgeIdentityRule {
    ForgeIdentityRule {
        id: format!("fid-{target}"),
        provider: ForgeProvider::Github,
        host: "github.com".into(),
        scope,
        target: target.into(),
        account: account.into(),
        origin_id: origin_id.map(str::to_owned),
        updated_at: "2026-01-01T00:00:00Z".into(),
    }
}

fn resolve(
    host: &str,
    repository: &str,
    current_origin_id: Option<&str>,
    transport_supported: bool,
    rules: &[ForgeIdentityRule],
    accounts: &[&str],
    has_unavailable_accounts: bool,
) -> ResolvedForgeIdentity {
    let available: Vec<String> = accounts.iter().map(|s| (*s).to_owned()).collect();
    resolve_forge_identity(&ResolveForgeIdentityInput {
        provider: ForgeProvider::Github,
        host,
        repository,
        current_origin_id,
        transport_supported,
        rules,
        available_accounts: &available,
        has_unavailable_accounts,
    })
}

#[test]
fn precedence_prefers_repository_then_owner_then_host_default() {
    let all_rules = vec![
        rule(ForgeIdentityScope::HostDefault, "*", "personal", None),
        rule(ForgeIdentityScope::Owner, "orbyn-dev", "oss", None),
        rule(
            ForgeIdentityScope::Repository,
            "orbyn-dev/app",
            "work",
            Some("orig-1"),
        ),
    ];
    for (host, repo, orig, want_acct, want_scope, want_label) in [
        (
            "GitHub.COM",
            "Orbyn-Dev/App",
            Some("orig-1"),
            "work",
            ForgeIdentityScope::Repository,
            "repository rule",
        ),
        (
            "github.com",
            "orbyn-dev/other",
            Some("orig-2"),
            "oss",
            ForgeIdentityScope::Owner,
            "owner rule",
        ),
        (
            "github.com",
            "someone/repo",
            Some("orig-3"),
            "personal",
            ForgeIdentityScope::HostDefault,
            "host default",
        ),
    ] {
        let res = resolve(
            host,
            repo,
            orig,
            true,
            &all_rules,
            &["work", "oss", "personal"],
            false,
        );
        assert_eq!(res.status, ForgeIdentityStatus::Ready);
        assert_eq!(res.account.as_deref(), Some(want_acct));
        assert_eq!(res.rule_scope, Some(want_scope));
        assert_eq!(res.rule_label, want_label);
    }
}

#[test]
fn revoked_repo_or_owner_rules_fail_closed_without_falling_through() {
    let repo_rules = vec![
        rule(ForgeIdentityScope::HostDefault, "*", "personal", None),
        rule(ForgeIdentityScope::Owner, "orbyn-dev", "oss", None),
        rule(
            ForgeIdentityScope::Repository,
            "orbyn-dev/app",
            "revoked-work",
            None,
        ),
    ];
    let res = resolve(
        "github.com",
        "orbyn-dev/app",
        Some("orig-1"),
        true,
        &repo_rules,
        &["oss", "personal"],
        false,
    );
    assert_eq!(res.status, ForgeIdentityStatus::AccountUnavailable);
    assert_eq!(res.account, None);
    assert_eq!(res.rule_scope, Some(ForgeIdentityScope::Repository));

    let owner_rules = vec![
        rule(ForgeIdentityScope::HostDefault, "*", "personal", None),
        rule(ForgeIdentityScope::Owner, "orbyn-dev", "revoked-org", None),
    ];
    let owner_res = resolve(
        "github.com",
        "orbyn-dev/app",
        None,
        true,
        &owner_rules,
        &["personal"],
        false,
    );
    assert_eq!(owner_res.status, ForgeIdentityStatus::AccountUnavailable);
    assert_eq!(owner_res.account, None);
    assert_eq!(owner_res.rule_scope, Some(ForgeIdentityScope::Owner));
}

#[test]
fn origin_id_drift_and_unsupported_transport_block() {
    let pinned = vec![rule(
        ForgeIdentityScope::Repository,
        "orbyn-dev/app",
        "work",
        Some("orig-old"),
    )];
    let drifted = resolve(
        "github.com",
        "orbyn-dev/app",
        Some("orig-new"),
        true,
        &pinned,
        &["work"],
        false,
    );
    assert_eq!(drifted.status, ForgeIdentityStatus::RemoteChanged);
    assert_eq!(drifted.account, None);
    assert_eq!(drifted.rule_scope, Some(ForgeIdentityScope::Repository));

    let host_default = vec![rule(ForgeIdentityScope::HostDefault, "*", "alice", None)];
    let bad = resolve(
        "github.com",
        "orbyn-dev/app",
        None,
        false,
        &host_default,
        &["alice"],
        false,
    );
    assert_eq!(bad.status, ForgeIdentityStatus::UnsupportedTransport);
    assert_eq!(bad.account, None);
}

#[test]
fn single_account_without_rules_stays_ready_and_expired_second_account_blocks() {
    let single = resolve(
        "github.com",
        "orbyn-dev/app",
        Some("orig-1"),
        true,
        &[],
        &["alice"],
        false,
    );
    assert_eq!(single.status, ForgeIdentityStatus::Ready);
    assert_eq!(single.account.as_deref(), Some("alice"));
    assert_eq!(single.rule_label, "single signed-in account");

    // Two accounts where one expired must never silently auto-select the remaining account.
    for (accts, has_unavail, want) in [
        (
            &["alice-work"][..],
            true,
            ForgeIdentityStatus::MissingMapping,
        ),
        (
            &["alice-work", "alice-oss"][..],
            false,
            ForgeIdentityStatus::MissingMapping,
        ),
        (&[][..], true, ForgeIdentityStatus::AccountUnavailable),
    ] {
        let res = resolve(
            "github.com",
            "orbyn-dev/app",
            Some("orig-1"),
            true,
            &[],
            accts,
            has_unavail,
        );
        assert_eq!(res.status, want);
        assert_eq!(res.account, None);
    }
}

#[test]
fn parse_remote_origin_handles_https_ssh_case_insensitive_git_and_rejects_unsupported() {
    let https = parse_remote_origin(
        "https://GitHub.com/Orbyn-Dev/Orbyn-Engineering.GIT",
        ForgeProvider::Github,
    );
    assert!(https.transport_supported);
    assert_eq!(https.host, "github.com");
    assert_eq!(https.repository, "orbyn-dev/orbyn-engineering");

    let scp = parse_remote_origin(
        "git@ghe.corp.example:Team/Service.git",
        ForgeProvider::Github,
    );
    assert!(scp.transport_supported);
    assert_eq!(scp.host, "ghe.corp.example");
    assert_eq!(scp.repository, "team/service");

    for bad in [
        "http://github.com/org/repo.git",
        "https://user:token@github.com/org/repo.git",
        "/tmp/local-repo",
    ] {
        assert!(!parse_remote_origin(bad, ForgeProvider::Github).transport_supported);
    }

    let http_repo = parse_remote_origin(
        "http://github.com/Orbyn-Dev/Demo.git",
        ForgeProvider::Github,
    );
    assert!(!http_repo.transport_supported);
    assert_eq!(http_repo.host, "github.com");
    assert_eq!(http_repo.repository, "orbyn-dev/demo");
}

#[test]
fn parse_remote_origin_preserves_gitlab_subgroups_and_normalizes_azure_devops_paths() {
    let gitlab_a = parse_remote_origin(
        "https://gitlab.com/Acme/Subgroup-A/Service.git",
        ForgeProvider::Gitlab,
    );
    let gitlab_b = parse_remote_origin(
        "git@gitlab.com:Acme/Subgroup-B/Service.git",
        ForgeProvider::Gitlab,
    );
    let gitlab_deep = parse_remote_origin(
        "ssh://git@gitlab.example.com:2222/Org/Team/Platform/Api.git",
        ForgeProvider::Gitlab,
    );
    assert!(gitlab_a.transport_supported);
    assert!(gitlab_b.transport_supported);
    assert!(gitlab_deep.transport_supported);
    assert_eq!(gitlab_a.repository, "acme/subgroup-a/service");
    assert_eq!(gitlab_b.repository, "acme/subgroup-b/service");
    assert_ne!(gitlab_a.repository, gitlab_b.repository);
    assert_eq!(gitlab_deep.repository, "org/team/platform/api");

    let az_https = parse_remote_origin(
        "https://dev.azure.com/AcmeOrg/CoreProj/_git/ServiceRepo",
        ForgeProvider::AzureDevops,
    );
    let az_ssh = parse_remote_origin(
        "git@ssh.dev.azure.com:v3/AcmeOrg/CoreProj/ServiceRepo",
        ForgeProvider::AzureDevops,
    );
    let az_default = parse_remote_origin(
        "https://dev.azure.com/AcmeOrg/_git/AcmeOrg.git",
        ForgeProvider::AzureDevops,
    );
    assert!(az_https.transport_supported);
    assert!(az_ssh.transport_supported);
    assert!(az_default.transport_supported);
    assert_eq!(az_https.repository, "acmeorg/coreproj/servicerepo");
    assert_eq!(az_ssh.repository, "acmeorg/coreproj/servicerepo");
    assert_eq!(az_default.repository, "acmeorg/acmeorg");
}

#[test]
fn gh_auth_status_parses_multi_host_multi_account_and_marks_failed_logins_unavailable() {
    let sample = r#"
github.com
  ✓ Logged in to github.com account alice-work (keyring)
  - Active account: true
  - Git operations protocol: https

  ✓ Logged in to github.com account alice-oss (keyring)
  - Active account: false
  - Git operations protocol: ssh

ghe.corp.example
  ✓ Logged in to ghe.corp.example account alice-corp (keyring)
  - Active account: true

  X Failed to log in to ghe.corp.example account alice-expired (keyring)
  - The token in keyring is invalid.
"#;
    let parsed: Vec<_> = auth_host_accounts(sample)
        .into_iter()
        .map(|a| (a.host, a.account, a.active, a.available))
        .collect();
    assert_eq!(
        parsed,
        vec![
            ("github.com".into(), "alice-work".into(), true, true),
            ("github.com".into(), "alice-oss".into(), false, true),
            ("ghe.corp.example".into(), "alice-corp".into(), true, true),
            (
                "ghe.corp.example".into(),
                "alice-expired".into(),
                false,
                false
            ),
        ]
    );
    assert_eq!(
        auth_accounts(sample),
        vec!["alice-work", "alice-oss", "alice-corp"]
    );
}
