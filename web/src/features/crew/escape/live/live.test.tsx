import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRoute } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { useConnection } from "../../../../product/state/connection";
import { PreviewNav } from "../../shared/preview-nav";
import { LiveEscapes } from "./LiveEscapes";
import { LiveRouteCounts } from "./LiveRouteCounts";
import { areaCounts, log, posts, project, row, stubFetch, stubWidth, type Answer, type Call } from "./support";

let calls: Call[] = [];
let answers: {
  preview: Answer;
  projects: Answer;
  log: Answer;
  logConfirmed: Answer;
  possible: Answer;
  detail: Answer;
  decide: Answer;
  gap: Answer;
  counts?: Answer;
};

beforeEach(() => {
  calls = [];
  useConnection.setState({ crewPreview: true });
  answers = {
    preview: { status: 200, body: { enabled: true } },
    projects: { status: 200, body: [project] },
    log: { status: 200, body: log() },
    logConfirmed: { status: 200, body: log() },
    possible: { status: 200, body: { project: "p-app", as_of: 1, total: 0, rows: [] } },
    detail: { status: 200, body: { escape: log().rows[0], events: [], truncated: false, check: null } },
    decide: { status: 200, body: log().rows[0] },
    gap: { status: 200, body: log().rows[0] },
  };
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  stubFetch(answers, calls);
});

describe("the escape log on the real routes", () => {
  it("counts the three states apart, never adds them, and omits unbuilt Not measured tiles and rate stubs", async () => {
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText("Escapes")).toBeInTheDocument();
    expect(screen.getByText(/2 possible · 1 dismissed, counted apart and never added/)).toBeInTheDocument();
    expect(screen.getByText(/of 38 merges · last 60 days$/)).toBeInTheDocument();
    expect(screen.getByText(/2 · 1 · 1 of 21/)).toBeInTheDocument();
    expect(screen.getByText(/0 · 0 · 0 of 5 · low sample/)).toBeInTheDocument();
    expect(screen.getByText("Last 60 days")).toBeInTheDocument();
    expect(screen.queryByText("Why it got through")).toBeNull();
    expect(screen.queryByText("Checks from escapes")).toBeNull();
    expect(screen.queryByText(/Not measured/)).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
  });

  it("names a row by what the read carries, and never invents a merge title", async () => {
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText("Old returnTo links stopped redirecting")).toBeInTheDocument();
    expect(screen.getByText("Reverted")).toBeInTheDocument();
    expect(screen.getAllByText("Confirmed escape")).toHaveLength(2);
    expect(screen.getAllByText(/Confirmed by you,/)).toHaveLength(2);
    expect(screen.getByText("Test gap")).toBeInTheDocument();
    expect(screen.queryByText(/Merged to main/)).toBeNull();
  });

  it("says so in one line when the window holds no escape", async () => {
    answers.log = { status: 200, body: log({ total: 0, possible: 0, confirmed: 0, dismissed: 0, merges: 14, rows: [], engines: [{ engine: "claude", merges: 14, possible: 0, confirmed: 0, dismissed: 0, low_sample: false }] }) };
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText("No escapes in the last 60 days")).toBeInTheDocument();
    expect(screen.getByText(/14 merges, and no possible, confirmed or dismissed escape/)).toBeInTheDocument();
    expect(screen.queryByText("Why it got through")).toBeNull();
  });

  it("flags the whole log low sample when the window holds fewer merges than a rate needs", async () => {
    answers.log = { status: 200, body: log({ merges: 6, low_sample: true, total: 1, possible: 0, confirmed: 1, dismissed: 0, engines: [{ engine: "claude", merges: 4, possible: 0, confirmed: 1, dismissed: 0, low_sample: true }], rows: [row({ state: "confirmed", decided_unix: 1_762_501_000, decided_by: "person" })] }) };
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText(/of 6 merges · last 60 days · low sample$/)).toBeInTheDocument();
  });

  it("fails closed on an unreadable log: dashes, no numbers, and a retry reads again", async () => {
    answers.log = { status: 500, body: { code: "unreadable", message: "The escape log on this device can’t be read." } };
    const user = userEvent.setup();
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText(/Can’t read escapes/)).toBeInTheDocument();
    expect(screen.getAllByText("—")).toHaveLength(2);
    expect(screen.getAllByText(/Not shown while the log can’t be read/)).toHaveLength(2);
    expect(screen.getByText(/unreadable: The escape log on this device can’t be read/)).toBeInTheDocument();
    answers.log = { status: 200, body: log() };
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Escapes")).toBeInTheDocument();
    expect(calls.filter(({ url }) => url.startsWith("/api/crew/escapes?"))).toHaveLength(2);
  });

  it("draws nothing and reads no escape route while Crew Preview is off", async () => {
    useConnection.setState({ crewPreview: false });
    const { container } = render(<LiveEscapes view="log" />);
    await waitFor(() => expect(container).toBeEmptyDOMElement());
    expect(calls.some(({ url }) => url.includes("/api/crew/preview"))).toBe(false);
    expect(calls.some(({ url }) => url.includes("/api/crew/escapes"))).toBe(false);
  });

  it("loads the project list itself when the shell has not (a Preview hash opens before the workspace loads)", async () => {
    useWorkspace.setState({ projects: { data: null, loading: false, error: null } });
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText("Escapes")).toBeInTheDocument();
    expect(calls.some(({ url }) => url.startsWith("/api/projects"))).toBe(true);
  });

  it("sends no write to draw: only the reads ran", async () => {
    render(<LiveEscapes view="log" />);
    await screen.findByText("Escapes");
    expect(posts(calls)).toHaveLength(0);
  });

  it("UX-478: aligns What it feeds with Autopilot by area and Router rules", async () => {
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText("What counts as an escape")).toBeInTheDocument();
    expect(
      screen.getByText(
        /A confirmed escape can lower Autopilot from Full to On in affected areas or restart recovery\. Possible and dismissed escapes do not change Autopilot\. The Router doesn’t use escape counts/,
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText(/feed neither the circuit breaker/)).toBeNull();
  });
});

/** Six escapes, as the design's sample page holds: enough for the panel's four-card limit to show. */
const sixRows = () =>
  Array.from({ length: 6 }, (_, index) =>
    row({
      id: `esc-${index}`,
      state: index < 3 ? "confirmed" : "possible",
      reason: `Escape number ${index}`,
      decided_unix: index < 3 ? 1_762_501_000 : null,
      decided_by: index < 3 ? "person" : null,
    }),
  );

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("the narrow log (Crew Designs v79 escape-narrow-window and escape-narrow-panel)", () => {
  it("draws the 640 px window as Escapes and Counted against tiles and a card per escape, never the table or Rate stub", async () => {
    stubWidth(600);
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText("Escapes")).toBeInTheDocument();
    expect(screen.getByText("Counted against")).toBeInTheDocument();
    expect(screen.getByText("Per engine")).toBeInTheDocument();
    expect(screen.getByText(/2 · 1 · 1 of 21/)).toBeInTheDocument();
    expect(screen.queryByText("Rate")).toBeNull();
    expect(screen.queryByText(/Not measured/)).toBeNull();
    expect(screen.queryByText(/Not shown yet/)).toBeNull();
    expect(screen.getByText(/2 possible · 1 dismissed, apart/)).toBeInTheDocument();
    expect(screen.getByText(/Of 38 merges · last 60 days/)).toBeInTheDocument();
    expect(screen.getByText("orbyn-engineering")).toBeInTheDocument();
    expect(screen.queryByText("When found")).toBeNull();
    expect(screen.getByText("Old returnTo links stopped redirecting")).toBeInTheDocument();
    expect(screen.getByText(/Showing 3 of 6 · newest found first/)).toBeInTheDocument();
  });

  it("draws the 320 px panel as one counts card and the first four escapes, cards only", async () => {
    answers.log = { status: 200, body: log({ rows: sixRows() }) };
    render(<LiveEscapes view="log" panel />);
    expect(await screen.findByText("3 confirmed")).toBeInTheDocument();
    expect(screen.getByText(/2 possible · 1 dismissed, counted apart/)).toBeInTheDocument();
    expect(screen.queryByText(/Not measured/)).toBeNull();
    expect(screen.getByText("Escape number 3")).toBeInTheDocument();
    expect(screen.queryByText("Escape number 4")).toBeNull();
    expect(screen.getByText(/Showing 4 of 6. The table, the timeline of an escape and its check are behind Open in Crew./)).toBeInTheDocument();
    expect(screen.queryByText("Escapes")).toBeNull();
    expect(screen.queryByText("When found")).toBeNull();
    expect(screen.queryByText("orbyn-engineering")).toBeNull();
  });

  it("goes narrow by its own measured width, and stays the full page at 640 px or more", async () => {
    stubWidth(640);
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText("When found")).toBeInTheDocument();
    expect(screen.queryByText("Rate")).toBeNull();
  });

  it("draws Open in Crew on the panel only, and it only navigates", async () => {
    // The panel is a Preview surface: the Preview route's links open the Preview frames.
    render(<PreviewNav><LiveEscapes view="log" panel /></PreviewNav>);
    await screen.findByText("3 confirmed");
    await userEvent.click(screen.getByRole("button", { name: "Open in Crew" }));
    expect(window.location.hash).toBe("#/preview/crew/escape-log");
    expect(posts(calls)).toHaveLength(0);
  });

  it("carries the Coverage link at every width, before the project chip: in the header, with the chip in a window, on its own line in the panel", async () => {
    const { unmount } = render(<LiveEscapes view="log" />);
    await screen.findByText("What counts as an escape");
    const chip = document.querySelector(".cx-t10sel") as HTMLElement;
    const full = screen.getByRole("link", { name: "Coverage" });
    expect(full).toHaveAttribute("href", "#/settings/crew/capacity/coverage?repo=p-app&from=escapes");
    expect(full.compareDocumentPosition(chip) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    unmount();
    stubWidth(600);
    const window600 = render(<LiveEscapes view="log" />);
    await screen.findByText(/newest found first/);
    expect(screen.getByRole("link", { name: "Coverage" }).parentElement).toContainElement(document.querySelector(".cx-t10sel") as HTMLElement);
    window600.unmount();
    render(<PreviewNav><LiveEscapes view="log" panel /></PreviewNav>);
    await screen.findByText("3 confirmed");
    expect(screen.getByRole("link", { name: "Coverage" })).toHaveAttribute("href", "#/preview/crew/capacity-live-coverage");
    expect(posts(calls)).toHaveLength(0);
  });

  it("keeps a narrow unreadable log to one dash card, never four tiles", async () => {
    stubWidth(600);
    answers.log = { status: 500, body: { code: "unreadable", message: "The escape log on this device can’t be read." } };
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText(/Can’t read escapes/)).toBeInTheDocument();
    expect(screen.getAllByText("—")).toHaveLength(1);
    expect(screen.getAllByText(/Not shown while the log can’t be read/)).toHaveLength(1);
  });

  it("reads the log once and sends no write, at either narrow width", async () => {
    stubWidth(600);
    render(<LiveEscapes view="log" panel />);
    await screen.findByText("3 confirmed");
    render(<LiveEscapes view="log" />);
    await screen.findByText("Counted against");
    expect(calls.filter(({ url }) => url.startsWith("/api/crew/escapes?"))).toHaveLength(2);
    expect(posts(calls)).toHaveLength(0);
  });

  it("links the empty escape log to Reviewer activity with project context instead of an unavailable Review queue (UX-238)", async () => {
    answers.log = {
      status: 200,
      body: log({
        total: 0,
        confirmed: 0,
        possible: 0,
        dismissed: 0,
        rows: [],
      }),
    };
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText(/No escapes in the last/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Open Reviewer activity" })).toHaveAttribute("href", "#/crew/activity?filter=reviewer&project=p-app");
    expect(screen.queryByRole("link", { name: "Open the Review queue" })).toBeNull();
  });
});

describe("the route counts card on the real counts route", () => {
  it("reads one area's counts from the connection flag without a preview probe", async () => {
    window.location.hash = "#/preview/crew/escape-route-counts?area=web/app";
    answers.counts = { status: 200, body: areaCounts() };
    render(<LiveRouteCounts variant="counts" />);
    expect(await screen.findByText(/Escape counts in web\/app/)).toBeInTheDocument();
    expect(screen.getByText(/12 merges · 1 possible · 2 confirmed · 0 dismissed/)).toBeInTheDocument();
    expect(calls.some(({ url }) => url.includes("/api/crew/preview"))).toBe(false);
    expect(posts(calls)).toHaveLength(0);
  });

  it("draws nothing and reads no route while Crew Preview is off", () => {
    useConnection.setState({ crewPreview: false });
    const { container } = render(<LiveRouteCounts variant="counts" />);
    expect(container).toBeEmptyDOMElement();
    expect(calls).toEqual([]);
  });
});

describe("escape log paging for older entries (UX-521)", () => {
  const makeRows = (count: number, offset = 0, sameTime = false) =>
    Array.from({ length: count }, (_, idx) => {
      const n = offset + idx + 1;
      return row({
        id: `esc-${String(n).padStart(4, "0")}`,
        state: "confirmed",
        reason: `Escape row ${n}`,
        found_unix: sameTime ? 1_762_500_000 : 1_762_500_000 - n,
        decided_unix: 1_762_501_000,
        decided_by: "person",
      });
    });

  it.each([49, 50])("omits Load more when all %i entries fit on the first page", async (total) => {
    answers.log = { status: 200, body: log({ total, rows: makeRows(total) }) };
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText(`Escape row ${total}`)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Load more" })).toBeNull();
  });

  it("loads the 51st entry with offset=50, focuses the newly loaded row, and hides Load more at the end", async () => {
    const user = userEvent.setup();
    const all = makeRows(51);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string) => {
        const url = String(input);
        calls.push({ url });
        if (url.includes("/api/crew/escapes?")) {
          const offset = Number(new URL(url, "http://localhost").searchParams.get("offset") ?? "0");
          return new Response(JSON.stringify(log({ total: 51, rows: all.slice(offset, offset + 50) })), { status: 200 });
        }
        return new Response(JSON.stringify([project]), { status: 200 });
      }),
    );
    render(<LiveEscapes view="log" />);
    const loadMore = await screen.findByRole("button", { name: "Load more" });
    expect(screen.getByText(/Showing 50 of 51/)).toBeInTheDocument();
    loadMore.focus();
    await user.keyboard("{Enter}");
    const row51 = await screen.findByRole("button", { name: "Escape row 51" });
    expect(row51).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Load more" })).toBeNull();
    expect(calls.some(({ url }) => url === "/api/crew/escapes?project=p-app&offset=50")).toBe(true);
  });

  it("pages 5,000 entries with equal timestamps in narrow window mode, handles failed load and retry, and preserves state filter on Possible", async () => {
    const user = userEvent.setup();
    stubWidth(390);
    const page1 = makeRows(50, 0, true);
    const page2 = makeRows(50, 50, true);
    let failSecond = true;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string) => {
        const url = String(input);
        calls.push({ url });
        if (url.includes("/api/crew/escapes?")) {
          const params = new URL(url, "http://localhost").searchParams;
          const offset = Number(params.get("offset") ?? "0");
          if (offset === 50 && failSecond) {
            failSecond = false;
            return new Response(JSON.stringify({ code: "unreadable", message: "Busy." }), { status: 503 });
          }
          return new Response(JSON.stringify(log({ total: 5000, rows: offset === 0 ? page1 : page2 })), { status: 200 });
        }
        if (url.includes("/api/crew/escapes/possible")) {
          return new Response(JSON.stringify({ project: "p-app", as_of: 1, total: 1, rows: [row({ id: "p-1" })] }), { status: 200 });
        }
        return new Response(JSON.stringify([project]), { status: 200 });
      }),
    );

    const { unmount } = render(<LiveEscapes view="log" />);
    expect(await screen.findByText(/Showing 50 of 5,000 · newest found first/)).toBeInTheDocument();
    const loadMore = screen.getByRole("button", { name: "Load more" });
    loadMore.focus();
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent(/Couldn’t load older escapes/);
    const retry = screen.getByRole("button", { name: "Try again" });
    expect(retry).toHaveFocus();
    expect(screen.getByText("Escape row 50")).toBeInTheDocument();

    await user.keyboard("{Enter}");
    const row51 = await screen.findByRole("button", { name: "Escape row 51" });
    expect(row51).toHaveFocus();
    expect(screen.getByText("Escape row 100")).toBeInTheDocument();
    expect(screen.getByText(/Showing 100 of 5,000 · newest found first/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Load more" })).toBeInTheDocument();
    unmount();

    // Confirmed escapes table on Possible preserves state=confirmed when paging older entries.
    render(<LiveEscapes view="possible" />);
    await user.click(await screen.findByRole("button", { name: "Load more" }));
    expect(await screen.findByRole("button", { name: "Escape row 100" })).toBeInTheDocument();
    expect(calls.some(({ url }) => url === "/api/crew/escapes?project=p-app&state=confirmed&offset=50")).toBe(true);
  });

  it("UX-564 & UX-566: stacks route preview columns, wraps unbroken area paths, constrains ProjectChip, and wraps mark dialog fix field", async () => {
    const second = { ...project, id: "p-two", name: "another-long-project-name" };
    useWorkspace.setState({ projects: { data: [project, second], loading: false, error: null } });
    answers.projects = { status: 200, body: [project, second] };
    answers.counts = { status: 200, body: { ...areaCounts(), merges: 0, engines: [] } };
    const longArea = "web/src/very/deep/unbroken/synthetic/area/path/without/any/spaces";
    window.location.hash = `#/preview/crew/escape-route-counts?area=${encodeURIComponent(longArea)}`;
    try {
      const { container } = render(<LiveRouteCounts variant="counts" />);
      expect(await screen.findByText(longArea)).toBeInTheDocument();
      expect(container.querySelector(".cx-rtc-head .cx-rtc-area")).toHaveTextContent(`Escape counts in ${longArea}`);
      expect(container.querySelector(".empty-title")).toHaveTextContent(`No merge touched ${longArea} in the last 60 days`);
      const trigger = screen.getByRole("button", { name: project.name });
      expect(trigger).toHaveClass("cx-t10sel");
      expect(trigger.querySelector(".cx-t10lbl")).toHaveTextContent(project.name);

      const css = readFileSync(join(__dirname, "../../shared/design.css"), "utf8");
      expect(css).toMatch(/@media \(max-width:640px\)\{[^}]*\.cx-rtc\{grid-template-columns:minmax\(0,1fr\)/);
      expect(css).toMatch(/\.cx-rtc-area\{[^}]*overflow-wrap:anywhere/);
      expect(css).toMatch(/\.cx-t10sel\{[^}]*max-width:100%/);
      expect(css).toMatch(/\.cx-cwdlg \.cx-fld2 \.cx-inp\{[^}]*white-space:normal;[^}]*overflow-wrap:anywhere;/);

      const fieldsCss = readFileSync(join(__dirname, "../../../../product/ui/styles/fields-dialogs.css"), "utf8");
      const emptyRule = /\.empty\s*\{([^}]*)\}/.exec(fieldsCss)?.[1] ?? "";
      expect(emptyRule).toMatch(/min-width:\s*0;/);
      expect(emptyRule).toMatch(/max-width:\s*100%;/);
      expect(emptyRule).toMatch(/overflow-wrap:\s*anywhere;/);
      const emptyTitleRule = /\.empty-title\s*\{([^}]*)\}/.exec(fieldsCss)?.[1] ?? "";
      expect(emptyTitleRule).toMatch(/max-width:\s*100%;/);
      expect(emptyTitleRule).toMatch(/overflow-wrap:\s*anywhere;/);
    } finally {
      window.location.hash = "";
    }
  });
});

describe("UX-571: escape log history Back pagination and focus restoration", () => {
  const makeTiedRows = (total: number) =>
    Array.from({ length: total }, (_, idx) =>
      row({ id: `tie-${999 - idx}`, state: "confirmed", reason: `Synthetic revert ${idx}`, found_unix: 1_762_500_000, decided_unix: 1_762_501_000, decided_by: "person" }),
    );

  function EscapeRouteApp() {
    const route = useRoute();
    const crewPage = route.name === "settings" ? route.crewPage : undefined;
    const view = crewPage === "possible" ? "possible" : crewPage === "escape" ? "detail" : "log";
    return <LiveEscapes view={view} id={route.name === "settings" ? route.id : undefined} initial={route.name === "settings" ? route.repo : undefined} />;
  }

  function stubPagedRoutes(
    getList: (repo: string | null, state: string | null, offset: number) => Response,
    projectList = [project],
    getPossible: () => Promise<Response> | Response = () => new Response(JSON.stringify({ project: "p-app", as_of: 1, total: 1, rows: [row({ id: "p-1" })] }), { status: 200 }),
  ) {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string) => {
        const url = String(input);
        calls.push({ url });
        if (url.includes("/api/crew/escapes/possible")) return getPossible();
        if (url.includes("/api/crew/escapes?")) {
          const p = new URL(url, "http://localhost").searchParams;
          return getList(p.get("project"), p.get("state"), Number(p.get("offset") ?? "0"));
        }
        if (/\/api\/crew\/escapes\/[A-Za-z0-9-]+$/.test(url)) {
          return new Response(JSON.stringify({ escape: row({ id: "tie-899", state: "confirmed" }), events: [], truncated: false, check: null }), { status: 200 });
        }
        return new Response(JSON.stringify(projectList), { status: 200 });
      }),
    );
  }

  const loadPage3AndOpen = async (user: ReturnType<typeof userEvent.setup>, targetName: string, withRetry = false) => {
    await user.click(await screen.findByRole("button", { name: "Load more" }));
    if (withRetry) {
      (await screen.findByRole("button", { name: "Try again" })).focus();
      await user.keyboard("{Enter}");
    }
    await screen.findByRole("button", { name: "Synthetic revert 50" });
    await user.click(screen.getByRole("button", { name: "Load more" }));
    const target = await screen.findByRole("button", { name: targetName });
    expect(screen.getByRole("button", { name: "Synthetic revert 102" })).toBeInTheDocument();
    await user.click(target);
    expect(await screen.findByText("Incident")).toBeInTheDocument();
  };

  it("restores page 3 (normal & retried), equal-timestamp row focus, and scroll clearance on Back, while keeping breadcrumb separate", async () => {
    const user = userEvent.setup();
    const tied = makeTiedRows(103);
    const generalRows = [row({ id: "gen-1", state: "possible", reason: "General undecided escape" })];
    let failPage2Once = true;
    let releasePossible: (() => void) | null = null;
    let holdBackPossible = false;
    const scrollIntoView = vi.fn();
    const origScroll = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = scrollIntoView;
    stubPagedRoutes(
      (_repo, state, offset) => {
        if (state !== "confirmed") return new Response(JSON.stringify(log({ total: 1, rows: generalRows })), { status: 200 });
        if (offset === 50 && failPage2Once) {
          failPage2Once = false;
          return new Response(JSON.stringify({ code: "unreadable", message: "Busy." }), { status: 503 });
        }
        return new Response(JSON.stringify(log({ total: tied.length, rows: tied.slice(offset, offset + 50) })), { status: 200 });
      },
      [project],
      () => {
        const res = new Response(JSON.stringify({ project: "p-app", as_of: 1, total: 1, rows: [row({ id: "p-1" })] }), { status: 200 });
        return holdBackPossible ? new Promise<Response>((resolve) => { releasePossible = () => resolve(res); }) : res;
      },
    );

    window.history.replaceState(null, "", "#/settings/crew/escapes/possible?repo=p-app");
    try {
      render(<EscapeRouteApp />);
      await loadPage3AndOpen(user, "Synthetic revert 100", true);
      await user.click(screen.getByRole("button", { name: "Escape log" }));
      expect(await screen.findByRole("button", { name: "General undecided escape" })).toBeInTheDocument();
      expect(window.location.hash).toBe("#/settings/crew/escapes");
      expect(screen.queryByRole("button", { name: "Synthetic revert 100" })).toBeNull();

      // Browser Back twice (general log -> detail -> possible) replays pages 1..3, keeps focus & re-scrolls after possible resolves.
      scrollIntoView.mockClear();
      act(() => window.history.back());
      await screen.findByText("Incident");
      holdBackPossible = true;
      const backAt = calls.length;
      act(() => window.history.back());
      await waitFor(() => expect(window.location.hash).toBe("#/settings/crew/escapes/possible?repo=p-app"));
      const restored101 = await screen.findByRole("button", { name: "Synthetic revert 100" });
      await waitFor(() =>
        expect(calls.slice(backAt).filter((c) => c.url.includes("state=confirmed")).map((c) => c.url)).toEqual([
          "/api/crew/escapes?project=p-app&state=confirmed",
          "/api/crew/escapes?project=p-app&state=confirmed&offset=50",
          "/api/crew/escapes?project=p-app&state=confirmed&offset=100",
        ]),
      );
      scrollIntoView.mockClear();
      await act(async () => { releasePossible?.(); });
      expect(await screen.findByText(/1 possible escape\./)).toBeInTheDocument();
      expect(restored101).toHaveFocus();
      expect(restored101).toHaveAttribute("data-focus-kept", "true");
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
      expect(readFileSync(join(__dirname, "escape-live.css"), "utf8")).toMatch(/\.cx-t14pg\s+\.cx-linkname\[data-escape-id\]\s*\{[^}]*scroll-margin-block:\s*12px;/);
    } finally {
      Element.prototype.scrollIntoView = origScroll;
      window.history.replaceState(null, "", "#/");
    }
  });

  it("falls back to nearby row, empty possible heading, and drops stale rows/override on project change or fresh nav", async () => {
    const user = userEvent.setup();
    const second = { ...project, id: "p-two", name: "second-repo" };
    useWorkspace.setState({ projects: { data: [project, second], loading: false, error: null } });
    let appRows = makeTiedRows(103);
    const twoRows = [row({ id: "two-1", project: "p-two", state: "confirmed", reason: "Second repo escape" })];
    let possibleTotal = 1;
    let releasePossible: (() => void) | null = null;
    stubPagedRoutes(
      (repo, _state, offset) => {
        const list = repo === "p-two" ? twoRows : appRows;
        return new Response(JSON.stringify(log({ project: repo ?? "p-app", total: list.length, rows: list.slice(offset, offset + 50) })), { status: 200 });
      },
      [project, second],
      () =>
        new Promise<Response>((resolve) => {
          const res = new Response(JSON.stringify({ project: "p-app", as_of: 1, total: possibleTotal, rows: possibleTotal ? [row({ id: "p-1" })] : [] }), { status: 200 });
          releasePossible = () => resolve(res);
          if (possibleTotal > 0) resolve(res);
        }),
    );

    window.history.replaceState(null, "", "#/settings/crew/escapes?repo=p-app");
    try {
      render(<EscapeRouteApp />);
      await loadPage3AndOpen(user, "Synthetic revert 100");
      appRows = appRows.filter((one) => one.id !== "tie-899");
      act(() => window.history.back());
      await waitFor(() => expect(screen.queryByRole("button", { name: "Synthetic revert 100" })).toBeNull());
      await waitFor(() => expect(screen.getByRole("button", { name: "Synthetic revert 101" })).toHaveFocus());

      // Switching project drops stale rows; fresh navigation to ?repo=p-app does not keep p-two override.
      await user.click(screen.getByRole("button", { name: project.name }));
      await user.click(await screen.findByRole("menuitem", { name: second.name }));
      expect(await screen.findByRole("button", { name: "Second repo escape" })).not.toHaveFocus();
      expect(screen.queryByRole("button", { name: "Synthetic revert 101" })).toBeNull();
      await user.click(screen.getByRole("button", { name: "Second repo escape" }));
      await screen.findByText("Incident");
      act(() => { window.location.hash = "#/settings/crew/escapes?repo=p-app"; });
      expect(await screen.findByRole("button", { name: "Synthetic revert 0" })).toBeInTheDocument();

      // Possible resolving to 0 after confirmed settles moves focus cleanly to the empty heading.
      act(() => { window.location.hash = "#/settings/crew/escapes/possible?repo=p-app"; });
      await screen.findByRole("tab", { name: /Possible/, selected: true });
      await user.click(await screen.findByRole("button", { name: "Synthetic revert 0" }));
      await screen.findByText("Incident");
      possibleTotal = 0;
      act(() => window.history.back());
      await screen.findByRole("button", { name: "Synthetic revert 0" });
      await act(async () => { releasePossible?.(); });
      await waitFor(() => expect(screen.getByText("Nothing waits for you")).toHaveFocus());
    } finally {
      window.history.replaceState(null, "", "#/");
    }
  });
});
