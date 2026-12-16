//! Static DAG cycle detection for Connected Conditional Routines (Phase 6).
//! Rejects self-loops (`A -> A`) and indirect cycles (`A -> B -> A`) before persistence.

use std::collections::{HashMap, HashSet};

use orbyn_contracts::CrewRoutineChain;

/// Returns `true` if setting `new_id -> next_id` over `chains` would create a cycle.
///
/// Performs a deterministic DFS along `next_routine_id` pointers starting from `next_id`.
/// Rejects both direct self-loops (`new_id == next_id`) and indirect cycles (`A -> B -> A`).
pub fn makes_loop(chains: &[CrewRoutineChain], new_id: &str, next_id: Option<&str>) -> bool {
    let Some(start) = next_id else {
        return false;
    };
    if start == new_id {
        return true;
    }

    let mut edges: HashMap<&str, Option<&str>> = HashMap::with_capacity(chains.len() + 1);
    for chain in chains {
        edges.insert(chain.id.as_str(), chain.next_routine_id.as_deref());
    }
    edges.insert(new_id, Some(start));

    let mut visited: HashSet<&str> = HashSet::new();
    visited.insert(new_id);

    let mut cursor = Some(start);
    while let Some(node) = cursor {
        if node == new_id || !visited.insert(node) {
            return true;
        }
        cursor = edges.get(node).copied().flatten();
    }
    false
}
