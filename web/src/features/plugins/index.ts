// Front door: the only module other features and app import from plugins.
import "../../styles/thread-panels.css";
import "../../styles/panels/panel-surface.css";
import "../../styles/panelStrip.css";
import "../../styles/pages.css";
export { PluginsPage } from "./PluginsPage";
export {
  createCompiledPanelRegistry,
  type CompiledPanelEntry,
  type PanelResolution,
} from "./pages/pluginPanelRegistry";
export { PluginAliasBanner, type PluginAliasBannerProps } from "./ui/PluginAliasBanner";
export { BrowserProfilesPanel } from "./surfaces/BrowserProfilesPanel";
export { SemStatusPanel, type SemStatusPanelProps } from "./surfaces/SemStatusPanel";
export { listBrowserProfiles } from "../../api/endpoints/plugins";
export {
  ApiFailure,
  NETWORK_ERROR,
  api,
  clearBrowserProfile,
  createBrowserProfile,
  deleteBrowserProfile,
  deviceTools,
  renameBrowserProfile,
  semStatus,
} from "./api";
export {
  PERMISSIONS_UPDATED_EVENT,
  isPermissionsBridgeAvailable,
  openPermissionPane,
  readPermissionsGuideStatus,
  resetPermissionsBridge,
  startPermissionsPoll,
  stopPermissionsPoll,
  subscribePermissionsUpdates,
  type PermissionPane,
  type PermissionPaneStatus,
  type PermissionsGuideStatus,
} from "./state/permissionsBridge";
export {
  resetPluginsStore,
  usePluginsStore,
  type PluginsState,
} from "./state/pluginsStore";
export type {
  AppConsentDecision,
  AppConsentGrant,
  ComputerAction,
  ComputerHelperRestartResult,
  ComputerHistoryEntry,
  ComputerMode,
  ComputerResult,
  ComputerStatus,
  ComputerUseConfig,
  PluginDescriptor,
  PluginGroup,
  PluginToggleRequest,
  PluginsOverview,
  SystemPermissionStatus,
  UpsertAppConsentGrantRequest,
  VoiceConfig,
  VoiceEngineKind,
  VoiceStatus,
  VoiceTranscriptEvent,
} from "../../api/types";
