use std::cell::RefCell;
use std::collections::HashMap;

use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, Message, define_class, msg_send};
use objc2_foundation::{
    MainThreadMarker, NSError, NSHTTPURLResponse, NSObjectProtocol, NSString, NSURL, NSURLRequest,
    NSURLResponse,
};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKDownload, WKNavigation, WKNavigationAction,
    WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKUserScript, WKUserScriptInjectionTime, WKWebView,
};

use super::super::TIMEOUT;
use super::super::page_js::INSTALL;
use super::super::policy::{lock_unpoisoned, loopback_text};
use super::{
    ActionDecision, BLOCK_OFF_MACHINE, Event, Job, NO_GUARD, ResponseDecision, decide_action,
    decide_response, failure,
};

// Every delegate still installed, by job. It is kept on the main thread because that is where the
// WKWebView calls it, and it keeps the delegate alive: `navigationDelegate` is a weak property.
thread_local! {
    static OPEN: RefCell<HashMap<u64, Retained<PageCheckDelegate>>> = RefCell::new(HashMap::new());
}

/// Forgets one job's delegate, on the main thread, after the window is going away.
pub(super) fn forget(job: u64) {
    OPEN.with(|open| {
        open.borrow_mut().remove(&job);
    });
}

/// One job's delegate. It holds the page's navigation object, which is how a completion is told
/// apart from the window's own initial blank document; the object is retained for as long as the
/// delegate, so its address cannot be reused by another navigation.
struct DelegateIvars {
    job: Job,
    navigation: RefCell<Option<Retained<WKNavigation>>>,
}

// The navigation and download guards, all on the web view's thread.
define_class!(
    // SAFETY: NSObject has no subclassing requirements, the ivars are main-thread state, and this
    // class implements no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbynPageCheckNavigationDelegate"]
    #[ivars = DelegateIvars]
    struct PageCheckDelegate;

    unsafe impl NSObjectProtocol for PageCheckDelegate {}

    // SAFETY: each signature is the one the generated protocol declares; the methods make no
    // assumptions about WebKit beyond the values it passes.
    unsafe impl WKNavigationDelegate for PageCheckDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn navigation_policy(
            &self,
            _webview: &WKWebView,
            action: &WKNavigationAction,
            handler: &Block<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let url = unsafe { action.request().URL() }
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string());
            let target = unsafe { action.targetFrame() };
            let main_frame = target
                .as_ref()
                .is_some_and(|frame| unsafe { frame.isMainFrame() });
            let new_window = target.is_none();
            let download = unsafe { action.shouldPerformDownload() };
            let decision = {
                let mut progress = lock_unpoisoned(&self.ivars().job.progress);
                decide_action(
                    url.as_deref(),
                    main_frame,
                    new_window,
                    download,
                    &mut progress,
                )
            };
            match decision {
                ActionDecision::Left => self.answer(Event::Left),
                ActionDecision::Moved => self.answer(Event::Moved),
                ActionDecision::Allow | ActionDecision::Cancel => {}
            }
            let policy = match decision {
                ActionDecision::Allow => WKNavigationActionPolicy::Allow,
                _ => WKNavigationActionPolicy::Cancel,
            };
            handler.call((policy,));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn navigation_response(
            &self,
            _webview: &WKWebView,
            response: &WKNavigationResponse,
            handler: &Block<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let main_frame = unsafe { response.isForMainFrame() };
            let can_show = unsafe { response.canShowMIMEType() };
            let raw: Retained<NSURLResponse> = unsafe { response.response() };
            let url = raw
                .URL()
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string());
            let http = raw.downcast::<NSHTTPURLResponse>().ok();
            let status = http.as_ref().map(|http| http.statusCode() as i64);
            let location = http
                .as_ref()
                .and_then(|http| http.valueForHTTPHeaderField(&NSString::from_str("Location")))
                .map(|location| location.to_string());
            let attachment = http
                .as_ref()
                .and_then(|http| {
                    http.valueForHTTPHeaderField(&NSString::from_str("Content-Disposition"))
                })
                .is_some_and(|value| {
                    value
                        .to_string()
                        .to_ascii_lowercase()
                        .contains("attachment")
                });
            let decision = {
                let mut progress = lock_unpoisoned(&self.ivars().job.progress);
                decide_response(
                    main_frame,
                    can_show,
                    url.as_deref(),
                    status,
                    location.as_deref(),
                    attachment,
                    &mut progress,
                )
            };
            match decision {
                ResponseDecision::Allow => {
                    handler.call((WKNavigationResponsePolicy::Allow,));
                }
                ResponseDecision::Cancel => {
                    handler.call((WKNavigationResponsePolicy::Cancel,));
                }
                ResponseDecision::Left => {
                    self.answer(Event::Left);
                    handler.call((WKNavigationResponsePolicy::Cancel,));
                }
                ResponseDecision::Failed(why) => {
                    self.answer(Event::Failed(why));
                    handler.call((WKNavigationResponsePolicy::Cancel,));
                }
            }
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, webview: &WKWebView, navigation: Option<&WKNavigation>) {
            if !self.is_page(navigation) {
                return;
            }
            if page_left(webview) {
                self.refuse_left(webview);
                return;
            }
            let (status, generation) = {
                let mut progress = lock_unpoisoned(&self.ivars().job.progress);
                let status = progress.status;
                let generation = progress.generation;
                if status.is_some() {
                    progress.loaded = Some(generation);
                }
                (status, generation)
            };
            match status {
                Some(status) => self.answer(Event::Loaded { status, generation }),
                None => self.answer(Event::Failed(
                    "The page could not be loaded: it did not answer.".to_owned(),
                )),
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            _webview: &WKWebView,
            navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            if self.is_page(navigation) {
                self.answer(Event::Failed(failure(error.code())));
            }
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(
            &self,
            _webview: &WKWebView,
            navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            if self.is_page(navigation) {
                self.answer(Event::Failed(failure(error.code())));
            }
        }

        #[unsafe(method(webView:didReceiveServerRedirectForProvisionalNavigation:))]
        fn did_redirect(&self, webview: &WKWebView, navigation: Option<&WKNavigation>) {
            if self.is_page(navigation) && page_left(webview) {
                self.refuse_left(webview);
            }
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn download_from_action(
            &self,
            _webview: &WKWebView,
            _action: &WKNavigationAction,
            download: &WKDownload,
        ) {
            unsafe { download.cancel(None) };
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn download_from_response(
            &self,
            _webview: &WKWebView,
            _response: &WKNavigationResponse,
            download: &WKDownload,
        ) {
            unsafe { download.cancel(None) };
        }
    }
);

impl PageCheckDelegate {
    fn new(mtm: MainThreadMarker, ivars: DelegateIvars) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(ivars);
        unsafe { msg_send![super(this), init] }
    }

    /// Keeps the page's own navigation object, so a completion for it can be told from the
    /// window's first blank document.
    fn remember(&self, navigation: Retained<WKNavigation>) {
        *self.ivars().navigation.borrow_mut() = Some(navigation);
    }

    /// True only for the page's own navigation; the blank document Tauri opens the window on is
    /// somebody else's navigation and is ignored.
    fn is_page(&self, navigation: Option<&WKNavigation>) -> bool {
        match (self.ivars().navigation.borrow().as_deref(), navigation) {
            (Some(page), Some(seen)) => std::ptr::eq(page, seen),
            _ => false,
        }
    }

    /// Sends one event, once, and never after the job has answered or run out of time. State is
    /// still written by the callbacks that find a failure; the worker reads it when it decides
    /// whether an image may be taken.
    fn answer(&self, event: Event) {
        let job = &self.ivars().job;
        if job.stopped() {
            return;
        }
        let mut progress = lock_unpoisoned(&job.progress);
        if progress.answered {
            return;
        }
        progress.answered = true;
        drop(progress);
        let _ = job.events.send(event);
    }

    /// Records that the page left this machine and stops the load it is showing.
    fn refuse_left(&self, webview: &WKWebView) {
        {
            let mut progress = lock_unpoisoned(&self.ivars().job.progress);
            progress.left = true;
        }
        self.answer(Event::Left);
        unsafe { webview.stopLoading() };
    }
}

/// True when the web view's own address has left this machine. Read again on completions because a
/// redirect can be followed at WebKit's own layer before a delegate decision.
fn page_left(webview: &WKWebView) -> bool {
    unsafe { webview.URL() }
        .and_then(|url| url.absoluteString())
        .map(|url| url.to_string())
        .is_some_and(|url| !loopback_text(&url))
}

/// The web view behind a Tauri platform handle, on the main thread.
///
/// # Safety
/// The caller runs on the main thread, from `with_webview`, while Tauri still holds the window and
/// its webview; the returned reference must not outlive that callback.
pub(super) unsafe fn view(webview: &tauri::webview::PlatformWebview) -> Result<&WKWebView, String> {
    let pointer = webview.inner().cast::<WKWebView>();
    if pointer.is_null() {
        return Err("The page's window could not be prepared.".to_owned());
    }
    Ok(unsafe { &*pointer })
}

/// Puts the navigation delegate and the network guard in place on the window's own thread, and only
/// then requests the page.
pub(super) fn load(
    webview: &tauri::webview::PlatformWebview,
    url: &url::Url,
    job_id: u64,
    job: &Job,
) -> Result<(), String> {
    if job.stopped() {
        return Err(TIMEOUT.to_owned());
    }
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| "The page's window could not be prepared.".to_owned())?;
    let webview = unsafe { view(webview)? }.retain();
    let delegate = PageCheckDelegate::new(
        mtm,
        DelegateIvars {
            job: job.clone(),
            navigation: RefCell::new(None),
        },
    );
    unsafe {
        webview.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // One image pixel per CSS pixel, whatever the monitor's scaling: the snapshot width is
        // divided by the window's backing scale, and the page must not be zoomed on top of that.
        webview.setPageZoom(1.0);
    }
    guard_and_load(webview, url.clone(), job_id, job.clone(), delegate, mtm)
}

/// Compiles the job's network guard, then adds it and loads the page from WebKit's completion handler.
///
/// The handler is copied by WebKit and called on the main thread. Until it runs, the retained web
/// view and delegate keep both alive; once the load starts, `OPEN` keeps the delegate alive. A guard
/// that cannot be compiled or handed back is the failure, and the page is never loaded without it.
fn guard_and_load(
    webview: Retained<WKWebView>,
    url: url::Url,
    job_id: u64,
    job: Job,
    delegate: Retained<PageCheckDelegate>,
    mtm: MainThreadMarker,
) -> Result<(), String> {
    let store =
        unsafe { WKContentRuleListStore::defaultStore(mtm) }.ok_or_else(|| NO_GUARD.to_owned())?;
    let identifier = NSString::from_str(&format!("orbyn-page-check-{job_id}"));
    let rules = NSString::from_str(BLOCK_OFF_MACHINE);
    let completion = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
        // The job may have answered or run out of time while the guard compiled: nobody reads a
        // page then, and the window may already be going away.
        if job.stopped() {
            return;
        }
        if !error.is_null() || list.is_null() {
            let _ = job.events.send(Event::Failed(NO_GUARD.to_owned()));
            return;
        }
        // SAFETY: WebKit passed a non-null list, valid for this main-thread callback.
        let list = unsafe { &*list };
        // `configuration` is a copy, but its user content controller is the same object the web
        // view uses, so the list reaches the page this callback is about to load.
        unsafe {
            webview
                .configuration()
                .userContentController()
                .addContentRuleList(list);
        }
        if job.console {
            install_console(&webview, mtm);
        }
        if let Err(why) = start_load(&webview, &url, job_id, &job, &delegate) {
            let _ = job.events.send(Event::Failed(why));
        }
    });
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&identifier),
            Some(&rules),
            Some(&*completion),
        );
    }
    Ok(())
}

/// Adds the console recorder as a document-start script for the main frame only, on the web view's
/// own user content controller, so it runs before any script of the page's document. Runs on the
/// main thread, before the page is requested; the script text is the fixed `INSTALL`.
fn install_console(webview: &WKWebView, mtm: MainThreadMarker) {
    let script = unsafe {
        WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            &NSString::from_str(INSTALL),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
        )
    };
    unsafe {
        webview
            .configuration()
            .userContentController()
            .addUserScript(&script);
    }
}

/// The rest of the load, once the web view has its guard: keep the delegate, request the page once,
/// and remember the navigation the delegate judges. Runs on the main thread.
fn start_load(
    webview: &WKWebView,
    url: &url::Url,
    job_id: u64,
    job: &Job,
    delegate: &PageCheckDelegate,
) -> Result<(), String> {
    OPEN.with(|open| {
        open.borrow_mut().insert(job_id, delegate.retain());
    });
    {
        let mut progress = lock_unpoisoned(&job.progress);
        if progress.requested {
            return Err("The page's address could not be opened.".to_owned());
        }
        progress.requested = true;
    }
    // The job may have answered while the guard was being compiled: nothing is loaded then, because
    // nobody reads the page.
    if job.stopped() {
        return Err(TIMEOUT.to_owned());
    }
    let address = NSURL::URLWithString(&NSString::from_str(url.as_str()))
        .ok_or_else(|| "The page's address could not be opened.".to_owned())?;
    let request = NSURLRequest::requestWithURL(&address);
    let navigation = unsafe { webview.loadRequest(&request) }
        .ok_or_else(|| "The page's address could not be opened.".to_owned())?;
    delegate.remember(navigation);
    Ok(())
}
