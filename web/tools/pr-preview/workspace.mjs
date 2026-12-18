import { crewQuoteFrames } from "./crewQuoteFrames.mjs";
import { crewSessionFrames } from "./crewSessionFrames.mjs";
import { crewRound15Frames } from "./crewRound15Frames.mjs";
import { crewRound16Frames } from "./crewRound16Frames.mjs";
import { crewWorkflowFrames } from "./crewWorkflowFrames.mjs";
import { crewCompactionFrames } from "./crewCompactionFrames.mjs";
import { crewSessionProgressFrames } from "./frames/crewSessionProgressFrames.mjs";
import { providerFrames } from "./providerFrames.mjs";
import { providerConfigOwnershipFrames } from "./frames/providerConfigOwnershipFrames.mjs";
import { providerModelFavouritesFrames } from "./frames/providerModelFavouritesFrames.mjs";
import { providerModelCapabilitiesFrames } from "./frames/providerModelCapabilitiesFrames.mjs";
import { providerMcpPermissionsFrames } from "./frames/providerMcpPermissionsFrames.mjs";
import { providerCodexPolicyFrames } from "./frames/providerCodexPolicyFrames.mjs";
import { providerCodexMcpFrames } from "./frames/providerCodexMcpFrames.mjs";

export const workspaceFrames = {
  ...providerFrames,
  ...providerConfigOwnershipFrames,
  ...providerModelFavouritesFrames,
  ...providerModelCapabilitiesFrames,
  ...providerMcpPermissionsFrames,
  ...providerCodexPolicyFrames,
  ...providerCodexMcpFrames,
  ...crewSessionFrames,
  ...crewRound15Frames,
  ...crewRound16Frames,
  ...crewWorkflowFrames,
  ...crewCompactionFrames,
  ...crewSessionProgressFrames,
  ...crewQuoteFrames,
  // Engineering workspace, pass 617.
  "chat-empty": { route: "#/new/p-app" },
  "chat-history": { route: "#/threads/t-done" },
  "chat-approval": { route: "#/threads/t-approval" },
  "narrow-chat": { route: "#/new/p-app", width: 390 },
  "preferences": { route: "#/settings/appearance" },
  "preferences-chat": { route: "#/settings/chat" },
  "inbox": { route: "#/crew/inbox?project=p-app", scenario: "crew" },
  "crew-team": { route: "#/crew/team", scenario: "crew" },
  "work-reviews": { route: "#/pulls" },
  "work-issues": { route: "#/issues" },
  "work-scheduled": { route: "#/tasks" },
  "code-empty": { route: "#/new/p-app", steps: [{ do: "click", role: "button", name: "Code", exact: true }] },
  "account": { route: "#/settings/account" },
  "first-run": { route: "#/", scenario: "first-run" },
  "archive": { route: "#/archive" },
};
