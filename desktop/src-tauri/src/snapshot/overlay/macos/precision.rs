use super::*;

pub(super) fn inventory(shared: &SessionShared) -> Vec<WindowCandidate> {
    let mut live = snapshot_window_candidates();
    // Ignore just this session's full-screen panels. Other windows owned by
    // this process, including the main window, still block the click.
    LIVE_OVERLAYS.with(|sessions| {
        if let Some(entry) = sessions.borrow().get(&shared.session_id) {
            live.retain(|w| {
                w.owner_pid != shared.self_pid
                    || !entry.panels.iter().any(|(panel, _)| {
                        u32::try_from(panel.windowNumber()).ok() == Some(w.window_id)
                            && w.window_id != 0
                    })
            });
        }
    });
    live
}
