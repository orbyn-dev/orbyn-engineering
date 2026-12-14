import Foundation

/// Geometric silhouette for an Orbyn Bot Face avatar.
public enum OrbynBotShape: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case diamond
    case block
    case squircle
    case shield
    case hex
    case cloud

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self).lowercased()
        switch raw {
        case "diamond": self = .diamond
        case "block", "pill": self = .block
        case "squircle": self = .squircle
        case "shield", "arch": self = .shield
        case "hex": self = .hex
        case "cloud", "circle": self = .cloud
        default: self = .squircle
        }
    }
}

/// Functional role of an Orbyn Crew bot.
public enum OrbynBotRole: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case chiefOfStaff = "chief_of_staff"
    case builder
    case designer
    case reviewer
    case qa
    case researcher
    case custom

    public var shape: OrbynBotShape {
        switch self {
        case .chiefOfStaff: return .diamond
        case .builder: return .block
        case .designer: return .squircle
        case .reviewer: return .shield
        case .qa: return .hex
        case .researcher: return .cloud
        case .custom: return .squircle
        }
    }

    public var roleLabel: String {
        switch self {
        case .chiefOfStaff: return "Chief of Staff"
        case .builder: return "Builder"
        case .designer: return "Designer"
        case .reviewer: return "Reviewer"
        case .qa: return "QA"
        case .researcher: return "Researcher"
        case .custom: return "Custom"
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self).lowercased()
        switch raw {
        case "chief_of_staff", "cos", "chief": self = .chiefOfStaff
        case "builder", "build": self = .builder
        case "designer", "design": self = .designer
        case "reviewer", "review": self = .reviewer
        case "qa", "tester", "test": self = .qa
        case "researcher", "research": self = .researcher
        default: self = .custom
        }
    }
}

/// Live activity state rendered by `BotFaceView` and status pills.
public enum OrbynBotState: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case idle
    case thinking
    case coding
    case reviewing
    case waiting
    case done
    case failed

    public var displayLabel: String {
        switch self {
        case .idle: return "Idle"
        case .thinking: return "Thinking"
        case .coding: return "Coding"
        case .reviewing: return "Reviewing"
        case .waiting: return "Waiting"
        case .done: return "Done"
        case .failed: return "Failed"
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self).lowercased()
        switch raw {
        case "idle", "dormant": self = .idle
        case "thinking", "acquiring", "compacting", "queued": self = .thinking
        case "coding", "working", "executing": self = .coding
        case "reviewing": self = .reviewing
        case "waiting", "paused", "waiting_approval": self = .waiting
        case "done", "completed", "retired": self = .done
        case "failed", "error", "stopped": self = .failed
        default: self = .idle
        }
    }
}

/// Summary of one delegated Crew bot session under a parent thread.
public struct DelegatedBotSummary: Codable, Sendable, Equatable, Identifiable {
    public var id: String { botId }
    public let threadId: String
    public let botId: String
    public let botName: String
    public let role: OrbynBotRole
    public let faceShape: OrbynBotShape
    public let faceColor: String
    public let state: OrbynBotState
    public let statusLabel: String
    public let activeTaskId: String?
    public let queueDepth: Int
    public let workerThreadId: String?
    public let worktree: String?
    public let ownedPaths: [String]
    public let contextPercent: Int?
    public let lastError: String?
    public let lastSummary: String?

    enum CodingKeys: String, CodingKey {
        case threadId = "thread_id"
        case botId = "bot_id"
        case botName = "bot_name"
        case role
        case faceShape = "face_shape"
        case faceColor = "face_color"
        case state
        case statusLabel = "status_label"
        case activeTaskId = "active_task_id"
        case queueDepth = "queue_depth"
        case workerThreadId = "worker_thread_id"
        case worktree
        case ownedPaths = "owned_paths"
        case contextPercent = "context_percent"
        case lastError = "last_error"
        case lastSummary = "last_summary"
    }

    public init(
        threadId: String,
        botId: String,
        botName: String,
        role: OrbynBotRole,
        faceShape: OrbynBotShape? = nil,
        faceColor: String = "",
        state: OrbynBotState,
        statusLabel: String? = nil,
        activeTaskId: String? = nil,
        queueDepth: Int = 0,
        workerThreadId: String? = nil,
        worktree: String? = nil,
        ownedPaths: [String] = [],
        contextPercent: Int? = nil,
        lastError: String? = nil,
        lastSummary: String? = nil
    ) {
        self.threadId = threadId
        self.botId = botId
        self.botName = botName
        self.role = role
        self.faceShape = faceShape ?? role.shape
        self.faceColor = faceColor
        self.state = state
        self.statusLabel = statusLabel ?? state.displayLabel
        self.activeTaskId = activeTaskId
        self.queueDepth = queueDepth
        self.workerThreadId = workerThreadId
        self.worktree = worktree
        self.ownedPaths = ownedPaths
        self.contextPercent = contextPercent
        self.lastError = lastError
        self.lastSummary = lastSummary
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let decodedRole = try c.decodeIfPresent(OrbynBotRole.self, forKey: .role) ?? .custom
        let decodedState = try c.decodeIfPresent(OrbynBotState.self, forKey: .state) ?? .idle
        self.threadId = try c.decodeIfPresent(String.self, forKey: .threadId) ?? ""
        self.botId = try c.decode(String.self, forKey: .botId)
        self.botName = try c.decode(String.self, forKey: .botName)
        self.role = decodedRole
        self.faceShape = try c.decodeIfPresent(OrbynBotShape.self, forKey: .faceShape) ?? decodedRole.shape
        self.faceColor = try c.decodeIfPresent(String.self, forKey: .faceColor) ?? ""
        self.state = decodedState
        self.statusLabel = try c.decodeIfPresent(String.self, forKey: .statusLabel) ?? decodedState.displayLabel
        self.activeTaskId = try c.decodeIfPresent(String.self, forKey: .activeTaskId)
        self.queueDepth = try c.decodeIfPresent(Int.self, forKey: .queueDepth) ?? 0
        self.workerThreadId = try c.decodeIfPresent(String.self, forKey: .workerThreadId)
        self.worktree = try c.decodeIfPresent(String.self, forKey: .worktree)
        self.ownedPaths = try c.decodeIfPresent([String].self, forKey: .ownedPaths) ?? []
        self.contextPercent = try c.decodeIfPresent(Int.self, forKey: .contextPercent)
        self.lastError = try c.decodeIfPresent(String.self, forKey: .lastError)
        self.lastSummary = try c.decodeIfPresent(String.self, forKey: .lastSummary)
    }
}

/// Directed handoff connector between two collaborating bots.
public struct TeamHandoffEdge: Codable, Sendable, Equatable, Identifiable {
    public let id: String
    public let taskId: String
    public let senderBotId: String
    public let recipientBotId: String
    public let label: String?

    enum CodingKeys: String, CodingKey {
        case id
        case taskId = "task_id"
        case senderBotId = "sender_bot_id"
        case recipientBotId = "recipient_bot_id"
        case label
    }

    public init(
        id: String? = nil,
        taskId: String,
        senderBotId: String,
        recipientBotId: String,
        label: String? = nil
    ) {
        self.id = id ?? "\(taskId):\(senderBotId)->\(recipientBotId)"
        self.taskId = taskId
        self.senderBotId = senderBotId
        self.recipientBotId = recipientBotId
        self.label = label
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let taskId = try c.decode(String.self, forKey: .taskId)
        let sender = try c.decode(String.self, forKey: .senderBotId)
        let recipient = try c.decode(String.self, forKey: .recipientBotId)
        self.taskId = taskId
        self.senderBotId = sender
        self.recipientBotId = recipient
        self.label = try c.decodeIfPresent(String.self, forKey: .label)
        self.id = try c.decodeIfPresent(String.self, forKey: .id) ?? "\(taskId):\(sender)->\(recipient)"
    }
}

/// Team Collaboration Strip snapshot returned from `/api/crew/threads/{id}/bots` or channel SSE.
public struct TeamCollabStripModel: Codable, Sendable, Equatable {
    public let threadId: String
    public let channelState: String
    public let bots: [DelegatedBotSummary]
    public let handoffs: [TeamHandoffEdge]
    public let timestamp: String?

    enum CodingKeys: String, CodingKey {
        case threadId = "thread_id"
        case channelState = "state"
        case bots
        case handoffs
        case timestamp
    }

    public init(
        threadId: String,
        channelState: String = "idle",
        bots: [DelegatedBotSummary] = [],
        handoffs: [TeamHandoffEdge] = [],
        timestamp: String? = nil
    ) {
        self.threadId = threadId
        self.channelState = channelState
        self.bots = bots
        self.handoffs = handoffs
        self.timestamp = timestamp
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.threadId = try c.decode(String.self, forKey: .threadId)
        self.channelState = try c.decodeIfPresent(String.self, forKey: .channelState) ?? "idle"
        self.bots = try c.decodeIfPresent([DelegatedBotSummary].self, forKey: .bots) ?? []
        self.handoffs = try c.decodeIfPresent([TeamHandoffEdge].self, forKey: .handoffs) ?? []
        self.timestamp = try c.decodeIfPresent(String.self, forKey: .timestamp)
    }
}
