package dev.orbyn.mobile.client

import dev.orbyn.mobile.model.ApprovalItem
import dev.orbyn.mobile.model.ApprovalState
import dev.orbyn.mobile.model.DecideApprovalRequest
import dev.orbyn.mobile.model.DelegatedBotSummary
import dev.orbyn.mobile.model.DiffSummary
import dev.orbyn.mobile.model.EnqueueMessageRequest
import dev.orbyn.mobile.model.FileDiff
import dev.orbyn.mobile.model.MobileEvent
import dev.orbyn.mobile.model.OrbynJson
import dev.orbyn.mobile.model.SessionPlanState
import dev.orbyn.mobile.model.ThreadChannelEvent
import dev.orbyn.mobile.model.ThreadMessage
import dev.orbyn.mobile.model.ThreadPostRequest
import dev.orbyn.mobile.model.ThreadSummary
import java.net.URI
import java.nio.charset.StandardCharsets
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString

@Serializable
private data class ThreadBotsPayload(
    @SerialName("thread_id") val threadId: String = "",
    val state: String = "idle",
    val bots: List<DelegatedBotSummary> = emptyList()
)

class OrbynClient(
    private val config: OrbynClientConfig,
    private val transport: OrbynHttpTransport = HttpUrlConnectionTransport(),
    private val ffiBridge: OrbynFfiBridge? = null
) {
    val baseUrl: String = validateEndpointUrl(config.baseUrl).toString().trimEnd('/')

    override fun toString(): String = "OrbynClient(baseUrl=$baseUrl)"

    suspend fun listApprovals(state: ApprovalState? = null): List<ApprovalItem> =
        withIoBoundary("listApprovals") {
            ffiBridge?.let { return@withIoBoundary it.listApprovals(state) }
            val query = state?.let {
                val encoded = OrbynJson.encodeToString(it).trim('"')
                "?state=${percentEncodePathSegment(encoded)}"
            }.orEmpty()
            val body = sendJson("GET", buildPath(listOf("api", "approvals")) + query, requiresPerson = false)
            OrbynJson.decodeFromString<List<ApprovalItem>>(body)
        }

    suspend fun decideApproval(
        approvalId: String,
        allow: Boolean,
        remember: Boolean = false,
        feedback: String? = null
    ): ApprovalItem = withIoBoundary("decideApproval") {
        ffiBridge?.let { return@withIoBoundary it.decideApproval(approvalId, allow, remember, feedback) }
        val path = buildPath(listOf("api", "approvals", approvalId, "decide"))
        val payload = OrbynJson.encodeToString(DecideApprovalRequest(allow, remember, feedback))
        val body = sendJson("POST", path, payload, requiresPerson = true)
        OrbynJson.decodeFromString<ApprovalItem>(body)
    }

    suspend fun listThreads(): List<ThreadSummary> = withIoBoundary("listThreads") {
        ffiBridge?.let { return@withIoBoundary it.listThreads() }
        val body = sendJson("GET", buildPath(listOf("api", "threads")), requiresPerson = false)
        OrbynJson.decodeFromString<List<ThreadSummary>>(body)
    }

    suspend fun getThreadMessages(threadId: String, limit: Int = 200): List<ThreadMessage> =
        withIoBoundary("getThreadMessages") {
            ffiBridge?.let { return@withIoBoundary it.getThreadMessages(threadId, limit) }
            val path = buildPath(listOf("api", "threads", threadId, "messages"))
            val body = sendJson("GET", "$path?limit=$limit", requiresPerson = false)
            OrbynJson.decodeFromString<List<ThreadMessage>>(body)
        }

    suspend fun getSessionPlan(threadId: String): SessionPlanState =
        withIoBoundary("getSessionPlan") {
            ffiBridge?.let { return@withIoBoundary it.getSessionPlan(threadId) }
            val path = buildPath(listOf("api", "threads", threadId, "session-plan"))
            val body = sendJson("GET", path, requiresPerson = false)
            OrbynJson.decodeFromString<SessionPlanState>(body)
        }

    suspend fun getThreadDiff(threadId: String): DiffSummary = withIoBoundary("getThreadDiff") {
        ffiBridge?.let { return@withIoBoundary it.getThreadDiff(threadId) }
        val path = buildPath(listOf("api", "threads", threadId, "diff"))
        val body = sendJson("GET", path, requiresPerson = false)
        val files = OrbynJson.decodeFromString<List<FileDiff>>(body)
        DiffSummary(files = files)
    }

    suspend fun getThreadBots(threadId: String): List<DelegatedBotSummary> =
        withIoBoundary("getThreadBots") {
            ffiBridge?.let { return@withIoBoundary it.getThreadBots(threadId) }
            val path = buildPath(listOf("api", "crew", "threads", threadId, "bots"))
            val body = sendJson("GET", path, requiresPerson = false)
            OrbynJson.decodeFromString<ThreadBotsPayload>(body).bots
        }

    suspend fun sendCrewFollowup(
        threadId: String,
        projectId: String,
        text: String,
        targetBotId: String? = null
    ): String = withIoBoundary("sendCrewFollowup") {
        ffiBridge?.let { return@withIoBoundary it.sendCrewFollowup(threadId, projectId, text, targetBotId) }
        val path = buildPath(listOf("api", "crew", "threads", threadId, "channel", "post"))
        val payload = OrbynJson.encodeToString(ThreadPostRequest(projectId, text, targetBotId))
        sendJson("POST", path, payload, requiresPerson = true)
    }

    /**
     * Enqueues a prompt onto the thread queue (`POST /api/threads/{id}/queue`).
     * This is a `local` route per `web/src/api/personKey.ts` and must never carry `x-orbyn-person`.
     */
    suspend fun enqueueFollowup(threadId: String, prompt: String): String =
        withIoBoundary("enqueueFollowup") {
            ffiBridge?.let { return@withIoBoundary it.enqueueFollowup(threadId, prompt) }
            val path = buildPath(listOf("api", "threads", threadId, "queue"))
            val payload = OrbynJson.encodeToString(EnqueueMessageRequest(prompt = prompt))
            sendJson("POST", path, payload, requiresPerson = false)
        }

    /**
     * Streams shell events from `GET /api/shell/events` (never sends `x-orbyn-person`).
     */
    fun streamEvents(): Flow<MobileEvent> {
        ffiBridge?.let { return it.streamEvents() }
        val request = buildRequest(
            method = "GET",
            path = buildPath(listOf("api", "shell", "events")),
            accept = "text/event-stream",
            requiresPerson = false
        )
        return streamParsedSse(request) { sse ->
            when {
                sse.event == "resync" -> MobileEvent.Resync(reason = sse.data)
                sse.data.isBlank() -> MobileEvent.Heartbeat
                else -> MobileEvent.ThreadEventFrame(event = sse.event, id = sse.id, data = sse.data)
            }
        }
    }

    fun streamChannelEvents(threadId: String): Flow<MobileEvent> {
        ffiBridge?.let { return it.streamChannelEvents(threadId) }
        val request = buildRequest(
            method = "GET",
            path = buildPath(listOf("api", "crew", "threads", threadId, "channel", "stream")),
            accept = "text/event-stream",
            requiresPerson = false
        )
        return streamParsedSse(request) { sse ->
            when {
                sse.event == "resync" -> MobileEvent.Resync(reason = sse.data)
                sse.data.isBlank() -> MobileEvent.Heartbeat
                else -> {
                    val payload = OrbynJson.decodeFromString<ThreadChannelEvent>(sse.data)
                    MobileEvent.ChannelUpdate(event = sse.event, payload = payload)
                }
            }
        }
    }

    fun streamThreadEvents(threadId: String, afterSeq: Long? = null): Flow<MobileEvent> {
        val basePath = buildPath(listOf("api", "threads", threadId, "events"))
        val query = afterSeq?.let { "?after=$it" }.orEmpty()
        val request = buildRequest(
            method = "GET",
            path = "$basePath$query",
            accept = "text/event-stream",
            requiresPerson = false
        )
        return streamParsedSse(request) { sse ->
            if (sse.event == "resync") {
                MobileEvent.Resync(reason = sse.data)
            } else {
                MobileEvent.ThreadEventFrame(event = sse.event, id = sse.id, data = sse.data)
            }
        }
    }

    private fun streamParsedSse(
        request: OrbynHttpRequest,
        mapper: (SseEvent) -> MobileEvent
    ): Flow<MobileEvent> = flow {
        val parser = SseLineParser()
        try {
            transport.streamSse(request).collect { chunk ->
                val events = parser.feed(chunk)
                for (event in events) {
                    emit(mapper(event))
                }
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            throw failure as? OrbynClientException
                ?: OrbynClientException("SSE stream error: ${failure.message}", cause = failure)
        }
    }.flowOn(Dispatchers.IO)

    private suspend fun sendJson(
        method: String,
        path: String,
        body: String? = null,
        requiresPerson: Boolean
    ): String {
        val request = buildRequest(
            method = method,
            path = path,
            accept = "application/json",
            requiresPerson = requiresPerson,
            body = body
        )
        val response = transport.execute(request)
        if (response.statusCode !in 200..299) {
            throw OrbynClientException(
                "HTTP ${response.statusCode} for $method $path: ${response.body}",
                statusCode = response.statusCode
            )
        }
        return response.body
    }

    private fun buildRequest(
        method: String,
        path: String,
        accept: String,
        requiresPerson: Boolean,
        body: String? = null
    ): OrbynHttpRequest {
        val headers = linkedMapOf(
            "Accept" to accept,
            "Authorization" to "Bearer ${config.bearerToken}"
        )
        val personKey = config.personKey
        if (requiresPerson && personKey != null) {
            headers[PERSON_HEADER] = personKey
        }
        return OrbynHttpRequest(
            method = method,
            url = "$baseUrl$path",
            headers = headers,
            body = body
        )
    }

    private suspend inline fun <T> withIoBoundary(
        operation: String,
        crossinline block: suspend () -> T
    ): T = withContext(Dispatchers.IO) {
        try {
            block()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: OrbynClientException) {
            throw failure
        } catch (failure: Exception) {
            throw OrbynClientException("$operation failed: ${failure.message}", cause = failure)
        }
    }

    companion object {
        fun validateEndpointUrl(rawUrl: String): URI {
            require(rawUrl.none { it.isControlChar() }) {
                "Endpoint URL must not contain control characters"
            }
            val trimmed = rawUrl.trim()
            require(trimmed.isNotEmpty()) { "Endpoint URL must not be empty" }
            val uri = try {
                URI(trimmed)
            } catch (e: Exception) {
                throw IllegalArgumentException("Invalid endpoint URL: $rawUrl", e)
            }
            require(uri.rawUserInfo == null && uri.userInfo == null) {
                "Endpoint URL must not embed credentials"
            }
            require(uri.rawQuery == null && uri.rawFragment == null) {
                "Endpoint URL must not contain query parameters or fragments"
            }
            val scheme = uri.scheme?.lowercase()
                ?: throw IllegalArgumentException("Endpoint URL must include https:// or loopback http://")
            val host = uri.host?.lowercase()?.removePrefix("[")?.removeSuffix("]")
                ?: throw IllegalArgumentException("Endpoint URL must include a host")
            when (scheme) {
                "https" -> Unit
                "http" -> require(isLoopbackHost(host)) {
                    "Cleartext http:// is allowed only for loopback hosts (localhost, 127.0.0.1, ::1), got: $host"
                }
                else -> throw IllegalArgumentException("Unsupported scheme '$scheme'; expected https or loopback http")
            }
            return uri
        }

        private fun isLoopbackHost(host: String): Boolean =
            host == "localhost" || host == "127.0.0.1" || host == "::1" || host == "0:0:0:0:0:0:0:1"

        fun buildPath(segments: List<String>): String =
            "/" + segments.joinToString("/") { percentEncodePathSegment(it) }

        fun percentEncodePathSegment(segment: String): String {
            require(segment.isNotEmpty()) { "Path segment must not be empty" }
            require(segment != "." && segment != "..") { "Path segment must not be '.' or '..'" }
            require(segment.none { it.isControlChar() }) {
                "Path segment must not contain control characters"
            }
            val bytes = segment.toByteArray(StandardCharsets.UTF_8)
            val sb = StringBuilder(bytes.size)
            for (b in bytes) {
                val code = b.toInt() and 0xFF
                val isUnreserved = (code in 'A'.code..'Z'.code) ||
                    (code in 'a'.code..'z'.code) ||
                    (code in '0'.code..'9'.code) ||
                    code == '-'.code || code == '_'.code || code == '.'.code || code == '~'.code
                if (isUnreserved) {
                    sb.append(code.toChar())
                } else {
                    sb.append('%')
                    sb.append(HEX_DIGITS[code ushr 4])
                    sb.append(HEX_DIGITS[code and 0x0F])
                }
            }
            return sb.toString()
        }

        private val HEX_DIGITS = charArrayOf(
            '0', '1', '2', '3', '4', '5', '6', '7',
            '8', '9', 'A', 'B', 'C', 'D', 'E', 'F'
        )
    }
}
