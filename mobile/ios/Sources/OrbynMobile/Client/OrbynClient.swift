import Foundation

/// Connection configuration for `OrbynClient`. Secret fields are redacted in descriptions.
public struct OrbynClientConfiguration: Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public let baseURL: URL
    public let bearerToken: String
    public let personKey: String?

    public init(baseURL: URL, bearerToken: String, personKey: String? = nil) {
        self.baseURL = baseURL
        self.bearerToken = bearerToken
        self.personKey = personKey
    }

    public var description: String {
        "OrbynClientConfiguration(baseURL: \(baseURL.absoluteString), bearerToken: <redacted>, personKey: \(personKey == nil ? "nil" : "<redacted>"))"
    }

    public var debugDescription: String { description }
}

/// Transport abstraction allowing deterministic unit testing without live sockets.
public protocol OrbynHTTPTransport: Sendable {
    func data(for request: URLRequest) async throws -> (Data, HTTPURLResponse)
    func bytes(for request: URLRequest) async throws -> (AsyncThrowingStream<Data, Error>, HTTPURLResponse)
}

private final class NoRedirectDelegate: NSObject, URLSessionTaskDelegate, Sendable {
    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        completionHandler(nil)
    }
}

/// Default `URLSession`-backed `OrbynHTTPTransport` that blocks HTTP redirects.
public final class URLSessionHTTPTransport: OrbynHTTPTransport, Sendable {
    private let session: URLSession
    private let redirectDelegate: NoRedirectDelegate

    public init(configuration: URLSessionConfiguration = .ephemeral) {
        let delegate = NoRedirectDelegate()
        self.redirectDelegate = delegate
        self.session = URLSession(configuration: configuration, delegate: delegate, delegateQueue: nil)
    }

    public func data(for request: URLRequest) async throws -> (Data, HTTPURLResponse) {
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else {
            throw OrbynClientError.invalidResponse
        }
        return (data, http)
    }

    public func bytes(for request: URLRequest) async throws -> (AsyncThrowingStream<Data, Error>, HTTPURLResponse) {
        let (asyncBytes, response) = try await session.bytes(for: request)
        guard let http = response as? HTTPURLResponse else {
            throw OrbynClientError.invalidResponse
        }
        let stream = AsyncThrowingStream<Data, Error> { continuation in
            let task = Task {
                do {
                    var chunk = Data()
                    chunk.reserveCapacity(4096)
                    for try await byte in asyncBytes {
                        chunk.append(byte)
                        if chunk.count >= 4096 || byte == 0x0A {
                            continuation.yield(chunk)
                            chunk.removeAll(keepingCapacity: true)
                        }
                    }
                    if !chunk.isEmpty {
                        continuation.yield(chunk)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in
                task.cancel()
            }
        }
        return (stream, http)
    }
}

/// Concurrency-safe Orbyn companion API client.
public actor OrbynClient: CustomStringConvertible, CustomDebugStringConvertible {
    public static let personHeader = "x-orbyn-person"

    private let validatedBaseURL: URL
    private let bearerToken: String
    private let personKey: String?
    private let transport: any OrbynHTTPTransport
    private let bridge: any OrbynFFIBridge
    private let encoder: JSONEncoder

    public init(
        configuration: OrbynClientConfiguration,
        transport: any OrbynHTTPTransport = URLSessionHTTPTransport(),
        bridge: any OrbynFFIBridge = PureSwiftOrbynFFIBridge()
    ) throws {
        self.validatedBaseURL = try bridge.validateEndpointURL(configuration.baseURL)
        self.bearerToken = try bridge.validateHeaderSecret(
            configuration.bearerToken,
            name: "bearerToken",
            allowEmpty: false
        )
        if let rawPersonKey = configuration.personKey {
            self.personKey = try bridge.validateHeaderSecret(
                rawPersonKey,
                name: "personKey",
                allowEmpty: false
            )
        } else {
            self.personKey = nil
        }
        self.transport = transport
        self.bridge = bridge
        self.encoder = JSONEncoder()
    }

    public nonisolated var description: String {
        "OrbynClient(baseURL: \(validatedBaseURL.absoluteString), bearerToken: <redacted>)"
    }

    public nonisolated var debugDescription: String { description }

    public func listPendingApprovals() async throws -> [ApprovalItem] {
        let request = try buildRequest(
            method: "GET",
            pathSegments: ["api", "approvals"],
            queryItems: [URLQueryItem(name: "state", value: "pending")],
            includePersonKey: false
        )
        let data = try await performData(request)
        return try bridge.decodeApprovals(data)
    }

    public func decideApproval(
        id: String,
        allow: Bool,
        remember: Bool,
        feedback: String? = nil
    ) async throws -> ApprovalItem {
        let body = DecideApprovalRequest(allow: allow, remember: remember, feedback: feedback)
        let encodedBody = try encoder.encode(body)
        let request = try buildRequest(
            method: "POST",
            pathSegments: ["api", "approvals", id, "decide"],
            body: encodedBody,
            includePersonKey: true
        )
        let data = try await performData(request)
        return try bridge.decodeApproval(data)
    }

    public func listThreads(projectId: String? = nil, archived: Bool = false) async throws -> [ThreadSummary] {
        var queryItems: [URLQueryItem] = [
            URLQueryItem(name: "archived", value: archived ? "true" : "false"),
        ]
        if let projectId, !projectId.isEmpty {
            queryItems.append(URLQueryItem(name: "project_id", value: projectId))
        }
        let request = try buildRequest(
            method: "GET",
            pathSegments: ["api", "threads"],
            queryItems: queryItems,
            includePersonKey: false
        )
        let data = try await performData(request)
        return try bridge.decodeThreads(data)
    }

    public func getTeamStrip(threadId: String) async throws -> TeamCollabStripModel {
        let request = try buildRequest(
            method: "GET",
            pathSegments: ["api", "crew", "threads", threadId, "bots"],
            includePersonKey: false
        )
        let data = try await performData(request)
        return try bridge.decodeTeamStrip(data)
    }

    public func getSessionPlan(threadId: String) async throws -> SessionPlanState {
        let request = try buildRequest(
            method: "GET",
            pathSegments: ["api", "threads", threadId, "session-plan"],
            includePersonKey: false
        )
        let data = try await performData(request)
        return try bridge.decodeSessionPlan(data)
    }

    public func getDiffSummary(threadId: String, scope: String = "worktree") async throws -> DiffSummary {
        let request = try buildRequest(
            method: "GET",
            pathSegments: ["api", "threads", threadId, "diff"],
            queryItems: [URLQueryItem(name: "scope", value: scope)],
            includePersonKey: false
        )
        let data = try await performData(request)
        let files = try bridge.decodeDiffFiles(data)
        return DiffSummary(threadId: threadId, files: files)
    }

    public func sendCrewFollowup(
        threadId: String,
        projectId: String,
        text: String,
        targetBotId: String? = nil
    ) async throws -> ThreadPostDecision {
        let body = ThreadPostRequest(projectId: projectId, text: text, targetBotId: targetBotId)
        let encodedBody = try encoder.encode(body)
        let request = try buildRequest(
            method: "POST",
            pathSegments: ["api", "crew", "threads", threadId, "channel", "post"],
            body: encodedBody,
            includePersonKey: true
        )
        let data = try await performData(request)
        return try bridge.decodePostDecision(data)
    }

    public func enqueueFollowup(
        threadId: String,
        prompt: String,
        attachmentIds: [String] = []
    ) async throws -> QueuedMessage {
        let body = EnqueueMessageRequest(prompt: prompt, attachmentIds: attachmentIds)
        let encodedBody = try encoder.encode(body)
        let request = try buildRequest(
            method: "POST",
            pathSegments: ["api", "threads", threadId, "queue"],
            body: encodedBody,
            includePersonKey: false
        )
        let data = try await performData(request)
        return try bridge.decodeQueuedMessage(data)
    }

    /// Streams daemon shell events from `GET /api/shell/events`.
    public func streamEvents(
        lastEventId: String? = nil
    ) -> AsyncThrowingStream<MobileEvent, Error> {
        streamSSE(pathSegments: ["api", "shell", "events"], lastEventId: lastEventId)
    }

    /// Streams thread-scoped events from `GET /api/threads/{id}/events`.
    public func streamThreadEvents(
        threadId: String,
        lastEventId: String? = nil
    ) -> AsyncThrowingStream<MobileEvent, Error> {
        streamSSE(pathSegments: ["api", "threads", threadId, "events"], lastEventId: lastEventId)
    }

    private func streamSSE(
        pathSegments: [String],
        lastEventId: String?
    ) -> AsyncThrowingStream<MobileEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    var request = try buildRequest(
                        method: "GET",
                        pathSegments: pathSegments,
                        includePersonKey: false
                    )
                    request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
                    if let lastEventId, !lastEventId.isEmpty {
                        let safeEventId = try bridge.validateHeaderSecret(
                            lastEventId,
                            name: "lastEventId",
                            allowEmpty: false
                        )
                        request.setValue(safeEventId, forHTTPHeaderField: "Last-Event-ID")
                    }

                    let (chunks, response) = try await transport.bytes(for: request)
                    try validateStatus(response, bodyData: nil)

                    var parser = SseLineParser()
                    for try await chunk in chunks {
                        let parsed = try parser.feed(chunk)
                        for event in parsed {
                            continuation.yield(
                                MobileEvent(eventId: event.id, event: event.event, rawData: event.data)
                            )
                        }
                    }
                    let trailing = try parser.flush()
                    for event in trailing {
                        continuation.yield(
                            MobileEvent(eventId: event.id, event: event.event, rawData: event.data)
                        )
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in
                task.cancel()
            }
        }
    }

    private func buildRequest(
        method: String,
        pathSegments: [String],
        queryItems: [URLQueryItem] = [],
        body: Data? = nil,
        includePersonKey: Bool
    ) throws -> URLRequest {
        let encodedSegments = try pathSegments.map { try bridge.encodePathSegment($0) }
        guard var components = URLComponents(url: validatedBaseURL, resolvingAgainstBaseURL: false) else {
            throw OrbynClientError.invalidURL("Cannot decompose base URL.")
        }
        let basePath = components.percentEncodedPath.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        let joinedSegments = encodedSegments.joined(separator: "/")
        components.percentEncodedPath = basePath.isEmpty ? "/\(joinedSegments)" : "/\(basePath)/\(joinedSegments)"
        if !queryItems.isEmpty {
            components.queryItems = queryItems
        }
        guard let url = components.url else {
            throw OrbynClientError.invalidURL("Failed to construct URL from components.")
        }

        let safeToken = try bridge.validateHeaderSecret(bearerToken, name: "bearerToken", allowEmpty: false)
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.setValue("Bearer \(safeToken)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        if includePersonKey, let personKey {
            let safePersonKey = try bridge.validateHeaderSecret(personKey, name: "personKey", allowEmpty: false)
            request.setValue(safePersonKey, forHTTPHeaderField: Self.personHeader)
        }
        return request
    }

    private func performData(_ request: URLRequest) async throws -> Data {
        let (data, response) = try await transport.data(for: request)
        try validateStatus(response, bodyData: data)
        return data
    }

    private func validateStatus(_ response: HTTPURLResponse, bodyData: Data?) throws {
        guard (200..<300).contains(response.statusCode) else {
            let message = bodyData.flatMap { String(data: $0, encoding: .utf8) }?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            throw OrbynClientError.httpError(
                statusCode: response.statusCode,
                message: (message?.isEmpty == false ? message : nil) ?? HTTPURLResponse.localizedString(forStatusCode: response.statusCode)
            )
        }
    }
}
