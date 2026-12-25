import "@fontsource-variable/geist/wght.css";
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
import "./styles/thread-home.css";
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
