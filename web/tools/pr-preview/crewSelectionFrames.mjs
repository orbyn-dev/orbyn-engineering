// DEVELOPMENT ONLY. Preview frames for Crew selection states, spread into the catalog.
const openSummary = (text) => [
  { do: "focus", selector: "summary", text },
  { do: "press", key: "Enter" },
];
export const crewSelectionFrames = {
  // Crew setup: an unmatched legacy effort asks for a replacement instead of defaulting.
  "crew-setup-needs-choice": { route: "#/crew/setup?project=p-app", scenario: "crew-needs-choice" },
  // Crew Next-Gen (Pass 614 frames): Return Briefing and Reality Compare states with mock data.
  "crew-return-briefing": {
    route: "#/crew/activity?project=p-app",
    scenario: "crew",
    steps: openSummary("While you were away"),
  },
  "crew-reality-compare": {
    route: "#/crew/activity?project=p-app",
    scenario: "crew",
    steps: [...openSummary("Project records"), ...openSummary("Compare evidence")],
  },
  "crew-reality-inspect": {
    route: "#/crew/activity?project=p-app",
    scenario: "crew",
    steps: [...openSummary("Project records"), ...openSummary("Compare evidence"), { do: "click", role: "button", name: "Inspect BTree index" }],
  },
  "crew-routine-approved": {
    route: "#/crew/activity?project=p-app",
    scenario: "crew",
    steps: [
      ...openSummary("While you were away"),
      { do: "click", role: "button", name: "Approve next step" },
      { do: "wait", ms: 600 },
    ],
  },
  "crew-feature-health": {
    route: "#/crew/activity?project=p-app",
    scenario: "crew",
    steps: [...openSummary("Project records"), ...openSummary("Feature health")],
  },
  "crew-feature-health-paused": {
    route: "#/crew/activity?project=p-app",
    scenario: "crew",
    steps: [
      ...openSummary("Project records"),
      ...openSummary("Feature health"),
      { do: "click", role: "checkbox", name: "Pause watcher" },
      { do: "wait", ms: 600 },
    ],
  },
  "crew-reality-start": {
    route: "#/crew/activity?project=p-app",
    scenario: "crew-nextgen-proposed",
    steps: [...openSummary("Project records"), ...openSummary("Compare evidence"), { do: "click", role: "button", name: "Start comparison" }],
  },
  "crew-reality-actions": {
    route: "#/crew/activity?project=p-app",
    scenario: "crew-nextgen-proposed",
    steps: [...openSummary("Project records"), ...openSummary("Compare evidence"), ...openSummary("Bind and import Counterexamples measurements")],
  },
  "crew-reality-binding": {
    route: "#/crew/activity?project=p-app",
    scenario: "crew-nextgen-proposed",
    steps: [
      ...openSummary("Project records"),
      ...openSummary("Compare evidence"),
      ...openSummary("Bind and import Counterexamples measurements"),
      { do: "fill", label: "Comparison ID", value: "cmp-1", exact: true },
      { do: "fill", label: "Comparison candidate ID for BTree index", value: "cmp-a", exact: true },
      { do: "fill", label: "Comparison candidate ID for Hash index", value: "cmp-b", exact: true },
      { do: "click", role: "button", name: "Bind comparison" },
      { do: "wait", ms: 600 },
    ],
  },
  "crew-feature-register": {
    route: "#/crew/activity?project=p-app",
    scenario: "crew-nextgen",
    steps: [
      ...openSummary("Project records"),
      ...openSummary("Feature health"),
      ...openSummary("Register feature"),
    ],
  },
  "crew-repair-proposal-inbox": { route: "#/crew/inbox?project=p-app", scenario: "crew-nextgen" },
};