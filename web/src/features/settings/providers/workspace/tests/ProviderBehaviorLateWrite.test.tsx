import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useWorkspace } from "../../../../../product/state/workspace";
import { ApiFailure, api as settingsApi } from "../../../api";
import { BehaviorArea } from "../areas/providerBehaviorArea";
import { clearProviderDrafts } from "../state/providerDrafts";
import { installProvidersMockLifecycle } from "./test-support";

installProvidersMockLifecycle({
  onBeforeRefresh: () => {
    useWorkspace.setState({
      projects: {
        data: [
          { id: "p-app", name: "Orbyn App" },
          { id: "p-two", name: "Second" },
        ] as never,
        error: null,
        loading: false,
      },
    });
  },
});

afterEach(() => clearProviderDrafts());

const accountA = {
  id: "codex",
  name: "Codex A",
  tier: "native",
  installed: true,
  auth: "logged_in",
  account: "a@example.com",
  capabilities: {},
} as never;

const accountB = {
  id: "codex-b",
  name: "Codex B",
  tier: "native",
  installed: true,
  auth: "logged_in",
  account: "b@example.com",
  instance_of: "codex",
  capabilities: {},
} as never;

const viewFor = (model: string, account?: string, generation = "g1") => {
  const baseModel = account === "codex-b" ? "gpt-6-b" : "gpt-6-a";
  return {
    engine: "codex",
    ...(account ? { account } : {}),
    model,
    options: [
      {
        id: "model",
        label: "Model",
        offered: [baseModel, "new-draft"],
        ...(generation === "none" ? {} : { requested: model }),
      },
    ],
    selection: { schema_version: 1, provider: "codex", model, options: {} },
    generation,
    layers: [],
    readback: "none",
    applies: "next_turn",
  } as never;
};

describe("UX-916: late behavior write settlement across account switches", () => {
  for (const operation of ["Save", "Clear"] as const) {
    for (const success of [true, false]) {
      for (const back of [true, false]) {
        it(`${operation} late ${success ? "success" : "failure"}${back ? " after returning to A" : " while on B"}`, async () => {
          let finish!: () => void;
          const pending = new Promise<never>((resolve, reject) => {
            finish = () =>
              success
                ? resolve({} as never)
                : reject(new ApiFailure("unavailable", "Old account request failed", 503));
          });
          const read = vi
            .spyOn(settingsApi, "providerBehavior")
            .mockImplementation(async (_engineId, query) =>
              query?.account === "codex-b" ? viewFor("gpt-6-b", "codex-b") : viewFor("gpt-6-a"),
            );
          const save = vi.spyOn(settingsApi, "setProviderBehavior").mockReturnValue(pending);
          const clear = vi.spyOn(settingsApi, "clearProviderBehavior").mockReturnValue(pending);
          try {
            const user = userEvent.setup();
            render(
              <BehaviorArea
                engine={accountA}
                engines={[accountA, accountB]}
                instances={[]}
                matrix={null}
                record={null}
                onOpenModels={() => undefined}
                onRefreshModels={() => undefined}
              />,
            );
            const field = () => screen.getByRole("combobox", { name: "Account default model" });
            const at = async (model: string) => waitFor(() => expect(field()).toHaveValue(model));
            await at("gpt-6-a");
            await user.click(screen.getByRole("button", { name: `${operation} account default` }));
            expect(operation === "Save" ? save : clear).toHaveBeenCalledTimes(1);
            await user.click(screen.getByRole("button", { name: "Codex B" }));
            await at("gpt-6-b");
            if (back) {
              await user.click(screen.getByRole("button", { name: "Codex A" }));
              await at("gpt-6-a");
            }
            await user.selectOptions(field(), "new-draft");
            expect(field()).toHaveValue("new-draft");

            await act(async () => {
              finish();
              await pending.catch(() => undefined);
            });

            expect(field()).toHaveValue("new-draft");
            expect(screen.queryByText(/Old account request failed/)).toBeNull();
            expect(screen.queryByText("Account default updated")).toBeNull();
            expect(screen.queryByText(/Account default cleared/)).toBeNull();
            expect(save.mock.calls.length + clear.mock.calls.length).toBe(1);
          } finally {
            void pending.catch(() => undefined);
            finish();
            read.mockRestore();
            save.mockRestore();
            clear.mockRestore();
          }
        });
      }
    }
  }

  it("does not clear active busy state or clobber a newer Save started after returning to A", async () => {
    let finishFirst!: () => void;
    let finishSecond!: () => void;
    const firstPending = new Promise<never>((_resolve, reject) => {
      finishFirst = () => reject(new ApiFailure("unavailable", "Old account request failed", 503));
    });
    const secondPending = new Promise<never>((resolve) => {
      finishSecond = () => resolve({} as never);
    });
    let activeModelA = "gpt-6-a";
    let activeGenA = "g1";
    const read = vi.spyOn(settingsApi, "providerBehavior").mockImplementation(async (_engineId, query) =>
      query?.account === "codex-b" ? viewFor("gpt-6-b", "codex-b") : viewFor(activeModelA, undefined, activeGenA),
    );
    const save = vi
      .spyOn(settingsApi, "setProviderBehavior")
      .mockReturnValueOnce(firstPending)
      .mockImplementationOnce(async (_id, body) => {
        activeModelA = body.model ?? "new-draft";
        activeGenA = "g2";
        return secondPending;
      });
    try {
      const user = userEvent.setup();
      render(
        <BehaviorArea
          engine={accountA}
          engines={[accountA, accountB]}
          instances={[]}
          matrix={null}
          record={null}
          onOpenModels={() => undefined}
          onRefreshModels={() => undefined}
        />,
      );
      const field = () => screen.getByRole("combobox", { name: "Account default model" });
      await waitFor(() => expect(field()).toHaveValue("gpt-6-a"));

      await user.click(screen.getByRole("button", { name: "Save account default" }));
      await user.click(screen.getByRole("button", { name: "Codex B" }));
      await waitFor(() => expect(field()).toHaveValue("gpt-6-b"));
      await user.click(screen.getByRole("button", { name: "Codex A" }));
      await waitFor(() => expect(field()).toHaveValue("gpt-6-a"));

      await user.selectOptions(field(), "new-draft");
      await user.click(screen.getByRole("button", { name: "Save account default" }));
      expect(screen.getByRole("button", { name: "Save account default" })).toBeDisabled();

      await act(async () => {
        finishFirst();
        await firstPending.catch(() => undefined);
      });
      expect(screen.queryByText(/Old account request failed/)).toBeNull();
      expect(screen.getByRole("button", { name: "Save account default" })).toBeDisabled();
      expect(field()).toHaveValue("new-draft");

      await act(async () => {
        finishSecond();
        await secondPending;
      });
      expect(await screen.findByText("Account default updated")).toBeVisible();
      expect(field()).toHaveValue("new-draft");
      expect(screen.getByRole("button", { name: "Save account default" })).toBeEnabled();
    } finally {
      void firstPending.catch(() => undefined);
      void secondPending.catch(() => undefined);
      finishFirst();
      finishSecond();
      read.mockRestore();
      save.mockRestore();
    }
  });

  it("handles normal Save and Clear on the active account without switching", async () => {
    let savedModel = "gpt-6-a";
    let savedGen = "g1";
    const read = vi.spyOn(settingsApi, "providerBehavior").mockImplementation(async () =>
      viewFor(savedModel, undefined, savedGen),
    );
    const save = vi
      .spyOn(settingsApi, "setProviderBehavior")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Save failed", 503))
      .mockImplementationOnce(async (_id, body) => {
        savedModel = body.model ?? "new-draft";
        savedGen = "g2";
        return {} as never;
      });
    const clear = vi.spyOn(settingsApi, "clearProviderBehavior").mockImplementation(async () => {
      savedModel = "gpt-6-a";
      savedGen = "none";
      return {} as never;
    });
    try {
      const user = userEvent.setup();
      render(
        <BehaviorArea
          engine={accountA}
          engines={[accountA, accountB]}
          instances={[]}
          matrix={null}
          record={null}
          onOpenModels={() => undefined}
          onRefreshModels={() => undefined}
        />,
      );
      const field = () => screen.getByRole("combobox", { name: "Account default model" });
      await waitFor(() => expect(field()).toHaveValue("gpt-6-a"));

      await user.selectOptions(field(), "new-draft");
      await user.click(screen.getByRole("button", { name: "Save account default" }));
      expect(await screen.findByText("Save failed")).toBeVisible();
      expect(field()).toHaveValue("new-draft");

      await user.click(screen.getByRole("button", { name: "Save account default" }));
      expect(await screen.findByText("Account default updated")).toBeVisible();
      expect(field()).toHaveValue("new-draft");

      await user.click(screen.getByRole("button", { name: "Clear account default" }));
      expect(await screen.findByText("Account default cleared; the harness default applies again.")).toBeVisible();
      expect(field()).toHaveValue("gpt-6-a");
      expect(screen.getByRole("button", { name: "Clear account default" })).toBeDisabled();
    } finally {
      read.mockRestore();
      save.mockRestore();
      clear.mockRestore();
    }
  });
});
