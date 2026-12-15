import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { ChatSection } from "./ChatSection";
import { DiffsSection } from "./DiffsSection";
import { preferenceWrites, sentEdits } from "../rows/preferenceWrites.test-support";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});
afterEach(() => vi.restoreAllMocks());

it("shows Open links from other apps here on a Mac client", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  render(<ChatSection />);
  expect(await screen.findByRole("switch", { name: "Open links from other apps here" })).toBeInTheDocument();
  expect(screen.getByText("macOS links open in the Browser panel")).toBeVisible();
});

it("leaves Open links from other apps here out on a Windows client", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  render(<ChatSection />);
  // Wait for the preferences to arrive before calling the row absent.
  expect(await screen.findByRole("switch", { name: "Snooze until limits reset" })).toBeInTheDocument();
  expect(screen.queryByRole("switch", { name: "Open links from other apps here" })).toBeNull();
  expect(screen.queryByText("macOS links open in the Browser panel")).toBeNull();
});

it("offers the reference usage-limit defaults with their existing preference keys", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  expect(await screen.findByRole("switch", { name: "Snooze until limits reset" })).not.toBeChecked();
  await user.click(screen.getByRole("switch", { name: "Resume after usage limits" }));
  await waitFor(() => expect(sentEdits()).toEqual([{ auto_resume_limited_threads: { op: "set", value: true } }]));
  const [write] = preferenceWrites();
  expect(write?.scope).toEqual({});
  expect(Object.keys(write?.if_match ?? {})).toEqual(["auto_resume_limited_threads"]);
});

it("turns review guides on and sets the guide model", async () => {
  const user = userEvent.setup();
  render(<DiffsSection />);
  await user.click(await screen.findByRole("switch", { name: "Review guides" }));
  await waitFor(() => expect(sentEdits()).toEqual([{ review_guides_enabled: { op: "set", value: true } }]));
  expect(screen.getByLabelText("Guide instructions")).toBeInTheDocument();
  await user.type(screen.getByLabelText("Guide model"), "big-model");
  await user.tab();
  await waitFor(() => expect(sentEdits()).toEqual([
    { review_guides_enabled: { op: "set", value: true } },
    { review_guide_model: { op: "set", value: "big-model" } },
  ]));
});

it("sets the diff view from settings and follows the diff panel's stored layout", async () => {
  const user = userEvent.setup();
  useUi.getState().setPrefs({ diffLayout: "stacked" });
  render(<DiffsSection />);
  const group = await screen.findByRole("radiogroup", { name: "Diff view" });
  expect(within(group).getByRole("radio", { name: "Unified" })).toBeChecked();
  await user.click(within(group).getByRole("radio", { name: "Split" }));
  expect(useUi.getState().diffLayout).toBe("split");
  act(() => useUi.getState().setPrefs({ diffLayout: "stacked" }));
  expect(within(group).getByRole("radio", { name: "Unified" })).toBeChecked();
});

it("offers Never as the only live idle-compaction choice and says why the other two wait", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  const group = await screen.findByRole("radiogroup", { name: "Idle compaction" });
  // Whatever is stored, nothing compacts: the control reads Never.
  expect(within(group).getByRole("radio", { name: "Never" })).toBeChecked();
  for (const name of ["On return", "Before cache expiry"]) {
    const choice = within(group).getByRole("radio", { name });
    expect(choice).toBeDisabled();
    expect(choice).toHaveAttribute("title", "Compaction spends model usage you did not ask for at that moment");
    await user.click(choice);
  }
  expect(screen.getByText(/idle compaction uses unrequested model tokens/)).toBeVisible();
  expect(screen.queryByText(/Planned/)).toBeNull();
  expect(sentEdits().filter((edit) => "idle_compaction" in edit)).toEqual([]);
});

it("s-x-chat-links: draws the search engine, where links open, links from other apps on a Mac, and the idle-thread and usage-limit rows", async () => {
  const user = userEvent.setup();
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  render(<ChatSection />);
  const engine = await screen.findByRole("button", { name: "Search engine" });
  expect(engine).toHaveTextContent("Google");
  await user.click(engine);
  expect(within(screen.getByRole("listbox")).getAllByRole("option").map((option) => option.textContent)).toEqual(["Google", "DuckDuckGo", "Bing", "Brave", "Kagi", "Startpage", "Custom…"]);
  await user.click(engine);
  expect(screen.getByText("For the Browser panel’s address bar")).toBeVisible();
  const links = screen.getByRole("radiogroup", { name: "Open links in" });
  expect(within(links).getAllByRole("radio").map((radio) => radio.textContent)).toEqual(["System browser", "Browser panel"]);
  expect(within(links).getByRole("radio", { name: "System browser" })).toBeChecked();
  expect(screen.getByRole("switch", { name: "Open links from other apps here" })).toBeInTheDocument();
  expect(screen.getByText("macOS links open in the Browser panel")).toBeVisible();
  expect(screen.getByText("Idle threads and limits")).toBeVisible();
  expect(screen.getByRole("switch", { name: "Compact idle threads" })).not.toBeChecked();
  const compaction = screen.getByRole("radiogroup", { name: "Idle compaction" });
  expect(within(compaction).getAllByRole("radio").map((radio) => radio.textContent)).toEqual(["On return", "Before cache expiry", "Never"]);
  expect(within(compaction).getByRole("radio", { name: "Never" })).toBeChecked();
  expect(within(compaction).getByRole("radio", { name: "On return" })).toBeDisabled();
  expect(screen.getByRole("switch", { name: "Snooze until limits reset" })).toBeInTheDocument();
  expect(screen.getByRole("switch", { name: "Resume after usage limits" })).toBeInTheDocument();
});
