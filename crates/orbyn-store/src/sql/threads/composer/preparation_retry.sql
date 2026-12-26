
ALTER TABLE thread_setup ADD COLUMN script TEXT;
ALTER TABLE thread_setup ADD COLUMN run_id TEXT;
ALTER TABLE thread_setup ADD COLUMN prompt TEXT;
ALTER TABLE thread_setup ADD COLUMN attachment_ids TEXT;
ALTER TABLE thread_setup ADD COLUMN engine TEXT;
ALTER TABLE thread_setup ADD COLUMN model_selection TEXT;
ALTER TABLE runs ADD COLUMN preparation_retry_of TEXT;
ALTER TABLE runs ADD COLUMN preparation_handoff TEXT;
ALTER TABLE queued_messages ADD COLUMN preparation_run_id TEXT;
