//! Machine-local forge identity rules. Never synced across devices.

use orbyn_contracts::{
    ForgeIdentityRule, ForgeIdentityScope, ForgeProvider, UpsertForgeIdentityRule,
};
use rusqlite::{Row, params};

use crate::error::{CoreError, Result};
use crate::util::{new_id, now};
use crate::{Store, parse_wire, wire_name};

fn has_invalid_chars(value: &str) -> bool {
    value
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace())
}

fn is_valid_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !matches!(segment, "." | "..")
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn strip_git_suffix_ci(value: &str) -> &str {
    if value
        .as_bytes()
        .last_chunk::<4>()
        .is_some_and(|tail| tail.eq_ignore_ascii_case(b".git"))
    {
        &value[..value.len() - 4]
    } else {
        value
    }
}

fn normalize_host(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('.')
        || trimmed.starts_with('-')
        || trimmed.ends_with('-')
        || trimmed.contains("..")
        || trimmed.contains(['/', '@', ':', '?', '#', '\\', '*'])
        || has_invalid_chars(trimmed)
    {
        return Err(CoreError::Invalid("Enter a valid forge host name.".into()));
    }
    let host = trimmed.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty()
        || host.ends_with('-')
        || host
            .split('.')
            .any(|label| label.is_empty() || label.starts_with('-') || label.ends_with('-'))
    {
        return Err(CoreError::Invalid("Enter a valid forge host name.".into()));
    }
    Ok(host)
}

fn normalize_account(raw: &str) -> Result<String> {
    let account = raw.trim();
    if account.is_empty()
        || account.starts_with('-')
        || has_invalid_chars(account)
        || !account
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'@'))
    {
        return Err(CoreError::Invalid(
            "Choose a valid signed-in account name.".into(),
        ));
    }
    Ok(account.to_owned())
}

fn normalize_target(scope: ForgeIdentityScope, host: &str, raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.contains(['?', '#', '\\', ':']) || has_invalid_chars(trimmed) {
        return Err(CoreError::Invalid(
            "Enter a valid forge identity target.".into(),
        ));
    }
    let target = trimmed.trim_matches('/').to_ascii_lowercase();
    match scope {
        ForgeIdentityScope::Repository => {
            if target.contains('*') {
                return Err(CoreError::Invalid(
                    "Repository rules must use owner/repo format.".into(),
                ));
            }
            let target = strip_git_suffix_ci(&target);
            let segments: Vec<&str> = target.split('/').collect();
            if segments.len() < 2 || !segments.iter().all(|segment| is_valid_segment(segment)) {
                return Err(CoreError::Invalid(
                    "Repository rules must use owner/repo format.".into(),
                ));
            }
            Ok(target.to_owned())
        }
        ForgeIdentityScope::Owner => {
            if target.contains(['/', '*']) || !is_valid_segment(&target) {
                return Err(CoreError::Invalid(
                    "Owner rules must name a single organization or user.".into(),
                ));
            }
            Ok(target)
        }
        ForgeIdentityScope::HostDefault => {
            if target.is_empty() || target == "*" || target == host {
                Ok("*".to_owned())
            } else {
                Err(CoreError::Invalid(
                    "Host default rules must target '*' or the rule's host.".into(),
                ))
            }
        }
    }
}

fn rule_row(row: &Row<'_>) -> rusqlite::Result<ForgeIdentityRule> {
    let provider: ForgeProvider = parse_wire(1, row.get("provider")?)?;
    let scope: ForgeIdentityScope = parse_wire(3, row.get("scope")?)?;
    Ok(ForgeIdentityRule {
        id: row.get("id")?,
        provider,
        host: row.get("host")?,
        scope,
        target: row.get("target")?,
        account: row.get("account")?,
        origin_id: row.get("origin_id")?,
        updated_at: row.get("updated_at")?,
    })
}

impl Store {
    pub fn list_forge_identity_rules(&self) -> Result<Vec<ForgeIdentityRule>> {
        let conn = self.reader();
        let mut stmt = conn.prepare(
            "SELECT id, provider, host, scope, target, account, origin_id, updated_at
             FROM forge_identity_rules
             ORDER BY provider, host,
                 CASE scope
                     WHEN 'repository' THEN 0
                     WHEN 'owner' THEN 1
                     ELSE 2
                 END,
                 target",
        )?;
        let rows = stmt.query_map([], rule_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn upsert_forge_identity_rule(
        &self,
        input: &UpsertForgeIdentityRule,
    ) -> Result<ForgeIdentityRule> {
        let host = normalize_host(&input.host)?;
        let target = normalize_target(input.scope, &host, &input.target)?;
        let account = normalize_account(&input.account)?;
        let origin_id = input
            .origin_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let provider = wire_name(input.provider)?;
        let scope = wire_name(input.scope)?;
        let id = new_id();
        let updated_at = now();
        self.commit(|tx, _| {
            let rule = tx.query_row(
                "INSERT INTO forge_identity_rules (
                    id, provider, host, scope, target, account, origin_id, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(provider, host, scope, target) DO UPDATE SET
                    account = excluded.account,
                    origin_id = COALESCE(excluded.origin_id, forge_identity_rules.origin_id),
                    updated_at = excluded.updated_at
                 RETURNING id, provider, host, scope, target, account, origin_id, updated_at",
                params![
                    id, provider, host, scope, target, account, origin_id, updated_at
                ],
                rule_row,
            )?;
            Ok(rule)
        })
    }

    pub fn delete_forge_identity_rule(&self, id: &str) -> Result<bool> {
        self.commit(|tx, _| {
            let deleted = tx.execute("DELETE FROM forge_identity_rules WHERE id = ?1", [id])?;
            Ok(deleted > 0)
        })
    }

    pub fn delete_forge_identity_rule_by_key(
        &self,
        provider: ForgeProvider,
        host: &str,
        scope: ForgeIdentityScope,
        target: &str,
    ) -> Result<bool> {
        let host = normalize_host(host)?;
        let target = normalize_target(scope, &host, target)?;
        let provider = wire_name(provider)?;
        let scope = wire_name(scope)?;
        self.commit(|tx, _| {
            let deleted = tx.execute(
                "DELETE FROM forge_identity_rules
                 WHERE provider = ?1 AND host = ?2 AND scope = ?3 AND target = ?4",
                params![provider, host, scope, target],
            )?;
            Ok(deleted > 0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrations;
    use crate::testing::TempDir;

    #[test]
    fn forge_identity_rule_crud_normalizes_and_upserts_in_place() {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("forge-id.sqlite3"), "epoch-a").unwrap();

        let created = store
            .upsert_forge_identity_rule(&UpsertForgeIdentityRule {
                provider: ForgeProvider::Github,
                host: "GitHub.COM.".into(),
                scope: ForgeIdentityScope::Repository,
                target: "Orbyn-Dev/Orbyn-Engineering".into(),
                account: "alice-work".into(),
                origin_id: Some("origin-1".into()),
            })
            .unwrap();
        assert_eq!(created.host, "github.com");
        assert_eq!(created.target, "orbyn-dev/orbyn-engineering");
        assert_eq!(created.account, "alice-work");
        assert_eq!(created.origin_id.as_deref(), Some("origin-1"));

        let updated = store
            .upsert_forge_identity_rule(&UpsertForgeIdentityRule {
                provider: ForgeProvider::Github,
                host: "github.com".into(),
                scope: ForgeIdentityScope::Repository,
                target: "orbyn-dev/orbyn-engineering.GIT".into(),
                account: "alice-oss".into(),
                origin_id: None,
            })
            .unwrap();
        assert_eq!(updated.id, created.id);
        assert_eq!(updated.account, "alice-oss");
        // Updating via Settings without origin_id preserves the pinned origin_id.
        assert_eq!(updated.origin_id.as_deref(), Some("origin-1"));

        let subgroup = store
            .upsert_forge_identity_rule(&UpsertForgeIdentityRule {
                provider: ForgeProvider::Gitlab,
                host: "gitlab.com".into(),
                scope: ForgeIdentityScope::Repository,
                target: "Acme/Subgroup-A/Service.git".into(),
                account: "alice-gitlab".into(),
                origin_id: None,
            })
            .unwrap();
        assert_eq!(subgroup.target, "acme/subgroup-a/service");
        assert!(store.delete_forge_identity_rule(&subgroup.id).unwrap());

        for (host, scope, target, account) in [
            (
                "user@github.com:443",
                ForgeIdentityScope::HostDefault,
                "*",
                "alice",
            ),
            (
                "github.com",
                ForgeIdentityScope::Owner,
                "orbyn-dev",
                "-flag",
            ),
            (
                "github.com",
                ForgeIdentityScope::Repository,
                "orbyn-dev/..",
                "alice",
            ),
            (
                "gitlab.com",
                ForgeIdentityScope::Repository,
                "acme/../service",
                "alice",
            ),
            (
                "github.com",
                ForgeIdentityScope::Repository,
                "org/😀a",
                "alice",
            ),
            (
                "github.com",
                ForgeIdentityScope::Repository,
                "org/😀.git",
                "alice",
            ),
        ] {
            assert!(
                store
                    .upsert_forge_identity_rule(&UpsertForgeIdentityRule {
                        provider: ForgeProvider::Github,
                        host: host.into(),
                        scope,
                        target: target.into(),
                        account: account.into(),
                        origin_id: None,
                    })
                    .is_err()
            );
        }

        let host_default = store
            .upsert_forge_identity_rule(&UpsertForgeIdentityRule {
                provider: ForgeProvider::Github,
                host: "github.com".into(),
                scope: ForgeIdentityScope::HostDefault,
                target: "github.com".into(),
                account: "alice-personal".into(),
                origin_id: None,
            })
            .unwrap();
        assert_eq!(host_default.target, "*");

        let all = store.list_forge_identity_rules().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].scope, ForgeIdentityScope::Repository);
        assert_eq!(all[1].scope, ForgeIdentityScope::HostDefault);

        assert!(store.delete_forge_identity_rule(&created.id).unwrap());
        assert!(!store.delete_forge_identity_rule(&created.id).unwrap());
        assert_eq!(store.list_forge_identity_rules().unwrap().len(), 1);
    }

    #[test]
    fn migration_158_rewind_preserves_rules_and_fails_closed_on_partial_schema() {
        let dir = TempDir::new();
        let path = dir.path().join("migration-158-rewind.sqlite3");
        let store = Store::open(&path, "epoch-a").unwrap();
        let saved = store
            .upsert_forge_identity_rule(&UpsertForgeIdentityRule {
                provider: ForgeProvider::Github,
                host: "github.com".into(),
                scope: ForgeIdentityScope::Owner,
                target: "orbyn-dev".into(),
                account: "work-acct".into(),
                origin_id: None,
            })
            .unwrap();
        drop(store);

        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute("DELETE FROM schema_migrations WHERE version = 158", [])
                .unwrap();
        }

        let reopened = Store::open(&path, "epoch-a").unwrap();
        let sql = migrations::MIGRATIONS
            .iter()
            .find(|(v, _)| *v == 158)
            .unwrap()
            .1;
        let recorded: String = reopened
            .reader()
            .query_row(
                "SELECT checksum FROM schema_migrations WHERE version = 158",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(recorded, crate::db::migration_checksum::checksum(sql));
        let rules = reopened.list_forge_identity_rules().unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].id, saved.id);
        assert_eq!(rules[0].account, "work-acct");
        drop(reopened);

        // Fail closed when the table exists but its index is missing.
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute("DROP INDEX forge_identity_rules_by_provider_host", [])
                .unwrap();
            conn.execute("DELETE FROM schema_migrations WHERE version = 158", [])
                .unwrap();
        }

        assert!(Store::open(&path, "epoch-b").is_err());

        let conn = rusqlite::Connection::open(&path).unwrap();
        let recorded: bool = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE version = 158)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!recorded);

        conn.execute(
            "CREATE INDEX forge_identity_rules_by_provider_host ON forge_identity_rules(provider, host, scope, target)",
            [],
        )
        .unwrap();
        drop(conn);
        assert!(Store::open(&path, "epoch-c").is_ok());
    }
}
