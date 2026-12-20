//! Linux human-shell browser requests use a private socket, never terminal output.
use super::PtySession;

#[cfg(target_os = "linux")]
pub(super) use linux::Bridge;
#[cfg(target_os = "linux")]
pub use linux::helper;

#[cfg(not(target_os = "linux"))]
pub(super) struct Bridge {
    pub(super) pid: u32,
}
#[cfg(not(target_os = "linux"))]
impl Bridge {
    pub(super) fn install(_: &mut portable_pty::CommandBuilder, _: bool) -> Option<Self> {
        None
    }
}

pub struct Owner {
    #[cfg(target_os = "linux")]
    inbox: Option<linux::Inbox>,
}

impl PtySession {
    pub fn browser_owner(&self, writable: bool, enabled: bool) -> Owner {
        #[cfg(not(target_os = "linux"))]
        let _ = (&self.browser, writable, enabled);
        Owner {
            #[cfg(target_os = "linux")]
            inbox: self
                .browser
                .as_ref()
                .filter(|_| writable)
                .and_then(|b| b.attach(enabled)),
        }
    }
}

impl Owner {
    pub async fn next_url(&self) -> String {
        #[cfg(target_os = "linux")]
        if let Some(inbox) = &self.inbox
            && let Some(url) = inbox.receive().await
        {
            return url;
        }
        std::future::pending().await
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::io::{Read, Write};
    use std::os::unix::{
        fs::{DirBuilderExt, symlink},
        net::UnixStream,
    };
    use std::path::PathBuf;
    use std::process::ExitCode;
    use std::sync::{Arc, Mutex, Weak};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixListener;

    const NAME: &str = "orbyn-browser";
    const LIMIT: usize = 4096;

    fn safe(url: &str) -> bool {
        let Some((scheme, rest)) = url.split_once("://") else {
            return false;
        };
        matches!(scheme, "http" | "https")
            && url.len() <= LIMIT
            && !url.contains(['\\', '\u{7f}'])
            && !url.chars().any(|c| c.is_control() || c.is_whitespace())
            && rest
                .split(['/', '?', '#'])
                .next()
                .is_some_and(|host| !host.is_empty() && !host.contains('@'))
            && reqwest::Url::parse(url).is_ok_and(|url| url.has_host())
    }

    /// Dispatch before CLI parsing or tracing. Arguments are data, never shell input.
    pub fn helper() -> Option<ExitCode> {
        let mut args = std::env::args_os();
        let path = PathBuf::from(args.next()?);
        if path.file_name()? != NAME {
            return None;
        }
        let mut send = || -> Option<()> {
            let url = args.next()?.into_string().ok()?;
            if args.next().is_some() || !safe(&url) {
                return None;
            }
            let mut socket = UnixStream::connect(path.with_file_name("open")).ok()?;
            socket.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
            socket.write_all(url.as_bytes()).ok()?;
            socket.shutdown(std::net::Shutdown::Write).ok()?;
            socket.read_exact(&mut [0]).ok()
        };
        Some(if send().is_some() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        })
    }

    type Active = Arc<Mutex<Weak<UnixListener>>>;
    pub(crate) struct Bridge {
        dir: PathBuf,
        pub(crate) pid: u32,
        active: Active,
    }
    impl Bridge {
        pub(crate) fn install(
            command: &mut portable_pty::CommandBuilder,
            enabled: bool,
        ) -> Option<Self> {
            if !enabled || std::env::var_os("BROWSER").is_some() {
                return None;
            }
            let dir = PathBuf::from(format!("/tmp/orbyn-{}", orbyn_util::util::new_id()));
            fs::DirBuilder::new().mode(0o700).create(&dir).ok()?;
            let bridge = Self {
                dir,
                pid: 0,
                active: Active::default(),
            };
            let path = bridge.dir.join(NAME);
            symlink(std::env::current_exe().ok()?, &path).ok()?;
            command.env("BROWSER", path);
            Some(bridge)
        }

        pub(super) fn attach(&self, enabled: bool) -> Option<Inbox> {
            let mut active = self.active.lock().ok()?;
            *active = Weak::new();
            let path = self.dir.join("open");
            let _ = fs::remove_file(&path);
            if !enabled || self.pid == 0 {
                return None;
            }
            let socket = Arc::new(UnixListener::bind(path).ok()?);
            *active = Arc::downgrade(&socket);
            Some(Inbox {
                socket,
                active: self.active.clone(),
                pid: self.pid,
            })
        }
    }
    impl Drop for Bridge {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.dir.join("open"));
            let _ = fs::remove_file(self.dir.join(NAME));
            let _ = fs::remove_dir(&self.dir);
        }
    }

    pub(super) struct Inbox {
        socket: Arc<UnixListener>,
        active: Active,
        pid: u32,
    }
    impl Inbox {
        pub(super) async fn receive(&self) -> Option<String> {
            loop {
                let (mut stream, _) = self.socket.accept().await.ok()?;
                let Some(pid) = stream.peer_cred().ok().and_then(|c| c.pid()) else {
                    continue;
                };
                // SAFETY: getsid takes a process id only. portable-pty starts a new session.
                if pid <= 0 || unsafe { libc::getsid(pid) } != self.pid as i32 {
                    continue;
                }
                let mut url = String::new();
                let mut read = (&mut stream).take(LIMIT as u64 + 1);
                if !matches!(
                    tokio::time::timeout(Duration::from_secs(2), read.read_to_string(&mut url))
                        .await,
                    Ok(Ok(_))
                ) || !safe(&url)
                {
                    continue;
                }
                if stream.write_all(&[1]).await.is_err() {
                    continue;
                }
                let current = self.active.lock().ok()?.upgrade()?;
                return Arc::ptr_eq(&current, &self.socket).then_some(url);
            }
        }
    }

    #[test]
    fn only_bounded_http_links_without_credentials_are_forwarded() {
        assert!(safe("http://localhost:1234/a?x=1&y=2"));
        for bad in [
            "file:///x",
            "javascript:alert(1)",
            "https://a:b@host",
            "http:///host",
            "https://h\n",
        ] {
            assert!(!safe(bad));
        }
        assert!(!safe(&format!("https://h/{}", "x".repeat(LIMIT))));
    }
}
