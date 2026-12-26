import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { ManagedProviderProfile } from "../../../api/endpoints/harness";
import { readSmartPrefs } from "../../voice";
import { api } from "../api";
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
