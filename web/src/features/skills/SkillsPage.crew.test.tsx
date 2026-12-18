import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { Project } from "../../api/types";
import type { SkillPackStatus } from "../../generated/SkillPackStatus";
import { useWorkspace } from "../../product/state/workspace";
import { moment, PROPOSED_GROUP_NOTE } from "../crew";
import { SkillsPage } from "./SkillsPage";
import { CREW_BOT_ROLES, crewBotRoleLabel, inferSkillBotRoles } from "./crewSkills";
import { resetSkillsStore } from "./skillsStore";

/** The design's sample SKILL.md, as the proposal read carries it. */
const SKILL_TEXT = [
  "---",
  "name: redirect-checks",
  'description: "Check where a redirect or returnTo link goes before changing code that follows it."',
  "---",
  "",
  "# Redirect checks",
  "",
  "Use when a task changes how the app follows a redirect or a returnTo link.",
  "",
  "1. Keep the target inside the app.",
  "2. Drop a returnTo that points to another host.",
  "3. Before renaming a helper that builds returnTo links, look for old links that still use it.",
  "",
  "Filled in from a fixed template, using 3 lessons from orbyn-engineering.",
].join("\n");

const project = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;

const proposal = (over: Record<string, unknown> = {}) => {
  const one = {
    id: "prop-redirect-checks",
    repo: "p-app",
    state: "open",
    text: SKILL_TEXT,
    lessons: [
      { id: "les-returnto", evidence: [{ kind: "task", id: "5b2d8a3" }, { kind: "task", id: "91c4e07" }] },
      { id: "les-navcleanup", evidence: [{ kind: "task", id: "8c1d4f6" }] },
      { id: "les-loginlink", evidence: [{ kind: "task", id: "3e6a9b0" }, { kind: "task", id: "6d2f8a1" }] },
    ],
    can_approve: true,
    skill: null,
    rev: 1,
    created_at: "2026-11-07T16:31:00Z",
    approved_at: null,
    ...over,
  };
  return one.state === "approved" && one.approved_at === null
    ? { ...one, approved_at: "2026-11-07T16:33:00Z" }
    : one;
};

const catalog: SkillPackStatus = {
  version: "123",
  digest: "123",
  signature_valid: true,
  source: "/library",
  skills: [
    { name: "architect", category: "Engineering practice", description: "Shape contracts", enabled: true },
    { name: "design-review", category: "Product design", description: "Inspect interfaces", enabled: true },
    { name: "tdd", category: "Engineering practice", description: "Write the test first", enabled: true },
  ],
};

type Answer = { status: number; body?: unknown } | "never";
let calls: string[] = [];
let answers: { preview?: Answer; proposals?: Answer };

function stubFetch() {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = String(input);
      calls.push(url);
      if (url.includes("/api/crew/preview")) return json(answers.preview ?? { status: 200, body: { enabled: true } });
      if (url.includes("/api/crew/skill-proposals?")) return json(answers.proposals ?? { status: 200, body: { proposals: [] } });
      return json({ status: 404, body: { code: "not_found", message: "No such route." } });
    }),
  );
}
const json = (answer: Answer) => {
  if (answer === "never") return new Promise<Response>(() => undefined) as unknown as Response;
  return new Response(answer.body === undefined ? null : JSON.stringify(answer.body), { status: answer.status });
};

beforeEach(() => {
  calls = [];
  answers = {};
  resetSkillsStore();
  vi.spyOn(api, "skills").mockResolvedValue(catalog);
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  stubFetch();
  window.location.hash = "#/skills";
});
afterEach(() => {
  vi.restoreAllMocks();
});

it("draws no Crew group when the service has no skill-proposal routes", async () => {
  answers.proposals = { status: 404, body: { code: "not_found", message: "Not found" } };
  render(<SkillsPage />);
  expect(await screen.findByRole("button", { name: /architect/ })).toBeInTheDocument();
  await waitFor(() => expect(calls.some((url) => url.includes("/api/crew/skill-proposals?"))).toBe(true));
  expect(screen.queryByRole("heading", { name: /^Proposed/ })).toBeNull();
  expect(screen.queryByRole("heading", { name: /^Added from lessons/ })).toBeNull();
  expect(screen.queryByText(/Nothing added from lessons yet\./)).toBeNull();
  expect(screen.getByText("3 built in")).toBeInTheDocument();
});

it("draws no Crew group while Crew Preview is off", async () => {
  answers.preview = { status: 404, body: { code: "not_found", message: "Not found" } };
  answers.proposals = { status: 200, body: { proposals: [proposal()] } };
  render(<SkillsPage />);
  expect(await screen.findByRole("button", { name: /architect/ })).toBeInTheDocument();
  await waitFor(() => expect(calls.some((url) => url.includes("/api/crew/preview"))).toBe(true));
  expect(calls.some((url) => url.includes("/api/crew/skill-proposals?"))).toBe(false);
  expect(screen.queryByRole("heading", { name: /^Proposed/ })).toBeNull();
  expect(screen.getByText("3 built in")).toBeInTheDocument();
});

it("draws a proposal waiting for the person as a Proposed card, and Review opens its page", async () => {
  answers.proposals = { status: 200, body: { proposals: [proposal()] } };
  const user = userEvent.setup();
  render(<SkillsPage />);
  expect(await screen.findByRole("heading", { name: /^Proposed/ })).toBeInTheDocument();
  expect(screen.getByText("3 built in · 1 proposed")).toBeInTheDocument();
  const card = screen.getByRole("region", { name: "Proposed skill redirect-checks" });
  expect(within(card).getByText("redirect-checks")).toBeInTheDocument();
  expect(
    within(card).getByText("Check where a redirect or returnTo link goes before changing code that follows it."),
  ).toBeInTheDocument();
  expect(within(card).getByText("Proposed")).toBeInTheDocument();
  expect(within(card).getByText("From 3 lessons · Personal")).toBeInTheDocument();
  expect(screen.getByText(PROPOSED_GROUP_NOTE)).toBeInTheDocument();
  await user.click(within(card).getByRole("button", { name: "Review" }));
  expect(window.location.hash).toBe("#/settings/crew/lessons/proposal?repo=p-app&id=prop-redirect-checks");
});

it("lists a skill approved from lessons under Added from lessons, as Personal", async () => {
  answers.proposals = {
    status: 200,
    body: { proposals: [proposal({ state: "approved", skill: { name: "redirect-checks" }, rev: 2 })] },
  };
  const user = userEvent.setup();
  render(<SkillsPage />);
  expect(await screen.findByRole("heading", { name: /^Added from lessons/ })).toBeInTheDocument();
  expect(screen.getByText("3 built in · 1 added from lessons")).toBeInTheDocument();
  const group = screen.getByRole("heading", { name: /^Added from lessons/ }).closest(".skills-group") as HTMLElement;
  expect(within(group).getByText("1")).toBeInTheDocument();
  expect(
    within(group).getByText("Approved from project lessons on this device."),
  ).toBeInTheDocument();
  expect(within(group).getByRole("link", { name: "redirect-checks" })).toHaveAttribute("href", "#/skills/redirect-checks");
  expect(within(group).getByText("Personal")).toBeInTheDocument();
  expect(within(group).getByText(/From 3 lessons in/)).toBeInTheDocument();
  await user.click(within(group).getByRole("button", { name: "orbyn-engineering" }));
  expect(window.location.hash).toBe("#/settings/crew/lessons?repo=p-app");
  expect(screen.getByRole("heading", { name: /^Built in/ })).toBeInTheDocument();
});

it("draws no Added heading or empty note when no skills are proposed or added", async () => {
  answers.proposals = { status: 200, body: { proposals: [] } };
  render(<SkillsPage />);
  expect(await screen.findByRole("heading", { name: /^Built in/ })).toBeInTheDocument();
<<<<<<< HEAD
  expect(screen.queryByText(/Nothing added from lessons yet\./)).toBeNull();
=======
  expect(
    screen.getByText("Skills you approve from Crew lessons appear here as Personal."),
  ).toBeInTheDocument();
>>>>>>> origin/main
  expect(screen.queryByRole("heading", { name: /^Added from lessons/ })).toBeNull();
  expect(screen.getByText("3 built in")).toBeInTheDocument();
});

it("draws one skill added from lessons on its own page with approval time, source lessons and read-only SKILL.md", async () => {
  window.location.hash = "#/skills/redirect-checks";
  answers.proposals = {
    status: 200,
    body: { proposals: [proposal({ state: "approved", skill: { name: "redirect-checks" }, rev: 2 })] },
  };
  render(<SkillsPage skill="redirect-checks" />);
  expect(await screen.findByText("Personal · Added from 3 lessons · All your projects")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "redirect-checks" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "What it does" })).toBeInTheDocument();
  expect(screen.getByText("Check where a redirect or returnTo link goes before changing code that follows it.")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Where it came from" })).toBeInTheDocument();
  expect(screen.getByText(`Added by you · ${moment("2026-11-07T16:33:00Z")}`)).toBeInTheDocument();
  expect(screen.getByText(/Kept on the Lessons page as Added as skill/)).toBeInTheDocument();

  const sourceList = screen.getByRole("list", { name: "Source lessons" });
  expect(within(sourceList).getAllByRole("listitem")).toHaveLength(3);
  expect(within(sourceList).getByRole("link", { name: "les-returnto" })).toHaveAttribute(
    "href",
    "#/settings/crew/lessons/lesson?repo=p-app&id=les-returnto",
  );
  expect(within(sourceList).getByRole("link", { name: "Task 5b2d8a3" })).toHaveAttribute("href", "#/crew/activity?task=5b2d8a3");
  expect(within(sourceList).getByRole("link", { name: "Task 8c1d4f6" })).toHaveAttribute("href", "#/crew/activity?task=8c1d4f6");

  const files = screen.getByRole("region", { name: "Files" });
  expect(within(files).getByRole("heading", { name: "Files" })).toBeInTheDocument();
  expect(within(files).getByText("SKILL.md")).toBeInTheDocument();
  expect(within(files).getByText("Read-only")).toBeInTheDocument();
  const code = files.querySelector("pre > code") as HTMLElement;
  expect(code).not.toBeNull();
  expect(code.textContent).toBe(SKILL_TEXT);
  expect(screen.getByRole("button", { name: "Use in a new chat" })).toBeInTheDocument();
});

it("falls back to Added by you. when approved_at is absent and renders skill text safely as plain text", async () => {
  window.location.hash = "#/skills/redirect-checks";
  const rawWithHtml = `${SKILL_TEXT}\n<img src=x onerror="alert(1)">`;
  const one = { ...proposal({ state: "approved", skill: { name: "redirect-checks" }, text: rawWithHtml, rev: 2 }), approved_at: null };
  answers.proposals = { status: 200, body: { proposals: [one] } };
  render(<SkillsPage skill="redirect-checks" />);
  expect(await screen.findByText("Added by you.")).toBeInTheDocument();
  const files = screen.getByRole("region", { name: "Files" });
  expect(files.querySelector("img")).toBeNull();
  expect(files.querySelector("pre > code")?.textContent).toBe(rawWithHtml);
});

it("keeps a just-added skill's address while its read is still running, with a loading line, not a blank page", async () => {
  window.location.hash = "#/skills/redirect-checks";
  answers.proposals = "never";
  render(<SkillsPage skill="redirect-checks" />);
  await waitFor(() => expect(calls.some((url) => url.includes("/api/crew/skill-proposals?"))).toBe(true));
  // The address is not rewritten: the proposals read has not said whether the skill exists, and the page says it is waiting.
  expect(window.location.hash).toBe("#/skills/redirect-checks");
  expect(screen.getByRole("heading", { name: "redirect-checks" })).toBeInTheDocument();
  expect(screen.getByRole("status", { name: "Loading skills" })).toBeInTheDocument();
});

it("keeps a bookmark to a skill when the Crew read failed, since a failed read proves nothing", async () => {
  window.location.hash = "#/skills/redirect-checks";
  answers.proposals = { status: 500, body: { code: "internal", message: "The service failed." } };
  render(<SkillsPage skill="redirect-checks" />);
  await waitFor(() => expect(calls.some((url) => url.includes("/api/crew/skill-proposals?"))).toBe(true));
  // Drain microtasks after the answer so the read's failure has been drawn before the address is judged.
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(window.location.hash).toBe("#/skills/redirect-checks");
});

it("rewrites a bookmark to a skill that does not exist once the Crew read answered without it", async () => {
  window.location.hash = "#/skills/redirect-checks";
  render(<SkillsPage skill="redirect-checks" />);
  await waitFor(() => expect(window.location.hash).toBe("#/skills"));
});

it("draws the Crew groups when the built-in catalog is empty", async () => {
  vi.spyOn(api, "skills").mockResolvedValue({ ...catalog, skills: [] });
  answers.proposals = { status: 200, body: { proposals: [proposal()] } };
  render(<SkillsPage />);
  expect(await screen.findByRole("heading", { name: /^Proposed/ })).toBeInTheDocument();
  expect(screen.getByRole("region", { name: "Proposed skill redirect-checks" })).toBeInTheDocument();
  expect(screen.getByText("No skills in this workspace yet.")).toBeInTheDocument();
});

it("keeps the Crew groups off a filtered page", async () => {
  answers.proposals = { status: 200, body: { proposals: [proposal()] } };
  const user = userEvent.setup();
  render(<SkillsPage />);
  expect(await screen.findByRole("heading", { name: /^Proposed/ })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Product design" }));
  expect(screen.queryByRole("heading", { name: /^Proposed/ })).toBeNull();
  expect(screen.queryByRole("heading", { name: /^Built in/ })).toBeNull();
  expect(screen.getByText("3 built in")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "All" }));
  expect(await screen.findByRole("heading", { name: /^Proposed/ })).toBeInTheDocument();
});
it("names an added skill by the service's own skill name, not the text's front matter", async () => {
  answers.proposals = {
    status: 200,
    body: {
      proposals: [
        proposal({
          state: "approved",
          skill: { name: "redirect-checks-v2" },
          rev: 2,
        }),
      ],
    },
  };
  render(<SkillsPage />);
  const group = (await screen.findByRole("heading", { name: /^Added from lessons/ })).closest(".skills-group") as HTMLElement;
  expect(within(group).getByText("redirect-checks-v2")).toBeInTheDocument();
  expect(within(group).queryByText("redirect-checks")).toBeNull();
  // The one line still comes from the SKILL.md text the proposal carries.
  expect(
    within(group).getByText("Check where a redirect or returnTo link goes before changing code that follows it."),
  ).toBeInTheDocument();
});

it("lists no added skill when the proposal carries none", async () => {
  answers.proposals = { status: 200, body: { proposals: [proposal({ state: "approved", skill: null, rev: 2 })] } };
  render(<SkillsPage />);
  expect(await screen.findByRole("heading", { name: /^Built in/ })).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: /^Added from lessons/ })).toBeNull();
<<<<<<< HEAD
  expect(screen.queryByText(/Nothing added from lessons yet\./)).toBeNull();
=======
  expect(screen.getByText("Skills you approve from Crew lessons appear here as Personal.")).toBeInTheDocument();
>>>>>>> origin/main
});

it("draws no added-skill line while a proposal waits", async () => {
  answers.proposals = { status: 200, body: { proposals: [proposal()] } };
  render(<SkillsPage />);
  expect(await screen.findByRole("heading", { name: /^Proposed/ })).toBeInTheDocument();
  expect(screen.queryByText(/Nothing added from lessons yet\./)).toBeNull();
});

it("defines the 6 persistent Crew Bot roles in canonical order with labels", () => {
  expect(CREW_BOT_ROLES).toEqual([
    { id: "chief", label: "Chief of Staff" },
    { id: "build", label: "Builder" },
    { id: "design", label: "UI/UX Designer" },
    { id: "review", label: "Reviewer" },
    { id: "qa", label: "QA / Release" },
    { id: "research", label: "Researcher" },
  ]);
  for (const role of CREW_BOT_ROLES) {
    expect(crewBotRoleLabel(role.id)).toBe(role.label);
  }
});

it("maps skills deterministically to persistent Crew Bot roles and defaults to Builder", () => {
  expect(inferSkillBotRoles({ name: "architect", description: "Shape contracts and workflow" })).toEqual(["chief"]);
  expect(inferSkillBotRoles({ name: "redirect-checks", description: "Keep redirects inside the app" })).toEqual(["build"]);
  expect(inferSkillBotRoles({ name: "orbyn-ui-design", category: "Product design", description: "Craft UX flows" })).toEqual(["design"]);
  expect(inferSkillBotRoles({ name: "interrogate", description: "Security audit and review" })).toEqual(["review"]);
  expect(inferSkillBotRoles({ name: "tdd", description: "Verify CI and release tests" })).toEqual(["qa"]);
  expect(inferSkillBotRoles({ name: "how", description: "Investigate why a subsystem behaves this way" })).toEqual(["research"]);
  expect(inferSkillBotRoles({ name: "why", description: "Trace design rationale" })).toEqual(["design", "research"]);
  expect(inferSkillBotRoles({ name: "redirect-checks", skillText: SKILL_TEXT })).toEqual(["build"]);
  expect(inferSkillBotRoles({ name: "design-review", category: "Product design", description: "Inspect interfaces" })).toEqual(["design", "review"]);
  expect(inferSkillBotRoles({ name: "custom-helper", description: "General notes on how and why this repository works" })).toEqual(["build"]);
});
