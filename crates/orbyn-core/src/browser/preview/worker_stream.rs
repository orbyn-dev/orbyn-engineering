//! Worker preview stream privacy pre-transmission helpers, stale epoch filtering,
//! adaptive per-viewer frame cadence, and workspace-mode safety guards.

use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::broadcast;

pub use orbyn_contracts::{
    PointerKind, PointerPhase, SessionWorkspaceMode, WorkerPointerEvent, WorkerPreviewFrame,
    WorkerPreviewFrameMeta,
};

pub use super::worker_privacy::{PrivacyDecision, classify_private_surface};
use super::{PreviewManager, lock};
use crate::error::{CoreError, Result};

/// Overview thumbnail capture interval (`~1.33 fps`).
pub const THUMBNAIL_CADENCE_INTERVAL: Duration = Duration::from_millis(750);

/// Focused inspect capture interval (`12.5 fps`).
pub const FOCUSED_CADENCE_INTERVAL: Duration = Duration::from_millis(80);

/// Valid browser zoom / scale envelope.
pub const MIN_PREVIEW_SCALE: f64 = 0.25;
pub const MAX_PREVIEW_SCALE: f64 = 3.0;

pub(crate) fn now_unix_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

/// Builds a [`WorkerPreviewFrame`] while enforcing the pre-transmission privacy gate.
///
/// Preserves pre-existing `meta.redacted == true` even when `decision` is `Allow`, and
/// discards raw JPEG bytes immediately whenever the surface is suppressed or redacted.
pub fn build_worker_frame(
    mut meta: WorkerPreviewFrameMeta,
    raw_jpeg_base64: Option<String>,
    decision: PrivacyDecision,
) -> WorkerPreviewFrame {
    if meta.redacted {
        if meta.redact_reason.is_none() {
            meta.redact_reason = Some(match decision {
                PrivacyDecision::Suppress { reason } => reason,
                PrivacyDecision::Allow => "Private surface hidden".into(),
            });
        }
        return WorkerPreviewFrame {
            meta,
            jpeg_base64: None,
        };
    }

    match decision {
        PrivacyDecision::Allow => {
            meta.redacted = false;
            meta.redact_reason = None;
            WorkerPreviewFrame {
                meta,
                jpeg_base64: raw_jpeg_base64,
            }
        }
        PrivacyDecision::Suppress { reason } => {
            meta.redacted = true;
            meta.redact_reason = Some(reason);
            WorkerPreviewFrame {
                meta,
                jpeg_base64: None,
            }
        }
    }
}

/// Validates that frame metadata has finite, bounded dimensions, scroll offsets, and scale.
pub fn is_valid_frame_meta(meta: &WorkerPreviewFrameMeta) -> bool {
    meta.width > 0
        && meta.height > 0
        && meta.scale.is_finite()
        && (MIN_PREVIEW_SCALE..=MAX_PREVIEW_SCALE).contains(&meta.scale)
        && meta.scroll_x.is_finite()
        && meta.scroll_y.is_finite()
}

/// Returns `true` only when the pointer event carries acknowledged, finite, in-bounds coordinates.
pub fn is_verified_pointer(event: &WorkerPointerEvent) -> bool {
    if !event.acknowledged || event.width == 0 || event.height == 0 {
        return false;
    }
    if !event.x.is_finite()
        || !event.y.is_finite()
        || !event.scale.is_finite()
        || !(MIN_PREVIEW_SCALE..=MAX_PREVIEW_SCALE).contains(&event.scale)
    {
        return false;
    }
    event.x >= 0.0
        && event.y >= 0.0
        && event.x <= f64::from(event.width)
        && event.y <= f64::from(event.height)
}

/// Adaptive capture cadence driven by active viewer visibility.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewCadence {
    /// Zero visible viewers: stop capture completely.
    #[default]
    Hidden,
    /// Overview thumbnail tile (`1-2 fps`).
    Thumbnail,
    /// Focused live inspection (`10-15 fps`).
    Focused,
}

impl PreviewCadence {
    /// Returns the capture interval for this cadence, or `None` when hidden.
    pub const fn interval(self) -> Option<Duration> {
        match self {
            Self::Hidden => None,
            Self::Thumbnail => Some(THUMBNAIL_CADENCE_INTERVAL),
            Self::Focused => Some(FOCUSED_CADENCE_INTERVAL),
        }
    }

    /// Resolves the highest-priority cadence required by active viewers.
    pub const fn resolve(focused_viewers: usize, thumbnail_viewers: usize) -> Self {
        if focused_viewers > 0 {
            Self::Focused
        } else if thumbnail_viewers > 0 {
            Self::Thumbnail
        } else {
            Self::Hidden
        }
    }
}

/// Per-viewer cadence reference counter so hiding one thumbnail never pauses another focused viewer,
/// and unregistering all worker viewers restores legacy `None` cadence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewCadenceTracker {
    focused_viewers: usize,
    thumbnail_viewers: usize,
    hidden_viewers: usize,
}

impl PreviewCadenceTracker {
    pub fn register(&mut self, cadence: PreviewCadence) {
        match cadence {
            PreviewCadence::Focused => {
                self.focused_viewers = self.focused_viewers.saturating_add(1);
            }
            PreviewCadence::Thumbnail => {
                self.thumbnail_viewers = self.thumbnail_viewers.saturating_add(1);
            }
            PreviewCadence::Hidden => {
                self.hidden_viewers = self.hidden_viewers.saturating_add(1);
            }
        }
    }

    pub fn unregister(&mut self, cadence: PreviewCadence) {
        match cadence {
            PreviewCadence::Focused => {
                self.focused_viewers = self.focused_viewers.saturating_sub(1);
            }
            PreviewCadence::Thumbnail => {
                self.thumbnail_viewers = self.thumbnail_viewers.saturating_sub(1);
            }
            PreviewCadence::Hidden => {
                self.hidden_viewers = self.hidden_viewers.saturating_sub(1);
            }
        }
    }

    pub fn transition(&mut self, from: PreviewCadence, to: PreviewCadence) {
        self.unregister(from);
        self.register(to);
    }

    /// Returns `Some(effective_cadence)` while any worker viewer is registered, or `None`
    /// once all worker viewers have unregistered so legacy `FRAME_EVERY` viewers keep streaming.
    pub const fn effective(&self) -> Option<PreviewCadence> {
        if self.focused_viewers == 0 && self.thumbnail_viewers == 0 && self.hidden_viewers == 0 {
            return None;
        }
        Some(PreviewCadence::resolve(
            self.focused_viewers,
            self.thumbnail_viewers,
        ))
    }
}

/// Rejects preview input targeting the user's personal desktop or non-visual code workers.
pub fn ensure_preview_input_allowed(mode: SessionWorkspaceMode) -> Result<()> {
    match mode {
        SessionWorkspaceMode::Browser | SessionWorkspaceMode::GuestDesktop => Ok(()),
        SessionWorkspaceMode::Personal => Err(CoreError::Invalid(
            "Personal desktop input is forbidden for worker previews.".into(),
        )),
        SessionWorkspaceMode::Code => Err(CoreError::Invalid(
            "Code workers do not accept visual preview pointer input.".into(),
        )),
    }
}

/// Returns the pointer kind permitted for a workspace mode, or `None` when pointers must
/// never be drawn (shell/Code workers and Personal desktop).
pub const fn pointer_kind_for_workspace(mode: SessionWorkspaceMode) -> Option<PointerKind> {
    match mode {
        SessionWorkspaceMode::Browser => Some(PointerKind::ActionMarker),
        SessionWorkspaceMode::GuestDesktop => Some(PointerKind::GuestPointer),
        SessionWorkspaceMode::Code | SessionWorkspaceMode::Personal => None,
    }
}

/// Drops stale frames and pointer events after navigation, resize, viewport epoch change,
/// sequence regression, or workspace lease generation mismatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameEpochGuard {
    workspace_id: String,
    generation: u64,
    surface_id: String,
    viewport_epoch: u64,
    last_frame_sequence: u64,
    last_pointer_sequence: u64,
}

impl FrameEpochGuard {
    pub fn new(
        workspace_id: impl Into<String>,
        generation: u64,
        surface_id: impl Into<String>,
        viewport_epoch: u64,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            generation,
            surface_id: surface_id.into(),
            viewport_epoch,
            last_frame_sequence: 0,
            last_pointer_sequence: 0,
        }
    }

    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }

    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub fn surface_id(&self) -> &str {
        &self.surface_id
    }

    pub const fn viewport_epoch(&self) -> u64 {
        self.viewport_epoch
    }

    /// Advances the active viewport epoch (e.g. on navigation, resize, or zoom change),
    /// invalidating any in-flight frames or pointer events from earlier epochs.
    pub fn advance_viewport_epoch(&mut self) -> u64 {
        self.viewport_epoch = self.viewport_epoch.saturating_add(1);
        self.viewport_epoch
    }

    /// Rebinds the guard to a new lease generation or surface, rejecting generation regression
    /// for the same `workspace_id`. Returns `true` if rebind succeeded.
    pub fn rebind_lease(
        &mut self,
        workspace_id: impl Into<String>,
        generation: u64,
        surface_id: impl Into<String>,
        viewport_epoch: u64,
    ) -> bool {
        let next_workspace = workspace_id.into();
        if next_workspace == self.workspace_id && generation < self.generation {
            return false;
        }
        self.workspace_id = next_workspace;
        self.generation = generation;
        self.surface_id = surface_id.into();
        self.viewport_epoch = viewport_epoch;
        self.last_frame_sequence = 0;
        self.last_pointer_sequence = 0;
        true
    }

    /// Returns `true` and advances the frame watermark if `meta` is valid and matches the active
    /// lease generation, surface, and viewport epoch with a strictly increasing sequence number.
    pub fn accept_frame(&mut self, meta: &WorkerPreviewFrameMeta) -> bool {
        if !is_valid_frame_meta(meta) {
            return false;
        }
        if meta.workspace_id != self.workspace_id
            || meta.generation != self.generation
            || meta.surface_id != self.surface_id
            || meta.viewport_epoch != self.viewport_epoch
            || meta.sequence <= self.last_frame_sequence
        {
            return false;
        }
        self.last_frame_sequence = meta.sequence;
        true
    }

    /// Returns `true` and advances the pointer watermark only if the surface is not redacted,
    /// coordinates are verified, and `(workspace_id, generation, surface_id, viewport_epoch)`
    /// match with a strictly increasing sequence number.
    pub fn accept_pointer(&mut self, event: &WorkerPointerEvent, surface_redacted: bool) -> bool {
        if surface_redacted || !is_verified_pointer(event) {
            return false;
        }
        if event.workspace_id != self.workspace_id
            || event.generation != self.generation
            || event.surface_id != self.surface_id
            || event.viewport_epoch != self.viewport_epoch
            || event.sequence <= self.last_pointer_sequence
        {
            return false;
        }
        self.last_pointer_sequence = event.sequence;
        true
    }
}

impl PreviewManager {
    /// Subscribes to structured worker preview frames (including privacy-redacted shields).
    pub fn subscribe_worker_frames(
        &self,
        thread_id: &str,
        id: &str,
    ) -> Result<broadcast::Receiver<WorkerPreviewFrame>> {
        let tab = self.tab(thread_id, id)?;
        let receiver = tab.worker_frames.subscribe();
        tab.initial_frame_pending.store(true, Ordering::Release);
        Ok(receiver)
    }

    /// Subscribes to verified worker pointer events anchored to the tab's lease and viewport epoch.
    pub fn subscribe_worker_pointers(
        &self,
        thread_id: &str,
        id: &str,
    ) -> Result<broadcast::Receiver<WorkerPointerEvent>> {
        Ok(self.tab(thread_id, id)?.worker_pointers.subscribe())
    }

    /// Registers a viewer's cadence (`Focused`/`Thumbnail`/`Hidden`) and returns the resolved cadence.
    pub fn register_cadence_viewer(
        &self,
        thread_id: &str,
        id: &str,
        cadence: PreviewCadence,
    ) -> Result<PreviewCadence> {
        let tab = self.tab(thread_id, id)?;
        let resolved = {
            let mut tracker = lock(&tab.cadence_tracker);
            tracker.register(cadence);
            tracker.effective().unwrap_or(PreviewCadence::Hidden)
        };
        if resolved != PreviewCadence::Hidden {
            tab.initial_frame_pending.store(true, Ordering::Release);
        }
        Ok(resolved)
    }

    /// Unregisters a viewer's cadence and returns the resolved cadence across remaining viewers.
    pub fn unregister_cadence_viewer(
        &self,
        thread_id: &str,
        id: &str,
        cadence: PreviewCadence,
    ) -> Result<PreviewCadence> {
        let tab = self.tab(thread_id, id)?;
        let mut tracker = lock(&tab.cadence_tracker);
        tracker.unregister(cadence);
        Ok(tracker.effective().unwrap_or(PreviewCadence::Hidden))
    }

    /// Transitions one viewer between cadences without disrupting other viewers.
    pub fn transition_cadence_viewer(
        &self,
        thread_id: &str,
        id: &str,
        from: PreviewCadence,
        to: PreviewCadence,
    ) -> Result<PreviewCadence> {
        let tab = self.tab(thread_id, id)?;
        let resolved = {
            let mut tracker = lock(&tab.cadence_tracker);
            tracker.transition(from, to);
            tracker.effective().unwrap_or(PreviewCadence::Hidden)
        };
        if resolved != PreviewCadence::Hidden {
            tab.initial_frame_pending.store(true, Ordering::Release);
        }
        Ok(resolved)
    }

    /// Returns the current monotonic viewport epoch for a preview tab.
    pub fn viewport_epoch(&self, thread_id: &str, id: &str) -> Result<u64> {
        Ok(self
            .tab(thread_id, id)?
            .viewport_epoch
            .load(Ordering::Acquire))
    }
}
