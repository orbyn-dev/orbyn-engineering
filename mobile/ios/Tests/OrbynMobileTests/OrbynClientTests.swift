import Foundation
import XCTest
@testable import OrbynMobile

private actor MockHTTPTransport: OrbynHTTPTransport {
    struct RecordedRequest: Sendable {
        let method: String
        let url: URL
        let headers: [String: String]
        let body: Data?
    }

    enum ResponseKind: Sendable {
        case data(statusCode: Int, body: Data)
        case stream(statusCode: Int, chunks: [Data])
    }

    private var recorded: [RecordedRequest] = []
    private var queued: [ResponseKind] = []

    func enqueue(_ response: ResponseKind) {
        queued.append(response)
    }

    func allRequests() -> [RecordedRequest] {
        recorded
    }

    func data(for request: URLRequest) async throws -> (Data, HTTPURLResponse) {
        recorded.append(
            RecordedRequest(
                method: request.httpMethod ?? "GET",
                url: request.url!,
                headers: request.allHTTPHeaderFields ?? [:],
                body: request.httpBody
            )
        )
        let next = queued.isEmpty ? ResponseKind.data(statusCode: 200, body: Data("[]".utf8)) : queued.removeFirst()
        switch next {
        case .data(let statusCode, let body):
            let response = HTTPURLResponse(url: request.url!, statusCode: statusCode, httpVersion: nil, headerFields: nil)!
            return (body, response)
        case .stream(let statusCode, _):
            let response = HTTPURLResponse(url: request.url!, statusCode: statusCode, httpVersion: nil, headerFields: nil)!
            return (Data(), response)
        }
    }

    func bytes(for request: URLRequest) async throws -> (AsyncThrowingStream<Data, Error>, HTTPURLResponse) {
        recorded.append(
            RecordedRequest(
                method: request.httpMethod ?? "GET",
                url: request.url!,
                headers: request.allHTTPHeaderFields ?? [:],
                body: request.httpBody
            )
        )
        let next = queued.isEmpty ? ResponseKind.stream(statusCode: 200, chunks: []) : queued.removeFirst()
        switch next {
        case .stream(let statusCode, let chunks):
            let response = HTTPURLResponse(url: request.url!, statusCode: statusCode, httpVersion: nil, headerFields: nil)!
            let stream = AsyncThrowingStream<Data, Error> { continuation in
                for chunk in chunks {
                    continuation.yield(chunk)
                }
                continuation.finish()
            }
            return (stream, response)
        case .data(let statusCode, let body):
            let response = HTTPURLResponse(url: request.url!, statusCode: statusCode, httpVersion: nil, headerFields: nil)!
            let stream = AsyncThrowingStream<Data, Error> { continuation in
                continuation.yield(body)
                continuation.finish()
            }
            return (stream, response)
        }
    }
}

final class OrbynClientTests: XCTestCase {
    func testEndpointValidationAndSecretRedaction() throws {
        // Reject non-loopback HTTP and invalid query/fragment/userinfo URLs
        let rejectedURLs = [
            "http://example.com:8443",
            "https://user:pass@orbyn.example.com",
            "https://user@orbyn.example.com",
            "https://orbyn.example.com?token=leak",
            "https://orbyn.example.com#frag",
        ]
        for raw in rejectedURLs {
            let cfg = OrbynClientConfiguration(
                baseURL: URL(string: raw)!,
                bearerToken: "tok_secret_123",
                personKey: "pk_secret_456"
            )
            XCTAssertThrowsError(try OrbynClient(configuration: cfg), "Expected rejection for \(raw)") { error in
                XCTAssertTrue("\(error)".contains("Insecure endpoint"))
            }
            XCTAssertFalse(cfg.description.contains("tok_secret_123"))
            XCTAssertFalse(cfg.description.contains("pk_secret_456"))
        }

        // Accept HTTPS and all loopback HTTP hosts
        for valid in [
            "https://orbyn.example.com",
            "http://localhost:7070",
            "http://127.0.0.1:7070",
            "http://[::1]:7070",
        ] {
            let cfg = OrbynClientConfiguration(baseURL: URL(string: valid)!, bearerToken: "tok_abc")
            let client = try OrbynClient(configuration: cfg)
            XCTAssertFalse(client.description.contains("tok_abc"))
        }
    }

    func testTokenControlCharAndPathTraversalRejection() async throws {
        // Reject empty or control-character bearer tokens & person keys
        for badToken in ["", "   ", "tok\r\nX-Evil: 1", "tok\n", "tok\0"] {
            let cfg = OrbynClientConfiguration(
                baseURL: URL(string: "https://orbyn.example.com")!,
                bearerToken: badToken
            )
            XCTAssertThrowsError(try OrbynClient(configuration: cfg))
        }
        for badPerson in ["", "pk\r\n", "pk\0"] {
            let cfg = OrbynClientConfiguration(
                baseURL: URL(string: "https://orbyn.example.com")!,
                bearerToken: "valid_tok",
                personKey: badPerson
            )
            XCTAssertThrowsError(try OrbynClient(configuration: cfg))
        }

        // Reject ".", "..", empty, whitespace-only, and control-char path segments
        let transport = MockHTTPTransport()
        let client = try OrbynClient(
            configuration: OrbynClientConfiguration(
                baseURL: URL(string: "http://127.0.0.1:7777")!,
                bearerToken: "valid_tok"
            ),
            transport: transport
        )
        for badSegment in ["", " ", ".", "..", "t\n1", "t\0"] {
            do {
                _ = try await client.getTeamStrip(threadId: badSegment)
                XCTFail("Expected rejection for segment '\(badSegment)'")
            } catch let error as OrbynClientError {
                guard case .invalidArgument = error else {
                    return XCTFail("Expected invalidArgument, got \(error)")
                }
            }
        }
    }

    func testPercentEncodingAndPersonKeyHeaderRouting() async throws {
        let transport = MockHTTPTransport()
        let config = OrbynClientConfiguration(
            baseURL: URL(string: "http://127.0.0.1:7777")!,
            bearerToken: "bearer_tok",
            personKey: "person_secret"
        )
        let client = try OrbynClient(configuration: config, transport: transport)

        // 1. GET pending approvals -> no x-orbyn-person
        await transport.enqueue(.data(statusCode: 200, body: Data("[]".utf8)))
        _ = try await client.listPendingApprovals()

        // 2. GET team strip with slash in thread ID -> percent-encoded t%2F1, no x-orbyn-person
        let stripJSON = #"{"thread_id":"t/1","state":"dispatched","bots":[]}"#
        await transport.enqueue(.data(statusCode: 200, body: Data(stripJSON.utf8)))
        _ = try await client.getTeamStrip(threadId: "t/1")

        // 3. POST decideApproval -> sends x-orbyn-person
        let approvalJSON = """
        {"id":"a/1","thread_id":"t/1","run_id":"r1","kind":"command","summary":"ls","state":"allowed","created_at":"2026-12-14T12:00:00Z"}
        """
        await transport.enqueue(.data(statusCode: 200, body: Data(approvalJSON.utf8)))
        _ = try await client.decideApproval(id: "a/1", allow: true, remember: false)

        // 4. POST sendCrewFollowup -> sends x-orbyn-person
        let postJSON = #"{"thread_id":"t/1","state":"routing","llm_routing_calls":0,"delegated_bots":[]}"#
        await transport.enqueue(.data(statusCode: 200, body: Data(postJSON.utf8)))
        _ = try await client.sendCrewFollowup(threadId: "t/1", projectId: "proj_1", text: "status?")

        // 5. POST /api/threads/{id}/queue (enqueueFollowup) -> local route, MUST OMIT x-orbyn-person
        let queueJSON = #"{"id":"q1","thread_id":"t/1","prompt":"next step","held":false,"created_at":"2026-12-14T12:00:00Z"}"#
        await transport.enqueue(.data(statusCode: 201, body: Data(queueJSON.utf8)))
        _ = try await client.enqueueFollowup(threadId: "t/1", prompt: "next step")

        let requests = await transport.allRequests()
        XCTAssertEqual(requests.count, 5)

        for req in requests {
            XCTAssertEqual(req.headers["Authorization"], "Bearer bearer_tok")
        }

        // GETs must NOT send x-orbyn-person
        XCTAssertNil(requests[0].headers[OrbynClient.personHeader])
        XCTAssertNil(requests[1].headers[OrbynClient.personHeader])
        XCTAssertTrue(requests[1].url.absoluteString.contains("/api/crew/threads/t%2F1/bots"))

        // Person-class writes MUST send x-orbyn-person
        XCTAssertEqual(requests[2].headers[OrbynClient.personHeader], "person_secret")
        XCTAssertTrue(requests[2].url.absoluteString.contains("/api/approvals/a%2F1/decide"))
        XCTAssertEqual(requests[3].headers[OrbynClient.personHeader], "person_secret")
        XCTAssertTrue(requests[3].url.absoluteString.contains("/api/crew/threads/t%2F1/channel/post"))

        // Local-class POST /api/threads/{id}/queue must NOT send x-orbyn-person
        XCTAssertNil(requests[4].headers[OrbynClient.personHeader])
        XCTAssertTrue(requests[4].url.absoluteString.contains("/api/threads/t%2F1/queue"))
    }

    func testChunkedSseParsingOnShellEventsAndHttpErrors() async throws {
        let transport = MockHTTPTransport()
        let config = OrbynClientConfiguration(
            baseURL: URL(string: "https://orbyn.local")!,
            bearerToken: "tok",
            personKey: "pk"
        )
        let client = try OrbynClient(configuration: config, transport: transport)

        let chunk1 = Data(": keepalive\r\nid: 1\r\nevent: update\r\ndata: {\"ok\":".utf8)
        let chunk2 = Data("true}\r\ndata: line2\r\n\r\n".utf8)
        let chunk3 = Data("data: final\n\n".utf8)
        await transport.enqueue(.stream(statusCode: 200, chunks: [chunk1, chunk2, chunk3]))

        var received: [MobileEvent] = []
        for try await event in await client.streamEvents(lastEventId: "0") {
            received.append(event)
        }

        XCTAssertEqual(received.count, 2)
        XCTAssertEqual(received[0].eventId, "1")
        XCTAssertEqual(received[0].event, "update")
        XCTAssertEqual(received[0].rawData, "{\"ok\":true}\nline2")
        XCTAssertEqual(received[1].event, "message")
        XCTAssertEqual(received[1].rawData, "final")

        let requests = await transport.allRequests()
        XCTAssertNil(requests[0].headers[OrbynClient.personHeader])
        XCTAssertEqual(requests[0].headers["Last-Event-ID"], "0")
        XCTAssertEqual(requests[0].url.path, "/api/shell/events")

        // HTTP error propagation
        await transport.enqueue(.data(statusCode: 403, body: Data("desktop_required".utf8)))
        do {
            _ = try await client.listThreads()
            XCTFail("Expected HTTP 403 error")
        } catch let error as OrbynClientError {
            XCTAssertEqual(error, .httpError(statusCode: 403, message: "desktop_required"))
        }
    }

    func testSseFrameCapEnforced() {
        var parser = SseLineParser(maxFrameBytes: 32)
        let oversized = Data(repeating: 0x61, count: 33)
        XCTAssertThrowsError(try parser.feed(oversized)) { error in
            XCTAssertEqual(error as? SseParseError, .frameTooLarge(maxBytes: 32))
        }
    }
}
