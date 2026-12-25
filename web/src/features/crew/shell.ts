// Slim shell-safe Crew entrypoint used by app/shell so initial boot avoids pulling the full Crew barrel.
export { BotFace } from "./bot-faces/BotFace";
export {
  parseCrewSubagentMention,
  resolveCrewSubagentBot,
  type CrewRosterEntryLike,
  type ResolvedCrewSubagentBot,
} from "./bot-faces/crewSubagent";
export { resolveBotFaceState, type BotStatusInput } from "./bot-faces/effectiveState";
export { readCrewFlowCrewsSafe, readCrewThreadBotsSafe, type ThreadBotsReadResult } from "./bot-faces/flowBots";
export { useBotSessionFocus } from "./bot-faces/focusStore";
export { DEFAULT_BOT_FACE_STYLE, isBotFaceStyle } from "./bot-faces/styles/meta";
export {
  DEFAULT_BOT_STATUS_LABEL,
  type BotFaceShape,
  type BotFaceStyle,
  type BotRole,
  type BotShape,
  type BotState,
} from "./bot-faces/types";
export { useBotStateReaction } from "./bot-faces/useFaceMotion";
export {
  resolveConfiguredBotAvatar,
  resolveConfiguredFaceStyle,
  resolveEffectiveRoles,
  useCrewProfiles,
  type ConfiguredBotAvatar,
} from "./home/crewProfileStore";
export { useCloseLead, type CloseOutcome } from "./lead/closeLead";
