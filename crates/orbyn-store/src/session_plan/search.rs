//! Quick Jump searches only step titles in current, trusted project sessions.
use std::collections::HashMap;

use orbyn_contracts::{
    SessionPlanStep, SessionPlanStepMatch, SessionPlanStepResults, SessionPlanStepSearch,
};
use rusqlite::{OptionalExtension, params, params_from_iter};

use super::Store;
use crate::error::{CoreError, Result};

const SESSION_LIMIT: usize = 64;
const MATCH_LIMIT: usize = 20;

impl Store {
    pub fn search_plan_steps(
        &self,
        project: &str,
        request: &SessionPlanStepSearch,
    ) -> Result<SessionPlanStepResults> {
        let query = request.query.trim();
        if !(2..=100).contains(&query.chars().count()) {
            return Err(CoreError::Invalid(
                "Search with 2 to 100 characters.".into(),
            ));
        }
        let needle = query.to_lowercase();
        let reader = self.reader();
        let tx = reader.unchecked_transaction()?;
        let trusted: bool = tx
            .query_row(
                "SELECT trusted FROM projects WHERE id=?1 AND removed_at IS NULL AND scratch=0",
                [project],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("project".into()))?;
        if !trusted {
            return Err(CoreError::FolderUntrusted);
        }

        // Limit the indexed walk *before* checking eligibility. Even a project
        // with thousands of archived or planless sessions has a fixed budget.
        // Rechecking a selection instead looks up one exact thread in this snapshot.
        let candidates = if let Some(hit) = &request.selection {
            vec![hit.thread_id.clone()]
        } else {
            let mut recent = tx.prepare_cached(
                "SELECT id FROM threads WHERE project_id=?1
                 ORDER BY updated_at DESC, rowid DESC LIMIT ?2",
            )?;
            let rows = recent.query_map(params![project, SESSION_LIMIT as i64 + 1], |row| {
                row.get::<_, String>(0)
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut result = SessionPlanStepResults {
            matches: Vec::new(),
            partial: candidates.len() > SESSION_LIMIT,
        };
        // Fetch only the step array of the last revision for eligible candidates in one batch query.
        let batch: Vec<&str> = candidates
            .iter()
            .take(SESSION_LIMIT)
            .map(String::as_str)
            .collect();
        let mut by_thread: HashMap<String, (String, u32, String)> = HashMap::new();
        if !batch.is_empty() {
            let marks = (2..=batch.len() + 1)
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(",");
            self.count_batch_query();
            let mut stmt = tx.prepare(&format!(
                "SELECT t.id, r.plan_id, r.revision, json_extract(r.payload, '$.steps')
                 FROM threads t JOIN session_plan_revisions r ON r.thread_id=t.id
                   AND r.revision=(SELECT MAX(v.revision) FROM session_plan_revisions v WHERE v.thread_id=t.id)
                 WHERE t.id IN ({marks}) AND t.project_id=?1 AND r.project_id=?1 AND r.payload IS NOT NULL
                   AND t.archived_at IS NULL AND t.removed_project_name IS NULL AND t.scratch=0
                   AND t.parent_thread_id IS NULL AND t.relation IS NOT 'subagent'
                   AND NOT EXISTS(SELECT 1 FROM crew_runs WHERE worker_thread_id=t.id)
                   AND NOT EXISTS(SELECT 1 FROM crew_background_runs WHERE id=t.id)"
            ))?;
            let mut rows = stmt.query(params_from_iter(std::iter::once(project).chain(batch)))?;
            while let Some(row) = rows.next()? {
                by_thread.insert(row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?));
            }
        }
        for thread in candidates.into_iter().take(SESSION_LIMIT) {
            let Some((plan_id, revision, steps)) = by_thread.get(&thread) else {
                continue;
            };
            let revision = *revision;
            for step in serde_json::from_str::<Vec<SessionPlanStep>>(steps)? {
                if !step.title.to_lowercase().contains(&needle) {
                    continue;
                }
                let hit = SessionPlanStepMatch {
                    thread_id: thread.clone(),
                    plan_id: plan_id.clone(),
                    revision,
                    step_id: step.id,
                    title: step.title,
                    completed: step.completed,
                };
                if request
                    .selection
                    .as_ref()
                    .is_some_and(|expected| expected != &hit)
                {
                    continue;
                }
                if result.matches.len() == MATCH_LIMIT {
                    result.partial = true;
                    return Ok(result);
                }
                result.matches.push(hit);
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
