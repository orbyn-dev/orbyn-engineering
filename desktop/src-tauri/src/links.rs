//! Where the window may go. The window shows the local service and nothing else, so
//! a page can never reach the shell's own pages or sit on someone else's site inside
//! the app. Links out go to the system browser.

use std::sync::atomic::{AtomicU16, Ordering};
use tauri::webview::{NewWindowResponse, WebviewWindowBuilder};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;
use url::Url;

/// The port the local service answers on, zero before it starts.
#[derive(Default)]
pub struct ServicePort(AtomicU16);

impl ServicePort {
    pub fn set(&self, port: u16) {
        self.0.store(port, Ordering::SeqCst);
    }

    pub fn get(&self) -> u16 {
        self.0.load(Ordering::SeqCst)
    }
}

/// True for the shell's loader, the running service and what a page makes itself.
pub fn stays_inside(url: &Url, port: u16) -> bool {
    if crate::desktop_origin::is_startup(url) {
        return true;
    }
    match url.scheme() {
        "tauri" => url.host_str() == Some("localhost"),
        "about" | "blob" | "data" => true,
        "http" => {
            url.host_str() == Some("tauri.localhost")
                || (url.host_str() == Some("127.0.0.1") && url.port() == Some(port) && port != 0)
        }
        _ => false,
    }
}

fn opens_outside(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "mailto")
}

/// Keep navigation and popup policy paired with the window that requested the link.
pub fn route_links<'a>(
    builder: WebviewWindowBuilder<'a, Wry, AppHandle>,
    app: &AppHandle,
    label: &str,
) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
    let navigating = app.clone();
    let opening = app.clone();
    let navigating_label = label.to_owned();
    let opening_label = label.to_owned();
    builder
        .on_navigation(move |url| on_navigation(&navigating, &navigating_label, url))
        .on_new_window(move |url, _| {
            open_outside(&opening, &opening_label, &url);
            NewWindowResponse::Deny
        })
}

/// Hands a link to the system. Any other scheme is dropped, since a page must not be
/// able to start whatever program claims it.
fn open_outside(app: &AppHandle, label: &str, url: &Url) {
    open_with(
        url,
        label,
        |url| app.opener().open_url(url.as_str(), None::<&str>).is_ok(),
        |label| {
            let label = label.to_owned();
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(window) = handle.get_webview_window(&label) {
                    handle
                        .dialog()
                        .message("Couldn't open the link.")
                        .title("Orbyn Engineering")
                        .kind(MessageDialogKind::Error)
                        .parent(&window)
                        .show(|_| {});
                }
            });
        },
    );
}

fn open_with(url: &Url, label: &str, open: impl FnOnce(&Url) -> bool, failed: impl FnOnce(&str)) {
    if opens_outside(url) && !open(url) {
        failed(label);
    }
}

fn on_navigation(app: &AppHandle, label: &str, url: &Url) -> bool {
    let port = app.state::<ServicePort>().get();
    let inside = stays_inside(url, port);
    if !inside {
        open_outside(app, label, url);
    }
    inside
}

/// The `orbyn://` links in a process's arguments.
#[cfg(any(target_os = "macos", test))]
pub fn links_in(args: &[String]) -> Vec<String> {
    args.iter()
        .filter(|arg| arg.starts_with("orbyn://"))
        .cloned()
        .collect()
}

/// Sends a deep link directly to a running core, waiting for the core lock rather than stranding
/// it in `waiting` under brief contention; queues it only while no core is attached yet.
pub(crate) fn deliver_or_queue_link<T>(
    waiting: &std::sync::Mutex<Vec<String>>,
    core_slot: &std::sync::Mutex<Option<T>>,
    url: String,
    send: impl FnOnce(&T, &str),
) {
    let mut waiting = waiting.lock().expect("link queue");
    match core_slot.lock().expect("core slot").as_ref() {
        Some(core) => send(core, &url),
        None => waiting.push(url),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn only_this_service_and_the_loader_stay_inside() {
        assert!(stays_inside(&url("tauri://localhost/index.html"), 0));
        assert!(stays_inside(&url("http://tauri.localhost/index.html"), 0));
        assert!(stays_inside(&url("http://127.0.0.1:5000/?token=x"), 5000));
        assert!(stays_inside(&url("about:blank"), 5000));
        assert!(!stays_inside(&url("http://127.0.0.1:5001/"), 5000));
        assert!(!stays_inside(&url("http://127.0.0.1/"), 0));
        assert!(!stays_inside(&url("https://127.0.0.1:5000/"), 5000));
        assert!(!stays_inside(&url("https://example.com/"), 5000));
        assert!(!stays_inside(&url("file:///etc/passwd"), 5000));
    }

    #[test]
    fn only_web_and_mail_links_leave() {
        assert!(opens_outside(&url("https://example.com/")));
        assert!(opens_outside(&url("mailto:a@example.com")));
        assert!(!opens_outside(&url("file:///Applications/Calculator.app")));
        assert!(!opens_outside(&url("smb://host/share")));
        assert!(!opens_outside(&url("vscode://file/x")));
    }

    #[test]
    fn opening_reports_only_an_allowed_launch_failure() {
        use std::cell::Cell;

        for scheme in [
            "http://example.com/",
            "https://example.com/",
            "mailto:a@example.com",
        ] {
            for succeeds in [true, false] {
                let opened = Cell::new(0);
                let reported = Cell::new(0);
                open_with(
                    &url(scheme),
                    "preview-2",
                    |_| {
                        opened.set(opened.get() + 1);
                        succeeds
                    },
                    |label| {
                        assert_eq!(label, "preview-2");
                        reported.set(reported.get() + 1);
                    },
                );
                assert_eq!(opened.get(), 1);
                assert_eq!(reported.get(), usize::from(!succeeds));
            }
        }
        let opened = Cell::new(false);
        let reported = Cell::new(false);
        open_with(
            &url("vscode://file/x"),
            "main",
            |_| {
                opened.set(true);
                false
            },
            |_| reported.set(true),
        );
        assert!(!opened.get());
        assert!(!reported.get());
    }

    #[test]
    fn failures_go_only_to_the_originating_window() {
        for origin in ["main", "preview-01", "menubar", "quick-launcher"] {
            let mut recipients = Vec::new();
            open_with(
                &url("https://example.com/?secret=x"),
                origin,
                |_| false,
                |label| {
                    recipients.push(label.to_owned());
                },
            );
            assert_eq!(recipients, [origin]);
        }
    }

    #[test]
    fn links_are_picked_out_of_arguments() {
        let args = [
            "app".to_owned(),
            "orbyn://usage".to_owned(),
            "--flag".to_owned(),
        ];
        assert_eq!(links_in(&args), ["orbyn://usage"]);
    }

    #[test]
    fn deliver_or_queue_link_waits_for_core_lock_instead_of_stranding_link() {
        use std::sync::{Arc, Barrier, Mutex};

        let waiting = Arc::new(Mutex::new(Vec::<String>::new()));
        let core = Arc::new(Mutex::new(Some(Mutex::new(Vec::<String>::new()))));
        let locked = Arc::new(Barrier::new(2));

        let waiting_t = Arc::clone(&waiting);
        let core_t = Arc::clone(&core);
        let locked_t = Arc::clone(&locked);
        let sender = std::thread::spawn(move || {
            locked_t.wait();
            super::deliver_or_queue_link(
                &waiting_t,
                &core_t,
                "orbyn://usage".into(),
                |sink, url| {
                    sink.lock().unwrap().push(url.to_owned());
                },
            );
        });

        let guard = core.lock().unwrap();
        locked.wait();
        std::thread::yield_now();
        drop(guard);

        sender.join().unwrap();
        assert!(waiting.lock().unwrap().is_empty());
        assert_eq!(
            *core.lock().unwrap().as_ref().unwrap().lock().unwrap(),
            vec!["orbyn://usage".to_owned()]
        );
    }
}
