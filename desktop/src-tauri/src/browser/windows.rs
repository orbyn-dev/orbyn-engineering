//! Windows: one hidden WebView2 window per job, captured with the runtime's own `CapturePreview`.
//! The job gets a profile folder of its own and a rasterisation scale of one, so the image is
//! exactly the viewport the check named. The window is destroyed before the folder is removed, and
//! the job keeps its environment alive until the runtime reports that its browser process has gone:
//! the exit is raised only while an environment exists, and the folder's files are only free once it
//! has been raised. The answer leaves before that teardown starts, so a finished image is never
//! turned into the timeout by its own cleanup. A job that has to answer before that - the answer is
//! the job's limit's, and window creation can outlast it - leaves the folder to the sweeps that
//! later image jobs and still-registered exit callbacks make; an exit nothing is registered for
//! sweeps nothing.
//!
//! The window opens on a document of its own and the page's address is requested only once the
//! navigation guards exist, so neither the page nor a child frame it creates can load before it is
//! held to the loopback rule. Every navigation is judged by the same rule as the address itself,
//! child frames included: WebView2 raises `FrameNavigationStarting` for a frame navigation, and the
//! page's own `NavigationStarting` never sees one.
//!
//! A check reads one document into an image and writes nothing, so every download the page asks for
//! is cancelled before the runtime takes it anywhere. The status and the image are of the one
//! navigation: the image is kept only while the page still shows the navigation the status came
//! from, so a page that moves on between its load and its capture answers with neither. A move to
//! the job's blank document is a move on too: it withdraws the load the status came from.
//!
//! A page's script dialogs never wait on a window nobody is looking at: the runtime's default
//! dialogs are turned off, so the runtime raises the dialog event instead of showing one, and every
//! dialog it raises is accepted as it opens. `alert`, `confirm`, `prompt` and a `beforeunload`
//! prompt therefore complete at once and cannot spend the job's limit.
//!
//! A job may also ask for the page's console errors, its measures and a probe, and this build
//! serves all three (`Caps` says so in every answer). Console errors are recorded by one fixed
//! script registered with `AddScriptToExecuteOnDocumentCreated` before the page's address is
//! requested; the runtime applies it to the page's documents and to its child frames, each of which
//! keeps a list of its own, and only the page's own is read. After the load, and after the image
//! when one was asked for, the job listens for the console window the request named (never past its
//! own limit), then runs the fixed read, measure and probe scripts with `ExecuteScript` in the
//! navigation whose status it reports; a page that moved on first answers with the usual
//! "navigated again" sentence. The runtime hands each script result back as a JSON string literal
//! around the script's own JSON string: that one layer is decoded here, and the page's own parsers
//! take over. A script that fails, or returns anything but a string, answers with a fixed sentence
//! and no page text. No page text crosses back beyond those fixed scripts' results.
//!
//! Status: served, built, not observed on Windows. The image, console, measures and probe paths are
//! all routed here (`served_caps` in `mod.rs` declares them), but the code was written by reading
//! the `wry` sources' use of the same `webview2-com` calls and has never been compiled or run on
//! Windows, so its behaviour in a real WebView2 is unproven until it is. Only its pure logic (the
//! decoding, the replies and the waiting rules) is tested, and on any OS.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::webview::DownloadEvent;
use tauri::{AppHandle, WebviewUrl, WebviewWindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, COREWEBVIEW2_WEB_ERROR_STATUS,
    COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT, COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED,
    COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE, COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT,
    COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN, ICoreWebView2, ICoreWebView2Controller3,
    ICoreWebView2Environment5, ICoreWebView2NavigationCompletedEventArgs,
    ICoreWebView2NavigationCompletedEventArgs2, ICoreWebView2NavigationStartingEventArgs,
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, BrowserProcessExitedEventHandler,
    CapturePreviewCompletedHandler, ExecuteScriptCompletedHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, ScriptDialogOpeningEventHandler,
};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{
    CoTaskMemFree, IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{HSTRING, Interface as _, PWSTR};

use super::page_js::INSTALL;
use super::policy::{
    CONSOLE_FAILED, LEFT, MOVED, Read, Replies, START, Slot, Wanted, answers_from, checked_capture,
    http_status, listening_window, lock_unpoisoned, loopback_text, stopped, unwrap_script_result,
};
use super::{Captured, MAX_PNG_BYTES, Request, TIMEOUT, profile_dir, time_left, window_label};
mod capture;
mod events;
mod exit;
mod folder;
mod guard;
mod read;
pub(super) use capture::capture;
use events::{Event, refuse_download};
use exit::{Watching, watch_exit};
use folder::*;
use guard::*;
use read::{listen, read_page};

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_job_abandoned_during_the_sweep_creates_no_window() {
        let deadline = Instant::now() + Duration::from_secs(5);
        // The sweep runs first and the question second, so an answer that went while it ran stops
        // the job before `build()`: the order is what this proves, not the question on its own.
        let abandoned = AtomicBool::new(false);
        assert!(!may_open(deadline, &abandoned, || {
            abandoned.store(true, Ordering::SeqCst);
        }));
        // A job still wanted and still in time goes on to its window.
        let waiting = AtomicBool::new(false);
        assert!(may_open(deadline, &waiting, || {}));
        // A limit that passed during the sweep is the same: no window, and no page read for it.
        assert!(!may_open(
            Instant::now() - Duration::from_millis(1),
            &waiting,
            || {}
        ));
        // The sweep runs either way: it is work for the folders earlier jobs left, not for this one.
        let swept = std::cell::Cell::new(false);
        assert!(may_open(deadline, &waiting, || swept.set(true)));
        assert!(swept.get());
    }

    #[test]
    fn a_child_frame_may_only_load_this_machine() {
        // The frame guard asks the page guard's question, so an iframe may not reach a host the
        // page's own address would have been refused for.
        assert!(navigation_allowed("http://127.0.0.1:5173/frame.html"));
        assert!(navigation_allowed("http://localhost:8080/frame"));
        assert!(navigation_allowed("http://[::1]:9/frame"));
        // The job's own blank document names no host.
        assert!(navigation_allowed(START));
        assert!(!navigation_allowed("https://example.com/frame"));
        assert!(!navigation_allowed("http://127.0.0.1.example.com/frame"));
        assert!(!navigation_allowed("http://10.0.0.1:80/frame"));
        assert!(!navigation_allowed(
            "file:///C:/Windows/System32/drivers/etc/hosts"
        ));
        assert!(!navigation_allowed("javascript:alert(1)"));
        assert!(!navigation_allowed("data:text/html,<iframe>"));
        assert!(!navigation_allowed(""));
    }

    #[test]
    fn every_download_a_page_asks_for_is_cancelled_before_it_is_written() {
        // The handler's answer is the runtime's decision, and `false` on a request is its cancel.
        let mut destination = PathBuf::from("C:\\temp\\page-check-download.bin");
        let requested = DownloadEvent::Requested {
            url: url::Url::parse("http://127.0.0.1:5173/report.csv").unwrap(),
            destination: &mut destination,
        };
        assert!(
            !refuse_download(requested),
            "a requested download is cancelled"
        );
        // Only a download that was allowed can finish, and none is, so that event cancels nothing.
        let finished = DownloadEvent::Finished {
            url: url::Url::parse("http://127.0.0.1:5173/report.csv").unwrap(),
            path: Some(PathBuf::from("C:\\temp\\page-check-download.bin")),
            success: false,
        };
        assert!(refuse_download(finished));
        assert_eq!(
            destination,
            PathBuf::from("C:\\temp\\page-check-download.bin")
        );
    }

    #[test]
    fn an_image_is_only_kept_for_the_navigation_whose_status_is_reported() {
        // The page still shows the navigation that loaded: the status and the image are of it.
        assert!(still_the_same_document(7, Some(7)));
        // The page started another navigation of its own after that load, so an image taken now is
        // of another document than the status: the job reports neither.
        assert!(!still_the_same_document(7, Some(8)));
        assert!(!still_the_same_document(7, None));
    }

    #[test]
    fn a_move_to_the_blank_document_withdraws_the_status_of_the_load_before_it() {
        // The guard's whole decision, applied as the guard applies it: the page's own navigation
        // records the number the capture proves its image against.
        let mut latest = recorded("http://127.0.0.1:5173/missing", Some(4));
        assert_eq!(latest, Some(4));
        assert!(still_the_same_document(4, latest));
        // The page then moves to the job's blank document: that is not the page's load, so the
        // number the capture would prove goes with it. Keeping that number - the load before the
        // blank one - would prove a blank image against the 404, and the job would report that
        // status with the wrong image.
        latest = recorded(START, Some(5));
        assert_eq!(latest, None);
        assert!(!still_the_same_document(4, latest));
        // The window's own first blank document records nothing either, so its completion never
        // matches a recorded number and is still ignored.
        assert_eq!(recorded(START, Some(1)), None);
        assert_ne!(recorded(START, Some(1)), Some(1));
        // A number the runtime will not give proves nothing: the number before it does not stand in.
        assert_eq!(recorded("http://127.0.0.1:5173/", None), None);
        // The page's next navigation records its own number again: ordinary capture resumes.
        latest = recorded("http://127.0.0.1:5173/again", Some(6));
        assert_eq!(latest, Some(6));
        assert!(still_the_same_document(6, latest));
    }

    #[test]
    fn a_page_that_leaves_while_its_image_is_taken_is_refused() {
        let loaded = || Event::Loaded {
            status: 404,
            navigation: 4,
        };
        // Nothing pending: the load and the image of it answer the job.
        assert!(!left_among(Vec::<Event>::new()));
        assert!(!left_among([loaded()]));
        // A load or a failure reported after the image changes nothing the job already has.
        assert!(!left_among([
            loaded(),
            Event::Failed("The page could not be loaded: it took too long.".to_owned()),
        ]));
        // A frame, or the page, that left this machine while the image was taken is the refusal, and
        // it is found wherever it sits among the events already queued.
        assert!(left_among([Event::Left]));
        assert!(left_among([loaded(), Event::Left]));
        assert!(left_among([Event::Left, loaded()]));
    }

    #[test]
    fn an_answered_page_is_a_load_and_a_failed_navigation_is_not() {
        // A completed HTTP response is a load whatever it answered: the check reports a 404 with its
        // image, so a 404 must not become a failure.
        assert_eq!(
            completion(Some(200), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN),
            Ok(200)
        );
        assert_eq!(
            completion(Some(404), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN),
            Ok(404)
        );
        assert_eq!(
            completion(Some(500), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN),
            Ok(500)
        );
        // Nothing answered: a navigation failure, never a status.
        let failed = completion(None, COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT);
        assert_eq!(
            failed,
            Err(failure(COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT))
        );
        assert_ne!(failed, Err("The page's answer had no status.".to_owned()));
        // A response that carries no status at all is not a load either.
        assert!(completion(Some(0), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN).is_err());
        assert!(completion(Some(-1), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN).is_err());
    }

    #[test]
    fn an_aborted_load_is_a_failure_even_when_it_carried_a_status() {
        // An aborted connection can have delivered the response headers before it stopped, so a
        // status on its own does not say the document arrived: the job answers with the failure.
        let aborted = || Err(failure(COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED));
        assert_eq!(
            completion(Some(200), COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED),
            aborted()
        );
        assert_eq!(
            completion(Some(404), COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED),
            aborted()
        );
        // The same 404 that did arrive is still a load with its status and its image: it is the
        // abort that is refused. The two answers are different answers, so a check can tell a
        // missing page from a load that never finished.
        let arrived = completion(Some(404), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN);
        assert_eq!(arrived, Ok(404));
        assert_ne!(arrived, aborted());
        // The refusal says the connection was stopped, never that the page answered.
        assert_eq!(
            aborted(),
            Err("The page could not be loaded: the connection was stopped.".to_owned())
        );
    }

    #[test]
    fn a_navigation_failure_says_what_happened() {
        assert_ne!(
            failure(COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT),
            failure(COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT)
        );
        assert!(
            failure(COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT).contains("could not be loaded")
        );
        assert_eq!(
            failure(COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED),
            "The page could not be loaded: that name does not resolve."
        );
    }

    #[test]
    fn a_folder_that_cannot_be_deleted_yet_stays_for_another_attempt() {
        let mut pending = vec![PathBuf::from("held"), PathBuf::from("free")];
        // The first pass removes one folder and cannot remove the other: only the success is
        // forgotten, so the held folder is tried again.
        assert_eq!(sweep(&mut pending, |path| path == Path::new("free")), 1);
        assert_eq!(pending, vec![PathBuf::from("held")]);
        // A later pass - the browser process exit - finally removes it, and only then is it gone
        // from the list.
        assert_eq!(sweep(&mut pending, |_| true), 0);
        assert!(pending.is_empty());
        // A folder that is already gone never stays waiting.
        let mut already_gone = vec![PathBuf::from("gone")];
        assert_eq!(sweep(&mut already_gone, |_| true), 0);
        assert!(already_gone.is_empty());
    }

    #[test]
    fn a_folder_goes_and_leaves_the_list_only_once_it_is_deleted() {
        let temp = crate::testing::TempDir::new("page-check-pending");
        let dir = temp.path().to_path_buf();
        remember(&dir);
        // The same folder is remembered once, however often it is reported.
        remember(&dir);
        assert_eq!(
            pending_paths().iter().filter(|held| *held == &dir).count(),
            1
        );
        sweep_pending();
        assert!(!dir.exists(), "the folder was removed");
        assert!(!pending_paths().contains(&dir), "and only then forgotten");
    }

    #[test]
    fn a_folder_that_is_not_there_is_already_deleted() {
        let temp = crate::testing::TempDir::new("page-check-missing");
        let missing = temp.path().join("never-made");
        assert!(gone(&missing));
    }

    #[test]
    fn listening_refuses_a_page_that_leaves_and_ignores_other_events() {
        let deadline = Instant::now() + Duration::from_secs(5);
        let (events, heard) = mpsc::channel();
        assert!(listen(&heard, None, deadline).is_ok());
        events.send(Event::Failed("x".to_owned())).unwrap();
        assert!(listen(&heard, Some(Duration::from_millis(20)), deadline).is_ok());
        events.send(Event::Left).unwrap();
        assert_eq!(
            listen(&heard, Some(Duration::from_millis(20)), deadline),
            Err(LEFT.to_owned())
        );
        // A limit that has passed is the timeout.
        assert_eq!(
            listen(
                &heard,
                Some(Duration::from_millis(20)),
                Instant::now() - Duration::from_millis(1)
            ),
            Err(TIMEOUT.to_owned())
        );
    }
}
