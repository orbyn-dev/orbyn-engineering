-- Machine-local rules mapping a repository, owner, or host default to a signed-in forge account.
-- Never synced across devices.
CREATE TABLE forge_identity_rules (
    id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    host TEXT NOT NULL,
    scope TEXT NOT NULL,
    target TEXT NOT NULL,
    account TEXT NOT NULL,
    origin_id TEXT,
    updated_at TEXT NOT NULL,
    UNIQUE(provider, host, scope, target)
);
CREATE INDEX forge_identity_rules_by_provider_host
    ON forge_identity_rules(provider, host, scope, target);
