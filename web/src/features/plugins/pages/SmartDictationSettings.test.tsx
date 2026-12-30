import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { ManagedProviderProfile } from "../../../api/endpoints/harness";
import type { VoiceStatus } from "../../../api/types";
import { readSmartPrefs, saveSmartPrefs } from "../../voice";
import { api } from "../api";
import { resetPluginsStore, usePluginsStore } from "../state/pluginsStore";
import { SmartDictationSettings } from "./SmartDictationSettings";

const chat = { profileId: "editor", modelId: "mini", revision: 2 };
const remote: ManagedProviderProfile = {
  profile_id: chat.profileId, name: "Editor", protocol: "open_ai_chat_completions",
  endpoint_url: "https://editor.example", normalized_route: "https://editor.example/v1/chat/completions",
  url_mode: "base_url", auth_mode: "bearer_key", is_local_loopback: false, explicit_local_trust: false,
  credential_ref: null, credential_revoked: false, has_credential: true,
  model_id: "mini", allowed_models: ["mini", "pro"], extra_headers: {}, verification: "text_verified",
  capabilities: {
    declared_tools: false, observed_tools: null, declared_streaming: true,
    observed_streaming: true, max_context_tokens: null, version: 1,
  },
  endpoint_capabilities: { streaming: "verified", tools: "unsupported", model_listing: "unsupported" },
  tools_permitted: false, revision: chat.revision,
};

afterEach(() => {
  cleanup();
  resetPluginsStore();
  localStorage.removeItem("orbyn.voice.smart.v1.atlas");
  vi.restoreAllMocks();
});

it("requires permission for the selected model and asks again after a connection change", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "projects").mockResolvedValue([{
    id: "atlas", name: "Atlas", path: "/atlas", trusted: true, is_git: true,
    managed: false, scratch: false, created_at: "2026-01-01",
  }]);
  const profiles = vi.spyOn(api, "listHarnessProfiles").mockResolvedValue({ profiles: [remote] });
  const refine = vi.spyOn(api, "voiceRefine").mockRejectedValue(new Error("old service"));
  const first = render(<SmartDictationSettings />);
  await user.click(await screen.findByRole("button", { name: "Dictation mode" }));
  await user.click(screen.getByRole("option", { name: "Smart Dictation" }));
  expect(screen.getByRole("button", { name: "Correction level" })).toHaveTextContent("Balanced");
  await user.click(screen.getByRole("button", { name: "Correction model" }));
  await user.click(await screen.findByRole("option", { name: "Editor · mini" }));
  await user.type(screen.getByLabelText("Project glossary"), "Orbyn, OAuth");
  const preview = screen.getByRole("button", { name: "Preview correction" });
  expect(preview).toBeDisabled();
  expect(refine).not.toHaveBeenCalled();
  await user.click(screen.getByRole("checkbox"));
  await user.click(preview);
  expect(await screen.findByText(/Correction unavailable/)).toBeVisible();
  expect(refine).toHaveBeenCalledWith(expect.objectContaining({ glossary: [], allow_remote: true }), expect.anything());
  expect(readSmartPrefs("atlas").glossary).toEqual(["Orbyn", "OAuth"]);
  first.unmount();
  profiles.mockResolvedValue({ profiles: [{ ...remote, revision: 3 }] });
  render(<SmartDictationSettings />);
  expect(await screen.findByRole("checkbox")).not.toBeChecked();
  expect(screen.getByRole("button", { name: "Preview correction" })).toBeDisabled();
});

it("binds inherited permission to the project revision and reports a failed revoke", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "projects").mockResolvedValue([{
    id: "atlas", name: "Atlas", path: "/atlas", trusted: true, is_git: true,
    managed: false, scratch: false, created_at: "2026-01-01",
  }]);
  vi.spyOn(api, "listHarnessProfiles").mockResolvedValue({ profiles: [remote] });
  const scope = { kind: "project" as const, project_id: "atlas" };
  vi.spyOn(api, "getEffectiveHarnessModel").mockResolvedValue({
    scope, effective: { ...remote, source_scope: scope, profile_name: remote.name },
  });
  render(<SmartDictationSettings />);
  await user.click(await screen.findByRole("button", { name: "Dictation mode" }));
  await user.click(screen.getByRole("option", { name: "Smart Dictation" }));
  const consent = await screen.findByRole("checkbox");
  expect(screen.getByText(/Preview uses the project model/)).toBeVisible();
  await user.click(consent);
  expect(readSmartPrefs("atlas").consent).toBe(JSON.stringify(["editor", 2, "mini", remote.normalized_route]));
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("quota"); });
  await user.click(consent);
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t save Smart Dictation settings");
  expect(readSmartPrefs("atlas").consent).toBeNull();
  expect(screen.queryByRole("button", { name: "Preview correction" })).toBeNull();
});

function enableRemote() {
  vi.spyOn(api, "projects").mockResolvedValue([{
    id: "atlas", name: "Atlas", path: "/atlas", trusted: true, is_git: true,
    managed: false, scratch: false, created_at: "2026-01-01",
  }]);
  vi.spyOn(api, "listHarnessProfiles").mockResolvedValue({ profiles: [remote] });
  saveSmartPrefs("atlas", {
    enabled: true, level: "balanced", model: { profileId: "editor", modelId: "mini" }, glossary: [],
    consent: JSON.stringify(["editor", 2, "mini", remote.normalized_route]),
  });
}

it("syncs two open panels and never restores revoked consent through a glossary edit", async () => {
  enableRemote();
  const refine = vi.spyOn(api, "voiceRefine").mockImplementation(() => new Promise(() => {}));
  const a = within(render(<SmartDictationSettings />).container);
  const b = within(render(<SmartDictationSettings />).container);
  const consent = await a.findByRole("checkbox");
  const revoke = await b.findByRole("checkbox");
  expect(consent).toBeChecked();
  fireEvent.click(a.getByRole("button", { name: "Preview correction" }));
  expect(refine).toHaveBeenCalledOnce();
  fireEvent.click(revoke);
  expect(refine.mock.calls[0]![1].aborted).toBe(true);
  expect(consent).not.toBeChecked();
  fireEvent.change(a.getByLabelText("Project glossary"), { target: { value: "Orbyn" } });
  expect(readSmartPrefs("atlas")).toMatchObject({ glossary: ["Orbyn"], consent: null });
  expect(b.getByLabelText("Project glossary")).toHaveValue("Orbyn");
  expect(a.getByRole("button", { name: "Preview correction" })).toBeDisabled();
});

it.each(["preview", "edit", "storage"])("checks another tab's saved change before %s", async action => {
  enableRemote();
  const refine = vi.spyOn(api, "voiceRefine");
  render(<SmartDictationSettings />);
  expect(await screen.findByRole("checkbox")).toBeChecked();
  const key = "orbyn.voice.smart.v1.atlas";
  localStorage.setItem(key, JSON.stringify({ ...readSmartPrefs("atlas"), enabled: false, consent: null }));
  if (action === "preview") fireEvent.click(screen.getByRole("button", { name: "Preview correction" }));
  if (action === "edit") fireEvent.change(screen.getByLabelText("Project glossary"), { target: { value: "stale" } });
  if (action === "storage") act(() => { window.dispatchEvent(new StorageEvent("storage", { key })); });
  expect(screen.queryByRole("checkbox")).toBeNull();
  expect(readSmartPrefs("atlas")).toMatchObject({ enabled: false, consent: null, glossary: [] });
  expect(refine).not.toHaveBeenCalled();
});

it("shows loading state for projects and retries project and model load failures", async () => {
  const user = userEvent.setup();
  let resolveProjects!: (v: Awaited<ReturnType<typeof api.projects>>) => void;
  const projectsSpy = vi.spyOn(api, "projects")
    .mockImplementationOnce(() => new Promise((r) => { resolveProjects = r; }))
    .mockResolvedValueOnce([{
      id: "atlas", name: "Atlas", path: "/atlas", trusted: true, is_git: true,
      managed: false, scratch: false, created_at: "2026-01-01",
    }]);
  saveSmartPrefs("atlas", { enabled: true, level: "balanced", model: null, glossary: [], consent: null });
  let resolveEffective!: (v: Awaited<ReturnType<typeof api.getEffectiveHarnessModel>>) => void;
  const profilesSpy = vi.spyOn(api, "listHarnessProfiles")
    .mockRejectedValueOnce(new Error("offline"))
    .mockResolvedValue({ profiles: [remote] });
  vi.spyOn(api, "getEffectiveHarnessModel")
    .mockImplementationOnce(() => new Promise((r) => { resolveEffective = r; }));

  render(<SmartDictationSettings />);
  expect(screen.getByRole("status")).toHaveTextContent("Loading projects…");
  expect(screen.queryByRole("button", { name: "Project" })).toBeNull();

  await act(async () => {
    resolveProjects([]);
  });
  expect(await screen.findByText(/Open a project/)).toBeVisible();

  // Re-test project error + retry
  cleanup();
  projectsSpy.mockReset();
  projectsSpy
    .mockRejectedValueOnce(new Error("network"))
    .mockResolvedValueOnce([{
      id: "atlas", name: "Atlas", path: "/atlas", trusted: true, is_git: true,
      managed: false, scratch: false, created_at: "2026-01-01",
    }]);
  render(<SmartDictationSettings />);
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load projects");
  await user.click(screen.getByRole("button", { name: "Retry loading projects" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load correction models");

  // Retry profiles -> effective model is still loading, must show "Loading models…"
  await user.click(screen.getByRole("button", { name: "Retry correction models" }));
  expect(profilesSpy).toHaveBeenCalledTimes(2);
  expect(await screen.findByRole("status")).toHaveTextContent("Loading models…");

  const scope = { kind: "project" as const, project_id: "atlas" };
  await act(async () => {
    resolveEffective({ scope, effective: { ...remote, source_scope: scope, profile_name: remote.name } });
  });
  expect(await screen.findByRole("checkbox")).toBeVisible();
});

it("recovers from effective model load failure on Retry without dropping focus to body", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "projects").mockResolvedValue([{
    id: "atlas", name: "Atlas", path: "/atlas", trusted: true, is_git: true,
    managed: false, scratch: false, created_at: "2026-01-01",
  }]);
  saveSmartPrefs("atlas", { enabled: true, level: "balanced", model: null, glossary: [], consent: null });
  vi.spyOn(api, "listHarnessProfiles").mockResolvedValue({ profiles: [remote] });
  const scope = { kind: "project" as const, project_id: "atlas" };
  const effectiveSpy = vi.spyOn(api, "getEffectiveHarnessModel")
    .mockRejectedValueOnce(new Error("timeout"))
    .mockResolvedValueOnce({ scope, effective: { ...remote, source_scope: scope, profile_name: remote.name } });

  render(<SmartDictationSettings />);
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load the project’s default model");
  const retry = screen.getByRole("button", { name: "Retry project default model" });
  expect(retry).toHaveTextContent("Retry");
  retry.focus();
  await user.click(retry);
  expect(effectiveSpy).toHaveBeenCalledTimes(2);
  expect(await screen.findByRole("checkbox")).toBeVisible();
  expect(document.activeElement).not.toBe(document.body);
  expect(screen.getByRole("region", { name: "Smart Dictation" }).contains(document.activeElement)).toBe(true);
});

const atlasProject = { id: "atlas", name: "Atlas", path: "/atlas", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-01-01" };
const setVoiceStatus = (ready: boolean, patch: Partial<VoiceStatus> = {}, voiceStatusError: ApiFailure | null = null) =>
  act(() => usePluginsStore.setState({
    voiceStatus: { ready, engine: "builtin_sherpa", model_installed: ready, listening: false, capabilities: ["smart_dictation"], ...patch },
    voiceStatusError,
  }));

it("UX-669: only reassures that dictation is available when the speech recognizer is ready, never when unavailable or pending", async () => {
  vi.spyOn(api, "projects").mockRejectedValue(new Error("projects offline"));
  render(<SmartDictationSettings />);
  const pendingAlert = await screen.findByRole("alert");
  expect(pendingAlert).toHaveTextContent("Couldn’t load projects. Checking speech recognition readiness…");
  expect(pendingAlert).not.toHaveTextContent(/Dictation is still available/i);
  expect(screen.getByRole("button", { name: "Retry loading projects" })).toHaveTextContent("Retry");

  setVoiceStatus(false, { error: "The built-in speech recognizer is unavailable in this build." });
  expect(pendingAlert).toHaveTextContent("Couldn’t load projects. Speech recognition is unavailable.");
  expect(pendingAlert).not.toHaveTextContent(/Dictation is still available/i);

  setVoiceStatus(true);
  expect(pendingAlert).toHaveTextContent("Couldn’t load projects. Dictation is still available.");

  for (const [patch, err] of [[{}, null], [{}, new ApiFailure("internal", "Voice daemon offline.", 503)]] as const) {
    cleanup();
    setVoiceStatus(err !== null, patch, err);
    render(<SmartDictationSettings />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t load projects. Speech recognition is unavailable.");
    expect(alert).not.toHaveTextContent(/Dictation is still available/i);
  }
});

it("UX-669: preserves keyboard focus on project Retry across repeated failures, Chromium pre-removal blur, and empty recovery", async () => {
  const user = userEvent.setup();
  let resolveRetry!: (v: Awaited<ReturnType<typeof api.projects>>) => void;
  const projectsSpy = vi.spyOn(api, "projects")
    .mockRejectedValueOnce(new Error("err 1")).mockRejectedValueOnce(new Error("err 2"))
    .mockImplementationOnce(() => new Promise(r => { resolveRetry = r; }));
  vi.spyOn(api, "listHarnessProfiles").mockResolvedValue({ profiles: [remote] });
  setVoiceStatus(true);

  render(<SmartDictationSettings />);
  const retry = await screen.findByRole("button", { name: "Retry loading projects" });
  retry.focus();
  expect(retry).toHaveFocus();

  await user.keyboard("{Enter}");
  expect(projectsSpy).toHaveBeenCalledTimes(2);
  expect(screen.getByRole("button", { name: "Retry loading projects" })).toHaveFocus();

  await user.keyboard("{Enter}");
  const busyRetry = screen.getByRole<HTMLButtonElement>("button", { name: "Retrying loading projects" });
  expect(busyRetry).toHaveFocus();

  // Simulate Chromium pre-removal blur right before React detaches the Retry button.
  const parent = busyRetry.parentNode!;
  const origRemoveChild = parent.removeChild.bind(parent);
  let sawPreRemovalBlur = false;
  const removeSpy = vi.spyOn(parent, "removeChild").mockImplementation(<T extends Node>(child: T): T => {
    if (Object.is(child, busyRetry)) {
      sawPreRemovalBlur = true;
      const wasDisabled = busyRetry.disabled;
      busyRetry.disabled = false;
      busyRetry.blur();
      busyRetry.disabled = wasDisabled;
      expect(busyRetry.isConnected).toBe(true);
      expect(document.activeElement).toBe(document.body);
    }
    return origRemoveChild(child);
  });
  try {
    await act(async () => { resolveRetry([atlasProject]); });
  } finally {
    removeSpy.mockRestore();
  }
  expect(sawPreRemovalBlur).toBe(true);
  expect(await screen.findByRole("button", { name: "Project" })).toHaveFocus();

  cleanup();
  projectsSpy.mockReset().mockRejectedValueOnce(new Error("err empty")).mockResolvedValueOnce([]);
  render(<SmartDictationSettings />);
  (await screen.findByRole("button", { name: "Retry loading projects" })).focus();
  await user.keyboard("{Enter}");
  expect(await screen.findByText(/Open a project/)).toBeVisible();
  expect(screen.getByRole("heading", { name: "Smart Dictation" })).toHaveFocus();
});

it("UX-669: never steals focus on project recovery when window is blurred or user moved focus away", async () => {
  const user = userEvent.setup();
  let resolveRetry!: (v: Awaited<ReturnType<typeof api.projects>>) => void;
  const projectsSpy = vi.spyOn(api, "projects")
    .mockRejectedValueOnce(new Error("err 1"))
    .mockImplementationOnce(() => new Promise(r => { resolveRetry = r; }));

  render(<SmartDictationSettings />);
  (await screen.findByRole("button", { name: "Retry loading projects" })).focus();
  await user.keyboard("{Enter}");
  await user.click(screen.getByText(/Clean up speech/));
  expect(document.activeElement).toBe(document.body);
  await act(async () => { resolveRetry([]); });
  expect(await screen.findByText(/Open a project/)).toBeVisible();
  expect(document.activeElement).toBe(document.body);

  cleanup();
  projectsSpy.mockReset().mockRejectedValueOnce(new Error("err 2"))
    .mockImplementationOnce(() => new Promise(r => { resolveRetry = r; }));
  render(<SmartDictationSettings />);
  const retry2 = await screen.findByRole("button", { name: "Retry loading projects" });
  retry2.focus();
  await user.keyboard("{Enter}");
  act(() => { window.dispatchEvent(new Event("blur")); retry2.blur(); });
  await act(async () => { resolveRetry([]); });
  await waitFor(() => expect(screen.getByText(/Open a project/)).toBeVisible());
  expect(document.activeElement).toBe(document.body);
});
