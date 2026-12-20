import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { ModelPrice } from "../../generated/ModelPrice";
import type { ServerSettings } from "../../generated/ServerSettings";
import { installMockFetch } from "../../test-support";
import { ModelPriceDialog } from "./ModelPriceDialog";

const settings = (patch: Partial<ServerSettings> = {}): ServerSettings => ({
  auto_settle: { after_days: null, on_merge: false, keep_pull_requests: true },
  snooze_presets: [],
  title_instructions: null,
  ...patch,
});

const price = (over: Partial<ModelPrice> = {}): ModelPrice => ({
  model: "claude-sonnet",
  input: 3,
  output: 15,
  cache_read: 0.3,
  cache_write: 3.75,
  ...over,
});

function serve(initial: ServerSettings) {
  const mock = installMockFetch();
  mock.handle("PUT", "/api/settings", initial);
  return mock;
}

let closed = 0;
let saved = 0;
beforeEach(() => {
  closed = 0;
  saved = 0;
});

const open = (model = "claude-sonnet") =>
  render(<ModelPriceDialog model={model} onClose={() => { closed += 1; }} onSaved={() => { saved += 1; }} />);

it("reads the model's standard rates and offers every tier", async () => {
  serve(settings({ model_prices: [price()] }));
  const user = userEvent.setup();
  open();
  expect(await screen.findByLabelText("Input")).toHaveValue(3);
  expect(screen.getByLabelText("Output")).toHaveValue(15);
  expect(screen.getByLabelText("Cached input")).toHaveValue(0.3);
  expect(screen.getByLabelText("Cache write")).toHaveValue(3.75);
  const tierTrigger = screen.getByRole("button", { name: "Tier" });
  expect(tierTrigger).toHaveTextContent("Standard");
  await user.click(tierTrigger);
  for (const tier of ["Standard", "Fast", "Priority", "Batch", "Flex", "Other"]) {
    expect(screen.getByRole("option", { name: tier })).toBeInTheDocument();
  }
  await user.keyboard("{Escape}");
});

it("shows another tier's own rates and an empty form where it has none", async () => {
  serve(settings({
    model_prices: [price(), price({ tier: "fast", input: 6, output: 30, cache_read: 0.6, cache_write: 7.5 })],
  }));
  const user = userEvent.setup();
  open();
  await screen.findByLabelText("Input");
  await user.type(screen.getByLabelText("Input"), "9");
  expect(screen.getByLabelText("Input")).toHaveValue(39);
  await user.click(screen.getByRole("button", { name: "Tier" }));
  await user.click(screen.getByRole("option", { name: "Fast" }));
  expect(screen.getByLabelText("Input")).toHaveValue(6);
  expect(screen.getByLabelText("Output")).toHaveValue(30);
  await user.click(screen.getByRole("button", { name: "Tier" }));
  await user.click(screen.getByRole("option", { name: "Priority" }));
  expect(screen.getByLabelText("Input")).toHaveValue(null);
  expect(screen.getByLabelText("Cache write")).toHaveValue(null);
});

it("saves the edited standard rates and the model it counts as", async () => {
  const mock = serve(settings({
    model_aliases: [{ model: "claude-sonnet", counts_as: "claude-opus" }],
    model_prices: [price({ input: 1, output: 2, cache_read: 0, cache_write: 0 })],
  }));
  const user = userEvent.setup();
  open();
  await screen.findByLabelText("Counts as");
  expect(screen.getByLabelText("Counts as")).toHaveValue("claude-opus");
  const input = screen.getByLabelText("Input");
  await user.clear(input);
  await user.type(input, "4");
  const output = screen.getByLabelText("Output");
  await user.clear(output);
  await user.type(output, "20");
  const alias = screen.getByLabelText("Counts as");
  await user.clear(alias);
  await user.type(alias, "claude-opus-5");
  await user.click(screen.getByRole("button", { name: "Save price" }));
  await waitFor(() => expect(saved).toBe(1));
  expect(closed).toBe(1);
  const stored = mock.handle("GET", "/api/settings").body as ServerSettings;
  expect(stored.model_prices).toEqual([price({ input: 4, output: 20, cache_read: 0, cache_write: 0 })]);
  expect(stored.model_aliases).toEqual([{ model: "claude-sonnet", counts_as: "claude-opus-5" }]);
});

it("keeps a non-standard rate under its tier, beside the standard one", async () => {
  const mock = serve(settings({ model_prices: [price()] }));
  const user = userEvent.setup();
  open();
  await screen.findByLabelText("Input");
  await user.click(screen.getByRole("button", { name: "Tier" }));
  await user.click(screen.getByRole("option", { name: "Fast" }));
  const rates: [label: string, value: string][] = [["Input", "6"], ["Output", "30"], ["Cached input", "0.6"], ["Cache write", "7.5"]];
  for (const [label, value] of rates) {
    await user.type(screen.getByLabelText(label), value);
  }
  await user.click(screen.getByRole("button", { name: "Save price" }));
  await waitFor(() => expect(saved).toBe(1));
  const stored = mock.handle("GET", "/api/settings").body as ServerSettings;
  expect(stored.model_prices).toEqual([price(), price({ tier: "fast", input: 6, output: 30, cache_read: 0.6, cache_write: 7.5 })]);
});

it("removes the price for the chosen tier when every rate is cleared, keeping the other tiers", async () => {
  const mock = serve(settings({
    model_aliases: [{ model: "claude-sonnet", counts_as: "claude-opus" }],
    model_prices: [
      price(),
      price({ tier: "fast", input: 6, output: 30, cache_read: 0.6, cache_write: 7.5 }),
    ],
  }));
  const user = userEvent.setup();
  open();
  await screen.findByLabelText("Input");
  for (const label of ["Input", "Output", "Cached input", "Cache write"]) await user.clear(screen.getByLabelText(label));
  await user.clear(screen.getByLabelText("Counts as"));
  await user.click(screen.getByRole("button", { name: "Save price" }));
  await waitFor(() => expect(saved).toBe(1));
  const stored = mock.handle("GET", "/api/settings").body as ServerSettings;
  expect(stored.model_prices).toEqual([price({ tier: "fast", input: 6, output: 30, cache_read: 0.6, cache_write: 7.5 })]);
  expect(stored.model_aliases).toEqual([]);
});

it("keeps the typed rates when the service refuses the save and says the changes are kept", async () => {
  const mock = serve(settings({ model_prices: [price()] }));
  mock.fail("/api/settings", 1, 500, "internal", "The price table could not be saved.", "PUT");
  const user = userEvent.setup();
  open();
  await screen.findByLabelText("Input");
  const input = screen.getByLabelText("Input");
  await user.clear(input);
  await user.type(input, "7");
  await user.click(screen.getByRole("button", { name: "Save price" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Your changes are kept. The price table could not be saved.");
  expect(input).toHaveValue(7);
  expect(screen.getByRole("button", { name: "Save price" })).toBeEnabled();
  expect(closed).toBe(0);
  expect(saved).toBe(0);
});

it("closes without saving when cancelled", async () => {
  const mock = serve(settings({ model_prices: [price()] }));
  const user = userEvent.setup();
  open();
  await screen.findByLabelText("Input");
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(closed).toBe(1);
  expect(saved).toBe(0);
  expect((mock.handle("GET", "/api/settings").body as ServerSettings).model_prices).toEqual([price()]);
});

it("shows a visible alert with Retry when loading settings fails, and enables Save price after retry succeeds", async () => {
  const mock = serve(settings({ model_prices: [price()] }));
  mock.fail("/api/settings", 1, 500, "internal", "Settings service unavailable.", "GET");
  const user = userEvent.setup();
  open();

  const alert = await screen.findByRole("alert");
  expect(alert).toBeVisible();
  expect(alert).toHaveTextContent("Settings service unavailable.");
  expect(screen.getByRole("button", { name: "Save price" })).toBeDisabled();

  const retryButton = screen.getByRole("button", { name: "Retry" });
  expect(retryButton).toBeVisible();
  await user.click(retryButton);

  await waitFor(() => expect(screen.getByRole("button", { name: "Save price" })).toBeEnabled());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByLabelText("Input")).toHaveValue(3);
  const settingsReads = vi.mocked(fetch).mock.calls.filter(
    ([url, init]) => (init?.method ?? "GET") === "GET" && String(url) === "/api/settings",
  );
  expect(settingsReads).toHaveLength(2);
});
