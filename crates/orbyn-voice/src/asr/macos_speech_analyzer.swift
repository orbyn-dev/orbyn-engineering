import AVFoundation
import Foundation
import Speech

public typealias OrbynMacosSpeechCallback = @convention(c) (Int32, UnsafePointer<CChar>?, UnsafeMutableRawPointer?) -> Void
private let orbynEventPartial: Int32 = 0, orbynEventFinal: Int32 = 1, orbynEventError: Int32 = 2, orbynEventEof: Int32 = 5

private final class LockedBox<T>: @unchecked Sendable {
    private let lock = NSLock(); private var value: T; init(_ v: T) { value = v }
    func set(_ v: T) { lock.lock(); value = v; lock.unlock() }; func get() -> T { lock.lock(); defer { lock.unlock() }; return value }
}
private func writeErr(_ buf: UnsafeMutablePointer<CChar>?, _ len: Int, _ msg: String) {
    guard let buf, len > 0 else { return }; let b = Array(msg.utf8), n = min(b.count, len - 1)
    for i in 0..<n { buf[i] = CChar(bitPattern: b[i]) }; buf[n] = 0
}
private func resolveLocale(_ utf8: UnsafePointer<CChar>?) -> Locale {
    if let utf8 { let s = String(cString: utf8).trimmingCharacters(in: .whitespacesAndNewlines); if !s.isEmpty { return Locale(identifier: s) } }
    return Locale(identifier: "en-US")
}
private func localesMatch(_ a: Locale, _ b: Locale) -> Bool {
    let norm = { (l: Locale) in l.identifier.replacingOccurrences(of: "_", with: "-").lowercased() }
    if norm(a) == norm(b) { return true }
    if #available(macOS 13.0, *) { return a.identifier(.bcp47).lowercased() == b.identifier(.bcp47).lowercased() }; return false
}
@available(macOS 26.0, *)
private final class StartGate: @unchecked Sendable {
    private let lock = NSLock(); private var abandoned = false; private var session: SpeechAnalyzerSession?; private var error: String?
    func completeSuccess(_ s: SpeechAnalyzerSession, startResults: () -> Task<Void, Never>) -> Bool {
        lock.lock(); if abandoned { lock.unlock(); return false }
        s.setResultsTask(startResults()); session = s; error = nil; lock.unlock(); return true
    }
    func completeFailure(_ msg: String) { lock.lock(); if !abandoned { session = nil; error = msg }; lock.unlock() }
    func abandonOnTimeout() { lock.lock(); abandoned = true; let r = session; session = nil; error = nil; lock.unlock(); r?.cancel() }
    func take() -> (SpeechAnalyzerSession?, String?) { lock.lock(); defer { lock.unlock() }; return (session, error) }
}
@available(macOS 26.0, *)
private final class SpeechAnalyzerSession: @unchecked Sendable {
    private let lock = NSLock(), audioLock = NSLock()
    private var detached = false, finished = false, inputClosed = false
    private var callback: OrbynMacosSpeechCallback?, ctx: UnsafeMutableRawPointer?
    private var continuation: AsyncStream<AnalyzerInput>.Continuation?, resultsTask: Task<Void, Never>?, analyzer: SpeechAnalyzer?
    private let inputFormat: AVAudioFormat, targetFormat: AVAudioFormat, converter: AVAudioConverter?
    init(cb: OrbynMacosSpeechCallback, ctx: UnsafeMutableRawPointer?, inFmt: AVAudioFormat, outFmt: AVAudioFormat, converter: AVAudioConverter?, cont: AsyncStream<AnalyzerInput>.Continuation, analyzer: SpeechAnalyzer) {
        self.callback = cb; self.ctx = ctx; self.inputFormat = inFmt; self.targetFormat = outFmt; self.converter = converter; self.continuation = cont; self.analyzer = analyzer
    }
    func setResultsTask(_ t: Task<Void, Never>) { lock.lock(); if detached { lock.unlock(); t.cancel(); return }; resultsTask = t; lock.unlock() }
    func emit(kind: Int32, text: String) {
        lock.lock(); defer { lock.unlock() }; guard !detached, let cb = callback else { return }
        if (kind == orbynEventError || kind == orbynEventEof) && finished { return }
        if kind == orbynEventError || kind == orbynEventEof { finished = true }
        let userCtx = ctx; text.withCString { cb(kind, $0, userCtx) }
    }
    func pushPcm(samples: UnsafePointer<Float>, count: Int) -> Bool {
        guard count > 0, count <= Int(AVAudioFrameCount.max) else { return false }
        lock.lock(); let cont = (!detached && !inputClosed && !finished) ? continuation : nil; lock.unlock()
        guard let cont, let inBuf = AVAudioPCMBuffer(pcmFormat: inputFormat, frameCapacity: AVAudioFrameCount(count)), let ch = inBuf.floatChannelData else { return false }
        inBuf.frameLength = AVAudioFrameCount(count); ch[0].update(from: samples, count: count)
        let outBuf: AVAudioPCMBuffer
        if let converter {
            audioLock.lock(); let cap = max(AVAudioFrameCount(ceil(Double(count) * targetFormat.sampleRate / inputFormat.sampleRate)) + 32, 1)
            guard let converted = AVAudioPCMBuffer(pcmFormat: targetFormat, frameCapacity: cap) else { audioLock.unlock(); return false }
            var provided = false; var err: NSError?
            let st = converter.convert(to: converted, error: &err) { _, s in if provided { s.pointee = .noDataNow; return nil }; provided = true; s.pointee = .haveData; return inBuf }
            audioLock.unlock()
            if st == .error || err != nil { return false }; if converted.frameLength == 0 { return true }; outBuf = converted
        } else { outBuf = inBuf }
        cont.yield(AnalyzerInput(buffer: outBuf)); return true
    }
    func finish() {
        lock.lock(); if inputClosed { lock.unlock(); return }; inputClosed = true; let cont = continuation; continuation = nil; let active = analyzer; lock.unlock()
        cont?.finish(); if let active { Task.detached(priority: .userInitiated) { try? await active.finalizeAndFinishThroughEndOfInput() } }
    }
    func cancel() {
        lock.lock(); let wasDetached = detached; detached = true; inputClosed = true; finished = true; callback = nil; ctx = nil
        let cont = continuation; continuation = nil; let task = resultsTask; resultsTask = nil; let active = analyzer; analyzer = nil; lock.unlock()
        if wasDetached { return }; cont?.finish(); task?.cancel()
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
    let req = resolveLocale(localeUtf8), sem = DispatchSemaphore(value: 0), box = LockedBox(false)
    Task.detached(priority: .userInitiated) { box.set(await resolveInstalledLocale(req) != nil); sem.signal() }
    return sem.wait(timeout: .now() + 2.0) == .timedOut ? false : box.get()
}
@_cdecl("orbyn_macos_speech_analyzer_start")
public func orbyn_macos_speech_analyzer_start(_ localeUtf8: UnsafePointer<CChar>?, _ sampleRateHz: UInt32, _ cb: OrbynMacosSpeechCallback?, _ ctx: UnsafeMutableRawPointer?, _ errBuf: UnsafeMutablePointer<CChar>?, _ errLen: Int) -> UnsafeMutableRawPointer? {
    guard #available(macOS 26.0, *) else { writeErr(errBuf, errLen, "macOS 26.0+ required for SpeechAnalyzer."); return nil }
    guard let cb, sampleRateHz > 0 else { writeErr(errBuf, errLen, "Invalid SpeechAnalyzer callback or sample rate."); return nil }
    let req = resolveLocale(localeUtf8), rawCtx = UInt(bitPattern: ctx), sem = DispatchSemaphore(value: 0), gate = StartGate()
    Task.detached(priority: .userInitiated) {
        defer { sem.signal() }
        guard let supported = await resolveInstalledLocale(req) else { gate.completeFailure("SpeechAnalyzer locale '\(req.identifier)' is not installed locally."); return }
        guard let inFmt = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: Double(sampleRateHz), channels: 1, interleaved: false) else { gate.completeFailure("Failed to create float32 mono AVAudioFormat."); return }
        let transcriber = SpeechTranscriber(locale: supported, transcriptionOptions: [], reportingOptions: [.volatileResults], attributeOptions: [])
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        let outFmt = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [transcriber], considering: inFmt) ?? inFmt
        let converter = outFmt == inFmt ? nil : AVAudioConverter(from: inFmt, to: outFmt)
        if outFmt != inFmt && converter == nil { gate.completeFailure("Failed to create AVAudioConverter."); return }
        let (stream, cont) = AsyncStream<AnalyzerInput>.makeStream()
        let session = SpeechAnalyzerSession(cb: cb, ctx: UnsafeMutableRawPointer(bitPattern: rawCtx), inFmt: inFmt, outFmt: outFmt, converter: converter, cont: cont, analyzer: analyzer)
        do { try await analyzer.start(inputSequence: stream) } catch { session.cancel(); gate.completeFailure(error.localizedDescription); return }
        if !gate.completeSuccess(session, startResults: { Task.detached(priority: .userInitiated) { do { for try await res in transcriber.results { session.emit(kind: res.isFinal ? orbynEventFinal : orbynEventPartial, text: String(res.text.characters)) }; session.emit(kind: orbynEventEof, text: "") } catch is CancellationError {} catch { session.emit(kind: orbynEventError, text: error.localizedDescription) } } }) { session.cancel() }
    }
    if sem.wait(timeout: .now() + 5.0) == .timedOut { gate.abandonOnTimeout(); writeErr(errBuf, errLen, "Timed out starting macOS SpeechAnalyzer."); return nil }
    let (session, err) = gate.take(); guard let session else { writeErr(errBuf, errLen, err ?? "Failed to start macOS SpeechAnalyzer."); return nil }
    writeErr(errBuf, errLen, ""); return Unmanaged.passRetained(session).toOpaque()
}
@_cdecl("orbyn_macos_speech_analyzer_push_pcm") public func orbyn_macos_speech_analyzer_push_pcm(_ h: UnsafeMutableRawPointer?, _ s: UnsafePointer<Float>?, _ n: Int) -> Bool { guard #available(macOS 26.0, *), let h, let s else { return false }; return Unmanaged<SpeechAnalyzerSession>.fromOpaque(h).takeUnretainedValue().pushPcm(samples: s, count: n) }
@_cdecl("orbyn_macos_speech_analyzer_finish") public func orbyn_macos_speech_analyzer_finish(_ h: UnsafeMutableRawPointer?) { guard #available(macOS 26.0, *), let h else { return }; Unmanaged<SpeechAnalyzerSession>.fromOpaque(h).takeUnretainedValue().finish() }
@_cdecl("orbyn_macos_speech_analyzer_cancel") public func orbyn_macos_speech_analyzer_cancel(_ h: UnsafeMutableRawPointer?) { guard #available(macOS 26.0, *), let h else { return }; Unmanaged<SpeechAnalyzerSession>.fromOpaque(h).takeUnretainedValue().cancel() }
@_cdecl("orbyn_macos_speech_analyzer_destroy") public func orbyn_macos_speech_analyzer_destroy(_ h: UnsafeMutableRawPointer?) { guard #available(macOS 26.0, *), let h else { return }; Unmanaged<SpeechAnalyzerSession>.fromOpaque(h).takeRetainedValue().cancel() }
