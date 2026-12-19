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

mod capture;
mod events;
mod exit;
mod folder;
mod guard;
mod read;

pub(super) use self::capture::capture;

#[cfg(test)]
mod tests;
