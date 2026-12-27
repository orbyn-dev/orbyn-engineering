import type { FuturesBehavior } from "../../../generated/FuturesBehavior";
import type { FuturesChoice } from "../../../generated/FuturesChoice";
import type { FuturesFixture } from "../../../generated/FuturesFixture";
import type { FuturesOperation } from "../../../generated/FuturesOperation";
import type { FuturesStatus } from "../../../generated/FuturesStatus";

export const fixtures: Record<FuturesFixture, string> = {
  theme: "Workspace theme", notifications: "Notifications", permissions: "Permissions",
};
export const events: Record<FuturesFixture, string> = {
  theme: "The company switches from Dark to Light.",
  notifications: "The team mutes notifications that used to be enabled.",
  permissions: "The organization denies access it used to allow.",
};
export const modes: Record<FuturesOperation["kind"], string> = {
  paradox: "Find a missing decision",
  rehearse: "Rehearse a policy change",
  combine: "Combine behaviors",
  stress: "Test an offline restart",
};
export const explanations: Record<FuturesOperation["kind"], string> = {
  paradox: "One person chose the setting. Another accepted the default. See whether the app can still tell them apart.",
  rehearse: "Try two storage designs. Lock the setting, restart, then remove the lock and compare what returns.",
  combine: "Select at least two requirements. See which can coexist when the device goes offline.",
  stress: "Miss one update at a time and restart twice from the same saved state. Find the first stale result.",
};
export const previewExplanations: Record<FuturesOperation["kind"], string> = {
  ...explanations,
  combine: "See which selected requirements can coexist when the device goes offline.",
};
export const behaviors: Record<FuturesBehavior, string> = {
  explicitOverride: "Keep personal choices", followPolicy: "Follow the organization default",
  offlineAccess: "Allow offline access", immediatePolicy: "Enforce policy immediately",
};
export const choices: Record<FuturesChoice, string> = {
  preserve: "Keep personal choices", policy: "Enforce the default", custom: "Describe another rule",
  defer: "Decide later", dismiss: "Dismiss this question",
};
export const statuses: Record<FuturesStatus, string> = {
  proposed: "Ready to replay", running: "Replaying", awaitingDecision: "Decision needed",
  completed: "Replay complete", inconclusive: "Inconclusive", recorded: "Decision recorded",
  deferred: "Deferred", cancelled: "Cancelled", stale: "Inputs changed",
};
