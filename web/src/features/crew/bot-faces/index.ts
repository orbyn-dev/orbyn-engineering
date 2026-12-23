export { BotFace } from "./BotFace";
export { BotStatusPill } from "./BotStatusPill";
export { useBotStateReaction } from "./useFaceMotion";
export { FaceStylePicker, type FaceStylePickerProps } from "./picker/FaceStylePicker";
export {
  BotAvatarPicker,
  type BotAvatarChange,
  type BotAvatarPickerProps,
} from "./picker/BotAvatarPicker";
export { BotFaceStyleButton, type BotFaceStyleButtonProps } from "./picker/BotFaceStyleButton";
export {
  BOT_COLOR_IDS,
  BOT_COLOR_PALETTE,
  DEFAULT_ROLE_COLOR_ID,
  contrastRatio,
  isBotColorId,
  normalizeHexColor,
  parseHexRgb,
  pickAccessibleEyeInk,
  relativeLuminance,
  resolveBotColor,
  type AccessibleEyeInk,
  type BotColorId,
  type BotColorSwatch,
  type ResolvedBotColor,
} from "./styles/palette";
export {
  BOT_SILHOUETTES,
  BOT_SILHOUETTE_IDS,
  DEFAULT_ROLE_SILHOUETTE_ID,
  VALID_BOT_FACE_SHAPES,
  isBotFaceShape,
  normalizeBotSilhouette,
  silhouetteMetaOf,
  type BotSilhouetteId,
  type BotSilhouetteMeta,
} from "./styles/silhouettes";
export {
  BOT_FACE_STYLES,
  BOT_FACE_STYLE_IDS,
  DEFAULT_BOT_FACE_STYLE,
  isBotFaceStyle,
  type FaceStyleMeta,
} from "./styles/meta";
export {
  CREW_MENTION_RE,
  canonicalBotIdMatches,
  parseCrewSubagentMention,
  resolveCrewSubagentBot,
  type CrewRosterEntryLike,
  type ResolvedCrewSubagentBot,
} from "./crewSubagent";
export { useBotSessionFocus } from "./focusStore";
export {
  readCrewFlowCrewsSafe,
  readCrewThreadBotsSafe,
  type ThreadBotsReadResult,
} from "./flowBots";
export {
  isBotFailed,
  isBotWaitingApproval,
  botFailureReason,
  botRunningActivity,
  resolveBotFaceState,
  type BotActivityKind,
  type BotFailureReason,
  type BotStatusInput,
} from "./effectiveState";
export {
  BOT_REACTION_SPECS,
  MAX_CONSUMED_BOT_REACTIONS,
  consumeBotReaction,
  consumedBotReactionCount,
  reactionFitsState,
  resetBotReactionHistory,
  resolveBotReaction,
  type BotReactionSpec,
  type ResolvedBotReaction,
} from "./reactions";
export {
  DEFAULT_BOT_STATUS_LABEL,
  ROLE_META,
  type BotAnimMode,
  type BotFaceProps,
  type BotFaceShape,
  type BotFaceStyle,
  type BotLegacyReactionKind,
  type BotReaction,
  type BotReactionDirection,
  type BotReactionInputKind,
  type BotReactionKind,
  type BotReactionSide,
  type BotRole,
  type BotRoleMeta,
  type BotSessionFocusStore,
  type BotShape,
  type BotSize,
  type BotState,
  type BotStatusPillProps,
  type FocusedBotSession,
} from "./types";
