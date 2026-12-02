/**
 * The six tabs' bodies, split so no file grows past the architecture limit. Each pane draws only the controls the
 * service listed in `state.controls`; a control a platform cannot do is absent, never disabled.
 */
export { AccessibilityPane } from "./ToolsAccessibility";
export { AppearancePane, TextPane } from "./ToolsAppearanceText";
export { LocationPane, PermissionsPane } from "./ToolsLocationPermissions";
export { PushPaneFor } from "./ToolsPush";
export { NotVerified } from "./ToolsShared";
