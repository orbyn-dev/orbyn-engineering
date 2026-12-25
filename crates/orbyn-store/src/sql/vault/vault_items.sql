-- 100% local encrypted vault items (never synced to cloud or account sync).
-- Ciphertext is XChaCha20-Poly1305 AEAD encrypted with per-item 24-byte nonce and bound AAD.
CREATE TABLE IF NOT EXISTS vault_items (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    category TEXT NOT NULL,
    env_var_name TEXT,
    username_or_hint TEXT,
    url_or_scope TEXT,
    ciphertext BLOB NOT NULL,
    nonce BLOB NOT NULL,
    last4_preview TEXT NOT NULL,
    project_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS vault_items_by_category ON vault_items (category, updated_at DESC);
CREATE INDEX IF NOT EXISTS vault_items_by_env_var ON vault_items (env_var_name) WHERE env_var_name IS NOT NULL;
