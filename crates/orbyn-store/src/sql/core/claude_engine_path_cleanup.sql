-- Migration 149: Claude runs only through the CLI driver; drop the retired device-local path preference.
DELETE FROM settings WHERE key IN ('pref:claude_engine_path', 'claude_engine_path');
DELETE FROM project_preferences WHERE key IN ('pref:claude_engine_path', 'claude_engine_path');
