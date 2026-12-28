import { mockSmartDraft } from "../voice/__tests__/smart/smartFixture";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ApiFailure, api } from "../../api/client";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import type { EngineStatus, Project, Thread } from "../../api/types";
import { DRAFT_KEY, useDraftStore } from "../../product/state/draftStore";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { useDictationStore, useLiveVoiceCallStore, useVoiceStore } from "../voice";
import { useSnapshot } from "../snapshot";
import { DraftView } from "./DraftView";
import { useDraftModelDefaults } from "./useDraftModelDefaults";

vi.mock("../../product/shell/shortcuts", async (original) => ({ ...(await original<typeof import("../../product/shell/shortcuts")>()), useCommand: () => undefined }));
vi.mock("../workspace/app-chrome/GitHubStarPrompt", () => ({ recordUserPrompt: () => undefined }));
vi.mock("./useDraftCheckout", () => ({ useDraftCheckout: () => ({ worktree: null, setWorktree: () => undefined, loading: false, error: null }) }));
vi.mock("./useDraftModelDefaults", () => ({ useDraftModelDefaults: vi.fn() }));
vi.mock("../repos", async (original) => ({ ...(await original<typeof import("../repos")>()), useRepos: () => ({ view: null }) }));
const noDefaults = {
  installed: [],
  engine: null,
  model: null,
  effort: null,
  loading: false,
  error: null,
  explicit: false,
  overridden: false,
  choose: () => undefined,
  reload: () => undefined,
};

let mock: MockApi;
beforeEach(() => {
  // The real model store reads the lists the composer's picker asks for; the service is the only fake.
  window.location.hash = "#/new";
  mock = installMockFetch();
  vi.mocked(useDraftModelDefaults).mockReturnValue(noDefaults);
  useVoiceStore.getState().reset();
  useDictationStore.getState().reset();
  useLiveVoiceCallStore.getState().reset();
  useDraftStore.setState({ files: [], snapShots: [], launch: null, missingAttachments: false });
  useUi.getState().setDraft(DRAFT_KEY, "");
});

afterEach(() => {
  for (const id of ["a", "Beta"]) localStorage.removeItem("orbyn.voice.smart.v1." + id);
  vi.restoreAllMocks();
});

it("keeps the draft frame mounted and unseen until projects and engines arrive, so nothing shifts", () => {
  useWorkspace.setState({ projects: { data: null, loading: true, error: null }, engines: { data: null, loading: true, error: null } });
  render(<DraftView projectId={null} />);
  const frame = document.querySelector(".draft-layout");
  const composer = screen.getByRole("textbox", { name: "Message" });
  expect(frame).toHaveAttribute("data-pending");
  expect(document.querySelector(".draft-main")).toBeInTheDocument();

  act(() => {
    useWorkspace.setState({
      projects: { data: [{ id: "a", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
      engines: { data: [{ id: "codex", name: "Codex", installed: true } as EngineStatus], loading: false, error: null },
    });
  });
  expect(document.querySelector(".draft-layout")).toBe(frame);
  expect(frame).not.toHaveAttribute("data-pending");
  expect(screen.getByRole("textbox", { name: "Message" })).toBe(composer);
  expect(composer).toHaveFocus();
});

it("leaves the focus where a person put it while projects and engines were still arriving", () => {
  useWorkspace.setState({ projects: { data: null, loading: true, error: null }, engines: { data: null, loading: true, error: null } });
  const row = document.createElement("button");
  row.textContent = "A thread row in the sidebar";
  document.body.append(row);
  render(<DraftView projectId={null} />);
  row.focus();
  act(() => {
    useWorkspace.setState({
      projects: { data: [{ id: "a", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
      engines: { data: [{ id: "codex", name: "Codex", installed: true } as EngineStatus], loading: false, error: null },
    });
  });
  expect(row).toHaveFocus();
  row.remove();
});

it("shows the visible Unmanaged word on the draft's engine chip and in place of the permission control", () => {
  const kiro = {
    id: "kiro", name: "Kiro", installed: true, tier: "acp",
    capabilities: { managed: false, permission_modes: ["supervised"], approvals: false, skill_delivery: [] },
  } as unknown as EngineStatus;
  // The engine's own list names it, so the chip's accessible name is the engine's like the mocked list's was.
  mock.setEngineModels("kiro", [{ id: "kiro-default", label: "Kiro", description: null, is_default: true, custom: false, options: [] }]);
  vi.mocked(useDraftModelDefaults).mockReturnValue({
    ...noDefaults,
    installed: [kiro],
    engine: kiro,
  });
  useWorkspace.setState({
    projects: {
      data: [{ id: "a", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project],
      loading: false,
      error: null,
    },
    engines: { data: [kiro], loading: false, error: null },
    threads: {},
    managed: { data: null, loading: false, error: null },
  });
  render(<DraftView projectId="a" />);
  expect(screen.getByRole("button", { name: "Kiro Unmanaged" })).toHaveTextContent("Unmanaged");
  expect(screen.getAllByText("Unmanaged").length).toBeGreaterThanOrEqual(2);
  expect(screen.getByText("Orbyn cannot ask before Kiro acts.")).toBeVisible();
  expect(screen.queryByRole("button", { name: /^Permissions:/ })).toBeNull();
});

it("makes the heading's project name a real switcher: tabbable, marked as a picker, opened with Enter", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({
    projects: { data: [{ id: "a", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
    engines: { data: [], loading: false, error: null },
    threads: {},
    managed: { data: null, loading: false, error: null },
  });
  render(<DraftView projectId="a" />);
  const hero = screen.getByRole("button", { name: "Fixture" });
  expect(hero).toHaveAttribute("aria-haspopup", "listbox");
  expect(hero).toHaveAttribute("aria-expanded", "false");
  // The designs draw a picker with a down chevron; the button carries it and it stays out of the accessible name.
  expect(hero.querySelector("svg")).not.toBeNull();
  hero.focus();
  expect(hero).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(await screen.findByRole("listbox", { name: "Projects" })).toBeVisible();
  expect(hero).toHaveAttribute("aria-expanded", "true");
});

it("draws an engine value that is not a control as a span, so it is neither tabbable nor a button", () => {
  useWorkspace.setState({
    projects: { data: [{ id: "a", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
    engines: { data: [], loading: false, error: null },
    threads: {},
    managed: { data: null, loading: false, error: null },
  });
  render(<DraftView projectId="a" />);
  // With no engine installed the composer shows "No engine": a value, not something to press.
  const value = screen.getByText("No engine");
  expect(value.classList.contains("composer-control")).toBe(true);
  expect(value.closest("button")).toBeNull();
  expect(value.closest("[tabindex]")).toBeNull();
  expect(screen.queryByRole("button", { name: /No engine/ })).toBeNull();
});

it("new-thread: asks what to build in the project, offers the suggestions, the message box, the checkout and the access mode", async () => {
  useWorkspace.setState({
    projects: { data: [{ id: "frame-nt", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/frame-nt" } as Project], loading: false, error: null },
    engines: { data: [{ id: "codex", name: "Codex", installed: true } as EngineStatus], loading: false, error: null },
    threads: {},
    managed: { data: null, loading: false, error: null },
  });
  render(<DraftView projectId="frame-nt" />);
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("What should we build in orbyn-engineering?");
  expect(screen.getByRole("button", { name: "orbyn-engineering" })).toHaveAttribute("aria-haspopup", "listbox");
  await userEvent.setup().click(screen.getByText("Suggestions", { selector: "summary" }));
  const suggestions = screen.getByRole("group", { name: "Suggestions" });
  expect(within(suggestions).getAllByRole("button").map((b) => b.textContent)).toEqual([
    "Fix a failing test",
    "Review an open pull request",
    "Explain this codebase",
    "Use a skill",
  ]);
  expect(screen.getByRole("textbox", { name: "Message" })).toHaveAttribute("placeholder", "Ask Orbyn…");
  expect(screen.getByRole("button", { name: "Current checkout" })).toHaveAttribute("aria-haspopup", "menu");
  expect(screen.getByRole("button", { name: "Permissions: Full access" })).toBeVisible();
});

it("retries the failed agent read instead of leaving the new thread loading", async () => {
  const refreshEngines = vi.fn(async () => undefined);
  useWorkspace.setState({
    projects: { data: [], loading: false, error: null },
    engines: { data: null, loading: false, error: new ApiFailure("offline", "Offline", 503) },
    refreshEngines,
  });
  render(<DraftView projectId={null} />);
  const failure = screen.getByRole("alert");
  expect(failure).toHaveTextContent("Couldn’t load agents");
  await userEvent.setup().click(within(failure).getByRole("button", { name: "Retry" }));
  expect(refreshEngines).toHaveBeenCalledTimes(1);
});

it("restores an unsent draft and its file in the selected project after returning from Code", async () => {
  const user = userEvent.setup();
  const projects = ["Alpha", "Beta"].map((name) => ({ id: name, name, path: "/work/" + name, trusted: true, is_git: true } as Project));
  useWorkspace.setState({
    projects: { data: projects, loading: false, error: null },
    engines: { data: [], loading: false, error: null },
    threads: {},
  });
  const original = useUi.getState().draftProject;
  const file = new File(["keep me"], "notes.txt");
  const view = render(<DraftView projectId="Beta" />);
  await user.type(screen.getByRole("textbox", { name: "Message" }), "Keep this draft");
  act(() => useDraftStore.getState().setFiles([file]));
  view.unmount();
  const returned = render(<DraftView projectId={null} />);
  try {
    expect(screen.getByRole("button", { name: "Beta" })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("Keep this draft");
    expect(screen.getByRole("button", { name: "Remove notes.txt" })).toBeVisible();
    expect(useDraftStore.getState().files[0]).toBe(file);
    expect(useWorkspace.getState().threads).toEqual({});
  } finally {
    returned.unmount();
    useDraftStore.getState().setFiles([]);
    useUi.getState().setDraft(DRAFT_KEY, "");
    useUi.getState().setPrefs({ draftProject: original });
  }
});

it("omits the redundant draft topbar on both desktop and phone so the shell owns the single 44px top bar (UX-007)", () => {
  useWorkspace.setState({
    projects: { data: [{ id: "a", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
    engines: { data: [{ id: "codex", name: "Codex", installed: true } as EngineStatus], loading: false, error: null },
    threads: {},
    managed: { data: null, loading: false, error: null },
  });
  setViewportWidth(1200);
  const desktop = render(<DraftView projectId="a" />);
  expect(desktop.container.querySelector(".topbar")).toBeNull();
  expect(desktop.container.querySelector(".crumb-title")).toBeNull();
  desktop.unmount();

  setViewportWidth(390);
  const phone = render(<DraftView projectId="a" />);
  expect(phone.container.querySelector(".topbar.draft-topbar")).toBeNull();
  expect(within(phone.container).queryByRole("link", { name: "Back to threads" })).toBeNull();
  setViewportWidth(1200);
});

it("renders the Suggestions disclosure with a Lucide chevron, single-row composer bar CSS, and single canonical Permissions trigger", async () => {
  const codex = {
    id: "codex", name: "Codex", installed: true,
    capabilities: { managed: true, permission_modes: ["supervised", "full_access"], approvals: true, skill_delivery: [] },
  } as unknown as EngineStatus;
  mock.setEngineModels("codex", [{
    id: "gpt-5", label: "GPT-5", description: null, is_default: true, custom: false,
    options: [{ id: "effort", label: "Effort", values: [{ id: "medium", label: "Medium", default: true }, { id: "high", label: "High", default: false }] }],
  }]);
  vi.mocked(useDraftModelDefaults).mockReturnValue({ ...noDefaults, installed: [codex], engine: codex, model: "gpt-5" });
  useWorkspace.setState({
    projects: { data: [{ id: "a", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
    engines: { data: [codex], loading: false, error: null },
    threads: {},
    managed: { data: null, loading: false, error: null },
  });
  render(<DraftView projectId="a" />);
  const summary = screen.getByText("Suggestions", { selector: "summary" });
  expect(summary.querySelector("svg.draft-ideas-chevron")).not.toBeNull();
  expect(summary.textContent?.trim()).toBe("Suggestions");

  // Permissions lives canonically in .composer-context, not duplicated on EffortTrigger.
  await waitFor(() => expect(document.querySelector("[data-effort-trigger]")).not.toBeNull());
  const effortBtn = document.querySelector("[data-effort-trigger]") as HTMLElement;
  expect(effortBtn).toHaveAttribute("aria-label", "Effort: Medium");
  expect(screen.getAllByRole("button", { name: /Permissions:/ })).toHaveLength(1);
  await userEvent.setup().click(effortBtn);
  expect(document.querySelector("[data-composer-permissions]")).toBeNull();

  const draftCss = readFileSync(join(process.cwd(), "src/features/onboarding/styles/draftView.css"), "utf8");
  const onboardingCss = readFileSync(join(process.cwd(), "src/features/onboarding/onboarding.css"), "utf8");
  expect(onboardingCss).not.toMatch(/\.draft-stage\s+\.composer-bar\s*\{[^}]*flex-wrap:\s*wrap/s);
  expect(draftCss).toMatch(/\.draft-stage\s+\.composer-bar\s*\{[^}]*flex-wrap:\s*nowrap;/s);
  expect(draftCss).toMatch(/\.draft-topbar-title\s*\{[^}]*font-size:\s*13\.5px;/s);
  expect(draftCss).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)/);
});

it("scopes flex-column box layout and padded textarea sizing to .draft-stage so the toolbar stays anchored at the bottom", () => {
  const draftCss = readFileSync(join(process.cwd(), "src/features/onboarding/styles/draftView.css"), "utf8");
  expect(draftCss).toMatch(/\.draft-stage\s+\.composer-box\s*\{[^}]*display:\s*flex;[^}]*flex-direction:\s*column;/s);
  expect(draftCss).toMatch(/\.draft-stage\s+\.composer\s+\.composer-box\s+textarea\s*\{[^}]*min-height:\s*64px;[^}]*padding:\s*14px\s+16px\s+8px;/s);
});

it("wraps the draft composer bar on narrow containers without shrinking Reply scope under the model picker", () => {
  const draftCss = readFileSync(join(process.cwd(), "src/features/onboarding/styles/draftView.css"), "utf8");
  const start = draftCss.indexOf("@container (max-width: 640px)");
  expect(start).toBeGreaterThan(-1);
  const openBrace = draftCss.indexOf("{", start);
  let depth = 0;
  let end = -1;
  for (let i = openBrace; i < draftCss.length; i++) {
    if (draftCss[i] === "{") depth++;
    else if (draftCss[i] === "}") {
      depth--;
      if (depth === 0) {
        end = i;
        break;
      }
    }
  }
  expect(end).toBeGreaterThan(openBrace);
  const narrowBlock = draftCss.slice(openBrace + 1, end);
  expect(narrowBlock).toMatch(/\.draft-stage\s+\.composer-bar\s*\{[^}]*flex-wrap:\s*wrap;/s);
  expect(narrowBlock).toMatch(/\.draft-stage\s+\.composer-left\s*\{[^}]*flex:\s*1\s+0\s+auto;/s);
  expect(narrowBlock).toMatch(/\.draft-stage\s+\.draft-composer-actions\s*\{[^}]*margin-left:\s*auto;/s);
});

const voiceCodex = { id: "codex", name: "Codex", installed: true, capabilities: { managed: true, permission_modes: ["supervised", "full_access"], approvals: true, skill_delivery: [] } } as unknown as EngineStatus;
const makeVoiceThread = (id = "t-voice-1", projectId = "a"): Thread => ({
  id, project_id: projectId, title: "Voice chat", engine: "codex", model: "gpt-5", cwd: `/fixture/${projectId}`,
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null,
  created_at: "2026-12-24T00:00:00Z", updated_at: "2026-12-24T00:00:00Z",
});
const setupVoiceDraft = (project: Project = { id: "a", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project, withEngine = true) => {
  vi.mocked(useDraftModelDefaults).mockReturnValue(withEngine ? { ...noDefaults, installed: [voiceCodex], engine: voiceCodex, model: "gpt-5" } : noDefaults);
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null }, engines: { data: withEngine ? [voiceCodex] : [], loading: false, error: null }, threads: {}, managed: { data: null, loading: false, error: null } });
};

it("drops failed recognition from the previous project before another draft can refine it", async () => {
  const user = userEvent.setup();
  setupVoiceDraft();
  const projects = ["Alpha", "Beta"].map(name => ({ id: name, name, trusted: true, path: "/" + name, is_git: true } as Project));
  useWorkspace.setState({ projects: { data: projects, loading: false, error: null } });
  const refine = mockSmartDraft("Beta");
  const send = vi.spyOn(api, "startRun");
  render(<DraftView projectId="Alpha" />);
  act(() => useDictationStore.setState({
    threadId: DRAFT_KEY, active: false, error: "Recognition failed", interimText: "private Alpha words",
  }));
  const staleInsert = screen.getByRole("button", { name: "Done, insert dictation" });
  await user.click(screen.getByRole("button", { name: "Alpha" }));
  await user.click(await screen.findByRole("option", { name: /Beta/ }));
  expect(screen.getByRole("button", { name: "Beta" })).toBeVisible();
  expect(staleInsert).not.toBeInTheDocument();
  await user.click(staleInsert);
  expect(useDictationStore.getState().interimText).toBe("");
  expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("");
  expect(refine).not.toHaveBeenCalled();
  expect(send).not.toHaveBeenCalled();
});

it("refines new-chat speech without creating a thread", async () => {
  const user = userEvent.setup();
  setupVoiceDraft();
  let finish!: () => void;
  const refine = mockSmartDraft("a").mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({ outcome: "refined", text: "Check login.", elapsed_ms: 1 });
  }));
  const create = vi.spyOn(api, "createThread");
  render(<DraftView projectId="a" />);
  act(() => useDictationStore.setState({ threadId: DRAFT_KEY, active: true }));
  act(() => useDictationStore.setState({
    threadId: DRAFT_KEY, active: false, error: "Recognition failed", interimText: "um check login",
  }));
  await user.click(screen.getByRole("button", { name: "Done, insert dictation" }));
  await waitFor(() => expect(refine).toHaveBeenCalledOnce());
  const project = screen.getByRole("button", { name: "Fixture" });
  project.focus();
  await act(async () => finish());
  expect(project).toHaveFocus();
  expect(await screen.findByText("Compare")).toBeVisible();
  expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("Check login.");
  await user.click(screen.getByText("Discard"));
  expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("");
  expect(refine).toHaveBeenCalledOnce();
  expect(create).not.toHaveBeenCalled();
});

it("renders dual Dictate + empty-input Start voice chat waveform on DraftView, creates a bound thread on click, morphs to Send on text or file, and opens LiveVoiceCallOverlay without stacking", async () => {
  const user = userEvent.setup();
  setupVoiceDraft();
  useVoiceStore.setState({ voiceEnabled: true, modelReady: true, error: "Stale mic error" });
  render(<DraftView projectId="a" />);
  expect(screen.getByTestId("composer-dictate-btn")).toBeVisible();
  const startVoice = screen.getByRole("button", { name: "Start voice chat" });
  expect(startVoice).toHaveAttribute("data-composer-action", "voice");
  expect(screen.queryByRole("button", { name: "Send" })).toBeNull();

  const created = makeVoiceThread("t-voice-1", "a");
  const createSpy = vi.spyOn(api, "createThread").mockResolvedValue(created);
  vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation(() => () => undefined);
  const liveStartSpy = vi.spyOn(api, "voiceLiveStart").mockResolvedValue({ active: true, session_id: "live-draft", provider: "local_hybrid", thread_id: created.id, locale: "en-US", tools: [], screen_frames_enabled: false, key_configured: true, last_announcement: null, error: null });
  await act(async () => { await useLiveVoiceCallStore.getState().startCall({ threadId: "t-1" }); await useLiveVoiceCallStore.getState().stopCall(); });
  liveStartSpy.mockClear();

  await waitFor(() => expect(startVoice).toBeEnabled());
  await user.click(startVoice);
  expect(await screen.findByTestId("live-voice-call-overlay")).toBeVisible();
  expect(createSpy).toHaveBeenCalledWith(expect.objectContaining({ project_id: "a", engine: "codex", model: "gpt-5", title: "Voice chat", worktree: null, skill_profile: null }));
  await waitFor(() => expect(liveStartSpy).toHaveBeenCalledWith(expect.objectContaining({ thread_id: created.id })));
  expect(useLiveVoiceCallStore.getState().threadId).toBe(created.id);
  expect(useWorkspace.getState().threads[created.id]).toEqual(created);
  expect(window.location.hash).toBe(`#/threads/${created.id}`);
  expect(screen.queryByTestId("live-voice-header")).toBeNull();

  await act(async () => { await useLiveVoiceCallStore.getState().stopCall(); });
  expect(screen.queryByTestId("live-voice-call-overlay")).toBeNull();
  expect(screen.queryByTestId("live-voice-header")).toBeNull();

  act(() => useDraftStore.getState().setFiles([new File(["a"], "spec.md")]));
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  act(() => useDraftStore.getState().setFiles([]));
  expect(screen.getByRole("button", { name: "Start voice chat" })).toBeVisible();

  vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
  vi.spyOn(api, "voiceStart").mockResolvedValue({
    session_id: "new-draft", listening: true, ready: true, engine: "os_native",
  });
  vi.spyOn(api, "voiceStop").mockResolvedValue({
    stopped: true, session_id: "new-draft", last_transcript: "Draft via dictation",
  });
  const send = vi.spyOn(api, "startRun");
  await act(async () => { useDictationStore.getState().startDictation(DRAFT_KEY, "toggle"); });
  act(() => useVoiceStore.getState().handleTranscriptEvent({
    session_id: "new-draft", utterance_seq: 1, text: "Draft via dictation",
    is_final: true, vad_active: false, source: "native",
  }));
  expect(screen.getByTestId("composer-dictation-bar")).toHaveTextContent("Draft via dictation");
  await user.click(screen.getByRole("button", { name: "Done, insert dictation" }));
  await waitFor(() => expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("Draft via dictation"));
  expect(send).not.toHaveBeenCalled();
  expect(createSpy).toHaveBeenCalledTimes(1);
  expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
});

it("handles createThread failure, untrusted project, and missing engine when starting live voice from DraftView", async () => {
  const user = userEvent.setup();
  const startCallSpy = vi.spyOn(useLiveVoiceCallStore.getState(), "startCall");

  setupVoiceDraft();
  const createSpy = vi.spyOn(api, "createThread").mockRejectedValueOnce(new ApiFailure("server_error", "Thread storage unavailable", 500));
  const first = render(<DraftView projectId="a" />);
  await waitFor(() => expect(screen.getByTestId("composer-start-voice-btn")).toBeEnabled());
  await user.click(screen.getByTestId("composer-start-voice-btn"));
  expect(await screen.findByRole("alert")).toHaveTextContent("Thread storage unavailable");
  expect(createSpy).toHaveBeenCalledTimes(1);
  expect(startCallSpy).not.toHaveBeenCalled();
  expect(screen.getByTestId("composer-start-voice-btn")).toBeEnabled();
  first.unmount();

  createSpy.mockClear();
  setupVoiceDraft({ id: "untrusted-proj", name: "Untrusted", trusted: false, is_git: true, path: "/fixture/u" } as Project);
  const second = render(<DraftView projectId="untrusted-proj" />);
  await waitFor(() => expect(screen.getByTestId("composer-start-voice-btn")).toBeEnabled());
  await user.click(screen.getByTestId("composer-start-voice-btn"));
  expect(window.location.hash).toBe("#/trust/untrusted-proj");
  expect(createSpy).not.toHaveBeenCalled();
  expect(startCallSpy).not.toHaveBeenCalled();
  second.unmount();

  setupVoiceDraft(undefined, false);
  render(<DraftView projectId="a" />);
  await waitFor(() => expect(screen.getByTestId("composer-start-voice-btn")).toBeEnabled());
  await user.click(screen.getByTestId("composer-start-voice-btn"));
  expect(await screen.findByRole("alert")).toHaveTextContent("Select an installed agent before starting voice chat.");
  expect(createSpy).not.toHaveBeenCalled();
  expect(startCallSpy).not.toHaveBeenCalled();
  expect(useLiveVoiceCallStore.getState().active).toBe(false);
});

it("patches non-default permission_mode on draft voice threads, deletes on patch failure, and aborts cleanly on unmount", async () => {
  const user = userEvent.setup();
  setupVoiceDraft();
  mock.handle("PUT", "/api/preferences", { values: { default_permission_mode: "supervised" } });
  vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation(() => () => undefined);
  const liveStartSpy = vi.spyOn(api, "voiceLiveStart").mockResolvedValue({ active: true, session_id: "live-sup", provider: "local_hybrid", thread_id: "t-sup", locale: "en-US", tools: [], screen_frames_enabled: false, key_configured: true, last_announcement: null, error: null });

  const createdSup = { ...makeVoiceThread("t-sup", "a"), lifecycle: { permission_mode: "full_access" } } as unknown as Thread;
  const patchedSup = { ...createdSup, lifecycle: { permission_mode: "supervised" } } as unknown as Thread;
  const createSpy = vi.spyOn(api, "createThread").mockResolvedValueOnce(createdSup);
  const patchSpy = vi.spyOn(api, "patchThread").mockResolvedValueOnce(patchedSup);
  const deleteSpy = vi.spyOn(api, "deleteThread").mockResolvedValue(undefined);
  const v1 = render(<DraftView projectId="a" />);
  await waitFor(() => expect(screen.getByTestId("composer-start-voice-btn")).toBeEnabled());
  await user.click(screen.getByTestId("composer-start-voice-btn"));
  await waitFor(() => expect(liveStartSpy).toHaveBeenCalledWith(expect.objectContaining({ thread_id: "t-sup" })));
  expect(patchSpy).toHaveBeenCalledWith("t-sup", { permission_mode: "supervised" });
  expect(useWorkspace.getState().threads["t-sup"]).toEqual(patchedSup);
  expect(window.location.hash).toBe("#/threads/t-sup");
  expect(useDraftStore.getState().launch).toBeNull();
  await act(async () => { await useLiveVoiceCallStore.getState().stopCall(); });
  v1.unmount();

  window.location.hash = "#/new";
  liveStartSpy.mockClear();
  createSpy.mockResolvedValueOnce({ ...makeVoiceThread("t-fail", "a"), lifecycle: { permission_mode: "full_access" } } as unknown as Thread);
  patchSpy.mockRejectedValueOnce(new ApiFailure("denied", "Permission mode denied", 403));
  const v2 = render(<DraftView projectId="a" />);
  await waitFor(() => expect(screen.getByTestId("composer-start-voice-btn")).toBeEnabled());
  await user.click(screen.getByTestId("composer-start-voice-btn"));
  expect(await screen.findByRole("alert")).toHaveTextContent("Permission mode denied");
  expect(deleteSpy).toHaveBeenCalledWith("t-fail");
  expect(useWorkspace.getState().threads["t-fail"]).toBeUndefined();
  expect(liveStartSpy).not.toHaveBeenCalled();
  expect(window.location.hash).toBe("#/new");
  expect(useDraftStore.getState().launch).toBeNull();
  v2.unmount();

  deleteSpy.mockClear();
  patchSpy.mockClear();
  let resolvePending!: (thread: Thread) => void;
  createSpy.mockImplementationOnce(() => new Promise<Thread>((resolve) => { resolvePending = resolve; }));
  const v3 = render(<DraftView projectId="a" />);
  await waitFor(() => expect(screen.getByTestId("composer-start-voice-btn")).toBeEnabled());
  await user.click(screen.getByTestId("composer-start-voice-btn"));
  expect(useDraftStore.getState().launch).toEqual({ phase: "sending", threadId: null });
  v3.unmount();
  await act(async () => { resolvePending(makeVoiceThread("t-abandoned", "a")); await Promise.resolve(); });
  await waitFor(() => expect(deleteSpy).toHaveBeenCalledWith("t-abandoned"));
  expect(patchSpy).not.toHaveBeenCalled();
  expect(liveStartSpy).not.toHaveBeenCalled();
  expect(useWorkspace.getState().threads["t-abandoned"]).toBeUndefined();
  expect(window.location.hash).toBe("#/new");
  expect(useDraftStore.getState().launch).toBeNull();
});

it("returns focus to the composer textarea when dismissing DraftFallbackBanner or PointAndChatTip", async () => {
  const user = userEvent.setup();
  const codex = {
    id: "codex",
    name: "Codex",
    installed: true,
    capabilities: { managed: true, permission_modes: ["supervised", "full_access"], approvals: true, skill_delivery: [] },
  } as unknown as EngineStatus;
  vi.mocked(useDraftModelDefaults).mockReturnValue({
    ...noDefaults,
    installed: [codex],
    engine: codex,
    fallback: {
      fromEngineName: "Claude",
      resetsAt: null,
      defaultSelection: { engine: "claude", model: null, effort: null },
    },
  });
  const prevUi = useUi.getState();
  const prevTipDismissed = prevUi.pointAndChatTipDismissed;
  const prevSnapshotEnabled = prevUi.snapshotEnabled;
  useUi.setState({ pointAndChatTipDismissed: false, snapshotEnabled: true } as never);
  useSnapshot.setState({
    status: "ready",
    state: { supported: true, enabled: true, platform: "macos" } as never,
    target: { kind: "draft" } as never,
  });
  useWorkspace.setState({
    projects: { data: [{ id: "a", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
    engines: { data: [codex], loading: false, error: null },
    threads: {},
    managed: { data: null, loading: false, error: null },
  });
  try {
    render(<DraftView projectId="a" />);
    const dismissFallback = screen.getByRole("button", { name: "Dismiss" });
    dismissFallback.focus();
    await user.click(dismissFallback);
    expect(screen.getByLabelText("Message")).toHaveFocus();

    const dismissTip = screen.getByRole("button", { name: "Dismiss Point and Chat tip" });
    dismissTip.focus();
    await user.click(dismissTip);
    expect(screen.getByLabelText("Message")).toHaveFocus();
  } finally {
    useUi.setState({ pointAndChatTipDismissed: prevTipDismissed, snapshotEnabled: prevSnapshotEnabled } as never);
    useSnapshot.setState({ status: "idle", state: null, target: null });
  }
});
