package dev.orbyn.mobile.client

import java.io.IOException

const val DEFAULT_MAX_FRAME_BYTES: Int = 1024 * 1024

data class SseEvent(
    val event: String = "message",
    val data: String,
    val id: String? = null
)

class SseFrameTooLargeException(message: String) : IOException(message)

/**
 * Bounded incremental Server-Sent Events parser supporting CRLF, LF, bare CR,
 * comments (`:`), multi-line `data:` concatenation, `event:`, and `id:`.
 */
class SseLineParser(
    private val maxFrameBytes: Int = DEFAULT_MAX_FRAME_BYTES
) {
    private val lineBuffer = StringBuilder()
    private val dataLines = mutableListOf<String>()
    private var eventType: String? = null
    private var eventId: String? = null
    private var hasData: Boolean = false
    private var pendingCr: Boolean = false
    private var currentLineBytes: Int = 0
    private var currentFrameBytes: Int = 0

    init {
        require(maxFrameBytes > 0) { "maxFrameBytes must be positive" }
    }

    fun feed(chunk: String): List<SseEvent> {
        if (chunk.isEmpty()) return emptyList()
        val emitted = mutableListOf<SseEvent>()
        for (index in chunk.indices) {
            val ch = chunk[index]
            if (pendingCr) {
                pendingCr = false
                if (ch == '\n') {
                    continue
                }
            }
            when (ch) {
                '\r' -> {
                    pendingCr = true
                    flushLine(emitted)
                }
                '\n' -> flushLine(emitted)
                else -> {
                    val charBytes = utf8ByteCost(ch)
                    if (currentFrameBytes + currentLineBytes + charBytes > maxFrameBytes) {
                        reset()
                        throw SseFrameTooLargeException(
                            "SSE frame exceeded cap of $maxFrameBytes bytes"
                        )
                    }
                    lineBuffer.append(ch)
                    currentLineBytes += charBytes
                }
            }
        }
        return emitted
    }

    fun reset() {
        lineBuffer.setLength(0)
        dataLines.clear()
        eventType = null
        eventId = null
        hasData = false
        pendingCr = false
        currentLineBytes = 0
        currentFrameBytes = 0
    }

    private fun flushLine(out: MutableList<SseEvent>) {
        val line = lineBuffer.toString()
        val lineBytes = currentLineBytes
        lineBuffer.setLength(0)
        currentLineBytes = 0

        if (line.isEmpty()) {
            if (hasData) {
                out.add(
                    SseEvent(
                        event = eventType ?: "message",
                        data = dataLines.joinToString("\n"),
                        id = eventId
                    )
                )
            }
            dataLines.clear()
            eventType = null
            hasData = false
            currentFrameBytes = 0
            return
        }

        if (line.startsWith(':')) {
            return
        }

        val colonIdx = line.indexOf(':')
        val field: String
        val value: String
        if (colonIdx < 0) {
            field = line
            value = ""
        } else {
            field = line.substring(0, colonIdx)
            val rawValue = line.substring(colonIdx + 1)
            value = if (rawValue.startsWith(' ')) rawValue.substring(1) else rawValue
        }

        when (field) {
            "event" -> {
                currentFrameBytes = checkFrameCap(currentFrameBytes + lineBytes)
                eventType = value
            }
            "data" -> {
                currentFrameBytes = checkFrameCap(currentFrameBytes + lineBytes)
                dataLines.add(value)
                hasData = true
            }
            "id" -> {
                if (!value.contains('\u0000')) {
                    currentFrameBytes = checkFrameCap(currentFrameBytes + lineBytes)
                    eventId = value
                }
            }
        }
    }

    private fun checkFrameCap(nextBytes: Int): Int {
        if (nextBytes > maxFrameBytes) {
            reset()
            throw SseFrameTooLargeException("SSE frame exceeded cap of $maxFrameBytes bytes")
        }
        return nextBytes
    }

    private fun utf8ByteCost(ch: Char): Int = when {
        ch.code <= 0x7F -> 1
        ch.code <= 0x7FF -> 2
        ch.isSurrogate() -> 2
        else -> 3
    }
}
