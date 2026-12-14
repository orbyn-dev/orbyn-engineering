package dev.orbyn.mobile.model

import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.descriptors.PrimitiveKind
import kotlinx.serialization.descriptors.PrimitiveSerialDescriptor
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement

val OrbynJson: Json = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
    explicitNulls = false
}

@Serializable(with = OrbynBotShapeSerializer::class)
enum class OrbynBotShape(val wireName: String) {
    Diamond("diamond"),
    Block("block"),
    Squircle("squircle"),
    Shield("shield"),
    Hex("hex"),
    Cloud("cloud");

    companion object {
        fun fromWire(value: String): OrbynBotShape = when (value.trim().lowercase()) {
            "diamond" -> Diamond
            "block", "pill" -> Block
            "squircle" -> Squircle
            "shield", "arch" -> Shield
            "hex" -> Hex
            "cloud", "circle" -> Cloud
            else -> Squircle
        }
    }
}

object OrbynBotShapeSerializer : KSerializer<OrbynBotShape> {
    override val descriptor: SerialDescriptor =
        PrimitiveSerialDescriptor("OrbynBotShape", PrimitiveKind.STRING)

    override fun serialize(encoder: Encoder, value: OrbynBotShape) {
        encoder.encodeString(value.wireName)
    }

    override fun deserialize(decoder: Decoder): OrbynBotShape =
        OrbynBotShape.fromWire(decoder.decodeString())
}

@Serializable(with = OrbynBotRoleSerializer::class)
enum class OrbynBotRole(
    val wireName: String,
    val displayName: String,
    val defaultShape: OrbynBotShape
) {
    ChiefOfStaff("chief_of_staff", "Chief of Staff", OrbynBotShape.Diamond),
    Builder("builder", "Builder", OrbynBotShape.Block),
    Designer("designer", "Designer", OrbynBotShape.Squircle),
    Reviewer("reviewer", "Reviewer", OrbynBotShape.Shield),
    Qa("qa", "QA", OrbynBotShape.Hex),
    Researcher("researcher", "Researcher", OrbynBotShape.Cloud),
    Custom("custom", "Custom", OrbynBotShape.Squircle);

    companion object {
        fun fromWire(value: String, botId: String? = null): OrbynBotRole {
            if (botId?.trim()?.lowercase() == "chief") return ChiefOfStaff
            return when (value.trim().lowercase()) {
                "chief_of_staff", "chief" -> ChiefOfStaff
                "builder" -> Builder
                "designer" -> Designer
                "reviewer" -> Reviewer
                "qa", "tester" -> Qa
                "researcher" -> Researcher
                "architect" -> Custom
                else -> Custom
            }
        }
    }
}

object OrbynBotRoleSerializer : KSerializer<OrbynBotRole> {
    override val descriptor: SerialDescriptor =
        PrimitiveSerialDescriptor("OrbynBotRole", PrimitiveKind.STRING)

    override fun serialize(encoder: Encoder, value: OrbynBotRole) {
        encoder.encodeString(value.wireName)
    }

    override fun deserialize(decoder: Decoder): OrbynBotRole =
        OrbynBotRole.fromWire(decoder.decodeString())
}

@Serializable(with = OrbynBotStateSerializer::class)
enum class OrbynBotState(val wireName: String, val defaultLabel: String) {
    Idle("idle", "Idle"),
    Thinking("thinking", "Thinking"),
    Coding("coding", "Coding"),
    Reviewing("reviewing", "Reviewing"),
    Waiting("waiting", "Waiting on you"),
    Done("done", "Done"),
    Failed("failed", "Failed");

    companion object {
        fun fromWire(value: String): OrbynBotState = when (value.trim().lowercase()) {
            "idle", "dormant" -> Idle
            "thinking", "acquiring", "compacting" -> Thinking
            "coding", "working", "executing" -> Coding
            "reviewing" -> Reviewing
            "waiting", "paused", "queued" -> Waiting
            "done", "retired", "completed" -> Done
            "failed", "error" -> Failed
            else -> Idle
        }
    }
}

object OrbynBotStateSerializer : KSerializer<OrbynBotState> {
    override val descriptor: SerialDescriptor =
        PrimitiveSerialDescriptor("OrbynBotState", PrimitiveKind.STRING)

    override fun serialize(encoder: Encoder, value: OrbynBotState) {
        encoder.encodeString(value.wireName)
    }

    override fun deserialize(decoder: Decoder): OrbynBotState =
        OrbynBotState.fromWire(decoder.decodeString())
}

private val WAITING_LABEL_REGEX = Regex(
    """\bwaiting(?:\s+on|\s+for)?\s+(?:approval|you|input|permission)\b""",
    RegexOption.IGNORE_CASE
)
private val FAILED_LABEL_REGEX = Regex("""^(?:failed|error)\b""", RegexOption.IGNORE_CASE)

@Serializable
data class DelegatedBotSummary(
    @SerialName("thread_id") val threadId: String,
    @SerialName("bot_id") val botId: String,
    @SerialName("bot_name") val botName: String,
    val role: OrbynBotRole = OrbynBotRole.Builder,
    @SerialName("face_shape") val faceShape: OrbynBotShape = OrbynBotShape.Block,
    @SerialName("face_color") val faceColor: String = "",
    val state: OrbynBotState = OrbynBotState.Idle,
    @SerialName("status_label") val statusLabel: String = "",
    @SerialName("active_task_id") val activeTaskId: String? = null,
    @SerialName("queue_depth") val queueDepth: Int = 0,
    @SerialName("worker_thread_id") val workerThreadId: String? = null,
    val worktree: String? = null,
    @SerialName("owned_paths") val ownedPaths: List<String> = emptyList(),
    @SerialName("context_percent") val contextPercent: Int? = null,
    @SerialName("last_error") val lastError: String? = null,
    @SerialName("last_summary") val lastSummary: String? = null
) {
    val effectiveRole: OrbynBotRole
        get() = if (botId.trim().lowercase() == "chief") OrbynBotRole.ChiefOfStaff else role

    val effectiveState: OrbynBotState
        get() {
            if (state == OrbynBotState.Waiting) return OrbynBotState.Waiting
            val label = statusLabel.trim()
            val isSettled = state == OrbynBotState.Idle || state == OrbynBotState.Done
            if (!isSettled && state != OrbynBotState.Failed &&
                label.isNotEmpty() && WAITING_LABEL_REGEX.containsMatchIn(label)
            ) {
                return OrbynBotState.Waiting
            }
            if (isSettled) {
                if (label.isNotEmpty()) {
                    if (FAILED_LABEL_REGEX.containsMatchIn(label)) return OrbynBotState.Failed
                    if (label.equals("done", ignoreCase = true)) return OrbynBotState.Done
                    return state
                }
                if (!lastError.isNullOrBlank()) return OrbynBotState.Failed
            }
            return state
        }

    val resolvedStatusLabel: String
        get() = statusLabel.ifBlank { effectiveState.defaultLabel }
}

@Serializable
data class TeamHandoffEdge(
    @SerialName("task_id") val taskId: String,
    @SerialName("sender_bot_id") val senderBotId: String,
    @SerialName("recipient_bot_id") val recipientBotId: String
)

@Serializable
data class TeamCollabStripModel(
    @SerialName("thread_id") val threadId: String,
    val bots: List<DelegatedBotSummary> = emptyList(),
    val handoffs: List<TeamHandoffEdge> = emptyList(),
    @SerialName("selected_bot_id") val selectedBotId: String? = null
)

@Serializable
enum class ActionKind {
    @SerialName("command") Command,
    @SerialName("file_change") FileChange,
    @SerialName("tool") Tool,
    @SerialName("computer") Computer,
    @SerialName("browser") Browser,
    @SerialName("network") Network,
    @SerialName("device") Device
}

@Serializable
enum class ApprovalState {
    @SerialName("pending") Pending,
    @SerialName("allowed") Allowed,
    @SerialName("denied") Denied,
    @SerialName("expired") Expired
}

@Serializable
data class ApprovalItem(
    val id: String,
    @SerialName("thread_id") val threadId: String,
    @SerialName("run_id") val runId: String,
    val kind: ActionKind,
    val summary: String,
    val detail: JsonElement? = null,
    val state: ApprovalState = ApprovalState.Pending,
    @SerialName("decided_by") val decidedBy: String? = null,
    @SerialName("decided_at") val decidedAt: String? = null,
    @SerialName("created_at") val createdAt: String
)

@Serializable
data class DecideApprovalRequest(
    val allow: Boolean,
    val remember: Boolean = false,
    val feedback: String? = null
)

@Serializable
data class SessionPlanStep(
    val id: String,
    val title: String,
    val completed: Boolean = false,
    @SerialName("depends_on") val dependsOn: List<String>? = null,
    val acceptance: String? = null,
    val evidence: String? = null,
    @SerialName("owner_bot") val ownerBot: String? = null,
    val status: String? = null
)

@Serializable
data class SessionPlan(
    val id: String,
    val title: String,
    val markdown: String = "",
    val constraints: String = "",
    val steps: List<SessionPlanStep> = emptyList()
)

@Serializable
data class SessionPlanState(
    val revision: Int,
    val plan: SessionPlan? = null
)

@Serializable
data class FileDiff(
    val path: String,
    val status: String,
    val additions: Int = 0,
    val deletions: Int = 0,
    val patch: String = "",
    @SerialName("hunk_staging") val hunkStaging: List<String> = emptyList(),
    @SerialName("repo_id") val repoId: String? = null
)

@Serializable
data class DiffSummary(
    val files: List<FileDiff> = emptyList(),
    @SerialName("total_additions") val totalAdditions: Int = files.sumOf { it.additions },
    @SerialName("total_deletions") val totalDeletions: Int = files.sumOf { it.deletions }
)

@Serializable
data class ContextUsage(
    val used: Long,
    val total: Long
)

@Serializable
data class ThreadSummary(
    val id: String,
    @SerialName("project_id") val projectId: String,
    val title: String,
    val engine: String,
    val model: String? = null,
    val cwd: String = "",
    @SerialName("created_at") val createdAt: String,
    @SerialName("updated_at") val updatedAt: String,
    val unread: Boolean = false,
    @SerialName("context_usage") val contextUsage: ContextUsage? = null
)

@Serializable
data class ThreadMessage(
    @SerialName("message_id") val messageId: String,
    val seq: Long,
    val role: String,
    val ts: String,
    val text: String
)

@Serializable
data class ThreadPostRequest(
    @SerialName("project_id") val projectId: String,
    val text: String,
    @SerialName("target_bot_id") val targetBotId: String? = null
)

@Serializable
data class EnqueueMessageRequest(
    val prompt: String,
    @SerialName("attachment_ids") val attachmentIds: List<String> = emptyList()
)

@Serializable
data class ThreadChannelEvent(
    @SerialName("thread_id") val threadId: String,
    val state: String,
    val bots: List<DelegatedBotSummary> = emptyList(),
    val timestamp: String,
    val handoff: TeamHandoffEdge? = null
)

@Serializable
sealed interface MobileEvent {
    @Serializable
    @SerialName("channel_update")
    data class ChannelUpdate(
        val event: String,
        val payload: ThreadChannelEvent
    ) : MobileEvent

    @Serializable
    @SerialName("thread_event")
    data class ThreadEventFrame(
        val event: String,
        val id: String? = null,
        val data: String
    ) : MobileEvent

    @Serializable
    @SerialName("resync")
    data class Resync(
        val reason: String,
        val newest: Long = 0L
    ) : MobileEvent

    @Serializable
    @SerialName("heartbeat")
    data object Heartbeat : MobileEvent
}
