//! Bounded parallel execution for independent read-only tool proposals
//! with strict write barriers and immediate cancellation responsiveness.

use std::sync::Arc;

use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::optimizations::OptimizationFlags;
use crate::tools::{HostPort, ToolOutcome, ToolProposal, ToolResult};

/// Returns `true` only for allowlisted side-effect-free read-only tools.
/// Unknown tools fail closed as mutating barriers.
pub fn is_read_only_tool(name: &str) -> bool {
    matches!(
        name,
        "read_file" | "list_files" | "search_files" | "stat_file"
    )
}

/// Executes a step's tool proposals through `HostPort`.
///
/// - When `flags.parallel_independent_reads == false`: executes all proposals serially.
/// - When `flags.parallel_independent_reads == true`: batches consecutive independent
///   read-only proposals up to `flags.effective_max_parallel_reads()` while strictly
///   serializing across any mutating tool (write barrier).
/// - Always preserves exact original `call_id`s and deterministic input order in the
///   returned `Vec<ToolResult>`, re-checks grants/cancellation via `HostPort::execute_tool`
///   for every call, and responds immediately to `cancel.cancelled()`.
pub async fn execute_step_proposals_with_barrier<H>(
    host: Arc<H>,
    proposals: Vec<ToolProposal>,
    flags: OptimizationFlags,
    cancel: CancellationToken,
) -> Vec<ToolResult>
where
    H: HostPort + ?Sized + 'static,
{
    if proposals.is_empty() {
        return Vec::new();
    }

    if !flags.parallel_independent_reads {
        let mut results = Vec::with_capacity(proposals.len());
        for proposal in proposals {
            results.push(execute_single(Arc::clone(&host), proposal, &cancel).await);
        }
        return results;
    }

    let max_parallel = flags.effective_max_parallel_reads();
    let mut results = Vec::with_capacity(proposals.len());
    let mut read_batch: Vec<ToolProposal> = Vec::new();

    for proposal in proposals {
        if is_read_only_tool(&proposal.name) {
            read_batch.push(proposal);
            continue;
        }

        // Write barrier: flush all prior reads before starting any mutating tool.
        if !read_batch.is_empty() {
            let batch = std::mem::take(&mut read_batch);
            let batch_results =
                execute_parallel_read_batch(Arc::clone(&host), batch, max_parallel, &cancel).await;
            results.extend(batch_results);
        }

        // Execute mutating proposal serially one-by-one.
        let result = execute_single(Arc::clone(&host), proposal, &cancel).await;
        results.push(result);
    }

    if !read_batch.is_empty() {
        let batch_results =
            execute_parallel_read_batch(Arc::clone(&host), read_batch, max_parallel, &cancel).await;
        results.extend(batch_results);
    }

    results
}

async fn execute_single<H>(
    host: Arc<H>,
    proposal: ToolProposal,
    cancel: &CancellationToken,
) -> ToolResult
where
    H: HostPort + ?Sized + 'static,
{
    let call_id = proposal.call_id.clone();
    let name = proposal.name.clone();
    let arguments = proposal.arguments.clone();

    if cancel.is_cancelled() {
        return cancelled_result(call_id, name, arguments);
    }

    let tool_cancel = cancel.child_token();
    let outcome = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            tool_cancel.cancel();
            ToolOutcome::Cancelled
        }
        res = host.execute_tool(proposal, tool_cancel.clone()) => res,
    };

    ToolResult {
        call_id,
        name,
        arguments: Some(arguments),
        outcome,
    }
}

fn cancelled_result(call_id: String, name: String, arguments: serde_json::Value) -> ToolResult {
    ToolResult {
        call_id,
        name,
        arguments: Some(arguments),
        outcome: ToolOutcome::Cancelled,
    }
}

async fn execute_parallel_read_batch<H>(
    host: Arc<H>,
    batch: Vec<ToolProposal>,
    max_parallel: usize,
    cancel: &CancellationToken,
) -> Vec<ToolResult>
where
    H: HostPort + ?Sized + 'static,
{
    let batch_len = batch.len();
    if cancel.is_cancelled() {
        return batch
            .into_iter()
            .map(|p| cancelled_result(p.call_id, p.name, p.arguments))
            .collect();
    }

    if batch_len == 1 {
        let mut out = Vec::with_capacity(1);
        if let Some(proposal) = batch.into_iter().next() {
            out.push(execute_single(host, proposal, cancel).await);
        }
        return out;
    }

    let semaphore = Arc::new(Semaphore::new(max_parallel.max(1)));
    let mut join_set: JoinSet<(usize, ToolResult)> = JoinSet::new();
    let mut fallback_meta: Vec<(String, String, serde_json::Value)> = Vec::with_capacity(batch_len);

    for (idx, proposal) in batch.into_iter().enumerate() {
        fallback_meta.push((
            proposal.call_id.clone(),
            proposal.name.clone(),
            proposal.arguments.clone(),
        ));

        let host_ref = Arc::clone(&host);
        let sem_ref = Arc::clone(&semaphore);
        let task_cancel = cancel.child_token();

        join_set.spawn(async move {
            let call_id = proposal.call_id.clone();
            let name = proposal.name.clone();
            let arguments = proposal.arguments.clone();

            let permit = tokio::select! {
                biased;
                _ = task_cancel.cancelled() => {
                    return (idx, cancelled_result(call_id, name, arguments));
                }
                acquired = sem_ref.acquire_owned() => match acquired {
                    Ok(permit) => permit,
                    Err(_) => return (idx, cancelled_result(call_id, name, arguments)),
                },
            };

            let outcome = tokio::select! {
                biased;
                _ = task_cancel.cancelled() => ToolOutcome::Cancelled,
                res = host_ref.execute_tool(proposal, task_cancel.clone()) => res,
            };
            drop(permit);

            (
                idx,
                ToolResult {
                    call_id,
                    name,
                    arguments: Some(arguments),
                    outcome,
                },
            )
        });
    }

    let mut ordered_slots: Vec<Option<ToolResult>> = vec![None; batch_len];
    let mut cancelled = false;

    while !join_set.is_empty() {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                cancelled = true;
                join_set.abort_all();
                break;
            }
            joined = join_set.join_next() => {
                if let Some(Ok((idx, result))) = joined
                    && let Some(slot) = ordered_slots.get_mut(idx)
                {
                    *slot = Some(result);
                }
            }
        }
    }

    let is_cancelled = cancelled || cancel.is_cancelled();
    ordered_slots
        .into_iter()
        .zip(fallback_meta)
        .map(|(maybe_res, (call_id, name, arguments))| {
            maybe_res.unwrap_or_else(|| {
                if is_cancelled {
                    cancelled_result(call_id, name, arguments)
                } else {
                    ToolResult {
                        call_id,
                        name,
                        arguments: Some(arguments),
                        outcome: ToolOutcome::Failed {
                            reason: "parallel read task failed".into(),
                        },
                    }
                }
            })
        })
        .collect()
}
