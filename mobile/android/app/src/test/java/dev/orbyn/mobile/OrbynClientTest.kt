package dev.orbyn.mobile

import dev.orbyn.mobile.client.OrbynClient
import dev.orbyn.mobile.client.OrbynClientConfig
import dev.orbyn.mobile.client.OrbynHttpRequest
import dev.orbyn.mobile.client.OrbynHttpResponse
import dev.orbyn.mobile.client.OrbynHttpTransport
import dev.orbyn.mobile.client.PERSON_HEADER
import dev.orbyn.mobile.client.SseFrameTooLargeException
import dev.orbyn.mobile.client.SseLineParser
import dev.orbyn.mobile.model.MobileEvent
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

private class RecordingTransport(
    private val responseProvider: suspend (OrbynHttpRequest) -> OrbynHttpResponse = {
        OrbynHttpResponse(200, "[]")
    },
    private val sseChunks: List<String> = emptyList()
) : OrbynHttpTransport {
    val requests = mutableListOf<OrbynHttpRequest>()

    override suspend fun execute(request: OrbynHttpRequest): OrbynHttpResponse {
        requests.add(request)
        return responseProvider(request)
    }

    override fun streamSse(request: OrbynHttpRequest): Flow<String> {
        requests.add(request)
        return flow {
            for (chunk in sseChunks) {
                emit(chunk)
            }
        }
    }
}

class OrbynClientTest {

    @Test
    fun configRedactsSecretsAndRejectsBlankOrControlChars() {
        val cfg = OrbynClientConfig(
            baseUrl = "https://orbyn.example.com",
            bearerToken = "super-secret-token",
            personKey = "person-secret-key"
        )
        val rendered = cfg.toString()
        assertFalse(rendered.contains("super-secret-token"))
        assertFalse(rendered.contains("person-secret-key"))
        assertTrue(rendered.contains("bearerToken=<redacted>"))
        assertTrue(rendered.contains("personKey=<redacted>"))

        assertThrows(IllegalArgumentException::class.java) {
            OrbynClientConfig("https://orbyn.example.com", bearerToken = "   ")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClientConfig("https://orbyn.example.com", bearerToken = "tok\r\n")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClientConfig("https://orbyn.example.com", bearerToken = "tok\u0000")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClientConfig("https://orbyn.example.com", bearerToken = "tok", personKey = "pk\n")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClientConfig("https://orbyn.example.com", bearerToken = "tok", personKey = "   ")
        }
    }

    @Test
    fun endpointValidationRejectsRemoteHttpUserInfoQueryFragmentAndControlChars() {
        OrbynClient.validateEndpointUrl("https://orbyn.example.com:8443")
        OrbynClient.validateEndpointUrl("http://localhost:7878")
        OrbynClient.validateEndpointUrl("http://127.0.0.1:7878")
        OrbynClient.validateEndpointUrl("http://[::1]:7878")

        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.validateEndpointUrl("http://192.168.1.42:7878")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.validateEndpointUrl("http://example.com")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.validateEndpointUrl("ftp://localhost:7878")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.validateEndpointUrl("https://user:pass@orbyn.example.com")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.validateEndpointUrl("https://orbyn.example.com?token=abc")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.validateEndpointUrl("https://orbyn.example.com#frag")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.validateEndpointUrl("https://orbyn.example.com\n")
        }
    }

    @Test
    fun pathSegmentsPercentEncodeAndRejectTraversalOrControlChars() = runTest {
        val transport = RecordingTransport(
            responseProvider = { OrbynHttpResponse(200, "[]") }
        )
        val client = OrbynClient(
            config = OrbynClientConfig(
                baseUrl = "http://127.0.0.1:7878/",
                bearerToken = "tok-1",
                personKey = "pk-secret"
            ),
            transport = transport
        )

        client.getThreadMessages("t/1")
        assertEquals(
            "http://127.0.0.1:7878/api/threads/t%2F1/messages?limit=200",
            transport.requests.single().url
        )
        assertEquals("t%2F1%20%232", OrbynClient.percentEncodePathSegment("t/1 #2"))

        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.percentEncodePathSegment("")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.percentEncodePathSegment(".")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.percentEncodePathSegment("..")
        }
        assertThrows(IllegalArgumentException::class.java) {
            OrbynClient.percentEncodePathSegment("bad\r\n")
        }
    }

    @Test
    fun personHeaderSentOnlyOnPersonWriteRoutesAndOmittedOnQueueAndGets() = runTest {
        val approvalJson = """
            {"id":"ap/1","thread_id":"t/1","run_id":"r1","kind":"command","summary":"Run","state":"pending","created_at":"2026-12-14T13:00:00Z"}
        """.trimIndent()
        val transport = RecordingTransport(
            responseProvider = { req ->
                when {
                    req.url.endsWith("/decide") -> OrbynHttpResponse(200, approvalJson)
                    req.url.endsWith("/session-plan") -> OrbynHttpResponse(200, """{"revision":1,"plan":null}""")
                    req.url.endsWith("/bots") -> OrbynHttpResponse(200, """{"thread_id":"t/1","state":"idle","bots":[]}""")
                    else -> OrbynHttpResponse(200, "[]")
                }
            }
        )
        val client = OrbynClient(
            config = OrbynClientConfig(
                baseUrl = "https://orbyn.local",
                bearerToken = "bearer-xyz",
                personKey = "person-secret"
            ),
            transport = transport
        )

        client.listApprovals()
        client.listThreads()
        client.getThreadMessages("t/1")
        client.getSessionPlan("t/1")
        client.getThreadDiff("t/1")
        client.getThreadBots("t/1")

        val getRequests = transport.requests.toList()
        assertEquals(6, getRequests.size)
        getRequests.forEach { req ->
            assertEquals("Bearer bearer-xyz", req.headers["Authorization"])
            assertFalse("GET ${req.url} must not carry $PERSON_HEADER", PERSON_HEADER in req.headers)
        }

        transport.requests.clear()
        client.decideApproval("ap/1", allow = true, remember = false)
        client.sendCrewFollowup("t/1", "proj-1", "Check diff", targetBotId = "reviewer")
        client.enqueueFollowup("t/1", "Follow up")

        val writeRequests = transport.requests.toList()
        assertEquals(3, writeRequests.size)
        assertEquals("person-secret", writeRequests[0].headers[PERSON_HEADER])
        assertEquals("person-secret", writeRequests[1].headers[PERSON_HEADER])
        assertFalse(
            "POST /api/threads/{id}/queue is a local route and must omit $PERSON_HEADER",
            PERSON_HEADER in writeRequests[2].headers
        )
        writeRequests.forEach { req ->
            assertEquals("Bearer bearer-xyz", req.headers["Authorization"])
        }
        assertTrue(writeRequests[0].url.endsWith("/api/approvals/ap%2F1/decide"))
        assertTrue(writeRequests[1].url.endsWith("/api/crew/threads/t%2F1/channel/post"))
        assertTrue(writeRequests[2].url.endsWith("/api/threads/t%2F1/queue"))
    }

    @Test
    fun sseParserHandlesChunkedCrlfCommentsAndMultilineData() {
        val parser = SseLineParser()
        val first = parser.feed(": keepalive\r\nevent: update\r")
        assertTrue(first.isEmpty())

        val second = parser.feed("\nid: 42\r\ndata: {\"line\":1}\r\ndata: second\r\n")
        assertTrue(second.isEmpty())

        val third = parser.feed("\r\n")
        assertEquals(1, third.size)
        assertEquals("update", third[0].event)
        assertEquals("42", third[0].id)
        assertEquals("{\"line\":1}\nsecond", third[0].data)
    }

    @Test
    fun sseParserEnforcesBoundedFrameCap() {
        val parser = SseLineParser(maxFrameBytes = 64)
        assertThrows(SseFrameTooLargeException::class.java) {
            parser.feed("data: " + "x".repeat(70) + "\n\n")
        }
    }

    @Test
    fun clientStreamsShellAndChannelEventsAndPropagatesCancellationException() = runTest {
        val shellSse = "event: ping\r\nid: 7\r\ndata: {\"ok\":true}\r\n\r\n"
        val shellTransport = RecordingTransport(sseChunks = listOf(shellSse))
        val shellClient = OrbynClient(
            config = OrbynClientConfig(
                baseUrl = "http://localhost:7878",
                bearerToken = "tok-shell",
                personKey = "secret"
            ),
            transport = shellTransport
        )
        val shellEvents = shellClient.streamEvents().toList()
        assertEquals(1, shellEvents.size)
        val frame = shellEvents.single() as MobileEvent.ThreadEventFrame
        assertEquals("ping", frame.event)
        assertEquals("7", frame.id)
        assertEquals("{\"ok\":true}", frame.data)
        assertEquals("http://localhost:7878/api/shell/events", shellTransport.requests.single().url)
        assertNull(shellTransport.requests.single().headers[PERSON_HEADER])

        val ssePayload = "event: snapshot\r\ndata: {\"thread_id\":\"th-1\",\"state\":\"dispatched\",\"bots\":[],\"timestamp\":\"2026-12-14T13:00:00Z\"}\r\n\r\n"
        val streamTransport = RecordingTransport(
            sseChunks = listOf(ssePayload.substring(0, 25), ssePayload.substring(25))
        )
        val client = OrbynClient(
            config = OrbynClientConfig(
                baseUrl = "http://localhost:7878",
                bearerToken = "tok-stream",
                personKey = "secret"
            ),
            transport = streamTransport
        )

        val events = client.streamChannelEvents("th-1").toList()
        assertEquals(1, events.size)
        val update = events.single() as MobileEvent.ChannelUpdate
        assertEquals("snapshot", update.event)
        assertEquals("th-1", update.payload.threadId)
        assertNull(streamTransport.requests.single().headers[PERSON_HEADER])

        val cancellingTransport = RecordingTransport(
            responseProvider = { throw CancellationException("cancelled by caller") }
        )
        val cancellingClient = OrbynClient(
            config = OrbynClientConfig(baseUrl = "https://orbyn.example.com", bearerToken = "tok-cancel"),
            transport = cancellingTransport
        )
        val caught = try {
            cancellingClient.listApprovals()
            null
        } catch (ce: CancellationException) {
            ce
        }
        assertEquals("cancelled by caller", caught?.message)
    }
}
