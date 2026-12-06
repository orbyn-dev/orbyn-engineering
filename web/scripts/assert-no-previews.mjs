// Fails the build if a platform design screen (src/features/platform) or a Crew preview screen (src/features/crew) reached the output.
// Those screens exist only behind the dev-only __ORBYN_PREVIEWS__ flag, which is false here.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

const markers = [
  "Available with Orbyn accounts",
  "platform-notice",
  "Sign in to Orbyn",
  "sam@example.com",
  // Crew preview-only code (features/crew/autopilot/review previews): the hash route (plain and as a regex source)
  // and a frame id. The real Crew screens ship in production behind the service's own flag, so their text and
  // classes ("Crew is not connected to this app yet", ap-*, the live Review queue's crew-apq-*) are not markers.
  "preview/crew",
  "preview\\/crew",
  "mergequeue-narrow-panel",
  // Crew Designs v20 to v23 (features/crew/{escape,capacity,oracle,backtest,settings,shared}): a frame id of each group.
  // The shared stage and frame classes (cx-stage, cx-frame) are not markers: the live capacity and escape screens, which ship
  // behind crew_preview, are built on the same shared Frame, so those classes are in the production bundle by design.
  "escape-narrow-window",
  "capacity-coverage-narrow-window",
  "oracle-narrow-window",
  "backtest-narrow-window",
  "settings-crew",
  // Crew dashboard (features/crew/dashboard): a frame id and the sample client the Preview frames use. The page itself ships behind Crew Preview.
  "dash-narrow-window",
  "createCrewDashboardMock",
  // Crew Designs Flow (features/crew/flow): a frame id.
  "flow-narrow-panel",
  "needsyou-narrow-panel",
  // Engine host design preview (features/settings/engineHost): the dev-only hash route and its mock.
  "preview/engine-host",
  "createEngineHostMock",
  // Issues design preview (features/issues): the dev-only hash route and its mock.
  "preview/issues",
  "createIssuesMock",
  // Cursor thread design preview (features/cursorthread): the dev-only hash route and its mock.
  "preview/cursor-thread",
  "createCursorThreadMock",
  // Repositories design preview (features/repos): the dev-only hash route and its mock.
  "preview/repos",
  "createReposMock",
  // Devices design preview (features/devices): the dev-only hash route, its mock and its live frames.
  "preview/devices",
  "createDevicesMock",
  "createDevicesPlannedMock",
  "device-input-touch",
  // Photo conversion, transcript drop and earlier-messages design previews (features/thread/composer, features/thread/earlier): the dev-only hash routes and their mocks.
  "preview/attachments",
  "createPhotoConversionMock",
  "createTranscriptsMock",
  "preview/earlier",
  "createEarlierMock",
  // Command blocks design preview (features/panels/terminal/blocks): the dev-only hash route (plain and as a regex source), its mock and its page class.
  "preview/command-blocks",
  "preview\\/command-blocks",
  "createCommandBlocksMock",
  "cbp-drawer",
  // Execution profiles design preview (features/profiles): the dev-only hash route and its mock. The real screens ship hidden behind a client that answers 404.
  "preview/profiles",
  "createProfilesMock",
  // Personal library design preview (features/library): the dev-only hash route and its mock. The real panel ships hidden behind a client that answers 404.
  "preview/library",
  "createLibraryMock",
  // Snap Shot design preview (features/snapshot): the dev-only hash route and its shell mock. The real feature is absent until the shell answers.
  "preview/snapshot",
  "createSnapshotMock",
  // Terminal-agent attention design preview (features/panels/terminal/attention): the dev-only hash route (plain and as a regex source), its mock and its page class.
  "preview/attention",
  "preview\\/attention",
  "createAttentionMock",
  "atp-thread",
  // Connections definition & compare design previews (features/settings/connections): the dev-only hash route, preview shell and non-colliding frame id.
  // `.conn-compare-*` / `conn-compare-heading` belong to the live read-only ConnectionsSection compare grid in production.
  "preview/connections",
  "preview\\/connections",
  "conn-preview-stage",
  "conn-defs",
  // Memory design preview (features/memory): the dev-only hash route and its preview container.
  "preview/memory",
  "preview\\/memory",
  "mem-preview-root",
];
const dir = process.argv[2] ?? "dist";
const walk = (path) =>
  readdirSync(path).flatMap((name) => {
    const full = join(path, name);
    return statSync(full).isDirectory() ? walk(full) : [full];
  });

const offenders = walk(dir)
  .filter((path) => /\.(js|css|html)$/.test(path))
  .filter((path) => {
    const text = readFileSync(path, "utf8");
    return markers.some((marker) => text.includes(marker));
  });

if (offenders.length > 0) {
  console.error(`Platform preview screens found in production output: ${offenders.join(", ")}`);
  process.exit(1);
}
console.log("No platform preview screens in production output.");
