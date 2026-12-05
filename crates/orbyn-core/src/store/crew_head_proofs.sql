-- Migration 101: a person's proof of a Crew task's checks on its pull request's head (`POST /api/crew/tasks/{id}/prove-head`). One
-- row per (task, head): the head commit the checks ran on, in full, the verdict, and the Evidence the verifier wrote, as a JSON
-- list. It is a table of its own, never `crew_evidence`: Review and the merge proof count every Evidence of a task as the task's
-- own verification, and the protocol's Evidence has no field that says it belongs to another commit than the task's result. The
-- row is the record for `head` alone, so a pull request that moves on again is not covered by it. A task's rows go when the task
-- does, and the writer keeps the newest ten of a task.
CREATE TABLE crew_head_proofs (
    task_id TEXT NOT NULL REFERENCES crew_tasks(id) ON DELETE CASCADE,
    head TEXT NOT NULL CHECK(length(head) IN (40, 64)),
    outcome TEXT NOT NULL CHECK(outcome IN ('passed', 'failed')),
    evidence TEXT NOT NULL CHECK(json_valid(evidence)),
    proved_unix INTEGER NOT NULL,
    PRIMARY KEY (task_id, head)
);
CREATE INDEX crew_head_proofs_newest ON crew_head_proofs(task_id, proved_unix);
