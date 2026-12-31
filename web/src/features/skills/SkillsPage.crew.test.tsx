import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { Project } from "../../api/types";
import type { SkillPackStatus } from "../../generated/SkillPackStatus";
import { DRAFT_KEY } from "../../product/state/draftStore";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { setViewportWidth } from "../../test-support";
import { moment, PROPOSED_GROUP_NOTE } from "../crew";
import { SkillsPage } from "./SkillsPage";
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
const json = (answer: Answer): Promise<Response> => {
  if (answer === "never") return new Promise<Response>(() => undefined);
  return Promise.resolve(new Response(answer.body === undefined ? null : JSON.stringify(answer.body), { status: answer.status }));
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
  await user.click(within(card).getByRole("button", { name: "Review: redirect-checks" }));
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
  expect(screen.queryByText(/Skills you approve from Crew lessons/)).toBeNull();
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
  expect(screen.queryByText(/Skills you approve from Crew lessons/)).toBeNull();
});

it("draws no added-skill line while a proposal waits", async () => {
  answers.proposals = { status: 200, body: { proposals: [proposal()] } };
  render(<SkillsPage />);
  expect(await screen.findByRole("heading", { name: /^Proposed/ })).toBeInTheDocument();
  expect(screen.queryByText(/Skills you approve from Crew lessons/)).toBeNull();
});

it("gives each proposed skill's Review button a distinct accessible name", async () => {
  const secondText = SKILL_TEXT.replace("name: redirect-checks", "name: safe-headers");
  answers.proposals = {
    status: 200,
    body: {
      proposals: [
        proposal({ id: "prop-1", text: SKILL_TEXT }),
        proposal({ id: "prop-2", text: secondText }),
      ],
    },
  };
  render(<SkillsPage />);
  expect(await screen.findByRole("button", { name: "Review: redirect-checks" })).toHaveTextContent("Review");
  expect(screen.getByRole("button", { name: "Review: safe-headers" })).toHaveTextContent("Review");
});

it("keeps personal skill scope, long names, breadcrumb, Back, and Use in a new chat intact on phone and desktop (UX-701)", async () => {
  const longSkill = "verify-redirect-and-returnto-targets-before-following-links-across-projects";
  const longProjectName = "very-long-workspace-project-name-for-personal-skill-draft-wrapping-checks";
  const longProject = {
    id: "p-long",
    name: longProjectName,
    trusted: true,
    is_git: true,
    path: "/fixture/long-project",
  } as Project;
  const previousDraftProject = useUi.getState().draftProject;
  const previousDraft = useUi.getState().drafts[DRAFT_KEY] ?? "";
  useWorkspace.setState({ projects: { data: [longProject], loading: false, error: null } });
  useUi.setState({ draftProject: longProject.id });
  useUi.getState().setDraft(DRAFT_KEY, "");
  answers.proposals = {
    status: 200,
    body: {
      proposals: [
        proposal({
          repo: longProject.id,
          state: "approved",
          skill: { name: longSkill },
          rev: 2,
        }),
      ],
    },
  };

  try {
    for (const width of [390, 320, 1280] as const) {
      window.location.hash = `#/skills/${longSkill}`;
      setViewportWidth(width);
      const user = userEvent.setup();
      const view = render(<SkillsPage skill={longSkill} />);

      const subtitle = await screen.findByText("Personal · Added from 3 lessons · All your projects");
      const nav = screen.getByRole("navigation", { name: "Breadcrumb" });
      expect(within(nav).getByRole("link", { name: "Skills" })).toHaveAttribute("href", "#/skills");
      expect(within(nav).getByText(longSkill)).toHaveAttribute("aria-current", "page");

      const header = view.container.querySelector(".skills-heading.skills-heading-detail") as HTMLElement;
      expect(header).not.toBeNull();
      const row = header.querySelector(".skills-heading-row") as HTMLElement;
      expect(row).not.toBeNull();
      expect(within(row).getByRole("heading", { level: 1, name: longSkill })).toHaveAttribute("data-page-title");

      expect(subtitle.parentElement).toBe(row);
      expect(subtitle).toHaveClass("skills-subtitle");

      if (width < 600) {
        const backLink = within(row).getByRole("link", { name: "Back to skills" });
        expect(backLink).toHaveAttribute("href", "#/skills");
      } else {
        expect(within(row).queryByRole("link", { name: "Back to skills" })).toBeNull();
      }

      const actions = row.querySelector(".skills-actions") as HTMLElement;
      expect(actions).not.toBeNull();
      expect(within(actions).getByText(`Draft in ${longProjectName}`)).toBeInTheDocument();
      const useButton = within(actions).getByRole("button", { name: "Use in a new chat" });
      expect(useButton).toBeInTheDocument();

      // The subtitle sits before the action container inside the heading row so it wraps before the CTA.
      expect(Boolean(subtitle.compareDocumentPosition(actions) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);
      expect(screen.getByText(/Available to all your projects on this device\./)).toBeInTheDocument();

      await user.click(useButton);
      expect(window.location.hash).toBe(`#/new/${longProject.id}`);
      expect(useUi.getState().drafts[DRAFT_KEY]).toBe(`$${longSkill} `);
      useUi.getState().setDraft(DRAFT_KEY, "");
      view.unmount();
    }

    const css = readFileSync(join(process.cwd(), "src/features/skills/skills.css"), "utf8");
    expect(css).toMatch(/\.skills-heading\.skills-heading-detail\s*\{[^}]*flex-wrap:\s*nowrap;[^}]*flex:\s*none;/s);
    expect(css).toMatch(/\.skills-heading-row\s*\{[^}]*flex-wrap:\s*wrap;[^}]*width:\s*100%;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
    expect(css).toMatch(/\.skills-crumbs\s*\{[^}]*flex-wrap:\s*wrap;[^}]*width:\s*100%;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
    expect(css).toMatch(/\.skills-subtitle\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s);
  } finally {
    setViewportWidth(1200);
    useUi.setState({ draftProject: previousDraftProject });
    useUi.getState().setDraft(DRAFT_KEY, previousDraft);
  }
});
