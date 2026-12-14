import Foundation

/// Pending or decided engine governance approval item.
public struct ApprovalItem: Codable, Sendable, Equatable, Identifiable {
    public let id: String
    public let threadId: String
    public let runId: String
    public let kind: String
    public let summary: String
    public let state: String
    public let decidedBy: String?
    public let decidedAt: String?
    public let createdAt: String

    enum CodingKeys: String, CodingKey {
        case id
        case threadId = "thread_id"
        case runId = "run_id"
        case kind
        case summary
        case state
        case decidedBy = "decided_by"
        case decidedAt = "decided_at"
        case createdAt = "created_at"
    }

    public init(
        id: String,
        threadId: String,
        runId: String,
        kind: String,
        summary: String,
        state: String,
        decidedBy: String? = nil,
        decidedAt: String? = nil,
        createdAt: String
    ) {
        self.id = id
        self.threadId = threadId
        self.runId = runId
        self.kind = kind
        self.summary = summary
        self.state = state
        self.decidedBy = decidedBy
        self.decidedAt = decidedAt
        self.createdAt = createdAt
    }
}

public struct DecideApprovalRequest: Codable, Sendable, Equatable {
    public let allow: Bool
    public let remember: Bool
    public let feedback: String?

    public init(allow: Bool, remember: Bool, feedback: String? = nil) {
        self.allow = allow
        self.remember = remember
        self.feedback = feedback
    }
}

/// Single step in an attached `SessionPlan`.
public struct SessionPlanStep: Codable, Sendable, Equatable, Identifiable {
    public let id: String
    public let title: String
    public let completed: Bool
    public let dependsOn: [String]?
    public let acceptance: String?
    public let evidence: String?
    public let ownerBot: String?
    public let status: String?

    enum CodingKeys: String, CodingKey {
        case id
        case title
        case completed
        case dependsOn = "depends_on"
        case acceptance
        case evidence
        case ownerBot = "owner_bot"
        case status
    }

    public init(
        id: String,
        title: String,
        completed: Bool,
        dependsOn: [String]? = nil,
        acceptance: String? = nil,
        evidence: String? = nil,
        ownerBot: String? = nil,
        status: String? = nil
    ) {
        self.id = id
        self.title = title
        self.completed = completed
        self.dependsOn = dependsOn
        self.acceptance = acceptance
        self.evidence = evidence
        self.ownerBot = ownerBot
        self.status = status
    }
}

public struct SessionPlan: Codable, Sendable, Equatable, Identifiable {
    public let id: String
    public let title: String
    public let markdown: String
    public let constraints: String
    public let steps: [SessionPlanStep]

    public init(
        id: String,
        title: String,
        markdown: String = "",
        constraints: String = "",
        steps: [SessionPlanStep]
    ) {
        self.id = id
        self.title = title
        self.markdown = markdown
        self.constraints = constraints
        self.steps = steps
    }
}

public struct SessionPlanState: Codable, Sendable, Equatable {
    public let revision: Int
    public let plan: SessionPlan?

    public init(revision: Int, plan: SessionPlan?) {
        self.revision = revision
        self.plan = plan
    }
}

/// Per-file diff returned by `/api/threads/{id}/diff`.
public struct FileDiff: Codable, Sendable, Equatable, Identifiable {
    public var id: String { "\(repoId ?? ""):\(path)" }
    public let path: String
    public let status: String
    public let additions: Int
    public let deletions: Int
    public let patch: String
    public let repoId: String?

    enum CodingKeys: String, CodingKey {
        case path
        case status
        case additions
        case deletions
        case patch
        case repoId = "repo_id"
    }

    public init(
        path: String,
        status: String,
        additions: Int,
        deletions: Int,
        patch: String,
        repoId: String? = nil
    ) {
        self.path = path
        self.status = status
        self.additions = additions
        self.deletions = deletions
        self.patch = patch
        self.repoId = repoId
    }
}

public struct DiffSummary: Codable, Sendable, Equatable {
    public let threadId: String
    public let files: [FileDiff]
    public let totalAdditions: Int
    public let totalDeletions: Int

    public init(threadId: String, files: [FileDiff]) {
        self.threadId = threadId
        self.files = files
        self.totalAdditions = files.reduce(0) { $0 + $1.additions }
        self.totalDeletions = files.reduce(0) { $0 + $1.deletions }
    }
}

public struct ThreadSummary: Codable, Sendable, Equatable, Identifiable {
    public let id: String
    public let projectId: String
    public let title: String
    public let engine: String
    public let model: String?
    public let cwd: String
    public let createdAt: String
    public let updatedAt: String

    enum CodingKeys: String, CodingKey {
        case id
        case projectId = "project_id"
        case title
        case engine
        case model
        case cwd
        case createdAt = "created_at"
        case updatedAt = "updated_at"
    }

    public init(
        id: String,
        projectId: String,
        title: String,
        engine: String = "codex",
        model: String? = nil,
        cwd: String = "",
        createdAt: String = "",
        updatedAt: String = ""
    ) {
        self.id = id
        self.projectId = projectId
        self.title = title
        self.engine = engine
        self.model = model
        self.cwd = cwd
        self.createdAt = createdAt
        self.updatedAt = updatedAt
    }
}

public struct MobileEvent: Sendable, Equatable, Identifiable {
    public var id: String { eventId ?? "\(event):\(rawData.hashValue)" }
    public let eventId: String?
    public let event: String
    public let rawData: String

    public init(eventId: String?, event: String, rawData: String) {
        self.eventId = eventId
        self.event = event
        self.rawData = rawData
    }
}

public struct ThreadPostRequest: Codable, Sendable, Equatable {
    public let projectId: String
    public let text: String
    public let targetBotId: String?

    enum CodingKeys: String, CodingKey {
        case projectId = "project_id"
        case text
        case targetBotId = "target_bot_id"
    }

    public init(projectId: String, text: String, targetBotId: String? = nil) {
        self.projectId = projectId
        self.text = text
        self.targetBotId = targetBotId
    }
}

public struct ThreadPostDecision: Codable, Sendable, Equatable {
    public let threadId: String
    public let state: String
    public let llmRoutingCalls: Int
    public let delegatedBots: [DelegatedBotSummary]

    enum CodingKeys: String, CodingKey {
        case threadId = "thread_id"
        case state
        case llmRoutingCalls = "llm_routing_calls"
        case delegatedBots = "delegated_bots"
    }

    public init(
        threadId: String,
        state: String,
        llmRoutingCalls: Int = 0,
        delegatedBots: [DelegatedBotSummary] = []
    ) {
        self.threadId = threadId
        self.state = state
        self.llmRoutingCalls = llmRoutingCalls
        self.delegatedBots = delegatedBots
    }
}

public struct EnqueueMessageRequest: Codable, Sendable, Equatable {
    public let prompt: String
    public let attachmentIds: [String]

    enum CodingKeys: String, CodingKey {
        case prompt
        case attachmentIds = "attachment_ids"
    }

    public init(prompt: String, attachmentIds: [String] = []) {
        self.prompt = prompt
        self.attachmentIds = attachmentIds
    }
}

public struct QueuedMessage: Codable, Sendable, Equatable, Identifiable {
    public let id: String
    public let threadId: String
    public let prompt: String
    public let held: Bool
    public let createdAt: String

    enum CodingKeys: String, CodingKey {
        case id
        case threadId = "thread_id"
        case prompt
        case held
        case createdAt = "created_at"
    }
}
