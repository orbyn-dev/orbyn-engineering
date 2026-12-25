// Front door of the Crew feature: the only module outside crew imports from it.
import "../../styles/thread-ask.css";
import "../../styles/thread-panels.css";
import "../../styles/panels/panel-surface.css";
import "../../styles/model-picker.css";
import "../../styles/diff.css";
import "../../styles/toolcalls.css";
import "../../styles/detailsCard.css";
import "../../styles/panelTabs.css";
import "../../styles/panelStrip.css";
import "../../styles/review.css";
import "../../styles/pages.css";
export { CrewPreview, crewPreviewRoute } from "./previews";
export { askCloseLead, type CloseOutcome } from "./lead/closeLead";
export { CloseLeadDialog } from "./lead/CloseLeadDialog";
export { useCrewNotifications } from "./notify/useCrewNotifications";
export { useCrewDigestNotification } from "./notify/useCrewDigestNotification";
export * from "./autopilot/approvals";
export { NeedsYouShared, refreshNeedsYou, useSharedNeeds } from "./needsyou/NeedsYouShared";
export {
  DEFAULT_CREW_MODEL,
  formatCrewModelLabel,
  resolveConfiguredBotAvatar,
  resolveConfiguredFaceStyle,
  resolveEffectiveRoles,
  useCrewProfiles,
  type ConfiguredBotAvatar,
  type CrewGlobalDefaults,
  type CrewRoleConfig,
  type CrewThreadMode,
  type ProjectCrewProfile,
  type ProjectSetupStatus,
} from "./home/crewProfileStore";
export { toWireProvider } from "./home/crewProfileCodec";
export { DEFAULT_CHIEF_WAKE_CEILING, effectiveChiefWakeCeiling } from "./home/execution/crewExecutionPolicy";
export {
  getProjectCrewProfile,
  getThreadBots,
  postThreadChannel,
  probeProjectCrewProfile,
  putProjectCrewProfile,
  setThreadChiefCommsMode,
  startCrewGoal,
  stopAllThreadBots,
  stopThreadBot,
  subscribeThreadChannel,
  type ThreadChannelEventKind,
  type ThreadChannelStreamHandlers,
} from "./home/crewChannelApi";
export { CrewNavRow } from "./flow/live/CrewNavRow";
export { chiefUnavailable, readChief, readDraftCrewState, type DraftChief, type DraftCrewState } from "./flow/live/chief";
export { useCrewFlag } from "./flow/live/useCrewFlag";
export { FuturesAction } from "./futures/Futures";
export { CounterexamplesAction } from "./counterexamples/CounterexamplesAction";
export { ComparisonCard } from "./counterexamples/ComparisonCard";
export { InlineFindingCard } from "./counterexamples/InlineFindingCard";
export { StartCrewDialog } from "./brief/StartCrewDialog";
export { useCrewBrief, type CrewBrief } from "./brief/useCrewBrief";
export { lineCountOf } from "./brief/model";
export { startCrewFromBrief } from "./writes/api";
export {
  botAllStopKey,
  botStopKey,
  goalStopKey,
  isPending as isPendingStop,
  jobStopKey,
  resetPendingStopsForTests,
  runPendingStop,
  usePendingStop,
  usePendingStopsRevision,
} from "./writes/pendingStops";
export { RunTab } from "./runpage/RunTab";
export { ProofFromCrewCard } from "./runpage/ProofFromCrewCard";
export { runLinkClient, setRunLinkClient, type RunLink, type RunLinkClient } from "./runpage/link";
export { crewStartDiskLow, crewStartOutcome, diskLowOf, diskSentence, floorText, freeText, isCrewStartTool, NO_WORKER_RAN, type DiskLow } from "./tool";
export { CrewToolBlock } from "./thread/CrewToolBlock";
export { CrewSummaryCard } from "./thread/CrewSummaryCard";
// Skill proposals and the skills added from lessons (KC9): the words the Skills page draws and the read it makes.
export {
  ADDED_EMPTY_LINE,
  ADDED_GROUP_NOTE,
  ALL_PROJECTS,
  AVAILABLE,
  PROPOSED_GROUP_NOTE,
  lessonsWord,
  skillText,
} from "./lessons/proposals/model";
export { moment } from "./lessons/model";
export { EvidenceIds } from "./lessons/LessonParts";
export { useAllProposals, type AllProposalsRead } from "./lessons/proposals/useAllProposals";
export { addedProposals, openProposals } from "./lessons/proposals/useProposals";
export type { SkillProposal, SkillProposalLesson } from "./lessons/proposals/types";
export {
  BOT_COLOR_IDS,
  BOT_COLOR_PALETTE,
  BOT_FACE_STYLES,
  BOT_FACE_STYLE_IDS,
  BOT_SILHOUETTES,
  BOT_SILHOUETTE_IDS,
  BotAvatarPicker,
  BotFace,
  BotFaceStyleButton,
  BotStatusPill,
  CREW_MENTION_RE,
  DEFAULT_BOT_FACE_STYLE,
  DEFAULT_BOT_STATUS_LABEL,
  DEFAULT_ROLE_COLOR_ID,
  DEFAULT_ROLE_SILHOUETTE_ID,
  FaceStylePicker,
  ROLE_META,
  canonicalBotIdMatches,
  contrastRatio,
  isBotColorId,
  isBotFaceShape,
  isBotFaceStyle,
  isBotFailed,
  isBotWaitingApproval,
  normalizeBotSilhouette,
  parseCrewSubagentMention,
  pickAccessibleEyeInk,
  readCrewFlowCrewsSafe,
  readCrewThreadBotsSafe,
  relativeLuminance,
  resolveBotColor,
  resolveBotFaceState,
  resolveCrewSubagentBot,
  silhouetteMetaOf,
  useBotSessionFocus,
  useBotStateReaction,
  type AccessibleEyeInk,
  type BotAvatarChange,
  type BotAvatarPickerProps,
  type BotColorId,
  type BotColorSwatch,
  type BotFaceProps,
  type BotFaceShape,
  type BotFaceStyle,
  type BotFaceStyleButtonProps,
  type BotReaction,
  type BotReactionKind,
  type BotRole,
  type BotRoleMeta,
  type BotSessionFocusStore,
  type BotShape,
  type BotSilhouetteId,
  type BotSilhouetteMeta,
  type BotSize,
  type BotState,
  type BotStatusInput,
  type BotStatusPillProps,
  type CrewRosterEntryLike,
  type FaceStyleMeta,
  type FaceStylePickerProps,
  type FocusedBotSession,
  type ResolvedBotColor,
  type ResolvedCrewSubagentBot,
  type ThreadBotsReadResult,
} from "./bot-faces";

export { PullStepWatch } from "./stepWatch/StepWatches";
export { StepWatchCard } from "./stepWatch/StepWatchCard";
export { StepWatchSetup } from "./stepWatch/StepWatchSetup";
export { useStepWatches } from "./stepWatch/useStepWatches";
export { WorkflowPlanActions } from "./workflows/WorkflowPlanActions";

export { markLiveHumanStop, markAllLiveHumanStops, clearLiveHumanStop, clearLiveHumanStopsForThread, liveHumanStopOf, subscribeLiveHumanStops, clearLiveHumanStopsForTest, useLiveHumanStop, useLiveHumanStopsRevision } from "./shared/liveStop";

export * from "./shared/continuityCopy";

export {
  PARALLEL_UNIT_LABELS,
  classifyParallelState,
  formatOverlapDuration,
  hasRecordedEvidence,
  summarizeGoalParallelism,
  summarizeSessionParallelism,
  type DependencyChainNode,
  type ParallelUnitState,
  type SessionParallelSummary,
} from "./home/goalOverlap";
