use tauri::webview::DownloadEvent;

/// What the page's window reports while the job runs.
pub(super) enum Event {
    /// The page's own document finished loading: a completed HTTP response, whatever it answered.
    /// The number is that navigation's own, so the image can be shown to be of the same document.
    Loaded { status: u16, navigation: u64 },
    /// The page, or one of its child frames, tried to go somewhere that is not this machine.
    Left,
    /// The browser could not load the page: a navigation failure rather than a status.
    Failed(String),
}

/// Every download the page asks for is refused, so nothing a page does can write a file out of a
/// check. The handler's answer is `false` to cancel: `DownloadEvent::Requested` is exactly what must
/// not happen, so the download is cancelled before the runtime takes it anywhere. A `Finished` event
/// can only follow a download that was allowed, and answers `true` because it cancels nothing.
pub(super) fn refuse_download(event: DownloadEvent<'_>) -> bool {
    !matches!(event, DownloadEvent::Requested { .. })
}
