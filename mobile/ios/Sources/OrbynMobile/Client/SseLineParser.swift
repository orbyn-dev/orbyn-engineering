import Foundation

/// Parsed Server-Sent Event frame emitted by `SseLineParser`.
public struct SseEvent: Sendable, Equatable {
    public let id: String?
    public let event: String
    public let data: String

    public init(id: String?, event: String, data: String) {
        self.id = id
        self.event = event
        self.data = data
    }
}

public enum SseParseError: Error, Sendable, Equatable, CustomStringConvertible {
    case frameTooLarge(maxBytes: Int)
    case invalidUTF8

    public var description: String {
        switch self {
        case .frameTooLarge(let maxBytes):
            return "SSE frame exceeded maximum size of \(maxBytes) bytes."
        case .invalidUTF8:
            return "SSE stream contained invalid UTF-8 bytes."
        }
    }
}

/// Bounded incremental SSE parser supporting CRLF/LF/CR, comments, and multi-line `data:` frames.
public struct SseLineParser: Sendable {
    public static let defaultMaxFrameBytes = 1_048_576 // 1 MiB

    public let maxFrameBytes: Int

    private var buffer = Data()
    private var currentEvent: String?
    private var currentId: String?
    private var dataLines: [String] = []
    private var frameBytes = 0
    private var pendingCR = false

    public init(maxFrameBytes: Int = SseLineParser.defaultMaxFrameBytes) {
        self.maxFrameBytes = max(1, maxFrameBytes)
    }

    /// Feeds a raw byte chunk and returns any complete SSE events decoded from it.
    public mutating func feed(_ chunk: Data) throws -> [SseEvent] {
        var events: [SseEvent] = []
        for byte in chunk {
            if pendingCR {
                pendingCR = false
                if byte == 0x0A { // LF following CR
                    continue
                }
            }

            if byte == 0x0D || byte == 0x0A { // CR or LF
                if byte == 0x0D {
                    pendingCR = true
                }
                if let event = try consumeBufferedLine() {
                    events.append(event)
                }
            } else {
                frameBytes += 1
                if frameBytes > maxFrameBytes {
                    resetAll()
                    throw SseParseError.frameTooLarge(maxBytes: maxFrameBytes)
                }
                buffer.append(byte)
            }
        }
        return events
    }

    /// Feeds a UTF-8 string chunk and returns any complete SSE events decoded from it.
    public mutating func feed(_ string: String) throws -> [SseEvent] {
        try feed(Data(string.utf8))
    }

    /// Flushes any trailing buffered frame at end-of-stream.
    public mutating func flush() throws -> [SseEvent] {
        var events: [SseEvent] = []
        if !buffer.isEmpty {
            if let event = try consumeBufferedLine() {
                events.append(event)
            }
        }
        if let dispatched = dispatchFrame() {
            events.append(dispatched)
        }
        pendingCR = false
        return events
    }

    private mutating func consumeBufferedLine() throws -> SseEvent? {
        let lineData = buffer
        buffer.removeAll(keepingCapacity: true)

        if lineData.isEmpty {
            return dispatchFrame()
        }

        guard let line = String(data: lineData, encoding: .utf8) else {
            resetAll()
            throw SseParseError.invalidUTF8
        }

        // SSE comment line starts with ':'
        if line.hasPrefix(":") {
            return nil
        }

        let field: String
        let value: String
        if let colonIdx = line.firstIndex(of: ":") {
            field = String(line[..<colonIdx])
            let afterColon = line.index(after: colonIdx)
            var rawValue = String(line[afterColon...])
            if rawValue.hasPrefix(" ") {
                rawValue.removeFirst()
            }
            value = rawValue
        } else {
            field = line
            value = ""
        }

        switch field {
        case "event":
            currentEvent = value
        case "data":
            dataLines.append(value)
        case "id":
            if !value.contains("\0") {
                currentId = value
            }
        case "retry":
            break
        default:
            break
        }
        return nil
    }

    private mutating func dispatchFrame() -> SseEvent? {
        defer {
            currentEvent = nil
            dataLines.removeAll(keepingCapacity: true)
            frameBytes = buffer.count
        }
        guard !dataLines.isEmpty || currentEvent != nil else {
            return nil
        }
        let eventName = (currentEvent?.isEmpty == false ? currentEvent : nil) ?? "message"
        let joinedData = dataLines.joined(separator: "\n")
        return SseEvent(id: currentId, event: eventName, data: joinedData)
    }

    private mutating func resetAll() {
        buffer.removeAll(keepingCapacity: false)
        currentEvent = nil
        dataLines.removeAll(keepingCapacity: false)
        frameBytes = 0
        pendingCR = false
    }
}
