CREATE TABLE IF NOT EXISTS plugin_states (
    plugin_id TEXT PRIMARY KEY,
    enabled INTEGER NOT NULL,
    config_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS computer_app_grants (
    app_id TEXT PRIMARY KEY,
    bundle_or_aumid TEXT NOT NULL,
    display_name TEXT NOT NULL,
    icon_data_url TEXT,
    decision TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
