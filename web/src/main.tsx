import "@fontsource-variable/geist/wght.css";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/400-italic.css";
import "@fontsource/jetbrains-mono/500.css";
import "@fontsource/jetbrains-mono/600.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { captureToken } from "./api/token";
import { trackInputModality } from "./lib/inputModality";
import { applyTheme, useUi } from "./product/state/ui";
import "./styles/tokens.css";
import "./styles/base.css";
import "./product/ui/styles/fields-dialogs.css";
import "./product/ui/styles/popovers-toasts.css";
import "./product/ui/styles/menus-motion.css";
import "./styles/shell.css";
import "./app/shell/styles/shell-chrome.css";
import "./styles/windowFrame.css";
import "./styles/thread-ask.css";
import "./styles/composer.css";
import "./styles/thread-panels.css";
import "./styles/model-picker.css";
import "./styles/thread-home.css";
import "./styles/documents.css";
import "./styles/rich-content.css";
import "./styles/thread-overlays.css";
import "./styles/diff.css";
import "./styles/browser.css";
import "./styles/toolcalls.css";
import "./styles/detailsCard.css";
import "./styles/tools.css";
import "./styles/panelTabs.css";
import "./styles/terminalInput.css";
import "./styles/commandBlocks.css";
import "./styles/terminalAttention.css";
import "./styles/panelStrip.css";
import "./styles/review.css";
import "./styles/explorer.css";
import "./styles/editor.css";
import "./styles/pages.css";
import { registerDevMocks } from "./product/devMocks";
import "./styles/layouts.css";
import "./styles/selection.css";
import "./styles/windowsSize.css";
import { App } from "./app/App";

captureToken();
applyTheme(useUi.getState().theme);
trackInputModality();

if (__ORBYN_PREVIEWS__) {
  void import("../mock/dev/registerDevMocks")
    .then((module) => module.registerAllDevMocks())
    .catch(() => registerDevMocks({}));
}

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
