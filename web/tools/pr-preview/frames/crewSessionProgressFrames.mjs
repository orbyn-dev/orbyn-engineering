// DEVELOPMENT ONLY. Round-21 S10/S4 session progress frames: worker detail durable progress + stats (present),
// absent/Unknown, crash-loop held progress, and narrow. Uses the existing crew-goals/crew/crew-crash-loop scenarios.
import { click } from "../crewSessionFrames.mjs";

const focusWorker = (text) => ({ do: "focus", selector: ".crew-sp-row", text });
// Focus (not hover) opens the detail, so after scrolling the panel the detail stays open; progress and
// stats sit below the fold in the worker detail.
const openWorkers = (scrollTop) => [click("button", "Session panel"), focusWorker("Builder"), { do: "scroll", selector: ".crew-sp-scroll", top: scrollTop }];

export const crewSessionProgressFrames = {
  // crew-session-progress: crew-goals t-done running Builder has recorded durable progress + stats; Reviewer has Unknown.
  "crew-session-progress": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: openWorkers(560),
    wait: 1600,
  },
  // crew-session-progress-absent: crew t-approval has no recorded progress or stats; every value reads Unknown.
  "crew-session-progress-absent": {
    route: "#/threads/t-approval",
    scenario: "crew",
    steps: openWorkers(500),
    wait: 1600,
  },
  // crew-session-progress-held: crew-crash-loop t-interrupted held Builder carries the persisted hold progress.
  "crew-session-progress-held": {
    route: "#/threads/t-interrupted",
    scenario: "crew-crash-loop",
    steps: openWorkers(300),
    wait: 1600,
  },
  // crew-session-progress-narrow: the present worker detail and stats at a 420 px window.
  "crew-session-progress-narrow": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    width: 420,
    steps: openWorkers(850),
    wait: 1600,
  },
};
