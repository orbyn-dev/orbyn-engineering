import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { useConnection } from "../../../../../product/state/connection";
import { useModelStore } from "../../../../../product/state/modelStore";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import * as parts from "../../ProviderParts";
import { ProvidersSection } from "../../Providers";

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ offline: false });
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
});

afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ offline: false });
});

async function openOpenCodeModels() {
  mock.reset("providers-models-capabilities");
  await useWorkspace.getState().refreshEngines();
  for (const id of ["opencode_work", "opencode_personal"]) {
    await useModelStore.getState().reload(id);
  }
  const user = userEvent.setup();
  render(<ProvidersSection />);
  const table = await screen.findByRole("table", { name: "Providers" });
  await user.click(within(table).getByRole("button", { name: "Open OpenCode" }));
  await screen.findByRole("heading", { level: 2, name: "OpenCode" });
  await user.click(await screen.findByRole("tab", { name: "Models" }));
  return user;
}

describe("custom model ID drafts", () => {
  it.each([
    { pending: false, switchAccount: false },
    { pending: false, switchAccount: true },
    { pending: true, switchAccount: false },
    { pending: true, switchAccount: true },
  ])("keeps manual IDs scoped to their account (pending=$pending, switching=$switchAccount)", async ({ pending, switchAccount }) => {
    let finish!: (ok: boolean) => void;
    const reply = new Promise<boolean>((resolve) => { finish = resolve; });
    const submitted = vi.fn((_engine: string, _id: string) => reply);
    vi.spyOn(parts, "useCustomModels").mockImplementation((engine) => ({
      mine: [],
      disabled: false,
      busy: false,
      error: null,
      retry: null,
      remove: async () => false,
      add: (id: string) => submitted(engine.id, id),
    }));

    const user = await openOpenCodeModels();
    await screen.findByRole("table", { name: "Models for Work" });
    const field = () => screen.getByRole("textbox", { name: "Model ID" });

    await user.type(field(), "work-id");
    if (pending) await user.click(screen.getByRole("button", { name: "Add custom model ID" }));
    if (switchAccount) {
      await user.click(within(screen.getByRole("group", { name: "Account" })).getByRole("button", { name: "Personal" }));
      await screen.findByRole("table", { name: "Models for Personal" });
      expect(field()).toHaveValue("");
    }

    await user.clear(field());
    await user.type(field(), "newer-id");
    await act(async () => {
      finish(true);
      await reply;
    });

    expect(field()).toHaveValue("newer-id");
    expect(submitted).toHaveBeenCalledTimes(pending ? 1 : 0);
    if (pending) expect(submitted).toHaveBeenCalledWith("opencode_work", "work-id");
  });
});
