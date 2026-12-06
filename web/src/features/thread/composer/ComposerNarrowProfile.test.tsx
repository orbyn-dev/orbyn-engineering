import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createProfilesMock } from "../../../../mock/profiles";
import { ApiFailure, api } from "../../../api/client";
import type { EngineModels, EngineStatus, Thread } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { forgetApplications, setProfilesApi } from "../../profiles";
import { Composer } from "./Composer";

class NarrowResizeObserver {
  constructor(private readonly cb: ResizeObserverCallback) {}
  observe(target: Element) {
    this.cb([{ target, contentRect: { width: 380 } } as ResizeObserverEntry], this as unknown as ResizeObserver);
  }
  unobserve() {}
  disconnect() {}
}

const makeEngine = (managed = true) =>
  ({
    id: "claude",
    name: "Claude",
    installed: true,
    capabilities: { managed, permission_modes: ["supervised", "auto_edits", "auto", "full_access"], approvals: true, skill_delivery: [] },
  }) as unknown as EngineStatus;

const makeThread = (patch: Partial<Thread> = {}): Thread =>
  ({
    id: "t1",
    project_id: "p1",
    title: "Narrow composer",
    engine: "claude",
    model: "claude-opus",
    cwd: "/r",
    worktree: null,
    skill_profile: null,
    scratch: false,
    active_run: null,
    last_run_state: null,
    created_at: "",
    updated_at: "",
    lifecycle: { permission_mode: "supervised" },
    ...patch,
  }) as unknown as Thread;

const catalog: EngineModels = {
  engine: "claude",
  source: "engine",
  checked_at: "fixture",
  error: null,
  fallback: false,
  models: [{ id: "claude-opus", label: "Claude Opus", description: null, is_default: true, custom: false, options: [] }],
  options: [],
  agents: [],
  output_styles: [],
};

let refreshThread: ReturnType<typeof vi.fn>;

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", NarrowResizeObserver);
  useUi.setState({ drafts: {}, stashes: {} });
  refreshThread = vi.fn(async () => undefined);
  useWorkspace.setState({
    approvals: { data: [], error: null, loading: false },
    engines: { data: [makeEngine(true)], error: null, loading: false },
    threads: { t1: makeThread() },
    refreshThread: refreshThread as never,
  });
  useModelStore.setState({ byEngine: { claude: catalog }, loading: {}, errors: {} });
  vi.spyOn(api, "queue").mockResolvedValue([]);
  vi.spyOn(api, "models").mockResolvedValue(catalog);
  vi.spyOn(api, "thread").mockResolvedValue(makeThread());
});

afterEach(() => {
  forgetApplications();
  setProfilesApi(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function openProfileSubmenu(user: ReturnType<typeof userEvent.setup>) {
  const overflow = await screen.findByRole("button", { name: "Composer controls" });
  await user.click(overflow);
  const controlsMenu = await screen.findByRole("menu", { name: "Composer controls" });
  await user.click(within(controlsMenu).getByRole("menuitem", { name: "Profile" }));
  return await screen.findByRole("menu", { name: "Profile" });
}

describe("Composer narrow folded Profile submenu", () => {
  it("lists No profile checked, shows disabled non-startable reason, applies a profile, updates the current mark, and clears to No profile", async () => {
    const mock = createProfilesMock();
    setProfilesApi(mock);
    const user = userEvent.setup();
    const { container } = render(<Composer thread={makeThread()} engine={makeEngine(true)} showContext />);

    expect(container.querySelector(".composer-controls[data-folded]")).not.toBeNull();

    const submenu = await openProfileSubmenu(user);
    expect(within(submenu).getByRole("menuitem", { name: "No profile" })).toHaveAttribute("aria-current", "true");

    const disabledItem = within(submenu).getByRole("menuitem", { name: /^Codex builder/ });
    expect(disabledItem).toBeDisabled();
    expect(disabledItem).toHaveAttribute("title", expect.stringContaining("Codex is not installed."));
    expect(within(submenu).getByText("Codex is not installed.")).toBeVisible();

    await user.click(within(submenu).getByRole("menuitem", { name: /^Careful/ }));
    await waitFor(() => expect(mock.writes).toEqual(["apply:thread:t1:builtin:careful:ack="]));
    expect(refreshThread).toHaveBeenCalledWith("t1");
    expect(screen.queryByRole("dialog")).toBeNull();

    const submenuAfterApply = await openProfileSubmenu(user);
    expect(within(submenuAfterApply).getByRole("menuitem", { name: /^Careful/ })).toHaveAttribute("aria-current", "true");
    expect(within(submenuAfterApply).getByRole("menuitem", { name: "No profile" })).not.toHaveAttribute("aria-current");

    await user.click(within(submenuAfterApply).getByRole("menuitem", { name: "No profile" }));
    const submenuAfterClear = await openProfileSubmenu(user);
    await waitFor(() =>
      expect(within(submenuAfterClear).getByRole("menuitem", { name: "No profile" })).toHaveAttribute("aria-current", "true"),
    );
    expect(within(submenuAfterClear).getByRole("menuitem", { name: /^Careful/ })).not.toHaveAttribute("aria-current");
  });

  it("opens the grant ConfirmDialog when selecting a grant-raising profile from the folded submenu and applies with ack_grants on confirm", async () => {
    const mock = createProfilesMock();
    setProfilesApi(mock);
    const user = userEvent.setup();
    const { container } = render(<Composer thread={makeThread()} engine={makeEngine(true)} showContext />);

    const submenu = await openProfileSubmenu(user);
    await user.click(within(submenu).getByRole("menuitem", { name: /^Hands off/ }));

    const dialog = await screen.findByRole("dialog");
    expect(container.querySelector(".composer-controls[data-folded]")?.contains(dialog)).toBe(false);
    expect(within(dialog).getByText("Full access: runs any command without asking.")).toBeVisible();
    expect(within(dialog).getByText("Autopilot Full: merges when checks pass.")).toBeVisible();
    expect(mock.writes).toEqual([]);

    await user.click(within(dialog).getByRole("button", { name: "Apply" }));
    await waitFor(() =>
      expect(mock.writes).toEqual(["apply:thread:t1:01j0000000000000000000a003:ack=full_access+autopilot_full"]),
    );
  });

  it("opens the grant ConfirmDialog on 409 confirm_required from the server and sends ack_grants on confirm", async () => {
    const mock = createProfilesMock();
    const realApply = mock.applyToThread;
    let attempts = 0;
    mock.applyToThread = async (id, body) => {
      attempts += 1;
      if (attempts === 1) throw new ApiFailure("confirm_required", "Confirm.", 409, { grants: ["full_access"] });
      return realApply(id, body);
    };
    setProfilesApi(mock);
    const user = userEvent.setup();
    render(<Composer thread={makeThread()} engine={makeEngine(true)} showContext />);

    const submenu = await openProfileSubmenu(user);
    await user.click(within(submenu).getByRole("menuitem", { name: /^Careful/ }));

    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("Full access: runs any command without asking.")).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(mock.writes).toEqual(["apply:thread:t1:builtin:careful:ack=full_access"]));
  });

  it("disables the Profile entry while a run is active and omits it on unmanaged engines", async () => {
    const mock = createProfilesMock();
    setProfilesApi(mock);
    const user = userEvent.setup();
    const busyView = render(
      <Composer thread={makeThread({ active_run: { id: "r1", state: "running" } as never })} engine={makeEngine(true)} showContext />,
    );
    await user.click(await screen.findByRole("button", { name: "Composer controls" }));
    const busyMenu = await screen.findByRole("menu", { name: "Composer controls" });
    await waitFor(() => expect(within(busyMenu).getByRole("menuitem", { name: "Profile" })).toBeDisabled());
    await user.keyboard("{Escape}");
    busyView.unmount();

    const unmanagedEngine = makeEngine(false);
    useWorkspace.setState({ engines: { data: [unmanagedEngine], error: null, loading: false } });
    render(<Composer thread={makeThread()} engine={unmanagedEngine} showContext />);
    await user.click(await screen.findByRole("button", { name: "Composer controls" }));
    const unmanagedMenu = await screen.findByRole("menu", { name: "Composer controls" });
    expect(within(unmanagedMenu).queryByRole("menuitem", { name: "Profile" })).toBeNull();
  });
});
