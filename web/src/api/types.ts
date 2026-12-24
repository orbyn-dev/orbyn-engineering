/**
 * The UI's view of the wire. Everything comes from `src/generated`. The few
 * adjustments here describe what JSON actually delivers.
 */
import type { Approval as ApprovalWire } from "../generated/Approval";
import type { Attachment } from "../generated/Attachment";
import type { EngineInstalls as EngineInstallsWire } from "../generated/EngineInstalls";
import type { EngineBilledRead as EngineBilledReadWire } from "../generated/EngineBilledRead";
import type { EngineLimits as EngineLimitsWire } from "../generated/EngineLimits";
import type { EngineStatus as EngineStatusWire } from "../generated/EngineStatus";
import type { EngineTools as EngineToolsWire } from "../generated/EngineTools";
import type { EngineUsage as EngineUsageWire } from "../generated/EngineUsage";
import type { ProviderEntry as ProviderEntryWire } from "../generated/ProviderEntry";
import type { LimitsOverview as LimitsOverviewWire } from "../generated/LimitsOverview";
import type { ModelUsage as ModelUsageWire } from "../generated/ModelUsage";
import type { PullCheck as PullCheckWire } from "../generated/PullCheck";
import type { PullConversation as PullConversationWire } from "../generated/PullConversation";
import type { PullFile as PullFileWire } from "../generated/PullFile";
import type { PullDetailsRequest as PullDetailsRequestWire } from "../generated/PullDetailsRequest";
import type { PullDetailsResponse as PullDetailsResponseWire } from "../generated/PullDetailsResponse";
import type { PullList as PullListWire } from "../generated/PullList";
import type { PullListEntry as PullListEntryWire } from "../generated/PullListEntry";
import type { PullBulkResult as PullBulkResultWire } from "../generated/PullBulkResult";
import type { PullComment as PullCommentWire } from "../generated/PullComment";
import type { PullRequest as PullRequestWire } from "../generated/PullRequest";
import type { PullStack as PullStackWire } from "../generated/PullStack";
import type { PullThread as PullThreadWire } from "../generated/PullThread";
import type { PullWatch as PullWatchWire } from "../generated/PullWatch";
import type { ReviewLineComment as ReviewLineCommentWire } from "../generated/ReviewLineComment";
import type { PullRequestDetail as PullRequestDetailWire } from "../generated/PullRequestDetail";
import type { PullGuideState as PullGuideStateWire } from "../generated/PullGuideState";
import type { AskedAboutStop as AskedAboutStopWire } from "../generated/AskedAboutStop";
import type { PullTimelineEvent as PullTimelineEventWire } from "../generated/PullTimelineEvent";
import type { FileContent as FileContentWire } from "../generated/FileContent";
import type { OutsideFile as OutsideFileWire } from "../generated/OutsideFile";
import type { FileEntry as FileEntryWire } from "../generated/FileEntry";
import type { Diagnostics as DiagnosticsWire } from "../generated/Diagnostics";
import type { ScheduledTask as ScheduledTaskWire } from "../generated/ScheduledTask";
import type { NativeSessionCount as NativeSessionCountWire } from "../generated/NativeSessionCount";
import type { CleanupPreview as CleanupPreviewWire } from "../generated/CleanupPreview";
import type { ThreadEvent } from "../generated/ThreadEvent";
import type { AgentUsage as AgentUsageWire } from "../generated/AgentUsage";
import type { AgentUsagePage as AgentUsagePageWire } from "../generated/AgentUsagePage";
import type { UsageReport as UsageReportWire } from "../generated/UsageReport";
import type { UsageRequestPage as UsageRequestPageWire } from "../generated/UsageRequestPage";
import type { UsageRequestRow as UsageRequestRowWire } from "../generated/UsageRequestRow";
import type { UsageSessionPage as UsageSessionPageWire } from "../generated/UsageSessionPage";
import type { UsageSessionRow as UsageSessionRowWire } from "../generated/UsageSessionRow";
import type { UsageScanProgress as UsageScanProgressWire } from "../generated/UsageScanProgress";

export type { AcpRegistryEntry } from "../generated/AcpRegistryEntry";
export type { BranchInfo } from "../generated/BranchInfo";
export type { GitAction } from "../generated/GitAction";
export type { GitActionResult } from "../generated/GitActionResult";
export type { GitPhase } from "../generated/GitPhase";
export type { PublishProject } from "../generated/PublishProject";
export type { RestorePoint } from "../generated/RestorePoint";
export type { CleanupReport } from "../generated/CleanupReport";
export type { OtlpResult } from "../generated/OtlpResult";
export type { ActionKind } from "../generated/ActionKind";
export type { AgUiEvent } from "../generated/AgUiEvent";
export type { ApiError } from "../generated/ApiError";
export type { ApplyAllResult } from "../generated/ApplyAllResult";
export type { Approval } from "../generated/Approval";
export type { ApprovalState } from "../generated/ApprovalState";
export type { Attachment } from "../generated/Attachment";

export type { AttachmentSource } from "../generated/AttachmentSource";

/** The Attachment answer now carries `source` itself; the alias keeps the callers that name it. */
export type AttachmentWithSource = Attachment;
export type { AuthState } from "../generated/AuthState";
export type { CreateThread } from "../generated/CreateThread";
export type { CustomEngine } from "../generated/CustomEngine";
export type { EngineFeedbackReceipt } from "../generated/EngineFeedbackReceipt";
export type { EngineFeedbackRequest } from "../generated/EngineFeedbackRequest";
export type { EngineModels } from "../generated/EngineModels";
export type EngineStatus = EngineStatusWire & { install_command?: string | null };
export type InstanceSecretStatus = { available: boolean; keys: string[] };
export type ProviderEntry = ProviderEntryWire & { install_command?: string | null };
export type ProviderList = { providers: Array<ProviderEntry>; install_commands?: Record<string, string> };
export type EngineInstalls = EngineInstallsWire & { install_command?: string | null };
export type { EngineTier } from "../generated/EngineTier";
export type { FileDiff } from "../generated/FileDiff";
export type { FsEntry } from "../generated/FsEntry";
export type { FsListing } from "../generated/FsListing";
export type { CloneJob } from "../generated/CloneJob";
export type { IncomingCommit } from "../generated/IncomingCommit";
export type { LibraryStatus } from "../generated/LibraryStatus";
export type { LibraryUpdateResult } from "../generated/LibraryUpdateResult";
export type { Mentions } from "../generated/Mentions";
export type { ModelInfo } from "../generated/ModelInfo";
export type { ModelOption } from "../generated/ModelOption";
export type { PermissionMode } from "../generated/PermissionMode";
export type { Project } from "../generated/Project";
export type { ProjectRemoval } from "../generated/ProjectRemoval";
export type { QueuedMessage } from "../generated/QueuedMessage";
export type { Run } from "../generated/Run";
export type { RunState } from "../generated/RunState";
export type { ServerInfo } from "../generated/ServerInfo";
export type { BrowserProfile } from "../generated/BrowserProfile";
export type { PickedElement } from "../generated/PickedElement";
export type { ShellAction } from "../generated/ShellAction";
export type { ShellEvent } from "../generated/ShellEvent";
export type { ShellStatus } from "../generated/ShellStatus";
export type { IdeDockState } from "../generated/IdeDockState";
export type { IdeFileLocation } from "../generated/IdeFileLocation";
export type { IdeMode } from "../generated/IdeMode";
export type { IdeOpenFileRequest } from "../generated/IdeOpenFileRequest";
export type { IdeSelectionHandoff } from "../generated/IdeSelectionHandoff";
export type { IdeStatus } from "../generated/IdeStatus";
export type { SetIdeMode } from "../generated/SetIdeMode";
export type { ServerSettings } from "../generated/ServerSettings";
export type { SlashCommand } from "../generated/SlashCommand";
export type { TargetStatus } from "../generated/TargetStatus";
export type { Thread } from "../generated/Thread";
export type { UpdateStatus } from "../generated/UpdateStatus";
export type { UpdateThread } from "../generated/UpdateThread";
export type { VersionSupport } from "../generated/VersionSupport";
export type { WorkspaceSetup } from "../generated/WorkspaceSetup";
export type { WorkspaceStatus } from "../generated/WorkspaceStatus";

/** ts-rs maps i64 to bigint, but JSON.parse produces a number. */
type Int64AsNumber<T, K extends keyof T> = Omit<T, K> & { [P in K]: number };

export type WireThreadEvent = Int64AsNumber<ThreadEvent, "seq">;

/** The generated JSON type, reached without naming its path under `crates`. */
export type JsonValue = ApprovalWire["detail"];

/** Deeply, every i64 as JSON.parse delivers it. */
export type Wired<T> = T extends bigint
  ? number
  : T extends (infer U)[]
    ? Wired<U>[]
    : T extends object
      ? { [K in keyof T]: Wired<T[K]> }
      : T;

export type DeviceUsageSummary = {
  device_id: string;
  device_name: string;
  os: string;
  is_self: boolean;
  scanned_at: string;
  total_tokens: number;
  total_cost: number | null;
  engines: string[];
};

export type UsageReport = Omit<Wired<UsageReportWire>, "engines"> & {
  engines: EngineUsage[];
  devices?: DeviceUsageSummary[];
  selected_device?: string;
};
export type UsageScanProgress = Wired<UsageScanProgressWire>;
export type UsageRequestRow = Wired<UsageRequestRowWire>;
export type UsageRequestPage = Wired<UsageRequestPageWire>;
export type UsageSessionRow = Wired<UsageSessionRowWire>;
export type UsageSessionPage = Wired<UsageSessionPageWire>;
export type AgentUsage = Wired<AgentUsageWire>;
export type AgentUsagePage = Wired<AgentUsagePageWire>;
export type EngineBilledRead = Wired<EngineBilledReadWire>;
export type EngineUsage = Wired<EngineUsageWire> & { billed_cents?: number; billed_read?: EngineBilledRead };
export type ModelUsage = Wired<ModelUsageWire>;
export type LimitsOverview = Omit<Wired<LimitsOverviewWire>, "engines"> & {
  engines: EngineLimits[];
};
export type EngineLimits = Wired<EngineLimitsWire> & { billed_cents?: number };

export type CursorAuthState = "logged_in" | "logged_out" | "api_key" | "pending";
export type CursorAuthSource = "browser" | "env" | "none";

export interface CursorAuthStatus {
  status: CursorAuthState;
  source: CursorAuthSource;
  instance_id?: string;
  email?: string;
  backend_url?: string;
  api_key_expires_at_ms?: number;
  login_url?: string;
}

export interface CursorAuthLoginRequest {
  instance_id?: string;
  open_browser?: boolean;
}

export interface CursorAuthLoginStart {
  status: "pending" | "logged_in";
  instance_id?: string;
  login_url?: string;
  email?: string;
}

export interface CursorAuthLogoutResponse {
  status: "logged_out";
  cleared: boolean;
  stopped: number;
  instance_id?: string;
}

export interface CursorAuthCancelResponse {
  cancelled: boolean;
  instance_id?: string;
}
export type EngineTools = Wired<EngineToolsWire>;
export type { ToolEntry } from "../generated/ToolEntry";
export type { ToolGroup } from "../generated/ToolGroup";
export type { ToolState } from "../generated/ToolState";
export type PullRequest = Wired<PullRequestWire>;
export type PullRequestDetail = Wired<PullRequestDetailWire>;
export type PullGuideState = Wired<PullGuideStateWire>;
export type PullGuide = NonNullable<PullGuideState["guide"]>;
export type { PullGuideStop } from "../generated/PullGuideStop";
export type AskedAboutStop = Wired<AskedAboutStopWire>;
export type PullDetailsRequest = Wired<PullDetailsRequestWire>;
export type PullDetailsResponse = Wired<PullDetailsResponseWire>;
export type PullList = Wired<PullListWire>;
export type PullListEntry = Wired<PullListEntryWire>;
export type PullCheck = Wired<PullCheckWire>;
export type { PullCheckLog } from "../generated/PullCheckLog";
export type PullConversation = Wired<PullConversationWire>;
export type PullFile = Wired<PullFileWire>;
export type PullComment = Wired<PullCommentWire>;
export type PullThread = Wired<PullThreadWire>;
export type PullStack = Wired<PullStackWire>;
export type PullWatch = Wired<PullWatchWire>;
export type PullBulkResult = Wired<PullBulkResultWire>;
export type ReviewLineComment = Wired<ReviewLineCommentWire>;
export type { MergePull } from "../generated/MergePull";
export type { PullCandidate } from "../generated/PullCandidate";
export type { PullCheckout } from "../generated/PullCheckout";
export type { UpdatePull } from "../generated/UpdatePull";
export type PullTimelineEvent = Wired<PullTimelineEventWire>;
export type { ForgeStatus } from "../generated/ForgeStatus";
export type { EditorInfo } from "../generated/EditorInfo";
export type FileEntry = Wired<FileEntryWire>;
export type FileContent = Wired<FileContentWire>;
export type OutsideFile = Wired<OutsideFileWire>;
export type { Checkpoint } from "../generated/Checkpoint";
export type { ProjectFileView } from "../generated/ProjectFileView";
export type { Question } from "../generated/Question";
export type { QuestionRequest } from "../generated/QuestionRequest";
export type { SearchHit } from "../generated/SearchHit";
export type { MessageSearch } from "../generated/MessageSearch";
export type { RunChanges } from "../generated/RunChanges";
export type { TerminalInfo } from "../generated/TerminalInfo";
export type { TerminalAttentionEvent } from "../generated/TerminalAttentionEvent";
export type { TerminalAttentionOpen } from "../generated/TerminalAttentionOpen";
export type Diagnostics = Wired<DiagnosticsWire>;
export type ScheduledTask = Wired<ScheduledTaskWire>;
export type { WebhookDelivery } from "../generated/WebhookDelivery";
export type { WebhookEndpoint } from "../generated/WebhookEndpoint";
export type { DependencyHealth } from "../generated/DependencyHealth";
export type { BinaryProbe } from "../generated/BinaryProbe";
export type NativeSessionCount = Wired<NativeSessionCountWire>;
export type CleanupPreview = Wired<CleanupPreviewWire>;
export type { WebhookAddress } from "../generated/WebhookAddress";
export type { TaskRun } from "../generated/TaskRun";
export type { WebhookFilter } from "../generated/WebhookFilter";
export type { KeybindingsView } from "../generated/KeybindingsView";
export type { CommitInfo } from "../generated/CommitInfo";
export type { PreviewConsoleEntry } from "../generated/PreviewConsoleEntry";
export type { PreviewTab } from "../generated/PreviewTab";
export type { LocalServer } from "../generated/LocalServer";
export type { KeybindingRule } from "../generated/KeybindingRule";
export type { PreferenceView } from "../generated/PreferenceView";
export type { GateHistoryOutcome } from "../generated/GateHistoryOutcome";
export type { GateHistoryCounts } from "../generated/GateHistoryCounts";
export type { GateHistoryEntry as GateHistoryEntryWire } from "../generated/GateHistoryEntry";
export type { GateHistoryErrorNotice } from "../generated/GateHistoryErrorNotice";
export type { GateHistorySummary as GateHistorySummaryWire } from "../generated/GateHistorySummary";
export type { PluginGroup } from "../generated/PluginGroup";
export type { PluginDescriptor } from "../generated/PluginDescriptor";
export type { PluginToggleRequest } from "../generated/PluginToggleRequest";
export type { PluginsOverview } from "../generated/PluginsOverview";
export type { ComputerMode } from "../generated/ComputerMode";
export type { ComputerUseConfig } from "../generated/ComputerUseConfig";
export type { ComputerStatus } from "../generated/ComputerStatus";
export type { ComputerAction } from "../generated/ComputerAction";
export type { ComputerResult } from "../generated/ComputerResult";
export type { AppConsentDecision } from "../generated/AppConsentDecision";
export type { AppConsentGrant } from "../generated/AppConsentGrant";
export type { UpsertAppConsentGrantRequest } from "../generated/UpsertAppConsentGrantRequest";
export type { SystemPermissionStatus } from "../generated/SystemPermissionStatus";
export type { ComputerHistoryEntry } from "../generated/ComputerHistoryEntry";
export type { VoiceEngineKind } from "../generated/VoiceEngineKind";
export type { LiveTalkerProvider } from "../generated/LiveTalkerProvider";
export type { VoiceInputMode } from "../generated/VoiceInputMode";
export type { VoiceConfig } from "../generated/VoiceConfig";
export type { VoiceStatus } from "../generated/VoiceStatus";
export interface RunningDesktopApp {
  id: string;
  name: string;
  pid: number;
  bundle_id?: string | null;
  is_active: boolean;
  icon_data_url?: string | null;
}

export type ComputerPermissionPane = "accessibility" | "screen_recording" | "microphone";

export interface ComputerHelperRestartResult {
  installed: boolean;
  staged?: boolean;
  running: boolean;
  pid?: number | null;
  bundle_id?: string | null;
  bundle_path?: string | null;
  ad_hoc_signed?: boolean | null;
  error?: string | null;
}

export type {
  LiveTalkerAudioRequest,
  LiveTalkerIngestResponse,
  LiveTalkerInterruptResponse,
  LiveTalkerMuteRequest,
  LiveTalkerMuteResponse,
  LiveTalkerStartRequest,
  LiveTalkerStatus,
  LiveTalkerStopResponse,
  LiveTalkerStreamEvent,
  LiveTalkerTranscriptRequest,
  LiveVoiceStreamHandlers,
  VoiceCatalogPreset,
  VoiceCatalogResponse,
  VoicePreviewRequest,
  VoicePreviewResponse,
  VoiceStartRequest,
  VoiceStartResponse,
  VoiceStopResponse,
  VoiceTranscriptEvent,
} from "./endpoints/voice";