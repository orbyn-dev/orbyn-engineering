import AVFoundation
import Foundation
import Speech

public typealias OrbynMacosSpeechCallback = @convention(c) (Int32, UnsafePointer<CChar>?, UnsafeMutableRawPointer?) -> Void
private let orbynEventPartial: Int32 = 0, orbynEventFinal: Int32 = 1, orbynEventError: Int32 = 2

private final class LockedBox<T>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: T
    init(_ value: T) { self.value = value }
    func set(_ next: T) { lock.lock(); value = next; lock.unlock() }
    func get() -> T { lock.lock(); defer { lock.unlock() }; return value }
}

private func writeErr(_ buf: UnsafeMutablePointer<CChar>?, _ len: Int, _ msg: String) {
    guard let buf, len > 0 else { return }
    let bytes = Array(msg.utf8), n = min(bytes.count, len - 1)
    for i in 0..<n { buf[i] = CChar(bitPattern: bytes[i]) }
    buf[n] = 0
}

private func resolveLocale(_ utf8: UnsafePointer<CChar>?) -> Locale {
    if let utf8 {
        let raw = String(cString: utf8).trimmingCharacters(in: .whitespacesAndNewlines)
        if !raw.isEmpty { return Locale(identifier: raw) }
    }
    return Locale(identifier: "en-US")
}

private func localesMatch(_ a: Locale, _ b: Locale) -> Bool {
    let norm = { (l: Locale) in l.identifier.replacingOccurrences(of: "_", with: "-").lowercased() }
    if norm(a) == norm(b) { return true }
    if #available(macOS 13.0, *) { return a.identifier(.bcp47).lowercased() == b.identifier(.bcp47).lowercased() }
    return false
}
private func runAsync<T: Sendable>(_ timeout: Double, _ op: @escaping @Sendable () async -> T) -> T? {
    let sem = DispatchSemaphore(value: 0), box = LockedBox<T?>(nil)
    Task.detached(priority: .userInitiated) { box.set(await op()); sem.signal() }
    return sem.wait(timeout: .now() + timeout) == .timedOut ? nil : box.get()
}
@available(macOS 26.0, *)
private struct StartOutcome: @unchecked Sendable { let session: SpeechAnalyzerSession?; let error: String? }
@available(macOS 26.0, *)
private final class SpeechAnalyzerSession: @unchecked Sendable {
    private let lock = NSLock(), audioLock = NSLock()
    private var detached = false, finished = false, inputClosed = false
    private var callback: OrbynMacosSpeechCallback?, ctx: UnsafeMutableRawPointer?
    private var continuation: AsyncStream<AnalyzerInput>.Continuation?, resultsTask: Task<Void, Never>?, analyzer: SpeechAnalyzer?
    private let inputFormat: AVAudioFormat, targetFormat: AVAudioFormat, converter: AVAudioConverter?
    init(
        cb: OrbynMacosSpeechCallback, ctx: UnsafeMutableRawPointer?, inFmt: AVAudioFormat,
        outFmt: AVAudioFormat, converter: AVAudioConverter?, cont: AsyncStream<AnalyzerInput>.Continuation, analyzer: SpeechAnalyzer
    ) {
        self.callback = cb; self.ctx = ctx; self.inputFormat = inFmt; self.targetFormat = outFmt
        self.converter = converter; self.continuation = cont; self.analyzer = analyzer
    }
    func setResultsTask(_ task: Task<Void, Never>) {
        lock.lock()
        if detached { lock.unlock(); task.cancel(); return }
        resultsTask = task; lock.unlock()
    }
    func emit(kind: Int32, text: String) {
        lock.lock(); defer { lock.unlock() }
        guard !detached, let cb = callback else { return }
        if kind == orbynEventError && finished { return }
        if kind == orbynEventError { finished = true }
        let userCtx = ctx
        text.withCString { cb(kind, $0, userCtx) }
    }
    func pushPcm(samples: UnsafePointer<Float>, count: Int) -> Bool {
        guard count > 0, count <= Int(AVAudioFrameCount.max) else { return false }
        lock.lock(); let cont = (!detached && !inputClosed && !finished) ? continuation : nil; lock.unlock()
        guard let cont else { return false }
        let frames = AVAudioFrameCount(count)
        guard let inBuf = AVAudioPCMBuffer(pcmFormat: inputFormat, frameCapacity: frames), let ch = inBuf.floatChannelData else { return false }
        inBuf.frameLength = frames; ch[0].update(from: samples, count: count)
        let outBuf: AVAudioPCMBuffer
        if let converter {
            audioLock.lock()
            let cap = max(AVAudioFrameCount(ceil(Double(count) * targetFormat.sampleRate / inputFormat.sampleRate)) + 32, 1)
            guard let converted = AVAudioPCMBuffer(pcmFormat: targetFormat, frameCapacity: cap) else { audioLock.unlock(); return false }
            var provided = false; var err: NSError?
            let st = converter.convert(to: converted, error: &err) { _, outStatus in
                if provided { outStatus.pointee = .noDataNow; return nil }
                provided = true; outStatus.pointee = .haveData; return inBuf
            }
            audioLock.unlock()
            if st == .error || err != nil || converted.frameLength == 0 { return false }
            outBuf = converted
        } else { outBuf = inBuf }
        cont.yield(AnalyzerInput(buffer: outBuf))
        return true
    }
    func finish() {
        lock.lock()
        if inputClosed { lock.unlock(); return }
        inputClosed = true; let cont = continuation; continuation = nil; let active = analyzer
        lock.unlock()
        cont?.finish()
        if let active { Task.detached(priority: .userInitiated) { try? await active.finalizeAndFinishThroughEndOfInput() } }
    }
    func cancel() {
        lock.lock()
        let wasDetached = detached
        detached = true; inputClosed = true; finished = true; callback = nil; ctx = nil
        let cont = continuation; continuation = nil; let task = resultsTask; resultsTask = nil; let active = analyzer; analyzer = nil
        lock.unlock()
        if wasDetached { return }
        cont?.finish(); task?.cancel()
        if let active { Task.detached(priority: .utility) { await active.cancelAndFinishNow() } }
    }
}
@available(macOS 26.0, *)
private func resolveInstalledLocale(_ req: Locale) async -> Locale? {
    guard SpeechTranscriber.isAvailable, let supported = await SpeechTranscriber.supportedLocale(equivalentTo: req) else { return nil }
    guard (await SpeechTranscriber.installedLocales).contains(where: { localesMatch($0, supported) }) else { return nil }
    let probe = SpeechTranscriber(locale: supported, transcriptionOptions: [], reportingOptions: [.volatileResults], attributeOptions: [])
    return await AssetInventory.status(forModules: [probe]) == .installed ? supported : nil
}
@_cdecl("orbyn_macos_speech_analyzer_is_available")
public func orbyn_macos_speech_analyzer_is_available(_ localeUtf8: UnsafePointer<CChar>?) -> Bool {
    guard #available(macOS 26.0, *) else { return false }
    let req = resolveLocale(localeUtf8)
    return runAsync(2.0) { await resolveInstalledLocale(req) != nil } ?? false
}
@_cdecl("orbyn_macos_speech_analyzer_start")
public func orbyn_macos_speech_analyzer_start(
    _ localeUtf8: UnsafePointer<CChar>?, _ sampleRateHz: UInt32, _ cb: OrbynMacosSpeechCallback?,
    _ ctx: UnsafeMutableRawPointer?, _ errBuf: UnsafeMutablePointer<CChar>?, _ errLen: Int
) -> UnsafeMutableRawPointer? {
    guard #available(macOS 26.0, *) else { writeErr(errBuf, errLen, "macOS 26.0+ required for SpeechAnalyzer."); return nil }
    guard let cb, sampleRateHz > 0 else { writeErr(errBuf, errLen, "Invalid SpeechAnalyzer callback or sample rate."); return nil }
    let req = resolveLocale(localeUtf8), rawCtx = UInt(bitPattern: ctx)
    let outcome = runAsync(5.0) { () async -> StartOutcome in
        guard let supported = await resolveInstalledLocale(req) else { return StartOutcome(session: nil, error: "SpeechAnalyzer locale '\(req.identifier)' is not installed locally.") }
        guard let inFmt = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: Double(sampleRateHz), channels: 1, interleaved: false) else { return StartOutcome(session: nil, error: "Failed to create float32 mono AVAudioFormat.") }
        let transcriber = SpeechTranscriber(locale: supported, transcriptionOptions: [], reportingOptions: [.volatileResults], attributeOptions: [])
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        let outFmt = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [transcriber]) ?? inFmt
        let converter = outFmt == inFmt ? nil : AVAudioConverter(from: inFmt, to: outFmt)
        if outFmt != inFmt && converter == nil { return StartOutcome(session: nil, error: "Failed to create AVAudioConverter.") }
        let (stream, cont) = AsyncStream<AnalyzerInput>.makeStream()
        let session = SpeechAnalyzerSession(cb: cb, ctx: UnsafeMutableRawPointer(bitPattern: rawCtx), inFmt: inFmt, outFmt: outFmt, converter: converter, cont: cont, analyzer: analyzer)
        session.setResultsTask(Task.detached(priority: .userInitiated) {
            do { for try await res in transcriber.results { session.emit(kind: res.isFinal ? orbynEventFinal : orbynEventPartial, text: String(res.text.characters)) } }
            catch is CancellationError {} catch { session.emit(kind: orbynEventError, text: error.localizedDescription) }
        })
        do { try await analyzer.start(inputSequence: stream); return StartOutcome(session: session, error: nil) }
        catch { session.cancel(); return StartOutcome(session: nil, error: error.localizedDescription) }
    }
    guard let outcome, let session = outcome.session else { writeErr(errBuf, errLen, outcome?.error ?? "Timed out starting macOS SpeechAnalyzer."); return nil }
    writeErr(errBuf, errLen, ""); return Unmanaged.passRetained(session).toOpaque()
}
@_cdecl("orbyn_macos_speech_analyzer_push_pcm")
public func orbyn_macos_speech_analyzer_push_pcm(_ h: UnsafeMutableRawPointer?, _ s: UnsafePointer<Float>?, _ n: Int) -> Bool {
    guard #available(macOS 26.0, *), let h, let s else { return false }
    return Unmanaged<SpeechAnalyzerSession>.fromOpaque(h).takeUnretainedValue().pushPcm(samples: s, count: n)
}
@_cdecl("orbyn_macos_speech_analyzer_finish")
public func orbyn_macos_speech_analyzer_finish(_ h: UnsafeMutableRawPointer?) {
    guard #available(macOS 26.0, *), let h else { return }; Unmanaged<SpeechAnalyzerSession>.fromOpaque(h).takeUnretainedValue().finish()
}
@_cdecl("orbyn_macos_speech_analyzer_cancel")
public func orbyn_macos_speech_analyzer_cancel(_ h: UnsafeMutableRawPointer?) {
    guard #available(macOS 26.0, *), let h else { return }; Unmanaged<SpeechAnalyzerSession>.fromOpaque(h).takeUnretainedValue().cancel()
}
@_cdecl("orbyn_macos_speech_analyzer_destroy")
public func orbyn_macos_speech_analyzer_destroy(_ h: UnsafeMutableRawPointer?) {
    guard #available(macOS 26.0, *), let h else { return }; Unmanaged<SpeechAnalyzerSession>.fromOpaque(h).takeRetainedValue().cancel()
}
