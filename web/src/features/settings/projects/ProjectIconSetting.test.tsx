import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import type { Project } from "../../../api/types";
import type { ProjectScopeCatalog } from "../../../generated/ProjectScopeCatalog";
import type { ProjectScopeCheckout } from "../../../generated/ProjectScopeCheckout";
import { useUi } from "../../../product/state/ui";
import { ProjectIconSetting } from "./ProjectIconSetting";

vi.mock("../../../product/ui/badges", () => ({ ProjectBadge: () => <span>badge</span> }));

const member: ProjectScopeCheckout = {
  project_id: "p1", physical_key: "k1", name: "One", metadata_revision: "4", path: "/one",
  repository_key: null, repository_label: null, repository_relative_path: null,
  grouping_mode: "separate", metadata_complete: true, unavailable: null,
};
const catalog = { version: "v1", groups: [{ key: "g1", label: "One", members: [member] }], metadata_complete: true,
  selection: { kind: "checkout", group_key: "g1", project_id: "p1" } } as unknown as ProjectScopeCatalog;
const query = { selection: { kind: "checkout" as const, group_key: "g1", project_id: "p1" } };
const imported = `./.orbyn-imported/${"a".repeat(64)}.png`;

const openIconMenu = async (user: ReturnType<typeof userEvent.setup>) => {
  await user.click(await screen.findByRole("button", { name: "Change icon…" }));
  return screen.findByRole("menu", { name: "Change project icon" });
};

const setup = (attached: boolean) => {
  vi.spyOn(api, "shell").mockResolvedValue({ attached, windows: 1, facts: {} } as never);
  const reload = vi.fn();
  render(<ProjectIconSetting query={query} catalog={catalog} members={[member]} projectName="One" disabled={false} loading={false} reload={reload} />);
  return reload;
};

beforeEach(() => { vi.restoreAllMocks(); });

it("offers the computer's own dialog only in the desktop app", async () => {
  setup(false);
  const user = userEvent.setup();
  await waitFor(() => expect(api.shell).toHaveBeenCalled());
  const menu = await openIconMenu(user);
  expect(within(menu).getByRole("menuitem", { name: "Icon, emoji, or monogram…" })).toBeVisible();
  expect(within(menu).getByRole("menuitem", { name: "Image from project…" })).toBeVisible();
  expect(within(menu).queryByRole("menuitem", { name: "Image from computer…" })).toBeNull();
});

it("asks the service with the observed revisions and applies what it returns", async () => {
  const chosen = vi.spyOn(api, "chooseProjectImage").mockResolvedValueOnce([
    { id: "p1", path: "/one", favicon_path: imported, metadata_revision: "5" } as Project,
  ]);
  const reload = setup(true);
  const user = userEvent.setup();
  await waitFor(() => expect(api.shell).toHaveBeenCalled());
  const menu = await openIconMenu(user);
  await user.click(within(menu).getByRole("menuitem", { name: "Image from computer…" }));
  expect(chosen).toHaveBeenCalledWith({ scope: query, membership_version: "v1", expected_revisions: { p1: "4" } });
  await waitFor(() => expect(reload).toHaveBeenCalled());
  expect(await screen.findByRole("button", { name: "Reset project icon" })).toBeVisible();
});

it("changes nothing when the dialog is cancelled", async () => {
  vi.spyOn(api, "chooseProjectImage").mockResolvedValueOnce(undefined);
  const reload = setup(true);
  const user = userEvent.setup();
  await waitFor(() => expect(api.shell).toHaveBeenCalled());
  const menu = await openIconMenu(user);
  await user.click(within(menu).getByRole("menuitem", { name: "Image from computer…" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Change icon…" })).toBeEnabled());
  expect(reload).not.toHaveBeenCalled();
  expect(screen.queryByRole("button", { name: "Reset project icon" })).toBeNull();
});

const withIcon: ProjectScopeCheckout = {
  ...member, metadata_revision: "4", favicon_path: "icon.png",
  project_icon: { kind: "emoji", emoji: "🚀" },
};
const edited = (over: Partial<Project> = {}): Project => ({
  id: "p1", name: "One", path: "/one", favicon_path: null, metadata_revision: "5",
  ...over,
} as Project);

const mount = (options: { attached?: boolean; selected?: ProjectScopeCheckout; catalog?: ProjectScopeCatalog; disabled?: boolean } = {}) => {
  vi.spyOn(api, "shell").mockResolvedValue({ attached: options.attached ?? false, windows: 1, facts: {} } as never);
  const reload = vi.fn();
  const view = render(<ProjectIconSetting query={query} catalog={options.catalog ?? catalog} members={[options.selected ?? member]}
    projectName="One" disabled={options.disabled ?? false} loading={false} reload={reload} />);
  return { reload, ...view };
};

it("saves an icon chosen in the picker with the observed revisions", async () => {
  const change = vi.spyOn(api, "changeProjectIcon").mockResolvedValue([edited({ project_icon: { kind: "emoji", emoji: "🚀" } })]);
  const { reload } = mount();
  const user = userEvent.setup();
  const menu = await openIconMenu(user);
  await user.click(within(menu).getByRole("menuitem", { name: "Icon, emoji, or monogram…" }));
  const picker = await screen.findByRole("dialog", { name: "Choose project icon" });
  await user.click(within(picker).getByRole("button", { name: "Emoji" }));
  await user.click(within(picker).getByRole("button", { name: "Rocket" }));
  await user.click(within(picker).getByRole("button", { name: "Save icon" }));
  expect(change).toHaveBeenCalledWith({ scope: query, membership_version: "v1", expected_revisions: { p1: "4" },
    icon: { kind: "emoji", emoji: "🚀" } });
  await waitFor(() => expect(reload).toHaveBeenCalled());
  expect(await screen.findByRole("button", { name: "Reset project icon" })).toBeVisible();
});

it("keeps an icon draft through a conflict, reloads, and saves again with the new catalog", async () => {
  const change = vi.spyOn(api, "changeProjectIcon")
    .mockRejectedValueOnce(new ApiFailure("settings_conflict", "Settings changed. Reload before saving.", 409))
    .mockResolvedValueOnce([edited({ project_icon: { kind: "emoji", emoji: "🛠️" } })]);
  const fresh = { ...catalog, version: "v2" } as ProjectScopeCatalog;
  const { reload, rerender } = mount();
  const user = userEvent.setup();
  const menu = await openIconMenu(user);
  await user.click(within(menu).getByRole("menuitem", { name: "Icon, emoji, or monogram…" }));
  const picker = await screen.findByRole("dialog", { name: "Choose project icon" });
  await user.click(within(picker).getByRole("button", { name: "Save icon" }));
  expect(await within(picker).findByRole("alert")).toHaveTextContent("Settings changed. Reload before saving.");
  await waitFor(() => expect(within(picker).getByRole("button", { name: "Save icon" })).toBeDisabled());
  await user.click(within(picker).getByRole("button", { name: "Reload" }));
  expect(reload).toHaveBeenCalled();
  rerender(<ProjectIconSetting query={query} catalog={fresh} members={[member]} projectName="One" disabled={false} loading={false} reload={reload} />);
  await waitFor(() => expect(within(picker).getByRole("button", { name: "Save icon" })).toBeEnabled());
  await user.click(within(picker).getByRole("button", { name: "Save icon" }));
  await waitFor(() => expect(change).toHaveBeenCalledTimes(2));
  expect(change.mock.calls[1]?.[0]).toMatchObject({ membership_version: "v2", expected_revisions: { p1: "4" } });
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose project icon" })).toBeNull());
});

it("chooses a project file and sends its path with the frozen baseline", async () => {
  vi.spyOn(api, "searchProjectImages").mockResolvedValue({ project_id: "p1", project_path: "/one", membership_version: "v1",
    entries: [{ path: imported, name: "icon.png" }], truncated: false });
  const change = vi.spyOn(api, "changeProjectImage").mockResolvedValue([edited({ favicon_path: imported })]);
  const { reload } = mount();
  const user = userEvent.setup();
  const menu = await openIconMenu(user);
  await user.click(within(menu).getByRole("menuitem", { name: "Image from project…" }));
  const picker = await screen.findByRole("dialog", { name: "Choose project icon" });
  await user.click(within(picker).getByRole("option", { name: /icon\.png/ }));
  await waitFor(() => expect(change).toHaveBeenCalledWith({ scope: query, membership_version: "v1", expected_revisions: { p1: "4" }, path: imported }));
  await waitFor(() => expect(reload).toHaveBeenCalled());
  expect(await screen.findByRole("button", { name: "Reset project icon" })).toBeVisible();
});

it("reports an image save conflict and refreshes the read", async () => {
  vi.spyOn(api, "searchProjectImages").mockResolvedValue({ project_id: "p1", project_path: "/one", membership_version: "v1",
    entries: [{ path: imported, name: "icon.png" }], truncated: false });
  vi.spyOn(api, "changeProjectImage").mockRejectedValue(new ApiFailure("settings_conflict", "Settings changed. Reload before saving.", 409));
  const { reload } = mount();
  const user = userEvent.setup();
  const menu = await openIconMenu(user);
  await user.click(within(menu).getByRole("menuitem", { name: "Image from project…" }));
  await user.click(await screen.findByRole("option", { name: /icon\.png/ }));
  await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Settings changed. Reload before saving."));
  await waitFor(() => expect(reload).toHaveBeenCalled());
});

it("resets a project icon to automatic", async () => {
  const change = vi.spyOn(api, "changeProjectIcon").mockResolvedValueOnce([edited()]);
  const { reload } = mount({ selected: withIcon });
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Reset project icon" }));
  expect(change).toHaveBeenCalledWith({ scope: query, membership_version: "v1", expected_revisions: { p1: "4" }, icon: null });
  await waitFor(() => expect(reload).toHaveBeenCalled());
  await waitFor(() => expect(screen.queryByRole("button", { name: "Reset project icon" })).toBeNull());
});

it("reports a refused reset without dropping the icon", async () => {
  vi.spyOn(api, "changeProjectIcon").mockRejectedValueOnce(new ApiFailure("icon_failed", "The icon could not be changed.", 500));
  mount({ selected: withIcon });
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Reset project icon" }));
  await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("The icon could not be changed."));
  expect(screen.getByRole("button", { name: "Reset project icon" })).toBeVisible();
});

it("reports a refused computer dialog and refreshes the project list", async () => {
  vi.spyOn(api, "chooseProjectImage").mockRejectedValue(new ApiFailure("settings_conflict", "Settings changed. Reload before saving.", 409));
  const { reload } = mount({ attached: true });
  const user = userEvent.setup();
  await waitFor(() => expect(api.shell).toHaveBeenCalled());
  const menu = await openIconMenu(user);
  await user.click(within(menu).getByRole("menuitem", { name: "Image from computer…" }));
  await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Settings changed. Reload before saving."));
  await waitFor(() => expect(reload).toHaveBeenCalled());
});

it("disables icon changes for a checkout without a usable metadata revision", async () => {
  const view = mount({ selected: { ...withIcon, metadata_revision: "01" } });
  const choose = await screen.findByRole("button", { name: "Change icon…" });
  expect(choose).toBeDisabled();
  expect(screen.getByRole("button", { name: "Reset project icon" })).toBeDisabled();
  view.rerender(<ProjectIconSetting query={query} catalog={catalog} members={[{ ...withIcon, metadata_revision: "9999999999999999999" }]}
    projectName="One" disabled={false} loading={false} reload={view.reload} />);
  expect(screen.getByRole("button", { name: "Change icon…" })).toBeDisabled();
  view.rerender(<ProjectIconSetting query={query} catalog={catalog} members={[withIcon]}
    projectName="One" disabled={false} loading={false} reload={view.reload} />);
  expect(screen.getByRole("button", { name: "Change icon…" })).toBeEnabled();
});

it("closes the icon menu cleanly when clicking Change icon… again", async () => {
  mount();
  const user = userEvent.setup();
  const trigger = await screen.findByRole("button", { name: "Change icon…" });
  await user.click(trigger);
  expect(await screen.findByRole("menu", { name: "Change project icon" })).toBeVisible();
  await user.click(trigger);
  await waitFor(() => expect(screen.queryByRole("menu", { name: "Change project icon" })).toBeNull());
});
