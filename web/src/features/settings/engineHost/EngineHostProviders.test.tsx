import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it } from "vitest";
import { createEngineHostMock } from "../../../../mock/engineHost";
import type { MockApi } from "../../../../mock/api";
import type { EngineStatus } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { ProvidersSection } from "../providers/Providers";
import { RuntimeExtras } from "../providers/workspace/providerRuntimeExtras";
import { EngineHostBanner } from "./HostCard";
import { KeyStorageRow } from "./KeyStorage";
import { setEngineHostApi } from "../../enginehost";

const store = { raw: [], instances: [], disabled: false, error: null, conflict: false, save: () => undefined, reload: () => undefined };
let mock: MockApi;
const engine = (id: string) => (mock.handle("GET", "/api/engines").body as EngineStatus[]).find((entry) => entry.id === id)!;

beforeEach(async () => {
  mock = installMockFetch();
  await useWorkspace.getState().refreshEngines();
});
afterEach(() => setEngineHostApi(null));

it("shows neither group on the Providers page while the service reports no engine host data", async () => {
  const user = userEvent.setup();
  render(<ProvidersSection />);
  await user.click(await screen.findByRole("button", { name: /^Advanced/ }));
  expect(await screen.findByText("ACP registry")).toBeVisible();
  expect(screen.queryByText("Engine host")).toBeNull();
  expect(screen.queryByText("API key storage")).toBeNull();
});

it("shows the Engine host and API key storage groups at the end of the Providers page once the service reports them", async () => {
  const user = userEvent.setup();
  setEngineHostApi(createEngineHostMock());
  render(<ProvidersSection />);
  await user.click(await screen.findByRole("button", { name: /^Advanced/ }));
  expect(await screen.findByRole("table", { name: "Engine host" })).toBeVisible();
  expect(await screen.findByRole("table", { name: "API key storage" })).toBeVisible();
});

it("shows a provider's host banner, API key row and Engine host card on its runtime page", async () => {
  setEngineHostApi(createEngineHostMock());
  const codex = engine("codex");
  render(
    <>
      <EngineHostBanner engineId="codex" />
      <RuntimeExtras engine={codex} store={store as never} onRecheck={() => undefined} onRemoved={() => undefined} />
      <KeyStorageRow engineId={codex.id} />
    </>,
  );
  expect(await screen.findByRole("group", { name: "Engine host" })).toBeVisible();
  expect(screen.getAllByRole("alert").some((alert) => /Codex engine host stopped at/.test(alert.textContent ?? ""))).toBe(true);
  expect(await screen.findByText("Orbyn stores nothing; Codex keeps its own sign-in.")).toBeVisible();
});

it("changes nothing on a runtime page while no host is reported", () => {
  const codex = engine("codex");
  render(
    <>
      <EngineHostBanner engineId="codex" />
      <RuntimeExtras engine={codex} store={store as never} onRecheck={() => undefined} onRemoved={() => undefined} />
      <KeyStorageRow engineId={codex.id} />
    </>,
  );
  expect(screen.queryByRole("group", { name: "Engine host" })).toBeNull();
  expect(screen.queryByText("API key storage")).toBeNull();
});

it("resolves a named engine instance to its family host card and banner, and lets stopped OpenCode serve Start", async () => {
  const hostMock = createEngineHostMock({
    hosts: [{ id: "opencode", name: "OpenCode", state: "stopped", can_retry: false }],
  });
  setEngineHostApi(hostMock);
  const instance = { ...engine("opencode"), id: "opencode:work", instance_of: "opencode", name: "OpenCode Work" } as EngineStatus;
  const withInstance = { ...store, instances: [{ id: "opencode:work" }], raw: [{ id: "opencode:work" }] };
  render(<RuntimeExtras engine={instance} store={withInstance as never} onRecheck={() => undefined} onRemoved={() => undefined} />);
  const card = await screen.findByRole("group", { name: "Engine host" });
  const start = within(card).getByRole("button", { name: "Start" });
  expect(start).toBeVisible();
  const user = userEvent.setup();
  await user.click(start);
  await waitFor(() => expect(hostMock.writes).toEqual(["retry:opencode"]));
});
