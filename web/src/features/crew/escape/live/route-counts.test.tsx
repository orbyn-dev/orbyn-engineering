import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useWorkspace } from "../../../../product/state/workspace";
import { ESCAPE_LIVE_SCREENS } from "./screens";
import { areaCounts, log, project, stubFetch, type Answer, type Call } from "./support";

let calls: Call[] = [];
let answers: Parameters<typeof stubFetch>[0];
const counted = (call: Call) => call.url.includes("/api/crew/escapes/counts");

const open = (frame: "escape-route-counts" | "escape-route-shifted", query = "") => {
  window.location.hash = `#/preview/crew/${frame}${query}`;
  const Screen = ESCAPE_LIVE_SCREENS[frame];
  return render(<Screen />);
};

beforeEach(() => {
  calls = [];
  const none: Answer = { status: 404, body: { code: "not_found", message: "No such route." } };
  answers = {
    preview: { status: 200, body: { enabled: true } },
    projects: { status: 200, body: [project] },
    log: { status: 200, body: log() },
    logConfirmed: { status: 200, body: log() },
    possible: none,
    detail: none,
    decide: none,
    gap: none,
    counts: { status: 200, body: areaCounts() },
  };
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  stubFetch(answers, calls);
});

afterEach(() => {
  window.location.hash = "";
});

describe("the Route card's escape counts on the real read", () => {
  it("escape-route-counts: reads the area's counts for the project and counts the three states apart, with no rate", async () => {
    open("escape-route-counts");
    expect(await screen.findByText("codex")).toBeInTheDocument();
    expect(screen.getByText(/12 merges · 1 possible · 2 confirmed · 0 dismissed · Rate: Not measured/)).toBeInTheDocument();
    expect(screen.getByText(/16 merges touched this area · possible, confirmed and dismissed are counted apart and never added/)).toBeInTheDocument();
    const read = calls.find(counted);
    expect(read?.url).toBe("/api/crew/escapes/counts?project=p-app&area=web%2Fapp");
    expect(screen.queryByText(/%/)).toBeNull();
  });

  it("escape-route-counts: an engine under the sample threshold says low sample, never a zero rate", async () => {
    open("escape-route-counts");
    expect(await screen.findByText(/4 merges · 0 possible · 0 confirmed · 0 dismissed · low sample · Rate: Not measured/)).toBeInTheDocument();
    expect(screen.getByText(/low sample is fewer than 10 merges/)).toBeInTheDocument();
    expect(screen.queryByText(/Rate: 0/)).toBeNull();
  });

  it("escape-route-counts: says the Router does not read the counts and implies no decision from them", async () => {
    const { container } = open("escape-route-counts");
    await screen.findByText("codex");
    const text = container.textContent ?? "";
    expect(text).toContain("Escape counts aren’t read by the Router yet");
    expect(text).toContain("Escape counts do not feed the Router yet.");
    expect(text).not.toContain("Escape counts are Not measured yet");
  });

  it("escape-route-counts: says so when the list is cut", async () => {
    answers.counts = { status: 200, body: areaCounts({ truncated: true }) };
    open("escape-route-counts");
    expect(await screen.findByText(/Only the 2 engines with the most merges are listed; more engines had a merge in this area/)).toBeInTheDocument();
  });

  it("escape-route-counts: a failed read says it can't read, shows no count and offers a retry", async () => {
    answers.counts = { status: 500, body: { code: "unreadable", message: "The escape log on this device can’t be read." } };
    open("escape-route-counts");
    expect(await screen.findByText("Can’t read the escape counts")).toBeInTheDocument();
    expect(screen.queryByText(/ merges · /)).toBeNull();
    expect(screen.queryByText(/0 confirmed/)).toBeNull();
    answers.counts = { status: 200, body: areaCounts() };
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("codex")).toBeInTheDocument();
    expect(calls.filter(counted)).toHaveLength(2);
  });

  it("escape-route-counts: shows loading while the read is in flight, then the counts", async () => {
    const inner = globalThis.fetch;
    let release: () => void = () => undefined;
    const held = new Promise<void>((resolve) => (release = resolve));
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
      if (String(input).includes("/api/crew/escapes/counts")) await held;
      return inner(input, init);
    }));
    open("escape-route-counts");
    expect(await screen.findByText("Reading the escape counts")).toBeInTheDocument();
    release();
    expect(await screen.findByText("codex")).toBeInTheDocument();
    expect(screen.queryByText("Reading the escape counts")).toBeNull();
  });

  it("escape-route-counts: an area with no merge says so and invents no row", async () => {
    answers.counts = { status: 200, body: areaCounts({ merges: 0, engines: [] }) };
    open("escape-route-counts", "?area=docs/none");
    expect(await screen.findByText("No merge touched docs/none in the last 60 days")).toBeInTheDocument();
    expect(screen.queryByText(/Rate:/)).toBeNull();
    expect(calls.find(counted)?.url).toContain("area=docs%2Fnone");
  });

  it("escape-route-counts: reads nothing while Crew Preview is off", async () => {
    answers.preview = { status: 404, body: { code: "not_found", message: "No such route." } };
    const { container } = open("escape-route-counts");
    await waitFor(() => expect(calls.some((call) => call.url.includes("/api/crew/preview"))).toBe(true));
    expect(container.textContent).toBe("");
    expect(calls.some(counted)).toBe(false);
  });

  it("escape-route-counts: opens the escape log of the project it read", async () => {
    open("escape-route-counts");
    await screen.findByText("codex");
    expect(screen.getByRole("link", { name: "Open the escape log" }).getAttribute("href")).toContain("p-app");
  });

  it("escape-route-shifted: reads its own area and says confirmed escapes decide nothing, with no Planned badge or Open the rule button", async () => {
    answers.counts = { status: 200, body: areaCounts({ area: "web/api", merges: 22, engines: [{ engine: "codex", merges: 11, possible: 0, confirmed: 1, dismissed: 0, low_sample: false }, { engine: "claude", merges: 11, possible: 0, confirmed: 0, dismissed: 0, low_sample: false }] }) };
    const { container } = open("escape-route-shifted");
    expect(await screen.findByText(/11 merges · 0 possible · 1 confirmed · 0 dismissed · Rate: Not measured/)).toBeInTheDocument();
    expect(calls.find(counted)?.url).toContain("area=web%2Fapi");
    await screen.findByText(/Both engines suit the task equally\./);
    const text = container.textContent ?? "";
    expect(text).toContain("Both engines suit the task equally.");
    expect(text).toContain("Confirmed escapes do not feed the Router yet.");
    expect(text).toContain("The Router does not read escape counts yet, so they did not decide between them");
    expect(text).not.toContain("Planned");
    expect(screen.queryByRole("button", { name: "Open the rule" })).toBeNull();
  });

  it("escape-route-shifted: an engine under the sample threshold never makes the engines equal", async () => {
    answers.counts = { status: 200, body: areaCounts({ area: "web/api", merges: 20, engines: [{ engine: "codex", merges: 11, possible: 0, confirmed: 1, dismissed: 0, low_sample: false }, { engine: "claude", merges: 9, possible: 0, confirmed: 0, dismissed: 0, low_sample: true }] }) };
    const { container } = open("escape-route-shifted");
    expect(await screen.findByText(/9 merges · 0 possible · 0 confirmed · 0 dismissed · low sample/)).toBeInTheDocument();
    const text = container.textContent ?? "";
    expect(text).not.toContain("Both engines suit the task equally.");
    expect(text).toContain("both need at least 10 merges in this area, and they don’t");
  });

  it("escape-route-shifted: the not-equal sentence and the tie-break rule name the stored minimum, not a fixed 10", async () => {
    answers.counts = { status: 200, body: areaCounts({ area: "web/api", merges: 20, min_merges: 20, engines: [{ engine: "codex", merges: 11, possible: 0, confirmed: 1, dismissed: 0, low_sample: true }, { engine: "claude", merges: 9, possible: 0, confirmed: 0, dismissed: 0, low_sample: true }] }) };
    const { container } = open("escape-route-shifted");
    expect(await screen.findByText(/9 merges · 0 possible · 0 confirmed · 0 dismissed · low sample/)).toBeInTheDocument();
    const text = container.textContent ?? "";
    expect(text).toContain("both need at least 20 merges in this area, and they don’t");
    expect(text).not.toContain("at least 10 merges");
  });

  it("escape-route-shifted: one engine under the minimum says nothing of equal engines or of merges", async () => {
    answers.counts = { status: 200, body: areaCounts({ area: "web/api", merges: 9, engines: [{ engine: "claude", merges: 9, possible: 0, confirmed: 0, dismissed: 0, low_sample: true }] }) };
    const { container } = open("escape-route-shifted");
    expect(await screen.findByText(/9 merges · 0 possible · 0 confirmed · 0 dismissed · low sample/)).toBeInTheDocument();
    const text = container.textContent ?? "";
    expect(text).not.toContain("Both engines suit the task equally.");
    expect(text).not.toContain("not shown as equal");
    expect(text).not.toMatch(/at least \d+ merges in this area/);
    expect(text).toContain("The Router does not read escape counts yet, so they did not decide, and you can pin either engine.");
  });

  it("escape-route-shifted: says nothing of equal engines or of merges when the counts can't be read", async () => {
    answers.counts = { status: 500, body: { code: "unreadable", message: "The escape log on this device can’t be read." } };
    const { container } = open("escape-route-shifted");
    expect(await screen.findByText("Can’t read the escape counts")).toBeInTheDocument();
    const text = container.textContent ?? "";
    expect(text).not.toContain("Both engines suit the task equally.");
    expect(text).not.toContain("at least 10 merges in this area");
    expect(text).toContain("The Router does not read escape counts yet, so they did not decide, and you can pin either engine.");
  });

  it("escape-route-shifted: while the counts load it says nothing of equal engines or of merges", async () => {
    const answered = vi.mocked(fetch);
    let held = false;
    vi.stubGlobal("fetch", (url: string, init?: RequestInit) => {
      if (!String(url).includes("/api/crew/escapes/counts")) return answered(url, init);
      held = true;
      return new Promise<Response>(() => {});
    });
    const { container } = open("escape-route-shifted");
    expect(await screen.findByText(/Why codex/)).toBeInTheDocument();
    await waitFor(() => expect(held).toBe(true));
    const text = container.textContent ?? "";
    expect(text).not.toContain("Both engines suit the task equally.");
    expect(text).not.toContain("at least 10 merges in this area");
    expect(text).toContain("The Router does not read escape counts yet, so they did not decide, and you can pin either engine.");
  });

  it("escape-route-shifted: removing the project after an equal read drops the equal claim", async () => {
    answers.counts = { status: 200, body: areaCounts({ area: "web/api", merges: 22, engines: [{ engine: "codex", merges: 11, possible: 0, confirmed: 1, dismissed: 0, low_sample: false }, { engine: "claude", merges: 11, possible: 0, confirmed: 0, dismissed: 0, low_sample: false }] }) };
    const { container } = open("escape-route-shifted");
    expect(await screen.findByText(/Both engines suit the task equally\./)).toBeInTheDocument();
    act(() => useWorkspace.setState({ projects: { data: [], loading: false, error: null } }));
    expect(await screen.findByText("No project to show")).toBeInTheDocument();
    const text = container.textContent ?? "";
    expect(text).not.toContain("Both engines suit the task equally.");
    expect(text).not.toContain("at least 10 merges in this area");
  });

  it("escape-route-shifted: a failed read says it can't read, never a zero", async () => {
    answers.counts = { status: 500, body: { code: "unreadable", message: "The escape log on this device can’t be read." } };
    open("escape-route-shifted");
    expect(await screen.findByText("Can’t read the escape counts")).toBeInTheDocument();
    expect(screen.queryByText(/ merges · /)).toBeNull();
  });
});
