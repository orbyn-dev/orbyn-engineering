// Front door: the UI store, its saved preferences and the theme applier.
export { fileName, fileTabId, issueTabLabel, parseFileTab, type FileTarget } from "./fileTab";
export { applyTheme, resolveTheme } from "./theme";
export { useUi } from "./store";
export { defaults as defaultPrefs } from "./defaults";
export {
  DEFAULT_SIDEBAR_WIDTH,
  DRAFT_LAYOUT,
  LAYOUT_CHOICES,
  RIGHT_TAB_IDS,
  cleanTabs,
  type ContextTab,
  type CrewNotificationTriggers,
  type EnvironmentIdentification,
  type LayoutChoice,
  type PaletteStart,
  type RightTab,
  type BuiltinTab,
  type FileTabId,
  type BotTab,
  type LeftBarView,
  isFileTab,
  isBotTab,
  botTabId,
  parseBotTab,
  isDynamicTab,
  defaultOrder,
  isPanelTab,
  type StashedPrompt,
  type ThemeChoice,
  type ThreadLayout,
  type ThreadNavigationOrigin,
  type ToastAction,
  type ToastOptions,
  type ToastKind,
  type Typography,
} from "./types";
