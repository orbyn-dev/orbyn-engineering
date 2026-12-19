-- Migration 147: match the effective cumulative lookup's COALESCE(session, '') equality
-- so the index serves the whole (account, harness, session, attempt, operation) group.
DROP INDEX IF EXISTS usage_requests_cumulative;
CREATE INDEX usage_requests_cumulative
    ON usage_requests(account, harness, COALESCE(session, ''), attempt, operation, id)
    WHERE semantics = 'cumulative';
