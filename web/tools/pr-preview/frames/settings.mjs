// DEVELOPMENT ONLY. Preview frames for the Settings pages, spread into the catalog.
import { click } from "../crewSessionFrames.mjs";

export const settingsFrames = {
  // Settings: one page for each section.
  "s-general": { route: "#/settings/general" },
  "settings-connect-planner": { route: "#/settings/general", steps: [{ do: "hover", role: "button", name: "Create code" }] },
  "settings-connect-planner-code": { route: "#/settings/general", steps: [click("button", "Create code")] },
  "settings-connect-planner-connected": { route: "#/settings/general", steps: [click("button", "Create code"), click("button", "Done")] },
  "settings-connect-planner-narrow": { route: "#/settings/general", width: 400, steps: [click("button", "Create code")] },
  "s-appearance": { route: "#/settings/appearance" },
  "s-chat": { route: "#/settings/chat" },
  "s-diffs": { route: "#/settings/diffs" },
  "s-keybindings": { route: "#/settings/keybindings" },
};
