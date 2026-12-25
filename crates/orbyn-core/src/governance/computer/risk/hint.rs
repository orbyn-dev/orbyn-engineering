//! Pre-approval AX element label resolution and snapshot caching for Computer Use risk checks.

use std::sync::Mutex;

use orbyn_computer::normalize::is_secure_role;
use orbyn_computer::{AxElement, AxTreeSnapshot, DesktopDriver, ObserveOptions};
use orbyn_contracts::ComputerAction;
use serde_json::Value;

use super::super::native_parse::opt_str;
use super::super::policy::is_protected_resolved_target;
use super::super::{ResolvedTarget, desktop, native, resolver};
use super::{action_kind_arg, is_forbidden_text, match_risky_label};

/// Maximum number of windows retained in [`SnapshotCache`]; oldest entry is evicted past this cap.
pub(in super::super) const MAX_CACHED_WINDOWS: usize = 16;

/// Bounded per-window cache of the most recent observed AX snapshot, used to inspect `element_id`
/// and semantic target labels before approval without unnecessary `snapshot_id` rotation.
#[derive(Default)]
pub(in super::super) struct SnapshotCache(Mutex<Vec<(u64, AxTreeSnapshot)>>);

impl SnapshotCache {
    /// Records snapshot/element metadata produced by `observe-window`, `find`, `pointer`, or `ax-action`.
    pub(in super::super) fn record_native_output(&self, command: &str, output: &Value) {
        match command {
            "observe-window" => {
                if let Some(raw) = output.get("snapshot")
                    && let Ok(snap) = serde_json::from_value::<AxTreeSnapshot>(raw.clone())
                {
                    self.insert(snap);
                }
            }
            "find" => {
                if let Some(wid) = output.get("window_id").and_then(Value::as_u64) {
                    if let Some(snap) = snapshot_from_hit(wid, output) {
                        self.insert(snap);
                    } else {
                        self.remove(wid);
                    }
                }
            }
            "pointer" | "ax-action" => {
                if let Some(wid) = output.get("window_id").and_then(Value::as_u64)
                    && let Some(hit) = output.get("resolved")
                    && let Some(snap) = snapshot_from_hit(wid, hit)
                {
                    self.insert(snap);
                }
            }
            _ => {}
        }
    }

    pub(in super::super) fn insert(&self, snap: AxTreeSnapshot) {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pos) = guard.iter().position(|(wid, _)| *wid == snap.window_id) {
            guard.remove(pos);
        } else if guard.len() >= MAX_CACHED_WINDOWS {
            guard.remove(0);
        }
        guard.push((snap.window_id, snap));
    }

    fn remove(&self, window_id: u64) {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.retain(|(wid, _)| *wid != window_id);
    }

    #[cfg(test)]
    pub(in super::super) fn len(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    #[cfg(test)]
    pub(in super::super) fn contains_window(&self, window_id: u64) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|(wid, _)| *wid == window_id)
    }

    fn lookup_label(&self, window_id: u64, snapshot_id: &str, element_id: &str) -> Option<String> {
        let guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (_, snap) = guard
            .iter()
            .find(|(wid, s)| *wid == window_id && s.snapshot_id == snapshot_id)?;
        snap.elements
            .iter()
            .find(|el| el.element_id == element_id)
            .and_then(best_label_from_ax_element)
    }

    fn lookup_semantic_label(&self, window_id: u64, semantic_target: &str) -> Option<String> {
        let guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (_, snap) = guard.iter().find(|(wid, _)| *wid == window_id)?;
        resolve_semantic_label_from_snapshot(snap, semantic_target)
    }
}

fn snapshot_from_hit(window_id: u64, hit: &Value) -> Option<AxTreeSnapshot> {
    let snapshot_id = opt_str(hit, "snapshot_id")?.to_owned();
    let element_id = opt_str(hit, "element_id")?.to_owned();
    let role = opt_str(hit, "role").unwrap_or("AXUnknown").to_owned();
    let label = opt_str(hit, "label").map(str::to_owned);
    let bounds = hit
        .get("bounds")
        .and_then(|v| serde_json::from_value(v.clone()).ok());
    let is_secure = is_secure_role(&role);
    Some(AxTreeSnapshot {
        snapshot_id,
        window_id,
        elements: vec![AxElement {
            element_id,
            role,
            subrole: None,
            title: label,
            label: None,
            value: None,
            bounds,
            enabled: true,
            focused: false,
            is_secure,
            actions: Vec::new(),
            depth: 1,
            children: Vec::new(),
        }],
        truncated: false,
        max_depth_reached: 1,
    })
}

fn best_label_from_ax_element(el: &AxElement) -> Option<String> {
    if el.is_secure || is_secure_role(&el.role) || el.subrole.as_deref().is_some_and(is_secure_role)
    {
        return Some("AXSecureTextField".to_owned());
    }
    let captions: Vec<&str> = [el.title.as_deref(), el.label.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if let Some(hit) = captions.iter().copied().find(|s| is_forbidden_text(s)) {
        return Some(hit.to_owned());
    }
    if let Some(hit) = captions
        .iter()
        .copied()
        .find(|s| match_risky_label(s).is_some())
    {
        return Some(hit.to_owned());
    }
    // Check `el.value` for forbidden/risky intent without copying raw user-entered values into `risk_reason`.
    if let Some(val) = el.value.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if is_forbidden_text(val) {
            return Some("AXSecureTextField".to_owned());
        }
        if let Some(matched) = match_risky_label(val) {
            return Some(format!("[redacted element value: {matched}]"));
        }
    }
    captions.first().map(|s| (*s).to_owned())
}

fn resolve_semantic_label_from_snapshot(
    snap: &AxTreeSnapshot,
    semantic_target: &str,
) -> Option<String> {
    let hit = resolver::resolve_in_ax_tree(snap, semantic_target)?;
    if let Some(ref hit_eid) = hit.element_id
        && let Some(el) = snap.elements.iter().find(|el| el.element_id == *hit_eid)
    {
        return best_label_from_ax_element(el);
    }
    hit.label
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn protected_window_marker(rt: &ResolvedTarget) -> Option<String> {
    let fields = [
        rt.window_title.as_deref(),
        rt.bundle_id.as_deref(),
        rt.app_name.as_deref(),
        Some(rt.app_id.as_str()),
    ];
    if is_protected_resolved_target(rt) || fields.into_iter().flatten().any(is_forbidden_text) {
        return fields
            .into_iter()
            .flatten()
            .find(|s| is_forbidden_text(s))
            .map(str::to_owned)
            .or_else(|| Some(rt.app_id.clone()));
    }
    None
}

/// Returns `true` when `args` specifies raw pointer coordinates (`x`/`y` or drag endpoints).
pub(super) fn has_raw_pointer_coords(args: &Value) -> bool {
    ["x", "y", "from_x", "from_y", "to_x", "to_y"]
        .iter()
        .any(|key| args.get(*key).is_some_and(|v| !v.is_null()))
}

/// Upgrades an otherwise-Safe ungrounded raw-coordinate pointer click/drag to `Risky`.
pub(super) fn require_grounded_pointer(
    tier: super::ActionRiskTier,
    args: &Value,
    target_label_hint: Option<&str>,
) -> super::ActionRiskTier {
    if tier.is_risky() {
        return tier;
    }
    let grounded = target_label_hint
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if !grounded && (has_raw_pointer_coords(args) || opt_str(args, "target").is_none()) {
        return super::ActionRiskTier::Risky {
            reason: "Ungrounded raw coordinate click".into(),
        };
    }
    tier
}

/// Resolves the target accessibility element's title/label prior to risk classification,
/// matching `native.rs` / `native_parse.rs` dispatch rules identically.
pub(in super::super) async fn resolve_element_label_hint(
    driver: &dyn DesktopDriver,
    snapshots: &SnapshotCache,
    action: &ComputerAction,
    resolved_target: Option<&ResolvedTarget>,
    prefer_sidecar: bool,
) -> Option<String> {
    let command = action.action.strip_prefix("desktop.")?;
    if !matches!(
        command,
        "pointer" | "ax-action" | "type" | "set-value" | "key" | "press"
    ) || (prefer_sidecar && desktop::is_known(command))
        || resolved_target.is_some_and(is_protected_resolved_target)
    {
        return None;
    }

    // Match `native.rs` / `native_parse.rs` exact dispatch branches before touching the driver.
    enum Lookup<'a> {
        SnapshotElement(&'a str, &'a str),
        Semantic(&'a str),
        Focused,
    }
    let lookup = match command {
        "pointer" => {
            let kind = action_kind_arg(&action.args);
            if matches!(kind.as_deref(), Some("scroll" | "move" | "hover" | "drag"))
                || has_raw_pointer_coords(&action.args)
            {
                return None;
            }
            Lookup::Semantic(opt_str(&action.args, "target")?)
        }
        "ax-action" => {
            let sid = opt_str(&action.args, "snapshot_id");
            let eid = opt_str(&action.args, "element_id")
                .or_else(|| opt_str(&action.args, "element_ref"));
            match (sid, eid) {
                (Some(s), Some(e)) => Lookup::SnapshotElement(s, e),
                _ => Lookup::Semantic(opt_str(&action.args, "target")?),
            }
        }
        "type" | "set-value" | "key" | "press" => Lookup::Focused,
        _ => return None,
    };

    let window_id = match resolved_target.and_then(|rt| rt.window_id) {
        Some(wid) => Some(wid),
        None => match native::resolve_window_id(driver, &action.target, &action.args).await {
            Ok(wid) => {
                let win_rt = native::resolve_window_target(driver, wid).await.ok()?;
                if let Some(marker) = protected_window_marker(&win_rt) {
                    return Some(marker);
                }
                Some(wid)
            }
            Err(_) if matches!(lookup, Lookup::Focused) => None,
            Err(_) => return None,
        },
    };

    match lookup {
        Lookup::SnapshotElement(sid, eid) => snapshots.lookup_label(window_id?, sid, eid),
        Lookup::Semantic(semantic) => {
            let window_id = window_id?;
            if let Some(cached) = snapshots.lookup_semantic_label(window_id, semantic) {
                return Some(cached);
            }
            let opts = ObserveOptions {
                include_screenshot: false,
                include_ocr: false,
                ..Default::default()
            };
            let obs = driver.observe_window(window_id, opts).await.ok()?;
            let label = resolve_semantic_label_from_snapshot(&obs.snapshot, semantic);
            snapshots.insert(obs.snapshot);
            label
        }
        Lookup::Focused => driver
            .focused_element(window_id)
            .await
            .ok()
            .flatten()
            .and_then(|el| best_label_from_ax_element(&el)),
    }
}
