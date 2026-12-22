//! macOS `SFSpeechRecognizer` streaming subprocess bridge (`stdin` PCM16 -> `stdout` JSON lines).

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tempfile::TempDir;

use crate::asr::AsrStream;
use crate::asr::os_native::{
    MACOS_SPEECH_HELPER_ENV_VAR, OsNativeBridgeEvent, f32_to_pcm16_le_bytes,
    parse_os_native_event_line,
};
use crate::error::{VoiceError, VoiceResult};
use crate::types::{FinalTranscript, PartialTranscript, VoiceEngineKind};

const SPEECH_FRAMEWORK_PATH: &str = "/System/Library/Frameworks/Speech.framework";
const FINISH_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_STDERR_BYTES: usize = 4096;

const SWIFT_BRIDGE_SOURCE: &str = r#"
import Foundation
import AVFoundation
import Speech

func emit(_ obj: [String: String]) {
    if let data = try? JSONSerialization.data(withJSONObject: obj),
       let line = String(data: data, encoding: .utf8) {
        print(line)
        fflush(stdout)
    }
}

final class CompletionFlag {
    private let lock = NSLock()
    private var finished = false

    func markDone() {
        lock.lock()
        finished = true
        lock.unlock()
    }

    var isDone: Bool {
        lock.lock()
        defer { lock.unlock() }
        return finished
    }
}

var localeId = "en-US"
let args = CommandLine.arguments
if let idx = args.firstIndex(of: "--locale"), idx + 1 < args.count {
    localeId = args[idx + 1]
}

var authStatus = SFSpeechRecognizer.authorizationStatus()
if authStatus == .notDetermined {
    let authDone = CompletionFlag()
    SFSpeechRecognizer.requestAuthorization { status in
        authStatus = status
        authDone.markDone()
    }
    while !authDone.isDone {
        RunLoop.current.run(mode: .default, before: Date(timeIntervalSinceNow: 0.05))
    }
}
guard authStatus == .authorized else {
    emit(["kind": "error", "message": "macOS Speech Recognition permission denied or restricted."])
    exit(1)
}

guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: localeId)),
      recognizer.isAvailable else {
    emit(["kind": "error", "message": "SFSpeechRecognizer is unavailable for locale \(localeId)"])
    exit(1)
}

let request = SFSpeechAudioBufferRecognitionRequest()
request.shouldReportPartialResults = true
if #available(macOS 10.15, *) {
    request.requiresOnDeviceRecognition = recognizer.supportsOnDeviceRecognition
}

guard let format = AVAudioFormat(
    commonFormat: .pcmFormatInt16, sampleRate: 16000, channels: 1, interleaved: true
) else {
    emit(["kind": "error", "message": "Failed to create 16kHz PCM16 audio format"])
    exit(1)
}

let done = CompletionFlag()
var exitCode: Int32 = 0
let task = recognizer.recognitionTask(with: request) { result, error in
    if let result = result {
        let text = result.bestTranscription.formattedString
        if result.isFinal {
            emit(["kind": "final", "text": text])
            done.markDone()
        } else {
            emit(["kind": "partial", "text": text])
        }
    }
    if let error = error {
        if !done.isDone {
            emit(["kind": "error", "message": error.localizedDescription])
            exitCode = 1
            done.markDone()
        }
    }
}

DispatchQueue.global(qos: .userInitiated).async {
    let stdin = FileHandle.standardInput
    var pendingByte = Data()
    while true {
        let incoming = stdin.availableData
        if incoming.isEmpty { break }
        var chunk = Data()
        if !pendingByte.isEmpty {
            chunk.append(pendingByte)
            pendingByte.removeAll(keepingCapacity: true)
        }
        chunk.append(incoming)
        if chunk.count % 2 != 0 {
            pendingByte.append(chunk.removeLast())
        }
        let frameCount = chunk.count / 2
        if frameCount == 0 { continue }
        guard let buffer = AVAudioPCMBuffer(
            pcmFormat: format, frameCapacity: AVAudioFrameCount(frameCount)
        ) else { continue }
        buffer.frameLength = AVAudioFrameCount(frameCount)
        chunk.withUnsafeBytes { raw in
            if let dst = buffer.int16ChannelData?[0], let src = raw.baseAddress {
                memcpy(dst, src, frameCount * 2)
            }
        }
        request.append(buffer)
    }
    request.endAudio()
}

while !done.isDone {
    RunLoop.current.run(mode: .default, before: Date(timeIntervalSinceNow: 0.05))
}
task.cancel()
exit(exitCode)
"#;

pub(super) enum BridgeLauncher {
    Helper(PathBuf),
    Swift(PathBuf),
}

pub(super) fn has_speech_framework() -> bool {
    Path::new(SPEECH_FRAMEWORK_PATH).exists()
}

pub(super) fn resolve_bridge_binary() -> Option<BridgeLauncher> {
    if let Some(env_path) = std::env::var_os(MACOS_SPEECH_HELPER_ENV_VAR)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(BridgeLauncher::Helper(env_path));
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("orbyn-macos-speech");
        if sibling.is_file() {
            return Some(BridgeLauncher::Helper(sibling));
        }
    }

    let default_swift = PathBuf::from("/usr/bin/swift");
    if default_swift.is_file() {
        return Some(BridgeLauncher::Swift(default_swift));
    }

    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("swift"))
            .find(|candidate| candidate.is_file())
            .map(BridgeLauncher::Swift)
    })
}

fn stage_swift_bridge_script() -> VoiceResult<(TempDir, PathBuf)> {
    let dir = tempfile::Builder::new()
        .prefix("orbyn-macos-speech-")
        .tempdir()?;
    let path = dir.path().join("bridge.swift");
    std::fs::write(&path, SWIFT_BRIDGE_SOURCE)?;
    Ok((dir, path))
}

fn append_bounded_tail(buf: &mut Vec<u8>, chunk: &[u8]) {
    if chunk.len() >= MAX_STDERR_BYTES {
        buf.clear();
        buf.extend_from_slice(&chunk[chunk.len() - MAX_STDERR_BYTES..]);
        return;
    }
    let overflow = (buf.len() + chunk.len()).saturating_sub(MAX_STDERR_BYTES);
    if overflow > 0 {
        buf.drain(..overflow);
    }
    buf.extend_from_slice(chunk);
}

pub(super) struct OsNativeStream {
    session_id: String,
    locale: String,
    sequence: u64,
    last_timestamp_ms: u64,
    last_partial: String,
    final_text: Option<String>,
    bridge_error: Option<String>,
    cancelled: bool,
    stdin: Option<ChildStdin>,
    rx: Receiver<VoiceResult<OsNativeBridgeEvent>>,
    stderr_tail: Arc<Mutex<Vec<u8>>>,
    child: Child,
    stdout_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
    _script_dir: Option<TempDir>,
}

impl OsNativeStream {
    pub(super) fn spawn(session_id: &str, locale: &str) -> VoiceResult<Self> {
        let launcher = resolve_bridge_binary().ok_or_else(|| VoiceError::RuntimeUnavailable {
            engine: VoiceEngineKind::OsNative.to_string(),
            detail: format!(
                "neither 'orbyn-macos-speech' ({MACOS_SPEECH_HELPER_ENV_VAR}) nor 'swift' was found"
            ),
        })?;

        let (mut cmd, script_dir) = match launcher {
            BridgeLauncher::Helper(bin) => {
                let mut c = Command::new(bin);
                c.arg("--locale").arg(locale);
                (c, None)
            }
            BridgeLauncher::Swift(swift) => {
                let (dir, script) = stage_swift_bridge_script()?;
                let mut c = Command::new(swift);
                c.arg(script).arg("--locale").arg(locale);
                (c, Some(dir))
            }
        };
        orbyn_host::child_env::for_tool(&mut cmd);

        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| {
            VoiceError::Asr("failed to attach stdout pipe to macOS speech bridge".to_string())
        })?;
        let stderr = child.stderr.take();

        let (tx, rx) = mpsc::channel();
        let stdout_thread = thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line_result in reader.lines() {
                match line_result {
                    Ok(line) if !line.trim().is_empty() => {
                        let _ = tx.send(parse_os_native_event_line(&line));
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        });

        let stderr_tail = Arc::new(Mutex::new(Vec::new()));
        let stderr_thread = stderr.map(|mut pipe| {
            let tail = Arc::clone(&stderr_tail);
            thread::spawn(move || {
                let mut buf = [0_u8; 512];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let mut guard = tail
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    append_bounded_tail(&mut guard, &buf[..n]);
                }
            })
        });

        Ok(Self {
            session_id: session_id.to_owned(),
            locale: locale.to_owned(),
            sequence: 0,
            last_timestamp_ms: 0,
            last_partial: String::new(),
            final_text: None,
            bridge_error: None,
            cancelled: false,
            stdin,
            rx,
            stderr_tail,
            child,
            stdout_thread: Some(stdout_thread),
            stderr_thread,
            _script_dir: script_dir,
        })
    }

    fn drain_events(&mut self) -> VoiceResult<Option<String>> {
        if let Some(err) = self.bridge_error.clone() {
            return Err(VoiceError::Asr(err));
        }
        let mut latest_partial: Option<String> = None;
        while let Ok(event) = self.rx.try_recv() {
            match event? {
                OsNativeBridgeEvent::Partial { text } if !text.is_empty() => {
                    latest_partial = Some(text);
                }
                OsNativeBridgeEvent::Partial { .. } => {}
                OsNativeBridgeEvent::Final { text } => self.final_text = Some(text),
                OsNativeBridgeEvent::Error { message } => {
                    self.bridge_error = Some(message.clone());
                    return Err(VoiceError::Asr(message));
                }
            }
        }
        Ok(latest_partial)
    }

    fn stderr_snippet(&self) -> String {
        let guard = self
            .stderr_tail
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        String::from_utf8_lossy(&guard).trim().to_owned()
    }

    fn shutdown_child(&mut self, force_kill: bool) -> Option<ExitStatus> {
        self.stdin.take();
        let status = if force_kill {
            let _ = self.child.kill();
            self.child.wait().ok()
        } else {
            self.child.try_wait().ok().flatten().or_else(|| {
                let _ = self.child.kill();
                self.child.wait().ok()
            })
        };
        if let Some(handle) = self.stdout_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
        status
    }
}

impl Drop for OsNativeStream {
    fn drop(&mut self) {
        self.shutdown_child(true);
    }
}

impl AsrStream for OsNativeStream {
    fn push_audio(
        &mut self,
        samples: &[f32],
        timestamp_ms: u64,
    ) -> VoiceResult<Option<PartialTranscript>> {
        if self.cancelled || samples.is_empty() {
            return Ok(None);
        }
        self.last_timestamp_ms = timestamp_ms;
        let mut latest_partial = self.drain_events()?;

        if let Some(stdin) = self.stdin.as_mut() {
            let write_res = stdin
                .write_all(&f32_to_pcm16_le_bytes(samples))
                .and_then(|()| stdin.flush());
            if let Err(io_err) = write_res {
                if io_err.kind() == ErrorKind::BrokenPipe {
                    if let Ok(Ok(OsNativeBridgeEvent::Error { message })) =
                        self.rx.recv_timeout(Duration::from_millis(100))
                    {
                        self.bridge_error = Some(message.clone());
                        return Err(VoiceError::Asr(message));
                    }
                    let _ = self.drain_events()?;
                    let stderr = self.stderr_snippet();
                    if !stderr.is_empty() {
                        return Err(VoiceError::Asr(format!(
                            "macOS speech bridge exited unexpectedly: {stderr}"
                        )));
                    }
                }
                return Err(VoiceError::Io(io_err));
            }
        }

        if let Some(newer) = self.drain_events()? {
            latest_partial = Some(newer);
        }

        if let Some(text) = latest_partial
            && text != self.last_partial
        {
            self.last_partial = text.clone();
            self.sequence += 1;
            return Ok(Some(PartialTranscript {
                session_id: self.session_id.clone(),
                sequence: self.sequence,
                text,
                is_stable: false,
                elapsed_ms: timestamp_ms,
            }));
        }
        Ok(None)
    }

    fn finish(&mut self) -> VoiceResult<FinalTranscript> {
        self.stdin.take();
        if self.cancelled {
            self.shutdown_child(true);
            return Ok(FinalTranscript {
                session_id: self.session_id.clone(),
                text: String::new(),
                duration_ms: self.last_timestamp_ms,
                engine: VoiceEngineKind::OsNative,
                locale: self.locale.clone(),
            });
        }

        let mut disconnected = false;
        let deadline = Instant::now() + FINISH_TIMEOUT;
        while self.final_text.is_none() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match self.rx.recv_timeout(remaining) {
                Ok(Ok(OsNativeBridgeEvent::Partial { text })) if !text.is_empty() => {
                    self.last_partial = text;
                }
                Ok(Ok(OsNativeBridgeEvent::Partial { .. })) => {}
                Ok(Ok(OsNativeBridgeEvent::Final { text })) => self.final_text = Some(text),
                Ok(Ok(OsNativeBridgeEvent::Error { message })) => {
                    self.bridge_error = Some(message.clone());
                    self.shutdown_child(false);
                    return Err(VoiceError::Asr(message));
                }
                Ok(Err(err)) => {
                    self.shutdown_child(true);
                    return Err(err);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    disconnected = true;
                    break;
                }
                Err(RecvTimeoutError::Timeout) => break,
            }
        }

        let status = self.shutdown_child(false);
        if let Some(err) = self.bridge_error.clone() {
            return Err(VoiceError::Asr(err));
        }

        if let Some(text) = self.final_text.take() {
            return Ok(FinalTranscript {
                session_id: self.session_id.clone(),
                text,
                duration_ms: self.last_timestamp_ms,
                engine: VoiceEngineKind::OsNative,
                locale: self.locale.clone(),
            });
        }

        let failed_exit = status.is_some_and(|s| !s.success());
        if failed_exit || disconnected {
            let stderr = self.stderr_snippet();
            let detail = if !stderr.is_empty() {
                format!("macOS speech bridge exited without a final transcript: {stderr}")
            } else if let Some(code) = status.and_then(|s| s.code()) {
                format!("macOS speech bridge exited with status {code} without a final transcript")
            } else {
                "macOS speech bridge disconnected without emitting a final transcript".to_string()
            };
            return Err(VoiceError::Asr(detail));
        }

        Ok(FinalTranscript {
            session_id: self.session_id.clone(),
            text: self.last_partial.clone(),
            duration_ms: self.last_timestamp_ms,
            engine: VoiceEngineKind::OsNative,
            locale: self.locale.clone(),
        })
    }

    fn cancel(&mut self) {
        self.cancelled = true;
        self.shutdown_child(true);
    }
}
