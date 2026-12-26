use std::sync::Arc;

use orbyn_contracts::ForgeProvider;
use tokio::sync::Barrier;

use crate::forge::auth_context::{
    EphemeralGitAuth, ForgeWriteAuth, RedactedToken, current_forge_auth, redact_forge_secret,
    resolve_github_token, with_forge_auth, with_token_resolver,
};

fn synth_auth(repo: &str, account: &str, token: &str) -> ForgeWriteAuth {
    ForgeWriteAuth {
        provider: ForgeProvider::Github,
        host: "github.com".into(),
        repository: repo.into(),
        account: account.into(),
        token: RedactedToken::new(token),
    }
}

#[test]
fn redacted_token_and_secret_redaction_scrub_raw_url_and_base64_forms() {
    let secret = "gho_synth+red/11=22";
    let token = RedactedToken::new(secret);
    assert_eq!(format!("{token}"), "[redacted]");
    assert_eq!(format!("{token:?}"), "[redacted]");
    let auth_dbg = format!("{:?}", synth_auth("org-a/repo-1", "acct-red", secret));
    assert!(!auth_dbg.contains(secret) && auth_dbg.contains("[redacted]"));

    let sample = "raw=gho_synth+red/11=22 u=gho_synth%2Bred%2F11%3D22 l=gho_synth%2bred%2f11%3d22 b64=Z2hvX3N5bnRoK3JlZC8xMT0yMg== basic=eC1hY2Nlc3MtdG9rZW46Z2hvX3N5bnRoK3JlZC8xMT0yMg==";
    let redacted = redact_forge_secret(sample, secret);
    assert!(!redacted.contains(secret) && !redacted.contains("%2B") && !redacted.contains("%2b"));
    assert!(!redacted.contains("Z2hvX3N5bnRo") && !redacted.contains("eC1hY2Nlc3MtdG9rZW46"));
    assert_eq!(redacted.matches("[redacted]").count(), 5);
}

#[tokio::test]
async fn simultaneous_jobs_barrier_isolates_credentials_and_cleans_up_ephemeral_dirs() {
    let barrier = Arc::new(Barrier::new(2));
    let (red, blue) = ("gho_synth_red_111111111111", "gho_synth_blue_222222222222");

    let run = |repo: &'static str,
               acct: &'static str,
               tok: &'static str,
               other: &'static str,
               b: Arc<Barrier>| async move {
        let auth = synth_auth(repo, acct, tok);
        with_forge_auth(auth, async move {
            let active = current_forge_auth().unwrap();
            assert_eq!((active.account.as_str(), active.repository.as_str()), (acct, repo));
            let ephemeral = EphemeralGitAuth::create(&active).unwrap();
            let dir = ephemeral.dir().to_path_buf();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
                assert_eq!(std::fs::metadata(dir.join("token")).unwrap().permissions().mode() & 0o777, 0o600);
            }
            b.wait().await;
            #[cfg(unix)]
            let mut cmd = {
                let mut c = tokio::process::Command::new("/bin/sh");
                c.args(["-c", "printf '%s|%s|%s' \"${GITHUB_TOKEN:-}\" \"$($GIT_ASKPASS Username)\" \"$($GIT_ASKPASS Password)\""]);
                c
            };
            #[cfg(windows)]
            let mut cmd = {
                let mut c = tokio::process::Command::new("cmd");
                // cmd.exe parses the command tail itself, including the quoted helper path.
                c.args(["/D", "/C"]).raw_arg(r#"echo %GITHUB_TOKEN% & call "%GIT_ASKPASS%" Username && call "%GIT_ASKPASS%" Password"#);
                c
            };
            cmd.env("GITHUB_TOKEN", "gho_ambient_wrong").env("GH_TOKEN", "gho_ambient_wrong");
            ephemeral.apply(&mut cmd);
            let out = cmd.output().await.unwrap();
            assert!(out.status.success());
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(!stdout.contains("gho_ambient_wrong") && !stdout.contains(other));
            assert!(stdout.contains("x-access-token") && stdout.contains(tok));
            drop(ephemeral);
            assert!(!dir.exists());
        })
        .await;
    };

    tokio::join!(
        run("org-a/repo-1", "acct-red", red, blue, barrier.clone()),
        run("org-b/repo-2", "acct-blue", blue, red, barrier),
    );
}

#[tokio::test]
async fn resolve_github_token_supports_injected_resolver_and_fails_closed_on_revocation() {
    let resolver = Arc::new(|host: &str, acct: &str| match (host, acct) {
        ("github.com", "acct-red") => Ok("gho_synth_red_111111111111\n".into()),
        ("github.com", "acct-bad") => Ok("gho_synth_red\ninjected: true".into()),
        _ => Err(orbyn_util::error::CoreError::PolicyDenied("revoked".into())),
    });
    with_token_resolver(resolver, async {
        assert_eq!(
            resolve_github_token("github.com", "acct-red")
                .await
                .unwrap()
                .expose(),
            "gho_synth_red_111111111111"
        );
        assert!(matches!(
            resolve_github_token("github.com", "acct-bad")
                .await
                .unwrap_err(),
            orbyn_util::error::CoreError::PolicyDenied(_)
        ));
        assert!(matches!(
            resolve_github_token("github.com", "revoked")
                .await
                .unwrap_err(),
            orbyn_util::error::CoreError::PolicyDenied(_)
        ));
    })
    .await;
}

#[tokio::test]
async fn git_user_redacts_active_forge_token_from_stderr_errors() {
    let dir = std::env::temp_dir().join(format!("orbyn-git-redact-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let secret = "gho_synth_red_111111111111";
    let err = with_forge_auth(synth_auth("org-a/repo-1", "acct-red", secret), async {
        crate::git::git_user(
            &dir,
            &["rev-parse", "--verify", &format!("refs/heads/{secret}")],
            std::time::Duration::from_secs(10),
        )
        .await
        .unwrap_err()
    })
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!err.to_string().contains(secret));
}
