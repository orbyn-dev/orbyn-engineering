import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { CrewTemplateTable } from "../../settings/CrewTemplateTable";
import { PerBotEditorModal } from "../../settings/PerBotEditorModal";
import type { CrewRoleConfig } from "../crewProfileStore";
import { CrewModelPicker } from "./CrewModelPicker";
import { canUseReviewerOnlyProvider, engineForProvider, reviewerOnlyBlockedReason } from "./crewModelPickerModel";

const makeEngine = (id: string, name: string, over: Partial<EngineStatus> = {}): EngineStatus => ({
  id, name, tier: "native", installed: true, path: `/usr/local/bin/${id}`, version: "1.0.0",
  auth: "signed_in", installer: "unknown", latest: null, support: "ok", update_command: null,
  manual_hint: null, sign_in_command: null, updating: false, problem: null,
  capabilities: { streaming: true, approvals: true, managed: true, permission_modes: [] },
  ...over,
}) as unknown as EngineStatus;

const kiroEngine = makeEngine("kiro", "Kiro", { tier: "acp", crew_role: "reviewer_only", crew_role_reason: "Not yet confined for writing work" });
const codexEngine = makeEngine("codex", "Codex");
const makeRole = (over: Partial<CrewRoleConfig> = {}): CrewRoleConfig => ({
  id: "build", role: "build", name: "Builder", provider: "Codex", model: "default", effort: "Medium",
  enabled: true, faceStyle: "mochi", responsibility: "", isolatedWorktree: true, ...over,
});

describe("CrewModelPicker reviewer_only guard (UX-511)", () => {
  beforeEach(() => {
    useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
    useWorkspace.setState({ engines: { data: [codexEngine, kiroEngine], error: null, loading: false } });
  });

  it("blocks reviewer_only for Chief and Builder (including named instances), allows Reviewer, and guards pointer/keyboard", async () => {
    const user = userEvent.setup();
    const engines = [codexEngine, kiroEngine, makeEngine("kiro-work", "Kiro Work", { tier: "acp", instance_of: "kiro" })];
    expect(canUseReviewerOnlyProvider("review")).toBe(true);
    expect(canUseReviewerOnlyProvider("chief")).toBe(false);
    expect(canUseReviewerOnlyProvider("build")).toBe(false);
    expect(engineForProvider(engines, "kiro-work")?.crew_role).toBe("reviewer_only");
    expect(reviewerOnlyBlockedReason(engines, "kiro-work", "chief")).toMatch(/Reviewer only/);
    expect(reviewerOnlyBlockedReason(engines, "kiro-work", "review")).toBeNull();

    const onSelect = vi.fn();
    const { rerender } = render(
      <CrewModelPicker provider="Codex" model="default" providerOptions={["Codex", "Kiro"]} liveModelsFor={() => undefined} ariaLabel="Model for Chief" roleType="chief" onSelect={onSelect} />,
    );
    await user.click(screen.getByRole("button", { name: "Model for Chief: Provider default Codex" }));
    const dialog = screen.getByRole("dialog", { name: "Model for Chief" });
    const kiroGroup = within(dialog).getByRole("group", { name: "Kiro" });
    expect(within(kiroGroup).getByText("Reviewer only")).toBeVisible();
    expect(within(kiroGroup).getByRole("note")).toHaveTextContent(/Reviewer only — Not yet confined for writing work/);
    const kiroOpt = within(kiroGroup).getByRole("option", { name: "Provider default" });
    expect(kiroOpt).toHaveAttribute("aria-disabled", "true");
    await user.click(kiroOpt);
    expect(onSelect).not.toHaveBeenCalled();

    const search = within(dialog).getByRole("combobox", { name: "Search models" });
    await user.type(search, "kiro");
    expect(search).not.toHaveAttribute("aria-activedescendant");
    await user.keyboard("{ArrowDown}{Enter}");
    expect(onSelect).not.toHaveBeenCalled();
    await user.clear(search);
    await user.keyboard("{ArrowDown}{Enter}");
    expect(onSelect).toHaveBeenCalledWith("Codex", "default");

    const onReviewer = vi.fn();
    rerender(<CrewModelPicker provider="Codex" model="default" providerOptions={["Codex", "Kiro"]} liveModelsFor={() => undefined} ariaLabel="Model for Reviewer" roleType="review" onSelect={onReviewer} />);
    await user.click(screen.getByRole("button", { name: "Model for Reviewer: Provider default Codex" }));
    const revKiro = within(within(screen.getByRole("dialog", { name: "Model for Reviewer" })).getByRole("group", { name: "Kiro" })).getByRole("option", { name: "Provider default" });
    expect(revKiro).not.toHaveAttribute("aria-disabled");
    await user.click(revKiro);
    expect(onReviewer).toHaveBeenCalledWith("Kiro", "default");
  });

  it("blocks Save bot for saved Kiro, late-loaded engines, and warns when switching a custom role from review to build", async () => {
    const user = userEvent.setup();
    const onUpdate = vi.fn(), onClose = vi.fn();
    const saved = render(<PerBotEditorModal role={makeRole({ provider: "Kiro" })} providerChoices={["Codex", "Kiro"]} byEngine={{}} liveModelsFor={() => undefined} onUpdateRole={onUpdate} onClose={onClose} />);
    const savedDlg = await screen.findByRole("dialog", { name: /Per-Bot Editor · Builder/ });
    expect(within(savedDlg).getByRole("alert")).toHaveTextContent(/Reviewer only/);
    expect(within(savedDlg).getByRole("button", { name: "Save bot" })).toBeDisabled();
    await user.click(within(savedDlg).getByRole("button", { name: "Cancel" }));
    expect(onUpdate).not.toHaveBeenCalled();
    saved.unmount();

    // Loading race: engines arrive after selecting Kiro -> Save bot disables + alert appears.
    useWorkspace.setState({ engines: { data: null, error: null, loading: true } });
    const race = render(<PerBotEditorModal role={makeRole()} providerChoices={["Codex", "Kiro"]} byEngine={{}} liveModelsFor={() => undefined} onUpdateRole={onUpdate} onClose={onClose} />);
    const raceDlg = await screen.findByRole("dialog", { name: /Per-Bot Editor · Builder/ });
    await user.click(within(raceDlg).getByRole("button", { name: /Editor model for Builder:/ }));
    await user.click(within(within(screen.getByRole("dialog", { name: "Editor model for Builder" })).getByRole("group", { name: "Kiro" })).getByRole("option", { name: "Provider default" }));
    act(() => useWorkspace.setState({ engines: { data: [codexEngine, kiroEngine], error: null, loading: false } }));
    expect(within(raceDlg).getByRole("alert")).toHaveTextContent(/Reviewer only/);
    expect(within(raceDlg).getByRole("button", { name: "Save bot" })).toBeDisabled();
    race.unmount();

    // Role-type switch from review -> build with Kiro surfaces inline alert in CrewTemplateTable.
    const customRev = makeRole({ id: "custom-1", role: "review", name: "Audit", provider: "Kiro", isolatedWorktree: false });
    const tbl = render(<CrewTemplateTable roles={[customRev]} providerChoices={["Codex", "Kiro"]} byEngine={{}} liveModelsFor={() => undefined} onUpdateRole={() => {}} onRemoveRole={() => {}} />);
    expect(screen.queryByRole("alert")).toBeNull();
    tbl.rerender(<CrewTemplateTable roles={[{ ...customRev, role: "build", isolatedWorktree: true }]} providerChoices={["Codex", "Kiro"]} byEngine={{}} liveModelsFor={() => undefined} onUpdateRole={() => {}} onRemoveRole={() => {}} />);
    expect(screen.getByRole("alert")).toHaveTextContent(/Reviewer only/);
  });
});
