// Front door of the Crew feature: the only module outside crew imports from it.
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
  resolveConfiguredFaceStyle,
  resolveEffectiveRoles,
  useCrewProfiles,
  type CrewGlobalDefaults,
  type CrewRoleConfig,
  type CrewThreadMode,
  type ProjectCrewProfile,
  type ProjectSetupStatus,
} from "./home/crewProfileStore";
export { toWireProvider } from "./home/crewProfileCodec";
export {
  getProjectCrewProfile,
  getThreadBots,
  postThreadChannel,
  probeProjectCrewProfile,
  putProjectCrewProfile,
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
  moment,
  skillText,
} from "./lessons/proposals/model";
export { EvidenceIds } from "./lessons/LessonParts";
export { useAllProposals, type AllProposalsRead } from "./lessons/proposals/useAllProposals";
export { addedProposals, openProposals } from "./lessons/proposals/useProposals";
export type { SkillProposal, SkillProposalLesson } from "./lessons/proposals/types";
export {
  BOT_FACE_STYLES,
  BOT_FACE_STYLE_IDS,
  BotFace,
  BotFaceStyleButton,
  BotStatusPill,
  CREW_MENTION_RE,
  DEFAULT_BOT_FACE_STYLE,
  DEFAULT_BOT_STATUS_LABEL,
  FaceStylePicker,
  ROLE_META,
  canonicalBotIdMatches,
  isBotFaceStyle,
  isBotFailed,
  isBotWaitingApproval,
  parseCrewSubagentMention,
  readCrewFlowCrewsSafe,
  readCrewThreadBotsSafe,
  resolveBotFaceState,
  resolveCrewSubagentBot,
  useBotSessionFocus,
  useBotStateReaction,
  type BotFaceProps,
  type BotFaceStyle,
  type BotFaceStyleButtonProps,
  type BotReaction,
  type BotReactionKind,
  type BotRole,
  type BotRoleMeta,
  type BotSessionFocusStore,
  type BotShape,
  type BotSize,
  type BotState,
  type BotStatusInput,
  type BotStatusPillProps,
  type CrewRosterEntryLike,
  type FaceStyleMeta,
  type FaceStylePickerProps,
  type FocusedBotSession,
  type ResolvedCrewSubagentBot,
  type ThreadBotsReadResult,
} from "./bot-faces";

export { PullStepWatch } from "./stepWatch/StepWatches";
export { StepWatchCard } from "./stepWatch/StepWatchCard";
export { StepWatchSetup } from "./stepWatch/StepWatchSetup";
export { useStepWatches } from "./stepWatch/useStepWatches";
export { WorkflowPlanActions } from "./workflows/WorkflowPlanActions";

export { markLiveHumanStop, markAllLiveHumanStops, clearLiveHumanStop, clearLiveHumanStopsForThread, liveHumanStopOf, subscribeLiveHumanStops, clearLiveHumanStopsForTest, useLiveHumanStop } from "./shared/liveStop";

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
