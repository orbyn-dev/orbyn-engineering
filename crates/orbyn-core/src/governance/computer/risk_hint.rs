//! Pre-approval AX element label resolution and snapshot caching for Computer Use risk checks.

use std::collections::HashMap;
use std::sync::Mutex;

use orbyn_computer::normalize::is_secure_role;
use orbyn_computer::{AxElement, AxTreeSnapshot, DesktopDriver, ObserveOptions};
use orbyn_contracts::ComputerAction;
use serde_json::Value;

use super::native_parse::opt_str;
use super::policy::is_protected_resolved_target;
use super::risk::{action_kind_arg, is_forbidden_text, match_risky_label};
use super::{ResolvedTarget, desktop, native, resolver};

/// Per-window cache of the most recent observed AX snapshot, used to inspect `element_id`
/// labels before approval without calling `observe_window` (which rotates `snapshot_id`).
#[derive(Default)]
pub(super) struct SnapshotCache(Mutex<HashMap<u64, AxTreeSnapshot>>);

impl SnapshotCache {
    pub(super) fn record_observe_output(&self, output: &Value) {
        let Some(raw) = output.get("snapshot") else {
            return;
        };
        if let Ok(snap) = serde_json::from_value::<AxTreeSnapshot>(raw.clone()) {
            self.insert(snap);
        }
    }

    fn insert(&self, snap: AxTreeSnapshot) {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert(snap.window_id, snap);
    }

    fn lookup_label(&self, window_id: u64, snapshot_id: &str, element_id: &str) -> Option<String> {
        let guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let snap = guard
            .get(&window_id)
            .filter(|s| s.snapshot_id == snapshot_id)?;
        snap.elements
            .iter()
            .find(|el| el.element_id == element_id)
            .and_then(best_label_from_ax_element)
    }
}

fn best_label_from_ax_element(el: &AxElement) -> Option<String> {
    if el.is_secure || is_secure_role(&el.role) || el.subrole.as_deref().is_some_and(is_secure_role)
    {
        return Some("AXSecureTextField".to_owned());
    }
    let fields: Vec<&str> = [
        el.title.as_deref(),
        el.label.as_deref(),
        el.value.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect();
    fields
        .iter()
        .copied()
        .find(|s| is_forbidden_text(s))
        .or_else(|| {
            fields
                .iter()
                .copied()
                .find(|s| match_risky_label(s).is_some())
        })
        .or_else(|| {
            el.title
                .as_deref()
                .or(el.label.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(str::to_owned)
}

/// Resolves the target accessibility element's title/label prior to risk classification so
/// semantic targets and element IDs on `desktop.pointer` / `desktop.ax-action` are checked
/// against Forbidden and Risky rules before `AlwaysAllow` can suppress approval.
pub(super) async fn resolve_element_label_hint(
    driver: &dyn DesktopDriver,
    snapshots: &SnapshotCache,
    action: &ComputerAction,
    resolved_target: Option<&ResolvedTarget>,
    prefer_sidecar: bool,
) -> Option<String> {
    let command = action.action.strip_prefix("desktop.")?;
    if !matches!(command, "pointer" | "ax-action")
        || (prefer_sidecar && desktop::is_known(command))
        || resolved_target.is_some_and(is_protected_resolved_target)
        || (command == "pointer" && action_kind_arg(&action.args).as_deref() == Some("scroll"))
    {
        return None;
    }
    let snapshot_id = opt_str(&action.args, "snapshot_id");
    let element_id =
        opt_str(&action.args, "element_id").or_else(|| opt_str(&action.args, "element_ref"));
    let semantic_target = opt_str(&action.args, "target");
    if element_id.is_none() && semantic_target.is_none() {
        return None;
    }
    let window_id = match resolved_target.and_then(|rt| rt.window_id) {
        Some(wid) => wid,
        None => native::resolve_window_id(driver, &action.target, &action.args)
            .await
            .ok()?,
    };
    if let (Some(sid), Some(eid)) = (snapshot_id, element_id) {
        return snapshots.lookup_label(window_id, sid, eid);
    }
    let opts = ObserveOptions {
        include_screenshot: false,
        include_ocr: false,
        ..Default::default()
    };
    let obs = driver.observe_window(window_id, opts).await.ok()?;
    let find_el = |eid: &str| {
        obs.snapshot
            .elements
            .iter()
            .find(|el| el.element_id == eid)
            .and_then(best_label_from_ax_element)
    };
    let label = if let Some(eid) = element_id {
        find_el(eid)
    } else {
        let hit = resolver::resolve_in_ax_tree(&obs.snapshot, semantic_target?)?;
        hit.element_id.as_deref().and_then(find_el).or_else(|| {
            hit.label
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        })
    };
    snapshots.insert(obs.snapshot);
    label
}
