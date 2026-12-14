import Foundation

/// Errors thrown by `OrbynClient` and `OrbynFFIBridge`. Never includes secret tokens or person keys.
public enum OrbynClientError: Error, Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    case insecureEndpoint(String)
    case invalidArgument(String)
    case invalidURL(String)
    case invalidResponse
    case httpError(statusCode: Int, message: String)
    case decodingFailed(String)
    case sseFailed(String)

    public var description: String {
        switch self {
        case .insecureEndpoint(let reason):
            return "Insecure endpoint rejected: \(reason)"
        case .invalidArgument(let detail):
            return "Invalid argument: \(detail)"
        case .invalidURL(let detail):
            return "Invalid request URL: \(detail)"
        case .invalidResponse:
            return "Expected an HTTP response from the Orbyn daemon."
        case .httpError(let statusCode, let message):
            return "HTTP \(statusCode): \(message)"
        case .decodingFailed(let detail):
            return "Failed to decode Orbyn payload: \(detail)"
        case .sseFailed(let detail):
            return "Event stream error: \(detail)"
        }
    }

    public var debugDescription: String { description }
}

/// Pluggable bridge contract matching `orbyn-mobile-ffi` C/UniFFI exports.
public protocol OrbynFFIBridge: Sendable {
    func validateEndpointURL(_ url: URL) throws -> URL
    func encodePathSegment(_ segment: String) throws -> String
    func validateHeaderSecret(_ value: String, name: String, allowEmpty: Bool) throws -> String
    func decodeApprovals(_ data: Data) throws -> [ApprovalItem]
    func decodeApproval(_ data: Data) throws -> ApprovalItem
    func decodeThreads(_ data: Data) throws -> [ThreadSummary]
    func decodeTeamStrip(_ data: Data) throws -> TeamCollabStripModel
    func decodeSessionPlan(_ data: Data) throws -> SessionPlanState
    func decodeDiffFiles(_ data: Data) throws -> [FileDiff]
    func decodePostDecision(_ data: Data) throws -> ThreadPostDecision
    func decodeQueuedMessage(_ data: Data) throws -> QueuedMessage
}

/// Pure Swift fallback implementation of `OrbynFFIBridge` matching Orbyn wire contracts.
public struct PureSwiftOrbynFFIBridge: OrbynFFIBridge, Sendable {
    private static let unreservedSegmentChars = CharacterSet(
        charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~"
    )
    private static let loopbackHosts: Set<String> = ["localhost", "127.0.0.1", "::1"]

    private let decoder: JSONDecoder

    public init() {
        self.decoder = JSONDecoder()
    }

    public func validateEndpointURL(_ url: URL) throws -> URL {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let scheme = components.scheme?.lowercased(),
              let rawHost = components.host?.lowercased(),
              !rawHost.isEmpty else {
            throw OrbynClientError.insecureEndpoint("URL must include a scheme and host.")
        }

        if components.user != nil || components.password != nil {
            throw OrbynClientError.insecureEndpoint("Endpoint URL must not embed credentials.")
        }
        if components.query != nil || components.fragment != nil {
            throw OrbynClientError.insecureEndpoint("Endpoint URL must not include a query or fragment.")
        }

        let normalizedHost = rawHost.trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        switch scheme {
        case "https":
            return url
        case "http":
            guard Self.loopbackHosts.contains(normalizedHost) else {
                throw OrbynClientError.insecureEndpoint(
                    "Cleartext HTTP is only permitted for loopback hosts (localhost, 127.0.0.1, ::1)."
                )
            }
            return url
        default:
            throw OrbynClientError.insecureEndpoint("Unsupported URL scheme '\(scheme)'.")
        }
    }

    public func encodePathSegment(_ segment: String) throws -> String {
        if segment.isEmpty || segment == "." || segment == ".." {
            throw OrbynClientError.invalidArgument("Path segment must not be empty or dot traversal.")
        }
        if segment.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            throw OrbynClientError.invalidArgument("Path segment must not be whitespace-only.")
        }
        if containsControlCharacter(segment) {
            throw OrbynClientError.invalidArgument("Path segment must not contain control characters.")
        }
        guard let encoded = segment.addingPercentEncoding(withAllowedCharacters: Self.unreservedSegmentChars) else {
            throw OrbynClientError.invalidArgument("Path segment could not be percent-encoded.")
        }
        return encoded
    }

    public func validateHeaderSecret(_ value: String, name: String, allowEmpty: Bool = false) throws -> String {
        if !allowEmpty && value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            throw OrbynClientError.invalidArgument("\(name) must not be empty.")
        }
        if containsControlCharacter(value) {
            throw OrbynClientError.invalidArgument("\(name) contains invalid control characters.")
        }
        return value
    }

    private func containsControlCharacter(_ value: String) -> Bool {
        value.unicodeScalars.contains { scalar in
            scalar.value < 0x20 || scalar.value == 0x7F
        }
    }

    public func decodeApprovals(_ data: Data) throws -> [ApprovalItem] {
        try decode([ApprovalItem].self, from: data)
    }

    public func decodeApproval(_ data: Data) throws -> ApprovalItem {
        try decode(ApprovalItem.self, from: data)
    }

    public func decodeThreads(_ data: Data) throws -> [ThreadSummary] {
        try decode([ThreadSummary].self, from: data)
    }

    public func decodeTeamStrip(_ data: Data) throws -> TeamCollabStripModel {
        try decode(TeamCollabStripModel.self, from: data)
    }

    public func decodeSessionPlan(_ data: Data) throws -> SessionPlanState {
        try decode(SessionPlanState.self, from: data)
    }

    public func decodeDiffFiles(_ data: Data) throws -> [FileDiff] {
        try decode([FileDiff].self, from: data)
    }

    public func decodePostDecision(_ data: Data) throws -> ThreadPostDecision {
        try decode(ThreadPostDecision.self, from: data)
    }

    public func decodeQueuedMessage(_ data: Data) throws -> QueuedMessage {
        try decode(QueuedMessage.self, from: data)
    }

    private func decode<T: Decodable>(_ type: T.Type, from data: Data) throws -> T {
        do {
            return try decoder.decode(type, from: data)
        } catch {
            throw OrbynClientError.decodingFailed(error.localizedDescription)
        }
    }
}
