// DEVELOPMENT ONLY. Round-16 design captures for W5's Chief monitoring delivery record: the
// reachable Chief-thread SessionPanel "Monitoring record" (delivered/cleared rows + record note)
// and the Context source row. Uses the mock crew-goals t-done session view (view.monitoring).
import { click } from "./crewSessionFrames.mjs";

const scrollTo = (top) => ({ do: "scroll", selector: ".crew-sp-scroll", top });

export const crewRound16Frames = {
  // crew-monitoring-delivery: Chief SessionPanel "Monitoring record" with delivered/cleared rows + note.
  "crew-monitoring-delivery": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: [click("button", "Session panel"), scrollTo(1485)],
    wait: 1500,
  },
  // crew-monitoring-context: the same Chief SessionPanel at the Context section (monitoring source row).
  "crew-monitoring-context": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: [click("button", "Session panel"), scrollTo(620)],
    wait: 1500,
  },
};
