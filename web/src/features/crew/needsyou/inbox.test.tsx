import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { Thread } from "../../../generated/Thread";
import type { Project } from "../../../generated/Project";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { HELD } from "../autopilot/approvals/copy";
import { BackgroundTab } from "../autopilot/approvals/Background";
import { inApp, randomNonce, trustedClick } from "../autopilot/approvals/test-support";
import { renderPreviewFrame } from "../shared/test-support";
import { NeedsYouInbox, resetInboxContinuity } from "./NeedsYouInbox";
import { NeedsYouShared, useSharedNeeds } from "./NeedsYouShared";
import { NEEDS_REFRESH_MS, useNeedsYou } from "./useNeedsYou";

let mock: MockApi;
const invoke = vi.fn<(command: string, args?: Record<string, unknown>) => unknown>();
// The frame helper imports App and sets this file's Crew frame deadline (2 × FRAME_LOAD_TIMEOUT) when it loads, so it
// is a static import here: imported inside the live-frame test it lands after Vitest has fixed that test's 5 s deadline,
// and the frame's own 15 s wait for the cold app chunk then cannot finish. Every test installs the owned mock in
// beforeEach, before it renders or reads anything.
beforeEach(async () => {
  resetInboxContinuity();
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  window.location.hash = "";
  window.localStorage.clear();
  invoke.mockReset();
  invoke.mockImplementation(async () => randomNonce());
  await inApp(false);
});

const calls = (part: string) => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes(part));
const writes = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method && init.method !== "GET");

async function open(scenario: "crew" | `crew-${string}`) {
  mock.reset(scenario);
  const user = userEvent.setup();
  const view = render(<NeedsYouInbox />);
  return { user, view };
}

/** The repository the areas read needs, as the areas page's own tests give it. */
const gitProject = (id: string, name: string) => ({ id, name, trusted: true, is_git: true, path: `/fixture/${id}` }) as Project;
function twoGitProjects() {
  useWorkspace.setState({ projects: { data: [gitProject("p-app", "orbyn-engineering"), gitProject("p-two", "other-repo")], loading: false, error: null } });
}
function oneGitProject() {
  useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project], loading: false, error: null } });
}

const list = () => screen.findByRole("list", { name: "Needs you" });

describe("the Needs you inbox on live data", () => {
  it("draws nothing while Crew Preview is off (the default scenario answers 404)", async () => {
    mock.reset("default");
    const { container } = render(<NeedsYouInbox />);
    await waitFor(() => expect(calls("/api/crew/preview")).toHaveLength(1));
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(container).toBeEmptyDOMElement();
    expect(calls("/api/crew/approvals/held")).toHaveLength(0);
  });

  it("lists held commands, the break on main and a background run, ranked, with the one count over all of them", async () => {
    await open("crew-held-account");
    const items = within(await list()).getAllByRole("listitem");
    // High risk first (the break on main), then the items without a stated risk, oldest first (the run is from 7 Nov).
    expect(items).toHaveLength(5);
    expect(items[0]).toHaveTextContent("Main broke and the cause isn’t certain");
    // Only a review item draws chips (v37): the break on main keeps its risk for the ranking alone. No row is amber.
    for (const row of items) {
      expect(row.querySelector(".ny-tag")).toBeNull();
      expect(row).not.toHaveAttribute("data-hi");
    }
    expect(items[0]).toHaveTextContent("Watch on main · 9be4410");
    expect(items[0]).toHaveTextContent("Nothing has been reverted. Main stays as it is until you choose.");
    expect(items[1]).toHaveTextContent("Paused: budget reached");
    expect(items[1]).toHaveTextContent("The run stopped at its budget. The budget cannot be changed; turn the crew off, or create a new crew with a bigger budget.");
    expect(items[1]).toHaveTextContent("Background crew · Fix failing CI");
    expect(items[2]).toHaveTextContent("DELETE FROM sessions");
    expect(items[3]).toHaveTextContent("aws s3 rb");
    expect(items[4]).toHaveTextContent("DELETE FROM orders");
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getAllByRole("button").map((one) => one.textContent)).toEqual(["Needs you 5", "Approvals 3", "Main 1", "Background 1"]);
    expect(bar).not.toHaveTextContent("Risk and reversibility");
  });

  it("a filter shows one kind and says which is pressed", async () => {
    const { user } = await open("crew-held-account");
    await list();
    await user.click(screen.getByRole("button", { name: "Approvals 3" }));
    expect(screen.getByRole("button", { name: "Approvals 3" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Needs you 5" })).toHaveAttribute("aria-pressed", "false");
    expect(within(screen.getByRole("list", { name: "Needs you" })).getAllByRole("listitem")).toHaveLength(3);
  });

  it("lists a task a trip wire stopped, and its Open goes to Activity", async () => {
    const { user } = await open("crew-tripwire");
    const item = (await screen.findByText("Stopped · too many denials")).closest("li") as HTMLElement;
    expect(item).toHaveTextContent("Tighten the redirect allow-list");
    expect(item).not.toHaveTextContent("task-client");
    await user.click(within(item).getByRole("button", { name: /^Open/ }));
    expect(window.location.hash).toBe("#/crew/activity?task=task-client");
  });

  it("Dismiss on a stop asks the service, which clears the row; nothing is remembered in this browser", async () => {
    const { user, view } = await open("crew-tripwire");
    const item = (await screen.findByText("Stopped · too many denials")).closest("li") as HTMLElement;
    expect(item).toHaveTextContent("3 denials in a row stopped the task.");
    await user.click(within(item).getByRole("button", { name: /^Dismiss/ }));
    await waitFor(() => expect(screen.queryByText("Stopped · too many denials")).toBeNull());
    const posts = vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === "/api/crew/needs-you/dismiss" && init?.method === "POST");
    expect(posts.map(([, init]) => JSON.parse(String(init?.body)))).toEqual([{ kind: "tripwire_stop", id: "task-client" }]);
    expect(window.localStorage.getItem("orbyn.needsyou.dismissedStops")).toBeNull();
    view.unmount();
    render(<NeedsYouInbox />);
    await screen.findByRole("list", { name: "Needs you" });
    expect(screen.queryByText("Stopped · too many denials")).toBeNull();
  });

  it("a demoted area is one line with its record, ranked below what waits on you (needsyou-demoted)", async () => {
    oneGitProject();
    await open("crew-areas-tripped");
    const items = within(await list()).getAllByRole("listitem");
    const item = items.find((one) => one.textContent?.includes("moved from Full to On")) as HTMLElement;
    expect(item).toHaveTextContent("web/auth moved from Full to On: 2 reverts in 14 days. Review or override.");
    expect(item).toHaveTextContent("Autopilot by area · circuit breaker · 9 merges in the window");
    expect(item).toHaveTextContent("Nothing is blocked. A High risk diff in web/auth now waits for you at the merge gate; Low and Medium still merge by themselves. Dismiss is remembered on this browser.");
    // It blocks nothing, so it waits below every item that waits on the person, whatever its age.
    expect(items[items.length - 1]).toBe(item);
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getByRole("button", { name: "Autonomy 1" })).toBeVisible();
  });

  it("a demotion's Dismiss is remembered on this browser: nothing is sent, and another read does not bring it back", async () => {
    oneGitProject();
    const { user, view } = await open("crew-areas-tripped");
    const item = (await screen.findByText("web/auth moved from Full to On: 2 reverts in 14 days. Review or override.")).closest("li") as HTMLElement;
    await user.click(within(item).getByRole("button", { name: /^Dismiss/ }));
    expect(screen.queryByText(/moved from Full to On/)).toBeNull();
    expect(writes()).toHaveLength(0);
    const stored = () => JSON.parse(window.localStorage.getItem("orbyn.needsyou.dismissedAutonomy") ?? "[]") as string[];
    expect(stored()).toHaveLength(1);
    view.unmount();
    render(<NeedsYouInbox />);
    await screen.findByRole("list", { name: "Needs you" });
    expect(screen.queryByText(/moved from Full to On/)).toBeNull();
    expect(stored()).toHaveLength(1);
  });

  it("the scoped inbox does not show the old ambiguous autonomy footer", async () => {
    twoGitProjects();
    const first = await open("crew-areas-tripped");
    await screen.findByRole("list", { name: "Needs you" });
    expect(screen.queryByText(/Autonomy shows/)).toBeNull();
    first.view.unmount();
    oneGitProject();
    await open("crew-areas-tripped");
    await screen.findByRole("list", { name: "Needs you" });
    expect(screen.queryByText(/Autonomy shows/)).toBeNull();
  });

  it("a dismissal is per repository, and pruning only touches the shown repository's own entries", async () => {
    oneGitProject();
    const origin = window.location.origin;
    const other = `${origin}|autonomy:p-other:web/auth:1`;
    const stale = `${origin}|autonomy:p-app:web/auth:9`;
    window.localStorage.setItem("orbyn.needsyou.dismissedAutonomy", JSON.stringify([other, stale]));
    await open("crew-areas-tripped");
    await screen.findByRole("list", { name: "Needs you" });
    const stored = () => JSON.parse(window.localStorage.getItem("orbyn.needsyou.dismissedAutonomy") ?? "[]") as string[];
    await waitFor(() => expect(stored()).not.toContain(stale));
    expect(stored()).toContain(other);
  });

  it("after an override only the areas are read again, not the whole inbox", async () => {
    oneGitProject();
    const { user } = await open("crew-areas-tripped");
    const item = (await screen.findByText("web/auth moved from Full to On: 2 reverts in 14 days. Review or override.")).closest("li") as HTMLElement;
    const before = { stops: calls("/api/crew/stops").length, review: calls("/api/crew/autopilot/review").length, areas: calls("/api/crew/autopilot/areas?").length };
    await user.click(within(item).getByRole("button", { name: /^Override/ }));
    const menu = await screen.findByRole("menu", { name: "web/auth override" });
    await user.click(within(menu).getByRole("menuitem", { name: "Off" }));
    const dialog = await screen.findByRole("dialog", { name: "Turn web/auth off?" });
    await user.click(within(dialog).getByRole("checkbox", { name: "I understand that everything in web/auth will wait for me." }));
    await user.click(within(dialog).getByRole("button", { name: "Turn it off" }));
    await waitFor(() => expect(calls("/api/crew/autopilot/areas?").length).toBeGreaterThan(before.areas));
    await waitFor(() => expect(screen.queryByText(/moved from Full to On/)).toBeNull());
    expect(calls("/api/crew/stops")).toHaveLength(before.stops);
    expect(calls("/api/crew/autopilot/review")).toHaveLength(before.review);
  });

  it("a demotion's Review opens Autopilot by area on the row's repository; it writes nothing", async () => {
    oneGitProject();
    const { user } = await open("crew-areas-tripped");
    const item = (await screen.findByText("web/auth moved from Full to On: 2 reverts in 14 days. Review or override.")).closest("li") as HTMLElement;
    await user.click(within(item).getByRole("button", { name: /^Review/ }));
    expect(window.location.hash).toBe("#/settings/crew/areas?repo=p-app");
    expect(writes()).toHaveLength(0);
  });

  it("a demotion's Override… opens the page's menu, and Off asks first with the same warning", async () => {
    oneGitProject();
    const { user } = await open("crew-areas-tripped");
    const item = (await screen.findByText("web/auth moved from Full to On: 2 reverts in 14 days. Review or override.")).closest("li") as HTMLElement;
    await user.click(within(item).getByRole("button", { name: /^Override/ }));
    const menu = await screen.findByRole("menu", { name: "web/auth override" });
    expect(menu).toHaveTextContent("web/auth is on On. What should it follow?");
    expect(within(menu).getAllByRole("menuitem").map((one) => one.getAttribute("aria-label"))).toEqual(["Follow the record", "Keep the ceiling", "Off"]);
    await user.click(within(menu).getByRole("menuitem", { name: "Off" }));
    const dialog = await screen.findByRole("dialog", { name: "Turn web/auth off?" });
    const confirm = within(dialog).getByRole("button", { name: "Turn it off" });
    expect(confirm).toBeDisabled();
    await user.click(within(dialog).getByRole("checkbox", { name: "I understand that everything in web/auth will wait for me." }));
    await user.click(confirm);
    await waitFor(() => expect(writes().map(([url, init]) => [String(url), init?.method])).toContainEqual(["/api/crew/autopilot/areas/override", "POST"]));
    // The area is no longer demoted, so the inbox's line is gone.
    await waitFor(() => expect(screen.queryByText(/moved from Full to On/)).toBeNull());
  });

  it("a background run's Open goes to Activity; the break on main has no screen to open yet", async () => {
    const { user } = await open("crew");
    const run = (await screen.findByText("Paused: budget reached")).closest("li") as HTMLElement;
    await user.click(within(run).getByRole("button", { name: /^Open/ }));
    expect(window.location.hash).toBe("#/crew/activity");
    const main = screen.getByText("Main broke and the cause isn’t certain").closest("li") as HTMLElement;
    const openMain = within(main).getByRole("button", { name: /^Open/ });
    expect(openMain).toBeDisabled();
    expect(openMain).toHaveAttribute("aria-description", "Crew is not connected to this app yet");
  });

  it("reports no pending requests when every source is empty", async () => {
    await open("crew-empty");
    expect(await screen.findByText("No pending requests")).toBeVisible();
    const status = screen.getByRole("status");
    expect(status.querySelector("p")).toBeNull();
    expect(screen.queryByRole("list", { name: "Needs you" })).toBeNull();
  });

  it("keeps a paused chat available to resume when no requests are pending", async ({ onTestFinished }) => {
    const previous = useWorkspace.getState().threads;
    onTestFinished(() => useWorkspace.setState({ threads: previous }));
    const paused = { id: "paused", title: "Check changes", project_id: "p-app",
      lifecycle: { limit: { resets_at: "2020-01-01T00:00:00Z" } } } as Thread;
    useWorkspace.setState({ threads: { paused } });
    window.location.hash = "#/crew/inbox";
    await open("crew-empty");
    expect(await screen.findByText("No pending requests")).toBeVisible();
    const section = screen.getByRole("region", { name: "Paused" });
    expect(within(section).getByRole("link", { name: "Check changes" })).toBeVisible();
    expect(within(section).getByRole("button", { name: "Resume" })).toBeEnabled();
  });

  it("keeps the project scope when opening Activity from an empty Inbox", async () => {
    twoGitProjects();
    window.location.hash = "#/crew/inbox?project=p-two";
    const { user } = await open("crew-empty");
    expect(await screen.findByText("No pending requests for this project")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "View activity" }));
    expect(window.location.hash).toBe("#/crew/activity?project=p-two");
    expect(writes()).toHaveLength(0);
  });

  it("offers View activity when there are no pending requests, and it only changes the tab", async () => {
    const { user } = await open("crew-empty");
    await user.click(await screen.findByRole("button", { name: "View activity" }));
    expect(window.location.hash).toBe("#/crew/activity");
    expect(writes()).toHaveLength(0);
  });

  it("says the service is not running when no source can be reached, with Retry", async () => {
    mock.reset("crew");
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/preview")) return real(input, init);
      throw new TypeError("Failed to fetch");
    });
    render(<NeedsYouInbox />);
    expect(await screen.findByText("Couldn’t load Inbox")).toBeVisible();
    expect(screen.getByText("Check that the Orbyn service is running.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  });

  it("announces the wait while the sources are read", async () => {
    mock.reset("crew");
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/preview")) return real(input, init);
      return new Promise<Response>(() => undefined);
    });
    render(<NeedsYouInbox />);
    expect(await screen.findByRole("status")).toHaveTextContent("Checking for requests…");
  });

  it("names the source it could not read, keeps the rest, and Try again reads again", async () => {
    mock.reset("crew");
    mock.fail("/api/crew/stops", 1, 503, "unavailable");
    const user = userEvent.setup();
    render(<NeedsYouInbox />);
    expect(await screen.findByText("Can’t read stops. The rest is shown.")).toBeVisible();
    expect(await list()).toBeVisible();
    await user.click(screen.getByRole("button", { name: /^Try again/ }));
    await waitFor(() => expect(screen.queryByText(/Can’t read/)).toBeNull());
    // Try again only reads: no request that changes anything is sent.
    expect(writes()).toHaveLength(0);
  });

  it("withholds the empty state until the only failed source recovers", async () => {
    mock.reset("crew-empty");
    mock.fail("/api/crew/stops", 1, 503, "unavailable");
    const user = userEvent.setup();
    render(<NeedsYouInbox />);
    expect(await screen.findByText("Can’t read stops. The rest is shown.")).toBeVisible();
    expect(screen.queryByText(/^No pending requests/)).toBeNull();
    await user.click(screen.getByRole("button", { name: /^Try again/ }));
    expect(await screen.findByText("No pending requests")).toBeVisible();
  });

  it("is an error when nothing could be read, and retrying reads again", async () => {
    mock.reset("crew");
    for (const path of ["/api/step-watches/needs-you", "/api/crew/stops", "/api/crew/autopilot/review", "/api/crew/background", "/api/crew/approvals/held", "/api/crew/approvals/second-engine", "/api/crew/flow/crews", "/api/crew/needs-you"]) mock.fail(path, 1, 503, "unavailable");
    const user = userEvent.setup();
    render(<NeedsYouInbox />);
    expect(await screen.findByText("Couldn’t load Inbox")).toBeVisible();
    await user.click(screen.getByRole("button", { name: /retry/i }));
    expect(await list()).toBeVisible();
  });

  it("keeps the last-checked time in the total error state", async () => {
    mock.reset("crew-empty");
    useConnection.setState({ crewPreview: true });
    window.location.hash = "#/crew/inbox";
    let shared: ReturnType<typeof useSharedNeeds> = null;
    function Peek() {
      shared = useSharedNeeds();
      return null;
    }
    render(
      <NeedsYouShared>
        <Peek />
        <NeedsYouInbox />
      </NeedsYouShared>,
    );
    await screen.findByText("No pending requests");
    await waitFor(() => expect(shared?.state.status).toBe("ready"));
    const retry = shared!.state.status === "ready" ? shared!.state.retry : () => undefined;
    for (const path of ["/api/step-watches/needs-you", "/api/crew/stops", "/api/crew/autopilot/review", "/api/crew/background", "/api/crew/approvals/held", "/api/crew/approvals/second-engine", "/api/crew/flow/crews", "/api/crew/needs-you"]) mock.fail(path, 1, 503, "unavailable");
    await act(async () => { retry(); });
    expect(await screen.findByText("Couldn’t load Inbox")).toBeVisible();
    expect(await screen.findByText(/^Last checked /)).toBeVisible();
    useConnection.setState({ crewPreview: false });
  });

  it("coalesces a retry while a source read is still in flight", async () => {
    mock.reset("crew-empty");
    let latest: ReturnType<typeof useNeedsYou> | undefined;
    function Probe() {
      latest = useNeedsYou(null);
      return null;
    }
    render(<Probe />);
    await waitFor(() => expect(latest?.status).toBe("ready"));
    const retry = latest!.status === "ready" ? latest!.retry : () => undefined;
    const real = vi.mocked(fetch).getMockImplementation()!;
    let stopsCalls = 0;
    let stopsSignal: AbortSignal | undefined;
    let releaseStops: (() => void) | undefined;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/stops")) {
        stopsCalls += 1;
        stopsSignal = init?.signal ?? undefined;
        return new Promise<Response>((resolve) => {
          void real(input, init).then((response) => { releaseStops = () => resolve(response); });
        });
      }
      return real(input, init);
    });
    act(() => { retry(); });
    await waitFor(() => expect(stopsCalls).toBe(1));
    await waitFor(() => expect(releaseStops).toBeDefined());
    const firstSignal = stopsSignal!;
    act(() => { retry(); });
    expect(stopsCalls).toBe(1);
    expect(firstSignal.aborted).toBe(false);
    await act(async () => { releaseStops?.(); await Promise.resolve(); });
  });
});

describe("answering from the inbox", () => {
  const row = async (text: RegExp) => (await screen.findByText(text)).closest("li") as HTMLElement;

  it("Deny sends the existing deny route and nothing else, and the item leaves the list", async () => {
    const { user } = await open("crew-held-account");
    const orders = await row(/DELETE FROM orders/);
    await user.click(within(orders).getByRole("button", { name: /^Deny/ }));
    await waitFor(() => expect(calls("/api/crew/approvals/hold-orders/deny")).toHaveLength(1));
    expect(writes().map(([url]) => String(url))).toEqual([expect.stringContaining("/api/crew/approvals/hold-orders/deny")]);
    await waitFor(() => expect(screen.queryByText(/DELETE FROM orders/)).toBeNull());
  });

  it("Approve is disabled in a non-desktop browser tab with the desktop-only reason; Deny still works", async () => {
    const { user } = await open("crew-held");
    const orders = await row(/DELETE FROM orders/);
    const approve = within(orders).getByRole("button", { name: /^Approve/ });
    expect(approve).toBeDisabled();
    expect(approve).toHaveAttribute("title", HELD.desktopOnly);
    expect(approve).toHaveAttribute("aria-description", HELD.desktopOnly);
    await user.click(within(orders).getByRole("button", { name: /^Deny/ }));
    await waitFor(() => expect(calls("/api/crew/approvals/hold-orders/deny")).toHaveLength(1));
    expect(window.location.hash).toBe("");
  });

  it("Approve runs inline via askPresence and approveOnce on a trusted click in the desktop app, staying in Inbox", async () => {
    const nonce = randomNonce();
    invoke.mockImplementation(async () => nonce);
    mock.reset("crew-held");
    await inApp(true, invoke);
    render(<NeedsYouInbox />);
    const orders = await row(/DELETE FROM orders/);
    const approve = within(orders).getByRole("button", { name: /^Approve/ });
    await waitFor(() => expect(approve).toBeEnabled());
    await trustedClick(approve);
    await waitFor(() => expect(calls("/api/crew/approvals/hold-orders/approve-once")).toHaveLength(1));
    expect(invoke).toHaveBeenCalledWith("crew_presence", { holdId: "hold-orders" });
    const sent = calls("/api/crew/approvals/hold-orders/approve-once");
    expect(new Headers(sent[0]?.[1]?.headers).get("x-orbyn-confirm")).toBe(nonce);
    expect(window.location.hash).toBe("");
    await waitFor(() => expect(screen.queryByText(/DELETE FROM orders/)).toBeNull());
  });

  it("opens a preview without writing and refuses a changed command after confirmation", async () => {
    mock.reset("crew-held");
    await inApp(true, invoke);
    render(<NeedsYouInbox />);
    const orders = await row(/DELETE FROM orders/);
    const approve = within(orders).getByRole("button", { name: /^Approve/ });
    await waitFor(() => expect(approve).toBeEnabled());
    await userEvent.click(within(orders).getByText(/DELETE FROM orders/));
    expect(orders.querySelector("details")?.open).toBe(true);
    expect(writes()).toHaveLength(0);
    const original = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const response = await original(input, init);
      if (!String(input).endsWith("/approvals/held")) return response;
      const data = await response.json() as { items: { command: string }[] };
      for (const hold of data.items) hold.command = "different command";
      return Response.json(data);
    });
    await trustedClick(approve);
    expect(await screen.findByText("This request changed. Review it again.")).toBeVisible();
    expect(calls("/approvals/held").length).toBeGreaterThanOrEqual(2);
    expect(calls("approve-once")).toHaveLength(0);
  });

  it("renders a refusal alert when desktop presence confirmation is refused", async () => {
    invoke.mockRejectedValue("timeout");
    mock.reset("crew-held");
    await inApp(true, invoke);
    render(<NeedsYouInbox />);
    const orders = await row(/DELETE FROM orders/);
    const approve = within(orders).getByRole("button", { name: /^Approve/ });
    await waitFor(() => expect(approve).toBeEnabled());
    await trustedClick(approve);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(HELD.refused);
    expect(calls("approve-once")).toHaveLength(0);
    expect(window.location.hash).toBe("");
  });

  it("a row already answered elsewhere keeps its place with Deny off and the reason (409)", async () => {
    // The service answers 409 but its list still has the hold open, so the row stays on screen as the window reloads.
    const { user } = await open("crew-held-account");
    const orders = await row(/DELETE FROM orders/);
    mock.fail("/api/crew/approvals/hold-orders/deny", 1, 409, "conflict");
    await user.click(within(orders).getByRole("button", { name: /^Deny/ }));
    await waitFor(() => expect(calls("/api/crew/approvals/hold-orders/deny")).toHaveLength(1));
    const deny = await waitFor(() => {
      const button = within(screen.getByText(/DELETE FROM orders/).closest("li") as HTMLElement).getByRole("button", { name: /^Deny/ });
      expect(button).toBeDisabled();
      return button;
    });
    expect(deny).toHaveAttribute("title", "Already decided.");
    expect(deny).toHaveAttribute("aria-description", "Already decided.");
    // No second request can be sent from it.
    await user.click(deny);
    expect(calls("/api/crew/approvals/hold-orders/deny")).toHaveLength(1);
  });

  it("from another computer, both Deny and Approve are off with the remote reason", async () => {
    useConnection.setState({ remote: true });
    await open("crew-held-account");
    const orders = await row(/DELETE FROM orders/);
    const deny = within(orders).getByRole("button", { name: /^Deny/ });
    const approve = within(orders).getByRole("button", { name: /^Approve/ });
    expect(deny).toBeDisabled();
    expect(deny).toHaveAttribute("title", HELD.remote);
    expect(approve).toBeDisabled();
    expect(approve).toHaveAttribute("title", HELD.remote);
  });

  it("offers no merge or revert: from an approval only Approve, Deny and Open exist (a demoted area's Override… is person-only)", async () => {
    await open("crew-held-account");
    await list();
    const labels = screen.getAllByRole("button").map((one) => (one.textContent ?? "").trim());
    for (const label of labels) expect(label).toMatch(/^(Open|Approve|Deny|Dismiss|Try again|Needs you \d+|Approvals \d+|Background \d+|Main \d+|Stops \d+)$/);
  });
});

describe("the watch rows (KC6)", () => {
  it("lists a failing watch and one whose checks could not run beside a background run, and Open asks the Background tab for that watch", async () => {
    oneGitProject();
    const { user } = await open("crew-background-watch-needsyou");
    const items = within(await list()).getAllByRole("listitem");
    expect(items.map((one) => one.textContent)).toEqual(
      expect.arrayContaining([
        expect.stringContaining("Watch could not run: Lockfile check"),
        expect.stringContaining("Watch failing: Redirect tests"),
        expect.stringContaining("Needs approval"),
      ]),
    );
    const failing = items.find((one) => one.textContent?.includes("Watch failing: Redirect tests"))!;
    expect(failing).toHaveTextContent("Watch · Redirect tests · turned failing");
    expect(failing).toHaveTextContent("This is raised once for this change and is meant not to repeat while the check keeps failing.");
    const couldNotRun = items.find((one) => one.textContent?.includes("Watch could not run: Lockfile check"))!;
    expect(couldNotRun).toHaveTextContent("3 checks in a row could not run: timed out.");
    // The service's row time is the latest check, not the streak's first error: it is a "one row since" claim, not "3 since".
    expect(couldNotRun).toHaveTextContent("3 checks in a row · one row since ");
    expect(couldNotRun).toHaveTextContent("One row for the whole stretch");
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getAllByRole("button").map((one) => one.textContent)).toEqual(["Needs you 3", "Background 3"]);
    const { useWatchFocus } = await import("../autopilot/approvals/watchFocus");
    useWatchFocus.setState({ id: null });
    await user.click(within(failing).getByRole("button", { name: "Open: Watch failing: Redirect tests" }));
    expect(useWatchFocus.getState().id).toBe("bg-watch-redirect");
  });

  it("Open on a watch of the second project opens the Background tab on that project, not the first git project", async () => {
    twoGitProjects();
    window.location.hash = "#/crew/inbox?project=p-two";
    const { user, view } = await open("crew-background-watch-needsyou-p-two");
    const failing = within(await list()).getAllByRole("listitem").find((one) => one.textContent?.includes("Watch failing: Redirect tests"))!;
    await user.click(within(failing).getByRole("button", { name: "Open: Watch failing: Redirect tests" }));
    view.unmount();
    vi.mocked(fetch).mockClear();
    render(<BackgroundTab />);
    expect(await screen.findByRole("region", { name: "Redirect tests watch" })).toBeVisible();
    const reads = calls("/api/crew/background?").map(([url]) => String(url));
    expect(reads.length).toBeGreaterThan(0);
    for (const url of reads) expect(url).toContain("project=p-two");
  });

  it("draws no watch row when the shared Needs you read is not served: a 404 is a service without watches, not an error", async () => {
    oneGitProject();
    mock.reset("crew-held-account");
    mock.fail("/api/crew/needs-you", 1, 404, "not_found", "Not found.");
    render(<NeedsYouInbox />);
    const items = within(await list()).getAllByRole("listitem");
    expect(items.some((one) => one.textContent?.includes("Watch failing:"))).toBe(false);
    expect(items.some((one) => one.textContent?.includes("Watch could not run:"))).toBe(false);
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("the live frame", () => {
  it("draws the inbox inside the Crew page on the app's own routes (needsyou-live)", async () => {
    mock.reset("crew-held-account");
    await renderPreviewFrame("needsyou-live");
    const items = within(await screen.findByRole("list", { name: "Needs you" })).getAllByRole("listitem");
    expect(items).toHaveLength(5);
    expect(screen.getByText("Inbox")).toBeVisible();
  });
});

describe("the Inbox tab of the Crew page", () => {
  it("is one of the Team, Activity and Inbox tabs while Crew Preview is on, and mounts the inbox", async () => {
    const { CrewSurface } = await import("../autopilot/approvals/CrewSurface");
    mock.reset("crew-held-account");
    const user = userEvent.setup();
    useConnection.setState({ crewPreview: true });
    render(<CrewSurface tab="approvals" />);
    const tabs = await screen.findAllByRole("tab");
    expect(tabs.map((one) => one.textContent)).toEqual(["Team", "Activity", expect.stringMatching(/^Inbox/)]);
    await user.click(screen.getByRole("tab", { name: /^Inbox/ }));
    expect(await screen.findByRole("list", { name: "Needs you" })).toBeVisible();
  });

  it("is not drawn while Crew Preview is off: no tab list at all", async () => {
    const { CrewSurface } = await import("../autopilot/approvals/CrewSurface");
    mock.reset("default");
    useConnection.setState({ crewPreview: false });
    const { container } = render(<CrewSurface tab="inbox" />);
    expect(calls("/api/crew/")).toHaveLength(0);
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(container).toBeEmptyDOMElement();
  });

  it("keeps the list and shows no error when a periodic read fails after it was shown", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      await open("crew-held-account");
      const before = within(await list()).getAllByRole("listitem").length;
      expect(before).toBeGreaterThan(0);
      const real = vi.mocked(fetch).getMockImplementation()!;
      vi.mocked(fetch).mockImplementation(async (input, init) =>
        String(input).includes("/api/crew/") && !String(input).includes("/api/crew/preview")
          ? new Response(JSON.stringify({ code: "unavailable", message: "The service is busy." }), { status: 503 })
          : real(input, init),
      );
      const reads = calls("/api/crew/").length;
      await act(async () => { vi.advanceTimersByTime(NEEDS_REFRESH_MS); });
      await waitFor(() => expect(calls("/api/crew/").length).toBeGreaterThan(reads));
      await act(async () => {
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();
      });
      expect(within(await list()).getAllByRole("listitem")).toHaveLength(before);
      expect(screen.queryByText("The service is busy.")).toBeNull();
      expect(screen.queryByRole("alert")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
});
