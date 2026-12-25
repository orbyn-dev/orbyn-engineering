//! Background OS writer thread for `LocalTrace`, keeping disk I/O off Tokio workers.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::thread::JoinHandle;

use super::Writer;

pub(super) fn backup(path: &Path, index: usize) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{index}"));
    PathBuf::from(name)
}

pub(super) enum TraceCommand {
    Line(Vec<u8>),
    Flush(SyncSender<()>),
    CloseForReset(SyncSender<()>),
    #[cfg(test)]
    Gate(std::sync::mpsc::Receiver<()>),
}

pub(super) struct AsyncTrace {
    tx: Option<SyncSender<TraceCommand>>,
    worker: Option<JoinHandle<()>>,
    dropped: AtomicU64,
}

impl AsyncTrace {
    pub(super) fn spawn(writer: Writer) -> io::Result<Self> {
        Self::spawn_with_capacity(writer, 4096)
    }

    pub(super) fn spawn_with_capacity(mut writer: Writer, cap: usize) -> io::Result<Self> {
        let (tx, rx) = std::sync::mpsc::sync_channel(cap);
        let worker = std::thread::Builder::new()
            .name("orbyn-local-trace".into())
            .spawn(move || {
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        TraceCommand::Line(line) if writer.append(&line).is_err() => {
                            tracing::warn!("could not record local operation timing")
                        }
                        TraceCommand::Line(_) => {}
                        TraceCommand::Flush(ack) => {
                            writer.flush();
                            let _ = ack.send(());
                        }
                        TraceCommand::CloseForReset(ack) => {
                            writer.flush();
                            writer.close();
                            let _ = ack.send(());
                        }
                        #[cfg(test)]
                        TraceCommand::Gate(gate) => {
                            let _ = gate.recv();
                        }
                    }
                }
                writer.flush();
                writer.close();
            })?;
        Ok(Self {
            tx: Some(tx),
            worker: Some(worker),
            dropped: AtomicU64::new(0),
        })
    }

    pub(super) fn send_line(&self, line: Vec<u8>) {
        if let Some(tx) = self.tx.as_ref()
            && let Err(TrySendError::Full(_)) = tx.try_send(TraceCommand::Line(line))
        {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn barrier(&self, close: bool) {
        let Some(tx) = self.tx.as_ref() else { return };
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(1);
        let cmd = if close {
            TraceCommand::CloseForReset(ack_tx)
        } else {
            TraceCommand::Flush(ack_tx)
        };
        if tx.send(cmd).is_ok() {
            let _ = ack_rx.recv();
        }
    }

    pub(super) fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

impl Drop for AsyncTrace {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::local_trace::{BACKUPS, LocalTrace, MAX_BYTES, recent, trace_path};
    use crate::testing::TempDir;

    #[test]
    fn flush_close_for_reset_and_channel_full_drops() {
        let dir = TempDir::new();
        let trace = LocalTrace::open(dir.path()).unwrap();
        trace.span("GET /api/info").finish(true);
        trace.flush();
        assert_eq!(recent(dir.path(), 10).unwrap()[0].name, "GET /api/info");
        trace.close_for_reset();
        std::fs::remove_dir_all(dir.path().join("logs")).unwrap();
        trace.span("GET /api/threads").finish(true);
        trace.flush();
        assert_eq!(recent(dir.path(), 10).unwrap()[0].name, "GET /api/threads");

        let d2 = TempDir::new();
        let w = Writer::open(trace_path(d2.path()), MAX_BYTES, BACKUPS).unwrap();
        let bounded =
            std::sync::Arc::new(LocalTrace(AsyncTrace::spawn_with_capacity(w, 2).unwrap()));
        let (gate_tx, gate_rx) = std::sync::mpsc::sync_channel(0);
        let tx = bounded.0.tx.as_ref().unwrap();
        tx.send(TraceCommand::Gate(gate_rx)).unwrap();
        tx.send(TraceCommand::Line(b"{}\n".to_vec())).unwrap();
        for i in 0..5 {
            bounded.span(&format!("GET /api/fast/{i}")).finish(true);
        }
        assert!(bounded.dropped_spans() >= 3);
        drop(gate_tx);
        bounded.flush();
    }
}
