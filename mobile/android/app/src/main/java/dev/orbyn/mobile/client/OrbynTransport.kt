package dev.orbyn.mobile.client

import dev.orbyn.mobile.model.ApprovalItem
import dev.orbyn.mobile.model.ApprovalState
import dev.orbyn.mobile.model.DelegatedBotSummary
import dev.orbyn.mobile.model.DiffSummary
import dev.orbyn.mobile.model.MobileEvent
import dev.orbyn.mobile.model.SessionPlanState
import dev.orbyn.mobile.model.ThreadMessage
import dev.orbyn.mobile.model.ThreadSummary
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.nio.charset.StandardCharsets
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.isActive
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.withContext

const val PERSON_HEADER: String = "x-orbyn-person"

internal fun Char.isControlChar(): Boolean = code < 0x20 || code == 0x7F

data class OrbynClientConfig(
    val baseUrl: String,
    val bearerToken: String,
    val personKey: String? = null
) {
    init {
        require(bearerToken.isNotBlank()) { "bearerToken must not be blank" }
        require(bearerToken.none { it.isControlChar() }) {
            "bearerToken must not contain control characters"
        }
        if (personKey != null) {
            require(personKey.isNotBlank()) { "personKey must not be blank when provided" }
            require(personKey.none { it.isControlChar() }) {
                "personKey must not contain control characters"
            }
        }
    }

    override fun toString(): String {
        val redactedPerson = if (personKey == null) "null" else "<redacted>"
        return "OrbynClientConfig(baseUrl=$baseUrl, bearerToken=<redacted>, personKey=$redactedPerson)"
    }
}

data class OrbynHttpRequest(
    val method: String,
    val url: String,
    val headers: Map<String, String> = emptyMap(),
    val body: String? = null
)

data class OrbynHttpResponse(
    val statusCode: Int,
    val body: String
)

class OrbynClientException(
    message: String,
    val statusCode: Int? = null,
    cause: Throwable? = null
) : IOException(message, cause)

interface OrbynHttpTransport {
    suspend fun execute(request: OrbynHttpRequest): OrbynHttpResponse
    fun streamSse(request: OrbynHttpRequest): Flow<String>
}

/**
 * Pluggable FFI bridge matching `orbyn-mobile-ffi` UniFFI exports.
 */
interface OrbynFfiBridge {
    suspend fun listApprovals(state: ApprovalState? = null): List<ApprovalItem>
    suspend fun decideApproval(
        approvalId: String,
        allow: Boolean,
        remember: Boolean = false,
        feedback: String? = null
    ): ApprovalItem
    suspend fun listThreads(): List<ThreadSummary>
    suspend fun getThreadMessages(threadId: String, limit: Int = 200): List<ThreadMessage>
    suspend fun getSessionPlan(threadId: String): SessionPlanState
    suspend fun getThreadDiff(threadId: String): DiffSummary
    suspend fun getThreadBots(threadId: String): List<DelegatedBotSummary>
    suspend fun sendCrewFollowup(
        threadId: String,
        projectId: String,
        text: String,
        targetBotId: String? = null
    ): String
    suspend fun enqueueFollowup(threadId: String, prompt: String): String
    fun streamEvents(): Flow<MobileEvent>
    fun streamChannelEvents(threadId: String): Flow<MobileEvent>
}

class HttpUrlConnectionTransport(
    private val connectTimeoutMs: Int = 10_000,
    private val readTimeoutMs: Int = 30_000
) : OrbynHttpTransport {

    override suspend fun execute(request: OrbynHttpRequest): OrbynHttpResponse =
        withContext(Dispatchers.IO) {
            runInterruptible {
                val connection = (URL(request.url).openConnection() as HttpURLConnection).apply {
                    requestMethod = request.method
                    connectTimeout = connectTimeoutMs
                    readTimeout = readTimeoutMs
                    useCaches = false
                    instanceFollowRedirects = false
                    request.headers.forEach { (key, value) -> setRequestProperty(key, value) }
                    if (request.body != null) {
                        doOutput = true
                        setRequestProperty("Content-Type", "application/json; charset=utf-8")
                    }
                }
                try {
                    if (request.body != null) {
                        connection.outputStream.use { stream ->
                            stream.write(request.body.toByteArray(StandardCharsets.UTF_8))
                        }
                    }
                    val status = connection.responseCode
                    val stream = if (status in 200..299) {
                        connection.inputStream
                    } else {
                        connection.errorStream
                    }
                    val text = stream?.bufferedReader(StandardCharsets.UTF_8)?.use { it.readText() }
                        .orEmpty()
                    OrbynHttpResponse(statusCode = status, body = text)
                } finally {
                    connection.disconnect()
                }
            }
        }

    override fun streamSse(request: OrbynHttpRequest): Flow<String> = flow {
        val connection = (URL(request.url).openConnection() as HttpURLConnection).apply {
            requestMethod = request.method
            connectTimeout = connectTimeoutMs
            readTimeout = 0
            useCaches = false
            instanceFollowRedirects = false
            request.headers.forEach { (key, value) -> setRequestProperty(key, value) }
        }
        try {
            val status = runInterruptible { connection.responseCode }
            if (status !in 200..299) {
                val errBody = runInterruptible {
                    connection.errorStream?.bufferedReader(StandardCharsets.UTF_8)?.use {
                        it.readText()
                    }.orEmpty()
                }
                throw OrbynClientException("SSE stream failed ($status): $errBody", statusCode = status)
            }
            val reader = connection.inputStream.bufferedReader(StandardCharsets.UTF_8)
            reader.use { buffered ->
                val charBuf = CharArray(4096)
                while (currentCoroutineContext().isActive) {
                    val readCount = runInterruptible { buffered.read(charBuf) }
                    if (readCount < 0) break
                    if (readCount > 0) {
                        emit(String(charBuf, 0, readCount))
                    }
                }
            }
        } finally {
            connection.disconnect()
        }
    }.flowOn(Dispatchers.IO)
}
